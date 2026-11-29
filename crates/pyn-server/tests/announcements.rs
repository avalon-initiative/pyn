//! The HTTP contract of instance announcements: administrators publish and remove, every signed-in user reads.

#[path = "common/cred.rs"]
mod cred;
use cred::{Cred, WithCred};
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use pyn_core::memory::{
    MemoryAccessStore, MemoryAuditStore, MemoryMetadataStore, MemoryObjectStore,
};
use pyn_core::{AccessService, AuthProvider, Repositories, Rules, SystemClock};
use pyn_proto as api;
use pyn_server::auth::{BearerAuth, DevHeaderAuth};
use pyn_server::{AppState, router};
use serde_json::{Value, json};
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";

fn server() -> Router {
    let clock = Arc::new(SystemClock);
    let objects = Arc::new(MemoryObjectStore::new());
    let audit = Arc::new(MemoryAuditStore::new());
    let access = Arc::new(
        AccessService::new(
            Arc::new(MemoryAccessStore::new()),
            clock.clone(),
            Arc::new(pyn_core::MemoryLimitEvents::new()),
        )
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
    router(AppState {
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
    })
}

struct Reply {
    status: StatusCode,
    body: Vec<u8>,
}

impl Reply {
    fn json<T: serde::de::DeserializeOwned>(&self) -> T {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&self.body)))
    }

    fn is(&self, status: StatusCode, code: &str) -> bool {
        self.status == status && self.json::<api::ErrorBody>().code == code
    }
}

async fn send(app: &Router, who: &str, method: &str, uri: &str, body: Option<Value>) -> Reply {
    let req = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .cred(&Cred::who(who))
        .body(Body::from(body.map(|b| b.to_string()).unwrap_or_default()))
        .unwrap();
    let r = app.clone().oneshot(req).await.unwrap();
    Reply {
        status: r.status(),
        body: r.into_body().collect().await.unwrap().to_bytes().to_vec(),
    }
}

/// A sign-in token for a new account that is not an administrator.
async fn member(app: &Router, name: &str) -> String {
    let body = json!({"username": name, "password": PASSWORD});
    let r = send(app, "root", "POST", "/v1/admin/users", Some(body.clone())).await;
    assert_eq!(r.status, StatusCode::CREATED);
    let r = send(app, "", "POST", "/v1/login", Some(body)).await;
    r.json::<api::CreatedToken>().token
}

async fn publish(app: &Router, title: &str, link: Option<&str>) -> api::Announcement {
    let r = send(
        app,
        "root",
        "POST",
        "/v1/admin/announcements",
        Some(json!({"title": title, "link": link})),
    )
    .await;
    assert_eq!(
        r.status,
        StatusCode::CREATED,
        "{}",
        String::from_utf8_lossy(&r.body)
    );
    r.json()
}

#[tokio::test]
async fn every_signed_in_user_reads_announcements_newest_first_in_pages() {
    let app = server();
    let alice = member(&app, "alice").await;
    let first = publish(&app, "  Maintenance on Friday  ", None).await;
    assert_eq!(first.title, "Maintenance on Friday");
    assert_eq!(first.created_by, "root");
    let second = publish(&app, "New release", Some("https://example.com/notes")).await;
    assert_eq!(second.link.as_deref(), Some("https://example.com/notes"));
    let third = publish(&app, "Welcome", Some("")).await;
    assert_eq!(third.link, None);

    let page: api::AnnouncementPage = send(&app, &alice, "GET", "/v1/announcements", None)
        .await
        .json();
    let ids: Vec<_> = page.announcements.iter().map(|a| a.id).collect();
    assert_eq!(ids, [third.id, second.id, first.id]);
    assert_eq!(page.next_before, None);

    let page: api::AnnouncementPage = send(&app, &alice, "GET", "/v1/announcements?limit=2", None)
        .await
        .json();
    assert_eq!(page.announcements, [third.clone(), second.clone()]);
    assert_eq!(page.next_before, Some(second.id));
    let uri = format!("/v1/announcements?limit=2&before={}", second.id);
    let page: api::AnnouncementPage = send(&app, &alice, "GET", &uri, None).await.json();
    assert_eq!(page.announcements, [first]);
    assert_eq!(page.next_before, None);

    let r = send(&app, "", "GET", "/v1/announcements", None).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn only_an_administrator_publishes_and_removes_and_both_are_audited() {
    let app = server();
    let alice = member(&app, "alice").await;
    let made = publish(&app, "Upgrade tonight", None).await;
    let uri = format!("/v1/admin/announcements/{}", made.id);
    for (method, uri, body) in [
        (
            "POST",
            "/v1/admin/announcements",
            Some(json!({"title": "mine"})),
        ),
        ("DELETE", uri.as_str(), None),
    ] {
        let r = send(&app, &alice, method, uri, body).await;
        assert!(
            r.is(StatusCode::FORBIDDEN, "server_admin_required"),
            "{method} {uri}: {} {}",
            r.status,
            String::from_utf8_lossy(&r.body)
        );
    }

    assert_eq!(
        send(&app, "root", "DELETE", &uri, None).await.status,
        StatusCode::NO_CONTENT
    );
    let r = send(&app, "root", "DELETE", &uri, None).await;
    assert!(r.is(StatusCode::NOT_FOUND, "announcement_not_found"));
    let page: api::AnnouncementPage = send(&app, &alice, "GET", "/v1/announcements", None)
        .await
        .json();
    assert!(page.announcements.is_empty());

    let log: api::AuditPage = send(&app, "root", "GET", "/v1/admin/audit", None)
        .await
        .json();
    let actions: Vec<_> = log
        .entries
        .iter()
        .map(|e| e.action.as_str())
        .filter(|a| a.starts_with("announcement_"))
        .collect();
    assert_eq!(actions, ["announcement_deleted", "announcement_created"]);
}

#[tokio::test]
async fn a_bad_title_or_link_is_refused() {
    let app = server();
    let long = "x".repeat(201);
    for body in [
        json!({"title": "   "}),
        json!({"title": long}),
        json!({"title": "two\nlines"}),
        json!({"title": "ok", "link": "javascript:alert(1)"}),
        json!({"title": "ok", "link": "ftp://example.com/file"}),
        json!({"title": "ok", "link": "example.com"}),
    ] {
        let r = send(
            &app,
            "root",
            "POST",
            "/v1/admin/announcements",
            Some(body.clone()),
        )
        .await;
        assert!(r.is(StatusCode::BAD_REQUEST, "invalid_request"), "{body}");
    }
    let page: api::AnnouncementPage = send(&app, "root", "GET", "/v1/announcements", None)
        .await
        .json();
    assert!(page.announcements.is_empty());
}
