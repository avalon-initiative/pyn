//! `POST /v1/admin/revoke-all-sessions` (#1552).

use crate::cred;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use cred::{Cred, WithCred};
use http_body_util::BodyExt;
use pyn_core::memory::{
    MemoryAccessStore, MemoryAuditStore, MemoryMetadataStore, MemoryObjectStore,
};
use pyn_core::{
    AccessConfig, AccessService, AuthProvider, Registration, RegistrationMode, Repositories, Rules,
    SystemClock, UserId,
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
    who: &Cred,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, HeaderMap, Vec<u8>) {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .cred(who)
        .body(Body::from(body.map(|b| b.to_string()).unwrap_or_default()))
        .unwrap();
    let r = app.clone().oneshot(req).await.unwrap();
    let (status, headers) = (r.status(), r.headers().clone());
    let bytes = r.into_body().collect().await.unwrap().to_bytes().to_vec();
    (status, headers, bytes)
}

async fn sign_up(app: &Router, name: &str) -> Cred {
    let body = json!({"username": name, "password": PASSWORD});
    send(
        app,
        &Cred::SignedOut,
        "POST",
        "/v1/register",
        Some(body.clone()),
    )
    .await;
    let (_, _, bytes) = send(app, &Cred::SignedOut, "POST", "/v1/login", Some(body)).await;
    Cred::token(
        &serde_json::from_slice::<api::CreatedToken>(&bytes)
            .unwrap()
            .token,
    )
}

#[tokio::test]
async fn an_administrator_ends_every_credential_their_own_included() {
    let (app, access) = server();
    access
        .register(Registration::new("root", PASSWORD))
        .await
        .unwrap();
    access.admin_for_tests(&UserId::new("root")).await.unwrap();
    let (record, cookie) = access.start_session("root", PASSWORD, None).await.unwrap();
    let root = Cred::session(&cookie, &record.csrf_token);
    let alice = sign_up(&app, "alice").await;

    let (status, headers, bytes) = send(
        &app,
        &root,
        "POST",
        "/v1/admin/users/alice/access-sessions",
        Some(json!({"reason": "abuse_report"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let acting = Cred::Acting {
        cookie,
        csrf: serde_json::from_slice::<api::StartedAccessSession>(&bytes)
            .unwrap()
            .csrf_token,
        access: cred::set_cookie_value(&headers, api::ACCESS_SESSION_COOKIE).unwrap(),
    };
    let (status, _, _) = send(&app, &acting, "GET", "/v1/me", None).await;
    assert_eq!(status, StatusCode::OK);
    const URI: &str = "/v1/admin/revoke-all-sessions";

    for refused in [&alice, &acting] {
        let (status, _, _) = send(&app, refused, "POST", URI, Some(json!({}))).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    let (status, _, bytes) = send(&app, &root, "POST", URI, Some(json!({}))).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let done: api::SessionsRevoked = serde_json::from_slice(&bytes).unwrap();
    assert_eq!((done.web_sessions, done.access_sessions), (1, 1));

    for gone in [&root, &alice, &acting] {
        let (status, _, _) = send(&app, gone, "GET", "/v1/me", None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    let alice = sign_up(&app, "alice").await;
    let (status, _, bytes) = send(&app, &alice, "GET", "/v1/me/notices", None).await;
    assert_eq!(status, StatusCode::OK);
    let notices: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(notices[0]["kind"], "sessions_revoked");
}
