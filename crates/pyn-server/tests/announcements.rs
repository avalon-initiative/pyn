//! The HTTP contract of instance announcements: administrators publish, edit and remove, every signed-in user reads
//! the ones that have not expired.

use crate::cred;
use cred::{Cred, WithCred};
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::{Duration, TimeZone, Utc};
use http_body_util::BodyExt;
use pyn_core::memory::{
    MemoryAccessStore, MemoryAuditStore, MemoryMetadataStore, MemoryObjectStore,
};
use pyn_core::{AccessService, AuthProvider, ManualClock, Repositories, Rules};
use pyn_proto as api;
use pyn_server::auth::{BearerAuth, DevHeaderAuth};
use pyn_server::{AppState, router};
use serde_json::{Value, json};
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";

fn server() -> Router {
    server_at(Arc::new(ManualClock::new(
        Utc.with_ymd_and_hms(2026, 11, 30, 12, 0, 0).unwrap(),
    )))
}

fn server_at(clock: Arc<ManualClock>) -> Router {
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
    let first = r.json::<api::CreatedToken>().token;
    let change = json!({"current": PASSWORD, "new": "a password of my own"});
    let r = send(app, &first, "PUT", "/v1/me/password", Some(change)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let body = json!({"username": name, "password": "a password of my own"});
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
    let listed: Vec<_> = page.announcements.iter().map(|a| a.id).collect();
    assert_eq!(listed, [third.id, second.id]);
    assert_eq!(page.next_before, Some(second.id));
    let uri = format!("/v1/announcements?limit=2&before={}", second.id);
    let page: api::AnnouncementPage = send(&app, &alice, "GET", &uri, None).await.json();
    assert_eq!(page.announcements.len(), 1);
    assert_eq!(page.announcements[0].id, first.id);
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

async fn publish_with(app: &Router, body: Value) -> api::Announcement {
    let r = send(app, "root", "POST", "/v1/admin/announcements", Some(body)).await;
    assert_eq!(
        r.status,
        StatusCode::CREATED,
        "{}",
        String::from_utf8_lossy(&r.body)
    );
    r.json()
}

#[tokio::test]
async fn a_body_is_read_whole_on_its_own_and_as_an_excerpt_in_the_list() {
    let app = server();
    let alice = member(&app, "alice").await;
    let post = format!("# Release 0.4\n\n{}", "Lots of news. ".repeat(40));
    let made = publish_with(&app, json!({"title": "Release", "body": post})).await;
    assert_eq!(made.body.as_deref(), Some(post.trim()));
    let excerpt = made.excerpt.clone().unwrap();
    assert!(
        excerpt.starts_with("# Release 0.4 Lots of news."),
        "{excerpt}"
    );
    assert!(
        excerpt.ends_with('…') && excerpt.chars().count() <= 201,
        "{excerpt}"
    );
    let plain = publish(&app, "No body", None).await;
    assert_eq!((plain.body, plain.excerpt), (None, None));

    let page: api::AnnouncementPage = send(&app, &alice, "GET", "/v1/announcements", None)
        .await
        .json();
    let listed = &page.announcements[1];
    assert_eq!(listed.id, made.id);
    assert_eq!(listed.body, None, "a list page has no body");
    assert_eq!(listed.excerpt.as_deref(), Some(excerpt.as_str()));

    let uri = format!("/v1/announcements/{}", made.id);
    let one: api::Announcement = send(&app, &alice, "GET", &uri, None).await.json();
    assert_eq!(one, made);
    let r = send(&app, &alice, "GET", "/v1/announcements/999", None).await;
    assert!(r.is(StatusCode::NOT_FOUND, "announcement_not_found"));
    let r = send(&app, "", "GET", &uri, None).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn an_announcement_expires_in_seven_days_by_default_or_as_asked_or_never() {
    let now = Utc.with_ymd_and_hms(2026, 11, 30, 12, 0, 0).unwrap();
    let clock = Arc::new(ManualClock::new(now));
    let app = server_at(clock.clone());
    let alice = member(&app, "alice").await;
    let week = publish_with(&app, json!({"title": "default"})).await;
    assert_eq!(week.expires_at, Some(now + Duration::days(7)));
    assert!(!week.expired);
    let hours = publish_with(&app, json!({"title": "soon", "expires_in_hours": 12})).await;
    assert_eq!(hours.expires_at, Some(now + Duration::hours(12)));
    let kept = publish_with(&app, json!({"title": "kept", "expires_in_hours": null})).await;
    assert_eq!(kept.expires_at, None);

    let live = |who: String| {
        let app = app.clone();
        async move {
            let page: api::AnnouncementPage = send(&app, &who, "GET", "/v1/announcements", None)
                .await
                .json();
            page.announcements.iter().map(|a| a.id).collect::<Vec<_>>()
        }
    };
    assert_eq!(live(alice.clone()).await, [kept.id, hours.id, week.id]);

    clock.advance(Duration::hours(12));
    assert_eq!(
        live(alice.clone()).await,
        [kept.id, week.id],
        "gone at once, with no cleanup job"
    );
    assert_eq!(live("root".into()).await, [kept.id, week.id]);
    let uri = format!("/v1/announcements/{}", hours.id);
    let r = send(&app, &alice, "GET", &uri, None).await;
    assert!(r.is(StatusCode::NOT_FOUND, "announcement_not_found"));
    let seen: api::Announcement = send(&app, "root", "GET", &uri, None).await.json();
    assert!(seen.expired);

    let all: api::AnnouncementPage = send(&app, "root", "GET", "/v1/admin/announcements", None)
        .await
        .json();
    let marked: Vec<_> = all
        .announcements
        .iter()
        .map(|a| (a.id, a.expired))
        .collect();
    assert_eq!(
        marked,
        [(kept.id, false), (hours.id, true), (week.id, false)]
    );
    let r = send(&app, &alice, "GET", "/v1/admin/announcements", None).await;
    assert!(r.is(StatusCode::FORBIDDEN, "server_admin_required"));

    clock.advance(Duration::days(365));
    let body = json!({"username": "alice", "password": "a password of my own"});
    let again = send(&app, "", "POST", "/v1/login", Some(body)).await;
    assert_eq!(
        live(again.json::<api::CreatedToken>().token).await,
        [kept.id]
    );

    for bad in [json!(0), json!(8761), json!(-1), json!("3d")] {
        let body = json!({"title": "t", "expires_in_hours": bad});
        let r = send(&app, "root", "POST", "/v1/admin/announcements", Some(body)).await;
        assert!(r.status.is_client_error(), "{bad}");
    }
}

#[tokio::test]
async fn an_administrator_edits_extends_and_clears_and_it_is_audited() {
    let now = Utc.with_ymd_and_hms(2026, 11, 30, 12, 0, 0).unwrap();
    let clock = Arc::new(ManualClock::new(now));
    let app = server_at(clock.clone());
    let alice = member(&app, "alice").await;
    let made = publish_with(
        &app,
        json!({"title": "Maintenance", "body": "Down for **an hour**.", "link": "https://example.com/a", "expires_in_hours": 1}),
    )
    .await;
    let uri = format!("/v1/admin/announcements/{}", made.id);
    let read = format!("/v1/announcements/{}", made.id);

    clock.advance(Duration::hours(2));
    let r = send(&app, &alice, "GET", &read, None).await;
    assert!(r.is(StatusCode::NOT_FOUND, "announcement_not_found"));
    let r = send(
        &app,
        "root",
        "PATCH",
        &uri,
        Some(json!({"expires_in_hours": 24})),
    )
    .await;
    assert_eq!(
        r.status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&r.body)
    );
    let extended: api::Announcement = r.json();
    assert_eq!(extended.expires_at, Some(now + Duration::hours(26)));
    assert!(!extended.expired);
    assert_eq!(
        (
            extended.title.as_str(),
            extended.body.as_deref(),
            extended.link.as_deref()
        ),
        (
            "Maintenance",
            Some("Down for **an hour**."),
            Some("https://example.com/a")
        )
    );
    let back: api::Announcement = send(&app, &alice, "GET", &read, None).await.json();
    assert_eq!(back, extended, "an extended one is back for everyone");

    let r = send(
        &app,
        "root",
        "PATCH",
        &uri,
        Some(json!({"title": " Done ", "body": null, "link": "", "expires_in_hours": null})),
    )
    .await;
    let cleared: api::Announcement = r.json();
    assert_eq!(cleared.title, "Done");
    assert_eq!(
        (cleared.body, cleared.excerpt, cleared.link),
        (None, None, None)
    );
    assert_eq!(cleared.expires_at, None);
    assert_eq!(cleared.created_at, now);

    for (who, body, status, code) in [
        (
            alice.as_str(),
            json!({"title": "mine"}),
            StatusCode::FORBIDDEN,
            "server_admin_required",
        ),
        (
            "root",
            json!({"title": " "}),
            StatusCode::BAD_REQUEST,
            "invalid_request",
        ),
        (
            "root",
            json!({"link": "ftp://example.com"}),
            StatusCode::BAD_REQUEST,
            "invalid_request",
        ),
        (
            "root",
            json!({"body": "a\u{0}b"}),
            StatusCode::BAD_REQUEST,
            "invalid_request",
        ),
        (
            "root",
            json!({"expires_in_hours": 0}),
            StatusCode::BAD_REQUEST,
            "invalid_request",
        ),
    ] {
        let r = send(&app, who, "PATCH", &uri, Some(body.clone())).await;
        assert!(
            r.is(status, code),
            "{body}: {} {}",
            r.status,
            String::from_utf8_lossy(&r.body)
        );
    }
    let r = send(
        &app,
        "root",
        "PATCH",
        "/v1/admin/announcements/999",
        Some(json!({})),
    )
    .await;
    assert!(r.is(StatusCode::NOT_FOUND, "announcement_not_found"));
    let unchanged: api::Announcement = send(&app, "root", "GET", &read, None).await.json();
    assert_eq!(
        unchanged.title, "Done",
        "a refused edit leaves nothing behind"
    );

    let log: api::AuditPage = send(&app, "root", "GET", "/v1/admin/audit", None)
        .await
        .json();
    let actions: Vec<_> = log
        .entries
        .iter()
        .map(|e| e.action.as_str())
        .filter(|a| a.starts_with("announcement_"))
        .collect();
    assert_eq!(
        actions,
        [
            "announcement_updated",
            "announcement_updated",
            "announcement_created"
        ]
    );
}

#[tokio::test]
async fn a_body_over_the_limit_or_with_control_characters_is_refused() {
    let app = server();
    let long = "x".repeat(pyn_core::ANNOUNCEMENT_BODY_BYTES + 1);
    for body in [
        json!({"title": "t", "body": long}),
        json!({"title": "t", "body": "a\u{1b}b"}),
    ] {
        let r = send(&app, "root", "POST", "/v1/admin/announcements", Some(body)).await;
        assert!(r.is(StatusCode::BAD_REQUEST, "invalid_request"));
    }
    let blank = publish_with(&app, json!({"title": "t", "body": "  \n "})).await;
    assert_eq!(blank.body, None);
}
