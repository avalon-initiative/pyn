//! The HTTP contract of first-run setup: what a fresh server serves, the token and the one-time administrator.

use crate::cred;
use cred::{Cred, WithCred};
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use pyn_core::memory::{
    MemoryAccessStore, MemoryAuditStore, MemoryMetadataStore, MemoryObjectStore, MemoryWebhookStore,
};

use pyn_core::{
    AccessConfig, AccessService, AccountId, DomainEvent, LimitEvents, Repositories, Rules,
    SystemClock, UserId,
};
use pyn_proto as api;
use pyn_server::auth::BearerAuth;
use pyn_server::events::WebhookLimitEvents;
use pyn_server::{AppState, router};
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef";
const PASSWORD: &str = "correct horse battery";

fn app() -> Router {
    app_with(Arc::new(pyn_core::MemoryLimitEvents::new())).0
}

fn app_with(events: Arc<dyn LimitEvents>) -> (Router, Arc<AccessService>) {
    let clock = Arc::new(SystemClock);
    let objects = Arc::new(MemoryObjectStore::new());
    let audit = Arc::new(MemoryAuditStore::new());
    let access = Arc::new(
        AccessService::new(Arc::new(MemoryAccessStore::new()), clock.clone(), events)
            .with_config(AccessConfig::default())
            .with_audit(audit.clone())
            .with_setup_token(TOKEN)
            .unwrap(),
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
        dev_auth: None,
        trusted_proxies: Default::default(),
        updates: None,
        storage: Default::default(),
        certificate: Default::default(),
        ready: Default::default(),
    });
    (app, access)
}

async fn send(app: &Router, req: Request<Body>) -> (StatusCode, Vec<u8>) {
    let r = app.clone().oneshot(req).await.unwrap();
    let status = r.status();
    (
        status,
        r.into_body().collect().await.unwrap().to_bytes().to_vec(),
    )
}

fn get(uri: &str) -> Request<Body> {
    Request::get(uri).body(Body::empty()).unwrap()
}

fn post(uri: &str, body: serde_json::Value) -> Request<Body> {
    Request::post(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn setup_body(token: &str) -> serde_json::Value {
    serde_json::json!({
        "token": token,
        "username": "root",
        "password": PASSWORD,
        "server_name": "Studio",
        "registration": "invite",
    })
}

fn code(body: &[u8]) -> String {
    serde_json::from_slice::<api::ErrorBody>(body).unwrap().code
}

#[tokio::test]
async fn a_fresh_server_serves_only_setup_and_the_health_check() {
    let app = app();
    assert_eq!(send(&app, get("/healthz")).await.0, StatusCode::OK);
    let (status, body) = send(&app, get("/v1/setup")).await;
    assert_eq!(status, StatusCode::OK);
    let info: api::SetupStatus = serde_json::from_slice(&body).unwrap();
    assert!(!info.initialised);

    for uri in ["/v1/registration", "/v1/me", "/v1/repos", "/openapi.json"] {
        let (status, body) = send(&app, get(uri)).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{uri}");
        assert_eq!(code(&body), "not_initialised");
    }
    let (status, body) = send(
        &app,
        post(
            "/v1/register",
            serde_json::json!({"username": "eve", "password": PASSWORD}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(code(&body), "not_initialised");
}

#[tokio::test]
async fn a_wrong_token_is_refused() {
    let app = app();
    let (status, body) = send(&app, post("/v1/setup", setup_body("wrong"))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(code(&body), "invalid_setup_token");
    let (_, body) = send(&app, get("/v1/setup")).await;
    assert!(
        !serde_json::from_slice::<api::SetupStatus>(&body)
            .unwrap()
            .initialised
    );
}

#[tokio::test]
async fn setup_creates_the_administrator_then_opens_the_server_and_never_runs_again() {
    let app = app();
    let (status, body) = send(&app, post("/v1/setup", setup_body(TOKEN))).await;
    assert_eq!(status, StatusCode::CREATED);
    let done: api::SetupCompleted = serde_json::from_slice(&body).unwrap();
    assert_eq!(done.user, "root");

    let (_, body) = send(&app, get("/v1/setup")).await;
    let info: api::SetupStatus = serde_json::from_slice(&body).unwrap();
    assert!(info.initialised);
    assert_eq!(info.server_name.as_deref(), Some("Studio"));
    assert_eq!(info.registration, "invite");

    let (_, body) = send(&app, get("/v1/registration")).await;
    let reg: api::RegistrationInfo = serde_json::from_slice(&body).unwrap();
    assert_eq!(reg.registration, "invite");

    let (status, body) = send(
        &app,
        post(
            "/v1/login",
            serde_json::json!({"username": "root", "password": PASSWORD}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));

    let (status, body) = send(&app, post("/v1/setup", setup_body(TOKEN))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(code(&body), "already_initialised");
}

#[tokio::test]
async fn the_setup_audit_entry_is_visible_to_the_administrator() {
    let app = app();
    send(&app, post("/v1/setup", setup_body(TOKEN))).await;
    let (_, body) = send(
        &app,
        post(
            "/v1/login",
            serde_json::json!({"username": "root", "password": PASSWORD}),
        ),
    )
    .await;
    let token = serde_json::from_slice::<serde_json::Value>(&body).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_string();
    let req = Request::get("/v1/admin/audit")
        .cred(&Cred::bearer(&token))
        .body(Body::empty())
        .unwrap();
    let (status, body) = send(&app, req).await;
    assert_eq!(status, StatusCode::OK);
    let page: api::AuditPage = serde_json::from_slice(&body).unwrap();
    assert_eq!(page.entries.len(), 1);
    assert_eq!(page.entries[0].action, "server_setup_completed");
}

#[tokio::test]
async fn setup_records_the_access_mode_and_a_new_server_is_private_by_default() {
    let before = app();
    let (_, body) = send(&before, get("/v1/setup")).await;
    let info: api::SetupStatus = serde_json::from_slice(&body).unwrap();
    assert_eq!(info.access_mode, "private");
    send(&before, post("/v1/setup", setup_body(TOKEN))).await;
    let (_, body) = send(&before, get("/v1/setup")).await;
    let info: api::SetupStatus = serde_json::from_slice(&body).unwrap();
    assert_eq!(info.access_mode, "private");

    let public = app();
    let mut body = setup_body(TOKEN);
    body["access_mode"] = "public".into();
    assert_eq!(
        send(&public, post("/v1/setup", body)).await.0,
        StatusCode::CREATED
    );
    let (_, body) = send(&public, get("/v1/setup")).await;
    let info: api::SetupStatus = serde_json::from_slice(&body).unwrap();
    assert_eq!(info.access_mode, "public");
    let (status, _) = send(&public, get("/v1/users/root")).await;
    assert_eq!(status, StatusCode::OK);

    let invalid = app();
    let mut body = setup_body(TOKEN);
    body["access_mode"] = "sideways".into();
    let (status, reply) = send(&invalid, post("/v1/setup", body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(code(&reply), "invalid_request");
}

#[tokio::test]
async fn event_bodies_name_the_address_recorded_at_setup() {
    let events = Arc::new(WebhookLimitEvents::new(
        Arc::new(MemoryWebhookStore::new()),
        "https://configured.example".into(),
    ));
    let (app, access) = app_with(events.clone());
    events.follow(&access);
    let named = || {
        let event = DomainEvent::AccountCreated {
            user: UserId::new("ana"),
            user_id: AccountId::new("u1"),
            pending_approval: false,
        };
        let draft = events.draft(event, chrono::Utc::now()).unwrap();
        serde_json::from_str::<serde_json::Value>(&draft.payload).unwrap()["server"].clone()
    };
    let mut body = setup_body(TOKEN);
    body["public_url"] = "https://recorded.example".into();
    let (status, answer) = send(&app, post("/v1/setup", body)).await;
    assert_eq!(status, StatusCode::CREATED, "{answer:?}");
    assert_eq!(access.public_url(), "https://recorded.example");
    assert_eq!(named(), access.public_url().as_str());
}
