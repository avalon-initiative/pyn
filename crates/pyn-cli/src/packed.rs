//! Packed transfer (decision #1545): a push or a fetch as one compressed pack of objects when the server offers it,
//! with the chunks of large files sent in parallel.

use std::collections::HashMap;
use std::io::Read;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Context, Result, bail};
use pyn_pack::PackReader;
use pyn_proto as api;

use crate::client::Api;
use crate::transport::Method;

/// Chunk uploads and large-file downloads at once.
pub const PARALLEL: usize = 4;
/// The largest frame the client accepts from a server.
const MAX_FRAME: u64 = 64 << 20;

/// Whether the server advertises packed transfer, asked once per server and run.
pub fn offered(api: &Api) -> bool {
    static SEEN: Mutex<Option<HashMap<String, bool>>> = Mutex::new(None);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(known) = seen.as_ref().and_then(|m| m.get(&api.base)) {
        return *known;
    }
    let offered = api
        .transport
        .send(api.anonymous(Method::GET, "/v1/capabilities"))
        .ok()
        .filter(|r| r.is_success())
        .and_then(|r| r.json::<api::ServerCapabilities>().ok())
        .is_some_and(|c| c.packed_transfer);
    seen.get_or_insert_default()
        .insert(api.base.clone(), offered);
    offered
}

pub fn push(api: &Api, branch: &str, pack: Vec<u8>) -> Result<api::PushResponse> {
    api.send(
        api.request(Method::POST, &api.repo_route("/push/packed")?)
            .query(&[("branch", branch)])
            .header("content-type", pyn_pack::CONTENT_TYPE)
            .body(pack),
    )?
    .json()
}

/// Starts a packed fetch; the frames are read and verified as they arrive.
pub fn fetch(
    api: &Api,
    request: &api::PackedFetchRequest,
) -> Result<(api::PackedFetchMeta, PackReader<Box<dyn Read + Send>>)> {
    let reply = api.send(
        api.request(Method::POST, &api.repo_route("/fetch/packed")?)
            .json(request),
    )?;
    let mut pack = PackReader::new(reply.into_reader(), MAX_FRAME)?;
    let first = pack
        .next_frame()?
        .context("the server's pack ended before its branch heads")?;
    if first.kind != pyn_pack::FrameKind::Meta {
        bail!("the server's pack does not start with its branch heads");
    }
    let meta = serde_json::from_slice(&first.body).context("the server's branch heads")?;
    Ok((meta, pack))
}

/// Runs `work` on every item with at most `PARALLEL` at once, stopping at the first error.
pub fn in_parallel<T: Sync>(items: &[T], work: impl Fn(&T) -> Result<()> + Sync) -> Result<()> {
    let next = AtomicUsize::new(0);
    let failed = Mutex::new(None);
    std::thread::scope(|scope| {
        for _ in 0..PARALLEL.min(items.len()) {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::SeqCst);
                    let Some(item) = items.get(at) else { return };
                    if let Err(e) = work(item) {
                        next.store(items.len(), Ordering::SeqCst);
                        failed
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .get_or_insert(e);
                        return;
                    }
                }
            });
        }
    });
    match failed.into_inner().unwrap_or_else(|e| e.into_inner()) {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_work_covers_every_item_and_reports_a_failure() {
        let seen = Mutex::new(Vec::new());
        in_parallel(&(0..50).collect::<Vec<_>>(), |i| {
            seen.lock().unwrap().push(*i);
            Ok(())
        })
        .unwrap();
        let mut seen = seen.into_inner().unwrap();
        seen.sort();
        assert_eq!(seen, (0..50).collect::<Vec<_>>());
        let err = in_parallel(&[1, 2, 3], |i| match i {
            2 => bail!("two failed"),
            _ => Ok(()),
        })
        .unwrap_err();
        assert_eq!(err.to_string(), "two failed");
        in_parallel::<u8>(&[], |_| bail!("no items")).unwrap();
    }
}
