use std::io::{Cursor, Read};
use std::sync::Arc;

use crate::cred;
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use cred::{Cred, WithCred};
use http_body_util::BodyExt;
use pyn_core::memory::{
    MemoryAccessStore, MemoryAuditStore, MemoryMetadataStore, MemoryObjectStore,
};
use pyn_core::{
    AccessConfig, AccessMode, AccessService, ArchiveLimits, AuthProvider, RateLimits,
    RegistrationMode, Repositories, Rules, SystemClock, UserId,
};
use pyn_proto as api;
use pyn_server::auth::{BearerAuth, DevHeaderAuth};
use pyn_server::request_limits::RequestLimits;
use pyn_server::{AppState, router_with};
use serde_json::json;
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";

async fn server() -> Router {
    build(RateLimits::default(), ArchiveLimits::default()).await
}

async fn build(limits: RateLimits, archive: ArchiveLimits) -> Router {
    build_with(limits, archive, RequestLimits::default()).await
}

async fn build_with(
    limits: RateLimits,
    archive: ArchiveLimits,
    request_limits: RequestLimits,
) -> Router {
    let clock = Arc::new(SystemClock);
    let objects = Arc::new(MemoryObjectStore::new());
    let audit = Arc::new(MemoryAuditStore::new());
    let meta = Arc::new(MemoryMetadataStore::new());
    let access = Arc::new(
        AccessService::new(
            Arc::new(MemoryAccessStore::new()),
            clock.clone(),
            Arc::new(pyn_core::MemoryLimitEvents::new()),
        )
        .with_config(AccessConfig {
            registration: RegistrationMode::Open,
            access_mode: AccessMode::Public,
            require_email_verification: false,
            limits,
            ..AccessConfig::default()
        })
        .with_registry(meta.clone())
        .with_audit(audit.clone()),
    );
    access.admin_for_tests(&UserId::new("root")).await.unwrap();
    let repos = Arc::new(
        Repositories::new(
            meta,
            objects.clone(),
            audit,
            access.clone(),
            clock,
            Rules::empty(),
        )
        .with_archive_limits(archive),
    );
    router_with(
        AppState {
            repos,
            objects,
            access: access.clone(),
            auth: Arc::new(BearerAuth { access }),
            dev_auth: Some(Arc::new(DevHeaderAuth) as Arc<dyn AuthProvider>),
            trusted_proxies: pyn_server::TrustedProxies::parse("10.0.0.1").unwrap(),
            updates: None,
            storage: Default::default(),
            certificate: Default::default(),
            ready: Default::default(),
        },
        request_limits,
    )
    .layer(axum::Extension(axum::extract::ConnectInfo(
        std::net::SocketAddr::from(([10, 0, 0, 1], 4000)),
    )))
}

struct Reply {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    body: Vec<u8>,
}

impl Reply {
    fn json<T: serde::de::DeserializeOwned>(&self) -> T {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&self.body)))
    }

    fn code(&self) -> String {
        self.json::<api::ErrorBody>().code
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn header(&self, name: &str) -> &str {
        self.headers[name].to_str().unwrap()
    }

    /// Every entry: its name, unix mode and bytes, in archive order.
    fn entries(&self) -> Vec<(String, u32, Vec<u8>)> {
        let mut zip = zip::ZipArchive::new(Cursor::new(self.body.clone()))
            .unwrap_or_else(|e| panic!("{e}: {} bytes", self.body.len()));
        (0..zip.len())
            .map(|i| {
                let mut f = zip.by_index(i).unwrap();
                let mut bytes = Vec::new();
                f.read_to_end(&mut bytes).unwrap();
                (f.name().unwrap().to_string(), f.unix_mode().unwrap(), bytes)
            })
            .collect()
    }

    fn names(&self) -> Vec<String> {
        self.entries().into_iter().map(|(n, _, _)| n).collect()
    }
}

/// `who` is a bearer token, a development user name, or empty for no credentials.
async fn send(
    app: &Router,
    who: &str,
    method: &str,
    uri: &str,
    content_type: &str,
    body: Vec<u8>,
    extra: &[(&str, &str)],
) -> Reply {
    let mut b = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", content_type);
    b = b.cred(&Cred::who(who));
    for (k, v) in extra {
        b = b.header(*k, *v);
    }
    let r = app
        .clone()
        .oneshot(b.body(Body::from(body)).unwrap())
        .await
        .unwrap();
    let (parts, body) = r.into_parts();
    Reply {
        status: parts.status,
        headers: parts.headers,
        body: body.collect().await.unwrap().to_bytes().to_vec(),
    }
}

async fn call(
    app: &Router,
    who: &str,
    method: &str,
    uri: &str,
    body: Option<serde_json::Value>,
) -> Reply {
    let bytes = body.map(|b| b.to_string().into_bytes()).unwrap_or_default();
    send(app, who, method, uri, "application/json", bytes, &[]).await
}

async fn archive(app: &Router, who: &str, repo: &str, query: &str) -> Reply {
    call(
        app,
        who,
        "GET",
        &format!("/v1/repos/{repo}/archive{query}"),
        None,
    )
    .await
}

async fn token_for(app: &Router, name: &str) -> String {
    let body = json!({"username": name, "password": PASSWORD});
    let r = call(app, "", "POST", "/v1/register", Some(body.clone())).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    let r = call(app, "", "POST", "/v1/login", Some(body)).await;
    r.json::<api::CreatedToken>().token
}

async fn make_repo(app: &Router, who: &str, name: &str, visibility: &str) {
    let body = json!({"name": name, "visibility": visibility});
    let r = call(app, who, "POST", "/v1/repos", Some(body)).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
}

/// A commit on the default branch; returns its id.
async fn commit(
    app: &Router,
    who: &str,
    repo: &str,
    path: &str,
    bytes: &[u8],
    mode: &str,
) -> String {
    let put = send(
        app,
        who,
        "PUT",
        &format!("/v1/repos/{repo}/objects"),
        "application/octet-stream",
        bytes.to_vec(),
        &[],
    )
    .await;
    assert_eq!(put.status, StatusCode::OK, "{}", put.text());
    let content = put.json::<api::PutObjectResponse>().content;
    let body = json!({"path": path, "content": content, "file_mode": mode, "base_revision": null, "message": "m"});
    let r = call(
        app,
        who,
        "POST",
        &format!("/v1/repos/{repo}/checkin"),
        Some(body),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let head = call(
        app,
        who,
        "GET",
        &format!("/v1/repos/{repo}/branches/main"),
        None,
    )
    .await;
    head.json::<api::Branch>().commit.unwrap()
}

#[tokio::test]
async fn a_branch_a_tag_and_a_commit_download_with_their_files_and_names() {
    let app = server().await;
    let alice = token_for(&app, "alice").await;
    make_repo(&app, &alice, "game", "public").await;
    let c1 = commit(&app, &alice, "alice/game", "docs/a.txt", b"one", "100644").await;
    let r = call(
        &app,
        &alice,
        "POST",
        "/v1/repos/alice/game/tags",
        Some(json!({"name": "rel/1.0"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let c2 = commit(&app, &alice, "alice/game", "b.txt", b"two", "100644").await;

    let main = archive(&app, "", "alice/game", "").await;
    assert_eq!(
        main.status,
        StatusCode::OK,
        "readable signed out when public"
    );
    assert_eq!(main.header("content-type"), "application/zip");
    assert!(
        main.header("content-disposition")
            .starts_with("attachment; filename=\"alice-game-main.zip\""),
        "{}",
        main.header("content-disposition")
    );
    assert_eq!(main.header("x-content-type-options"), "nosniff");
    assert_eq!(main.header(api::REF_KIND_HEADER), "branch");
    assert_eq!(main.header(api::REF_COMMIT_HEADER), c2);
    assert_eq!(
        main.names(),
        [
            "alice-game-main/.pyn/pyn.toml",
            "alice-game-main/b.txt",
            "alice-game-main/docs/a.txt"
        ]
    );
    let files = main.entries();
    assert_eq!(files[1].2, b"two");
    assert_eq!(files[2].2, b"one");

    let tag = archive(&app, "", "alice/game", "?ref=rel/1.0").await;
    assert!(
        tag.header("content-disposition")
            .starts_with("attachment; filename=\"alice-game-rel-1.0.zip\""),
        "a slash in the ref is replaced"
    );
    assert_eq!(tag.header(api::REF_KIND_HEADER), "tag");
    assert_eq!(
        tag.names(),
        [
            "alice-game-rel-1.0/.pyn/pyn.toml",
            "alice-game-rel-1.0/docs/a.txt"
        ],
        "the tag's files only"
    );

    let by_id = archive(&app, "", "alice/game", &format!("?ref={}", &c1[..8])).await;
    assert_eq!(by_id.header(api::REF_KIND_HEADER), "commit");
    assert!(
        by_id
            .header("content-disposition")
            .contains(&format!("alice-game-{c1}.zip")),
        "an abbreviation is named by the full id"
    );
    assert_eq!(by_id.names().len(), 2);

    let r = call(
        &app,
        &alice,
        "POST",
        "/v1/repos/alice/game/branches",
        Some(json!({"name": "feature/x", "start": c1})),
    )
    .await;
    assert!(r.status.is_success(), "{}", r.text());
    let branch = archive(&app, "", "alice/game", "?branch=feature/x").await;
    assert!(
        branch
            .header("content-disposition")
            .contains("alice-game-feature-x.zip")
    );
    assert_eq!(branch.names().len(), 2);

    let r = archive(&app, "", "alice/game", "?ref=nope").await;
    assert_eq!(
        (r.status, r.code()),
        (StatusCode::NOT_FOUND, "ref_not_found".into())
    );
    let r = archive(&app, "", "alice/game", "?branch=rel/1.0").await;
    assert_eq!(r.code(), "branch_not_found", "branch names only a branch");
    let r = archive(&app, "", "alice/game", "?ref=main&branch=main").await;
    assert_eq!(
        (r.status, r.code()),
        (StatusCode::BAD_REQUEST, "invalid_request".into())
    );
}

#[tokio::test]
async fn large_files_stream_whole_and_modes_are_kept_without_links() {
    let app = server().await;
    let alice = token_for(&app, "alice").await;
    make_repo(&app, &alice, "game", "public").await;
    let text: Vec<u8> = (0..300_000u32)
        .flat_map(|i| format!("line {i}\n").into_bytes())
        .collect();
    let binary: Vec<u8> = (0..700_000u64).map(|i| (i * 7919 % 251) as u8).collect();
    commit(&app, &alice, "alice/game", "big.txt", &text, "100644").await;
    commit(&app, &alice, "alice/game", "big.bin", &binary, "100644").await;
    commit(
        &app,
        &alice,
        "alice/game",
        "run.sh",
        b"#!/bin/sh\n",
        "100755",
    )
    .await;
    commit(
        &app,
        &alice,
        "alice/game",
        "up",
        b"../../etc/passwd",
        "120000",
    )
    .await;

    let r = archive(&app, &alice, "alice/game", "").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert!(
        r.body.len() < text.len(),
        "text is compressed: {} bytes",
        r.body.len()
    );
    let entries = r.entries();
    let find = |name: &str| {
        entries
            .iter()
            .find(|(n, _, _)| n == &format!("alice-game-main/{name}"))
            .unwrap_or_else(|| panic!("{name}"))
    };
    assert_eq!(find("big.txt").2, text);
    assert_eq!(find("big.bin").2, binary);
    assert_eq!(find("run.sh").1, 0o100755);
    let link = find("up");
    assert_eq!(
        (link.1, link.2.as_slice()),
        (0o100644, b"../../etc/passwd".as_slice()),
        "a symlink is a plain file holding its target"
    );
    for (name, _, _) in &entries {
        assert!(
            name.starts_with("alice-game-main/") && !name.contains(".."),
            "{name}"
        );
    }
}

#[tokio::test]
async fn a_private_repository_downloads_only_for_its_members() {
    let app = server().await;
    let alice = token_for(&app, "alice").await;
    let bob = token_for(&app, "bob").await;
    make_repo(&app, &alice, "game", "private").await;
    commit(&app, &alice, "alice/game", "a.txt", b"one", "100644").await;

    for who in ["", bob.as_str()] {
        let r = archive(&app, who, "alice/game", "").await;
        assert_eq!(
            (r.status, r.code()),
            (StatusCode::NOT_FOUND, "repo_not_found".into()),
            "an outsider is told nothing exists"
        );
    }
    let r = archive(&app, &alice, "alice/game", "").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert_eq!(r.names().len(), 2);
}

#[tokio::test]
async fn archives_past_the_file_or_byte_limit_are_refused() {
    let files = build(
        RateLimits::default(),
        ArchiveLimits {
            max_files: 2,
            ..ArchiveLimits::default()
        },
    )
    .await;
    let alice = token_for(&files, "alice").await;
    make_repo(&files, &alice, "game", "public").await;
    let c1 = commit(&files, &alice, "alice/game", "a.txt", b"one", "100644").await;
    commit(&files, &alice, "alice/game", "b.txt", b"two", "100644").await;
    let r = archive(&files, &alice, "alice/game", "").await;
    assert_eq!(
        (r.status, r.code()),
        (StatusCode::PAYLOAD_TOO_LARGE, "archive_too_large".into())
    );
    let r = archive(&files, &alice, "alice/game", &format!("?ref={c1}")).await;
    assert_eq!(r.status, StatusCode::OK, "two files fit: {}", r.text());

    let bytes = build(
        RateLimits::default(),
        ArchiveLimits {
            max_bytes: 1_000,
            ..ArchiveLimits::default()
        },
    )
    .await;
    let alice = token_for(&bytes, "alice").await;
    make_repo(&bytes, &alice, "game", "public").await;
    commit(&bytes, &alice, "alice/game", "a.bin", &[7; 2_000], "100644").await;
    let r = archive(&bytes, &alice, "alice/game", "").await;
    assert_eq!(
        (r.status, r.code()),
        (StatusCode::PAYLOAD_TOO_LARGE, "archive_too_large".into())
    );
}

#[tokio::test]
async fn downloads_are_rate_limited_per_account_and_per_client_address() {
    let app = build(
        RateLimits {
            archive_per_caller: 2,
            ..RateLimits::default()
        },
        ArchiveLimits::default(),
    )
    .await;
    let alice = token_for(&app, "alice").await;
    make_repo(&app, &alice, "game", "public").await;
    let from = |who: &str, ip: &str| {
        let (app, who, ip) = (app.clone(), who.to_string(), ip.to_string());
        async move {
            send(
                &app,
                &who,
                "GET",
                "/v1/repos/alice/game/archive",
                "application/json",
                Vec::new(),
                &[("x-forwarded-for", ip.as_str())],
            )
            .await
        }
    };
    for _ in 0..2 {
        assert_eq!(from("", "203.0.113.9").await.status, StatusCode::OK);
    }
    let r = from("", "203.0.113.9").await;
    assert_eq!(
        (r.status, r.code()),
        (StatusCode::TOO_MANY_REQUESTS, "too_many_attempts".into())
    );
    assert!(r.headers.contains_key("retry-after"));
    assert_eq!(
        from("", "203.0.113.10").await.status,
        StatusCode::OK,
        "another address has its own count"
    );
    for _ in 0..2 {
        assert_eq!(from(&alice, "203.0.113.9").await.status, StatusCode::OK);
    }
    let r = from(&alice, "203.0.113.11").await;
    assert_eq!(
        r.status,
        StatusCode::TOO_MANY_REQUESTS,
        "an account is counted wherever it calls from"
    );
}

#[tokio::test]
async fn an_archive_keeps_its_slot_until_the_last_byte_is_sent() {
    let app = build_with(
        RateLimits::default(),
        ArchiveLimits::default(),
        RequestLimits {
            request_timeout: Some(std::time::Duration::from_millis(300)),
            max_expensive: 1,
            ..RequestLimits::default()
        },
    )
    .await;
    let alice = token_for(&app, "alice").await;
    make_repo(&app, &alice, "game", "public").await;
    commit(
        &app,
        &alice,
        "alice/game",
        "big.bin",
        &vec![7u8; 2 << 20],
        "100644",
    )
    .await;

    let request = Request::builder()
        .uri("/v1/repos/alice/game/archive")
        .cred(&Cred::who(&alice))
        .body(Body::empty())
        .unwrap();
    let held = app.clone().oneshot(request).await.unwrap();
    assert_eq!(held.status(), StatusCode::OK);
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let other = call(&app, &alice, "GET", "/v1/repos/alice/game/summary", None).await;
    assert_eq!(
        other.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        other.text()
    );

    let body = held.into_body().collect().await.unwrap().to_bytes();
    assert!(!body.is_empty());
    let after = call(&app, &alice, "GET", "/v1/repos/alice/game/summary", None).await;
    assert_eq!(after.status, StatusCode::OK, "{}", after.text());
}
