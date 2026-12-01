//! Packed transfer (decision #1545): a push and a fetch as one streamed, compressed body of objects (`pyn-pack`).

use std::io::{self, Write};

use axum::body::{Body, Bytes};
use axum::extract::{Query, State};
use axum::http::{HeaderValue, header};
use axum::response::Response;
use futures_util::TryStreamExt;
use pyn_core::{FETCH_MAX_LIMIT, FetchQuery, Keying, ObjectId, Permission, PushObjects, PynError};
use pyn_pack::{Frame, FrameKind, PackReader, PackWriter};
use pyn_proto as api;
use tokio::io::AsyncReadExt;
use tokio::sync::mpsc;

use crate::caller::{RepoCaller, RepoReader};
use crate::json::Json;
use crate::push_api::{MAX_PUSH_BYTES, push_response};
use crate::{ApiResult, AppState, MAX_OBJECT_BYTES, RepoAddress, branch_of, parse_object_id};

/// The largest frame a packed push may carry; a larger file goes as chunks.
const MAX_FRAME: u64 = 16 << 20;
/// Frames in flight between the decoder or encoder thread and the handler.
const IN_FLIGHT: usize = 4;
const WRITE_BUFFER: usize = 64 << 10;

fn pack_error(e: pyn_pack::Error) -> PynError {
    match e {
        pyn_pack::Error::Mismatch { .. } => PynError::PushInvalid(e.to_string()),
        pyn_pack::Error::TooLarge { max, .. } => PynError::ObjectTooLarge { limit: max },
        e => PynError::InvalidRequest(e.to_string()),
    }
}

fn reader_of(body: Body) -> pyn_core::ObjectReader {
    Box::pin(tokio_util::io::StreamReader::new(
        body.into_data_stream().map_err(io::Error::other),
    ))
}

/// Decodes the body on a blocking thread, handing verified frames over a bounded channel.
fn decode(body: Body) -> mpsc::Receiver<Result<Frame, pyn_pack::Error>> {
    let (tx, rx) = mpsc::channel(IN_FLIGHT);
    let bridge = tokio_util::io::SyncIoBridge::new(reader_of(body));
    tokio::task::spawn_blocking(move || {
        let pack = match PackReader::new(bridge, MAX_FRAME) {
            Ok(pack) => pack,
            Err(e) => {
                let _ = tx.blocking_send(Err(e));
                return;
            }
        };
        for frame in pack {
            let stop = frame.is_err();
            if tx.blocking_send(frame).is_err() || stop {
                return;
            }
        }
    });
    rx
}

fn same(stored: ObjectId, frame: &Frame) -> Result<(), PynError> {
    if stored == frame.object_id() {
        return Ok(());
    }
    Err(PynError::PushInvalid(format!(
        "{} {} was stored as {stored}",
        frame.kind.name(),
        frame.object_id()
    )))
}

/// Like `/push`, with the blobs, chunks and large-file assemblies in the same body: they are stored as they arrive,
/// then the commits and trees are applied as one push.
#[utoipa::path(post, path = "/v1/repos/{owner}/{name}/push/packed", params(RepoAddress, ("branch" = Option<String>, Query, description = "the branch to push to; the default branch if omitted")),
    request_body(content = Vec<u8>, content_type = "application/x-pyn-pack", description = "a pack (docs/concepts/commits.md#packed-transfer): blob, chunk, assemble, tree and commit frames"),
    responses(
    (status = 200, body = api::PushResponse),
    (status = 409, body = api::ErrorBody, description = "as for /push: branch_exists, not_fast_forward, merge_conflict, lock_required, lock_held, stale_base, storage_limit_reached, review_required, policy_changed"),
    (status = 400, body = api::ErrorBody, description = "invalid_request for a body that is not a pack, a cut-short or malformed one, an unknown frame kind or a meta frame; push_invalid for a frame that does not hash to its id, an assembly that does not give its id, and as for /push; invalid_path as for /push; object_missing for a blob neither sent nor stored or a chunk an assembly lacks; invalid_rules"),
    (status = 413, body = api::ErrorBody, description = "object_too_large for a frame over 16 MiB or commits and trees over 64 MiB in all; push_too_large as for /push"),
    (status = 422, body = api::ErrorBody, description = "push_unsupported, as for /push"),
    (status = 404, body = api::ErrorBody, description = "commit_not_found for an unknown parent"),
    (status = 403, body = api::ErrorBody, description = "forbidden, as for /push"),
    (status = 429, body = api::ErrorBody, description = "uploads_busy: too many uploads by this user or on the server; Retry-After says how many seconds to wait"),
))]
pub(crate) async fn push_packed(
    State(s): State<AppState>,
    Query(query): Query<api::PackedPushQuery>,
    RepoCaller {
        repo,
        principal: who,
        ..
    }: RepoCaller,
    body: Body,
) -> ApiResult<Json<api::PushResponse>> {
    who.require(Permission::Checkin)?;
    repo.service.ensure_writable().await?;
    let _permit = s.repos.upload_permit(&who.user)?;
    let branch = branch_of(query.branch.as_deref());
    let mut frames = decode(body);
    let mut objects = PushObjects {
        commits: Vec::new(),
        trees: Vec::new(),
    };
    let mut held = 0usize;
    while let Some(frame) = frames.recv().await {
        let frame = frame.map_err(pack_error)?;
        let len = frame.body.len() as u64;
        match frame.kind {
            FrameKind::Blob | FrameKind::Chunk => {
                let keying = match frame.kind {
                    FrameKind::Blob => Keying::Blob { len },
                    _ => Keying::Raw,
                };
                let max = match frame.kind {
                    FrameKind::Blob => MAX_OBJECT_BYTES,
                    _ => pyn_chunk::MAX_CHUNK as u64,
                };
                let reader = Box::pin(io::Cursor::new(frame.body.clone()));
                let stored = repo.service.upload(reader, keying, Some(max), len).await?;
                same(stored, &frame)?;
            }
            FrameKind::Assemble => {
                let chunks: Vec<ObjectId> = frame.chunks().collect();
                let stored = repo
                    .service
                    .assemble(&chunks, Some(MAX_OBJECT_BYTES))
                    .await?;
                same(stored, &frame)?;
            }
            FrameKind::Commit | FrameKind::Tree => {
                held += frame.body.len();
                if held > MAX_PUSH_BYTES {
                    return Err(PynError::ObjectTooLarge {
                        limit: MAX_PUSH_BYTES as u64,
                    }
                    .into());
                }
                let id = frame.object_id();
                match frame.kind {
                    FrameKind::Commit => objects.commits.push((id, frame.body)),
                    _ => objects.trees.push((id, frame.body)),
                }
            }
            FrameKind::Meta => {
                return Err(PynError::InvalidRequest("a push carries no meta frame".into()).into());
            }
        }
    }
    let pushed = repo
        .service
        .push_commits_recorded(&who, branch, objects)
        .await?;
    push_response(&s, &repo, branch, pushed).await
}

/// A `Write` that hands its bytes to the response body in pieces; a closed body is a broken pipe.
struct ToBody {
    tx: mpsc::Sender<Result<Bytes, io::Error>>,
    buf: Vec<u8>,
}

impl ToBody {
    fn send(&mut self) -> io::Result<()> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let piece = Bytes::from(std::mem::take(&mut self.buf));
        self.tx
            .blocking_send(Ok(piece))
            .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))
    }
}

impl Write for ToBody {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(data);
        if self.buf.len() >= WRITE_BUFFER {
            self.send()?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.send()
    }
}

type Outgoing = Result<(FrameKind, Vec<u8>), String>;

/// Encodes frames on a blocking thread; an `Err` cuts the body off without the end marker, so the client sees a
/// truncated pack rather than a complete one.
fn encode(mut frames: mpsc::Receiver<Outgoing>, tx: mpsc::Sender<Result<Bytes, io::Error>>) {
    let failed = tx.clone();
    let out = ToBody {
        tx,
        buf: Vec::with_capacity(WRITE_BUFFER),
    };
    let result = (|| -> io::Result<()> {
        let mut pack = PackWriter::new(out)?;
        while let Some(next) = frames.blocking_recv() {
            let (kind, body) = next.map_err(io::Error::other)?;
            pack.object(kind, &body)?;
        }
        pack.finish()?.flush()
    })();
    if let Err(e) = result {
        let _ = failed.blocking_send(Err(e));
    }
}

/// The negotiation of `/fetch` answered with one pack: the branch heads, then every missing commit after its trees,
/// then the blobs at or under 1 MiB of `blobs_at` that `blobs_since` lacks.
#[utoipa::path(post, path = "/v1/repos/{owner}/{name}/fetch/packed", params(RepoAddress), request_body = api::PackedFetchRequest, responses(
    (status = 200, content_type = "application/x-pyn-pack", body = inline(crate::FileContent), description = "a pack (docs/concepts/commits.md#packed-transfer): a meta frame holding a PackedFetchMeta, tree and commit frames parents first, then blob frames"),
    (status = 400, body = api::ErrorBody, description = "invalid_request for a malformed id or too many haves"),
    (status = 404, body = api::ErrorBody, description = "branch_not_found for a branch the repository does not have; commit_not_found when blobs_at names neither a wanted branch nor a commit"),
))]
pub(crate) async fn fetch_packed(
    RepoReader { repo, .. }: RepoReader,
    Json(req): Json<api::PackedFetchRequest>,
) -> ApiResult<Response> {
    let haves: Vec<ObjectId> = req
        .haves
        .iter()
        .map(|h| parse_object_id(h))
        .collect::<Result<_, _>>()?;
    let mut query = FetchQuery {
        branches: req.branches,
        haves,
        cursor: None,
        limit: Some(FETCH_MAX_LIMIT),
    };
    let first = repo.service.fetch(&query).await?;
    let blobs_at = match req.blobs_at.as_deref() {
        None => None,
        Some(spec) => match first.refs.iter().find(|(b, _)| b == spec) {
            Some((_, head)) => *head,
            None => Some(repo.service.resolve_commit(spec).await?),
        },
    };
    let since = req
        .blobs_since
        .as_deref()
        .map(parse_object_id)
        .transpose()?;
    let blobs = match &blobs_at {
        Some(at) => repo.service.blobs_between(at, since.as_ref()).await?,
        None => Vec::new(),
    };
    let meta = serde_json::to_vec(&api::PackedFetchMeta {
        refs: first
            .refs
            .iter()
            .map(|(branch, head)| api::FetchRef {
                branch: branch.clone(),
                head: head.map(|h| h.to_hex()),
            })
            .collect(),
        blobs_at: blobs_at.map(|c| c.to_hex()),
    })
    .map_err(|e| PynError::Storage(e.to_string()))?;

    let (frames_tx, frames_rx) = mpsc::channel::<Outgoing>(IN_FLIGHT);
    let (body_tx, body_rx) = mpsc::channel(IN_FLIGHT);
    tokio::task::spawn_blocking(move || encode(frames_rx, body_tx));
    tokio::spawn(async move {
        let send = |item: Outgoing| {
            let tx = frames_tx.clone();
            async move { tx.send(item).await.is_ok() }
        };
        let produced: Result<(), PynError> = async {
            if !send(Ok((FrameKind::Meta, meta))).await {
                return Ok(());
            }
            let mut page = first;
            loop {
                for c in page.commits {
                    for (_, tree) in c.trees {
                        if !send(Ok((FrameKind::Tree, tree))).await {
                            return Ok(());
                        }
                    }
                    if !send(Ok((FrameKind::Commit, c.raw))).await {
                        return Ok(());
                    }
                }
                match page.next {
                    Some(next) => {
                        query.branches.clear();
                        query.cursor = Some(next);
                        page = repo.service.fetch(&query).await?;
                    }
                    None => break,
                }
            }
            for id in blobs {
                let mut found = repo.service.read_blob(&id, None).await?;
                if found.total > pyn_chunk::SMALL_OBJECT as u64 {
                    continue;
                }
                let mut bytes =
                    Vec::with_capacity(usize::try_from(found.total).unwrap_or_default());
                found
                    .reader
                    .read_to_end(&mut bytes)
                    .await
                    .map_err(|e| PynError::Storage(e.to_string()))?;
                if !send(Ok((FrameKind::Blob, bytes))).await {
                    return Ok(());
                }
            }
            Ok(())
        }
        .await;
        if let Err(e) = produced {
            tracing::warn!(error = %e, "a packed fetch stopped part way");
            let _ = frames_tx.send(Err(e.to_string())).await;
        }
    });
    let stream = futures_util::stream::unfold(body_rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    });
    let mut res = Response::new(Body::from_stream(stream));
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(pyn_pack::CONTENT_TYPE),
    );
    crate::content_type::harden(res.headers_mut());
    Ok(res)
}
