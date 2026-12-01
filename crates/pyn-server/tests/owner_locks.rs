//! `GET /v1/owners/{owner}/locks` and `POST /v1/owners/{owner}/force-unlock`: the owner-wide lock list with its filters
//! and paging, what an outsider sees of it, and the forced release with a refusal per path.

use std::sync::Arc;

use crate::cred;
use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use cred::{Cred, WithCred};
use http_body_util::BodyExt;
use pyn_core::memory::{
    MemoryAccessStore, MemoryAuditStore, MemoryMetadataStore, MemoryObjectStore,
};
use pyn_core::{
    AccessConfig, AccessMode, AccessService, AuthProvider, RegistrationMode, Repositories, Rules,
    SystemClock,
};
use pyn_server::auth::{BearerAuth, DevHeaderAuth};
use pyn_server::{AppState, router};
use serde_json::{Value, json};
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";
const RULES: &str = "[meta]\ndefault = \"shared\"\n[exclusive]\npaths = [\"Content/\"]\n";

struct World {
    app: Router,
    alice: Cred,
    bob: Cred,
    carol: Cred,
}

async fn call(
    app: &Router,
    cred: &Cred,
    method: Method,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut b = Request::builder().method(method).uri(uri).cred(cred);
    if body.is_some() {
        b = b.header("content-type", "application/json");
    }
    let body = body.map_or_else(Body::empty, |v| Body::from(v.to_string()));
    let r = app.clone().oneshot(b.body(body).unwrap()).await.unwrap();
    let status = r.status();
    let bytes = r.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn ok(app: &Router, cred: &Cred, method: Method, uri: &str, body: Option<Value>) -> Value {
    let (status, v) = call(app, cred, method.clone(), uri, body).await;
    assert!(status.is_success(), "{method} {uri}: {status} {v}");
    v
}

async fn account(app: &Router, name: &str) -> Cred {
    let body = json!({"username": name, "password": PASSWORD});
    let (status, _) = call(
        app,
        &Cred::SignedOut,
        Method::POST,
        "/v1/register",
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (_, v) = call(app, &Cred::SignedOut, Method::POST, "/v1/login", Some(body)).await;
    Cred::token(v["token"].as_str().unwrap())
}

/// alice owns `game` and `tools` (private) and `open` (public). bob writes in `game` and administers `tools`; dave
/// writes in all three and holds a lock in each, bob one in `game`; carol has no role anywhere.
async fn world() -> World {
    let clock = Arc::new(SystemClock);
    let meta = Arc::new(MemoryMetadataStore::new());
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
            access_mode: AccessMode::Public,
            require_email_verification: false,
            ..AccessConfig::default()
        })
        .with_registry(meta.clone())
        .with_audit(audit.clone()),
    );
    let repos = Arc::new(Repositories::new(
        meta,
        objects.clone(),
        audit,
        access.clone(),
        clock,
        Rules::from_toml(RULES).unwrap(),
    ));
    let app = router(AppState {
        repos,
        objects,
        access: access.clone(),
        auth: Arc::new(BearerAuth { access }),
        dev_auth: Some(Arc::new(DevHeaderAuth) as Arc<dyn AuthProvider>),
        trust_forwarded: false,
        trusted_proxies: 1,
        updates: None,
        storage: Default::default(),
        certificate: Default::default(),
        ready: Default::default(),
    });
    let (alice, bob, carol, dave) = (
        account(&app, "alice").await,
        account(&app, "bob").await,
        account(&app, "carol").await,
        account(&app, "dave").await,
    );
    for (name, visibility) in [
        ("game", "private"),
        ("tools", "private"),
        ("open", "public"),
    ] {
        let body = json!({"name": name, "visibility": visibility, "starter_policy": false});
        ok(&app, &alice, Method::POST, "/v1/repos", Some(body)).await;
    }
    for (repo, who, role) in [
        ("game", "bob", "writer"),
        ("tools", "bob", "admin"),
        ("game", "dave", "writer"),
        ("tools", "dave", "writer"),
        ("open", "dave", "writer"),
    ] {
        let uri = format!("/v1/repos/alice/{repo}/members/{who}");
        ok(&app, &alice, Method::PUT, &uri, Some(json!({"role": role}))).await;
    }
    for (repo, who, file) in [
        ("game", &dave, "Content/a.umap"),
        ("game", &bob, "Content/b.umap"),
        ("tools", &dave, "Content/c.umap"),
        ("open", &dave, "Content/d.umap"),
    ] {
        let uri = format!("/v1/repos/alice/{repo}/checkout");
        ok(&app, who, Method::POST, &uri, Some(json!({"path": file}))).await;
    }
    World {
        app,
        alice,
        bob,
        carol,
    }
}

impl World {
    async fn list(&self, cred: &Cred, query: &str) -> Value {
        ok(
            &self.app,
            cred,
            Method::GET,
            &format!("/v1/owners/alice/locks{query}"),
            None,
        )
        .await
    }
}

fn rows(page: &Value) -> Vec<String> {
    page["locks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            let holder = l["lock"]["owner"].as_str().unwrap_or("-");
            format!(
                "{}/{} {holder}",
                l["name"].as_str().unwrap(),
                l["lock"]["path"].as_str().unwrap()
            )
        })
        .collect()
}

#[tokio::test]
async fn the_owner_lists_every_lock_and_narrows_it_by_holder_repository_and_lease() {
    let w = world().await;
    let all = w.list(&w.alice, "").await;
    assert_eq!(
        rows(&all),
        [
            "game/Content/a.umap dave",
            "game/Content/b.umap bob",
            "open/Content/d.umap dave",
            "tools/Content/c.umap dave",
        ]
    );
    assert!(all["next_after"].is_null());
    let lock = &all["locks"][0]["lock"];
    assert_eq!(lock["identity"]["user"], "dave", "{lock}");
    assert!(lock["acquired_at"].is_string() && lock["expires_at"].is_string());

    assert_eq!(
        rows(&w.list(&w.alice, "?holder=Dave&repo=tools").await),
        ["tools/Content/c.umap dave"]
    );
    assert!(rows(&w.list(&w.alice, "?older_than_minutes=60").await).is_empty());
    assert_eq!(
        rows(&w.list(&w.alice, "?older_than_minutes=0").await).len(),
        4
    );
    assert!(
        rows(&w.list(&w.alice, "?expiring=true").await).is_empty(),
        "eight-hour leases are not within the 30-minute lead"
    );
    assert_eq!(
        rows(&w.list(&w.alice, "?expiring_within_minutes=600").await).len(),
        4
    );
    let (status, v) = call(
        &w.app,
        &w.alice,
        Method::GET,
        "/v1/owners/alice/locks?expiring=true&expiring_within_minutes=5",
        None,
    )
    .await;
    assert_eq!(
        (status, v["code"].as_str()),
        (StatusCode::BAD_REQUEST, Some("invalid_request"))
    );
}

#[tokio::test]
async fn pages_follow_next_after_and_a_malformed_cursor_is_refused() {
    let w = world().await;
    let first = w.list(&w.alice, "?limit=3").await;
    assert_eq!(rows(&first).len(), 3);
    assert_eq!(first["next_after"], "alice/open/Content/d.umap");
    let second = w
        .list(&w.alice, "?limit=3&after=alice/open/Content/d.umap")
        .await;
    assert_eq!(rows(&second), ["tools/Content/c.umap dave"]);
    assert!(second["next_after"].is_null());
    let (status, v) = call(
        &w.app,
        &w.alice,
        Method::GET,
        "/v1/owners/alice/locks?after=alice",
        None,
    )
    .await;
    assert_eq!(
        (status, v["code"].as_str()),
        (StatusCode::BAD_REQUEST, Some("invalid_request"))
    );
}

#[tokio::test]
async fn a_caller_sees_what_they_may_read_and_an_outsider_no_holder() {
    let w = world().await;
    assert_eq!(
        rows(&w.list(&w.bob, "").await),
        [
            "game/Content/a.umap dave",
            "game/Content/b.umap bob",
            "open/Content/d.umap -",
            "tools/Content/c.umap dave",
        ]
    );
    let seen = w.list(&w.carol, "").await;
    assert_eq!(rows(&seen), ["open/Content/d.umap -"]);
    let keys: Vec<_> = seen["locks"][0]["lock"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    assert_eq!(keys, ["path"], "only the path for an outsider");
    for query in [
        "?holder=dave",
        "?older_than_minutes=0",
        "?expiring_within_minutes=600",
    ] {
        assert!(
            rows(&w.list(&w.carol, query).await).is_empty(),
            "{query} would tell an outsider who holds what"
        );
    }
    let (status, _) = call(
        &w.app,
        &Cred::SignedOut,
        Method::GET,
        "/v1/owners/alice/locks",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_forced_release_removes_what_the_caller_may_and_reports_each_refusal() {
    let w = world().await;
    let uri = "/v1/owners/alice/force-unlock";
    for body in [
        json!({"reason": "left"}),
        json!({"reason": " ", "holder": "dave"}),
    ] {
        let (status, v) = call(&w.app, &w.bob, Method::POST, uri, Some(body)).await;
        assert_eq!(
            (status, v["code"].as_str()),
            (StatusCode::BAD_REQUEST, Some("invalid_request"))
        );
    }

    let done = ok(
        &w.app,
        &w.bob,
        Method::POST,
        uri,
        Some(json!({"reason": "dave left", "holder": "dave"})),
    )
    .await;
    let released: Vec<_> = done["released"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            format!(
                "{}/{} {}",
                l["name"].as_str().unwrap(),
                l["lock"]["path"].as_str().unwrap(),
                l["lock"]["owner"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(
        released,
        ["tools/Content/c.umap dave"],
        "bob administers tools"
    );
    let refused: Vec<_> = done["refused"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            format!(
                "{}/{} {}",
                r["name"].as_str().unwrap(),
                r["path"].as_str().unwrap(),
                r["code"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(
        refused,
        ["game/Content/a.umap forbidden"],
        "a writer may not force; open, where bob has no role, is not considered"
    );

    let audit = ok(
        &w.app,
        &w.alice,
        Method::GET,
        "/v1/repos/alice/tools/audit",
        None,
    )
    .await;
    let forced = audit["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["action"] == "force_unlock")
        .unwrap();
    assert_eq!(forced["actor"], "bob");
    assert_eq!(forced["path"], "Content/c.umap");
    assert!(
        forced["detail"].as_str().unwrap().contains("dave left"),
        "{forced}"
    );

    let done = ok(
        &w.app,
        &w.alice,
        Method::POST,
        uri,
        Some(json!({"reason": "cleanup", "holder": "dave"})),
    )
    .await;
    assert_eq!(done["released"].as_array().unwrap().len(), 2);
    assert!(done["refused"].as_array().unwrap().is_empty());
    assert_eq!(
        rows(&w.list(&w.alice, "").await),
        ["game/Content/b.umap bob"]
    );

    let (status, _) = call(
        &w.app,
        &w.carol,
        Method::POST,
        uri,
        Some(json!({"reason": "x", "repo": "open"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "nothing selected for an outsider");
}
