//! A path or query that does not parse is answered with the usual error body.

use std::sync::Arc;

use crate::cred;
use axum::body::Body;
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderMap, Request, StatusCode};
use cred::{Cred, WithCred};
use http_body_util::BodyExt;
use pyn_core::memory::{
    MemoryAccessStore, MemoryAuditStore, MemoryMetadataStore, MemoryObjectStore,
};
use pyn_core::{
    AccessService, AuthProvider, MetadataStore, RepoId, RepoRecord, RepoSettings, Repositories,
    Rules, SystemClock, UserId, Visibility,
};
use pyn_proto as api;
use pyn_server::auth::{BearerAuth, DevHeaderAuth};
use pyn_server::{AppState, router};
use tower::ServiceExt;

async fn app() -> axum::Router {
    let clock = Arc::new(SystemClock);
    let objects = Arc::new(MemoryObjectStore::new());
    let audit = Arc::new(MemoryAuditStore::new());
    let meta = Arc::new(MemoryMetadataStore::new());
    meta.create_repo(RepoRecord {
        id: RepoId::new("t"),
        owner: UserId::new("alice"),
        name: "game".into(),
        visibility: Visibility::Private,
        settings: RepoSettings::default(),
        storage_cap: None,
        object_format: Default::default(),
        initial_policy: None,
        import_policy: None,
        created_at: chrono::Utc::now(),
        about: Default::default(),
        fork_of: None,
        restriction: None,
    })
    .await
    .unwrap();
    let access = Arc::new(
        AccessService::new(
            Arc::new(MemoryAccessStore::new()),
            clock.clone(),
            Arc::new(pyn_core::MemoryLimitEvents::new()),
        )
        .with_registry(meta.clone())
        .with_audit(audit.clone()),
    );
    let repos = Arc::new(Repositories::new(
        meta,
        objects.clone(),
        audit,
        access.clone(),
        clock,
        Rules::from_toml("[meta]\ndefault = \"shared\"\n").unwrap(),
    ));
    router(AppState {
        repos,
        objects,
        access: access.clone(),
        auth: Arc::new(BearerAuth { access }),
        dev_auth: Some(Arc::new(DevHeaderAuth) as Arc<dyn AuthProvider>),
        trusted_proxies: Default::default(),
        updates: None,
        storage: Default::default(),
        certificate: Default::default(),
        ready: Default::default(),
    })
}

async fn get(uri: &str, who: &Cred) -> (StatusCode, HeaderMap, Vec<u8>) {
    let request = Request::get(uri).cred(who).body(Body::empty()).unwrap();
    let r = app().await.oneshot(request).await.unwrap();
    let (status, headers) = (r.status(), r.headers().clone());
    let body = r.into_body().collect().await.unwrap().to_bytes().to_vec();
    (status, headers, body)
}

async fn refused(uri: &str, who: &Cred) -> api::ErrorBody {
    let (status, headers, body) = get(uri, who).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}");
    assert_eq!(headers[CONTENT_TYPE], "application/json", "{uri}");
    let error: api::ErrorBody = serde_json::from_slice(&body).unwrap();
    assert_eq!(error.code, "invalid_request", "{uri}");
    error
}

#[tokio::test]
async fn a_query_that_does_not_parse_names_the_parameter() {
    let alice = Cred::dev("alice");
    for (uri, named) in [
        (
            "/v1/repos/alice/game/content?path=a.txt&revision=abc",
            "revision",
        ),
        ("/v1/repos/alice/game/content", "path"),
        ("/v1/repos/alice/game/locks?limit=abc", "limit"),
    ] {
        let error = refused(uri, &alice).await;
        assert!(error.message.contains(named), "{uri}: {}", error.message);
    }
}

#[tokio::test]
async fn a_path_segment_that_does_not_parse_says_what_it_was() {
    let alice = Cred::dev("alice");
    for uri in ["/v1/repos/alice/game/pulls/abc", "/v1/announcements/abc"] {
        let error = refused(uri, &alice).await;
        assert!(error.message.contains("abc"), "{uri}: {}", error.message);
    }
}

#[tokio::test]
async fn a_signed_out_route_refuses_a_path_that_is_not_utf8_the_same_way() {
    refused("/v1/users/%FF", &Cred::SignedOut).await;
}

#[tokio::test]
async fn an_lfs_query_that_does_not_parse_keeps_the_lfs_error_form() {
    let (status, headers, body) = get(
        "/v1/repos/alice/game/info/lfs/locks?limit=abc",
        &Cred::dev("alice"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(headers[CONTENT_TYPE], "application/vnd.git-lfs+json");
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(body["message"].as_str().unwrap().contains("limit"));
}
