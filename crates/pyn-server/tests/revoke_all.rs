//! `POST /v1/admin/revoke-all-sessions` (#1552).

use crate::cred;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use cred::{Cred, WithCred};
use http_body_util::BodyExt;
use pyn_core::memory::{
    MemoryAccessStore, MemoryAuditStore, MemoryMetadataStore, MemoryObjectStore,
};
use pyn_core::{
    AccessConfig, AccessService, AuthProvider, RegistrationMode, Repositories, Rules, SystemClock,
    UserId,
};
use pyn_proto as api;
use pyn_server::auth::{BearerAuth, DevHeaderAuth};
use pyn_server::{AppState, router};
use serde_json::{Value, json};
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";

fn server() -> (Router, Arc<AccessService>) {
    let clock = Arc::new(SystemClock);
    let objects = Arc::new(MemoryObjectStore::new());
    let audit = Arc::new(MemoryAuditStore::new());
    let access = Arc::new(
        AccessService::new(
            Arc::new(MemoryAccessStore::new()),
            clock.clone(),
            Arc::new(pyn_core::MemoryLimitEvents::new()),
        )
        .with_config(AccessConfig {
            registration: RegistrationMode::Open,
            require_email_verification: false,
            ..AccessConfig::default()
        })
        .with_audit(audit.clone()),
    );
    let repos = Arc::new(Repositories::new(
        Arc::new(MemoryMetadataStore::new()),
        objects.clone(),
        audit,
        access.clone(),
        clock,
        Rules::empty(),
    ));
    let app = router(AppState {
        repos,
        objects,
        access: access.clone(),
        auth: Arc::new(BearerAuth {
            access: access.clone(),
        }),
        dev_auth: Some(Arc::new(DevHeaderAuth) as Arc<dyn AuthProvider>),
        trusted_proxies: Default::default(),
        updates: None,
        storage: Default::default(),
        certificate: Default::default(),
        ready: Default::default(),
    });
    (app, access)
}

async fn send(
    app: &Router,
    token: &str,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Vec<u8>) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .cred(&Cred::who(token))
        .body(Body::from(body.map(|b| b.to_string()).unwrap_or_default()))
        .unwrap();
    let r = app.clone().oneshot(req).await.unwrap();
    let status = r.status();
    (
        status,
        r.into_body().collect().await.unwrap().to_bytes().to_vec(),
    )
}

async fn sign_up(app: &Router, name: &str) -> String {
    let body = json!({"username": name, "password": PASSWORD});
    send(app, "", "POST", "/v1/register", Some(body.clone())).await;
    let (_, bytes) = send(app, "", "POST", "/v1/login", Some(body)).await;
    serde_json::from_slice::<api::CreatedToken>(&bytes)
        .unwrap()
        .token
}

#[tokio::test]
async fn an_administrator_ends_every_credential_their_own_included() {
    let (app, access) = server();
    let root = access.admin_for_tests(&UserId::new("root")).await.unwrap();
    let alice = sign_up(&app, "alice").await;
    let (status, bytes) = send(
        &app,
        &root,
        "POST",
        "/v1/admin/users/alice/access-sessions",
        Some(json!({"reason": "other", "notes": "a report"})),
    )
    .await;
    assert!(status.is_success());
    let session = serde_json::from_slice::<api::StartedAccessSession>(&bytes)
        .unwrap()
        .secret;
    const URI: &str = "/v1/admin/revoke-all-sessions";

    for refused in [&alice, &session] {
        let (status, _) = send(&app, refused, "POST", URI, Some(json!({}))).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    let (status, bytes) = send(&app, &root, "POST", URI, Some(json!({}))).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let done: api::SessionsRevoked = serde_json::from_slice(&bytes).unwrap();
    assert_eq!((done.sign_in_tokens, done.access_sessions), (2, 1));

    for gone in [&root, &alice, &session] {
        let (status, _) = send(&app, gone, "GET", "/v1/me", None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    let alice = sign_up(&app, "alice").await;
    let (status, bytes) = send(&app, &alice, "GET", "/v1/me/notices", None).await;
    assert_eq!(status, StatusCode::OK);
    let notices: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(notices[0]["kind"], "sessions_revoked");
}
