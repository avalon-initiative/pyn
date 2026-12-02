//! A one-time password is enforced by the server (#1576): while the mark is set, every credential of the account
//! reaches only the sign-in and session routes, `GET /v1/me` and `PUT /v1/me/password`.

use crate::cred;
use cred::{Cred, Sent, send};
use std::sync::Arc;

use axum::Router;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::{TimeZone, Utc};
use pyn_core::memory::{
    MemoryAccessStore, MemoryAuditStore, MemoryMetadataStore, MemoryObjectStore,
};
use pyn_core::{
    AccessConfig, AccessService, AccessStore, AuthProvider, ManualClock, RegistrationMode,
    Repositories, Rules, UserId,
};
use pyn_proto as api;
use pyn_server::auth::{BearerAuth, DevHeaderAuth};
use pyn_server::{AppState, router};
use serde_json::json;

const PASSWORD: &str = "correct horse battery";

struct Server {
    app: Router,
    store: Arc<MemoryAccessStore>,
}

fn server() -> Server {
    let clock = Arc::new(ManualClock::new(
        Utc.with_ymd_and_hms(2026, 10, 8, 9, 0, 0).unwrap(),
    ));
    let objects = Arc::new(MemoryObjectStore::new());
    let audit = Arc::new(MemoryAuditStore::new());
    let meta = Arc::new(MemoryMetadataStore::new());
    let store = Arc::new(MemoryAccessStore::new());
    let access = Arc::new(
        AccessService::new(
            store.clone(),
            clock.clone(),
            Arc::new(pyn_core::MemoryLimitEvents::new()),
        )
        .with_config(AccessConfig {
            registration: RegistrationMode::Open,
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
        Rules::empty(),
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
    Server { app, store }
}

fn json<T: serde::de::DeserializeOwned>(r: &Sent) -> T {
    serde_json::from_slice(&r.body)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&r.body)))
}

impl Server {
    async fn call(
        &self,
        cred: &Cred,
        method: &str,
        uri: &str,
        body: Option<serde_json::Value>,
    ) -> Sent {
        send(&self.app, cred, method, uri, body, &[]).await
    }

    async fn session(&self, name: &str, password: &str) -> Cred {
        let r = send(
            &self.app,
            &Cred::SignedOut,
            "POST",
            "/v1/session",
            Some(json!({"username": name, "password": password})),
            &[("origin", cred::BROWSER_ORIGIN)],
        )
        .await;
        assert_eq!(
            r.status.as_u16(),
            200,
            "{}",
            String::from_utf8_lossy(&r.body)
        );
        let cookie = r.headers["set-cookie"].to_str().unwrap().to_string();
        let cookie = cookie
            .split(';')
            .next()
            .unwrap()
            .strip_prefix(&format!("{}=", api::SESSION_COOKIE))
            .unwrap()
            .to_string();
        let info: api::SessionInfo = json(&r);
        Cred::session(&cookie, &info.csrf_token)
    }
}

fn token_body(name: &str) -> serde_json::Value {
    cred::token_body(name, ["alice/game"], ["read"])
}

fn refused(r: &Sent) {
    assert_eq!(
        r.status.as_u16(),
        403,
        "{}",
        String::from_utf8_lossy(&r.body)
    );
    assert_eq!(json::<api::ErrorBody>(r).code, "password_change_required");
}

/// git-lfs sends the token as the Basic password.
async fn git_lfs_is_refused(s: &Server, token: &Cred) {
    let Cred::Token(secret) = token else {
        panic!("a token")
    };
    let basic = format!("Basic {}", STANDARD.encode(format!("alice:{secret}")));
    let r = send(
        &s.app,
        &Cred::SignedOut,
        "GET",
        "/v1/repos/alice/game/info/lfs/locks",
        None,
        &[("authorization", &basic)],
    )
    .await;
    assert_eq!(r.status.as_u16(), 403);
    let body: serde_json::Value = json(&r);
    assert!(body["message"].as_str().unwrap().contains("password"));
}

#[tokio::test]
async fn every_credential_is_refused_until_the_password_changes() {
    let s = server();
    let r = s
        .call(
            &Cred::SignedOut,
            "POST",
            "/v1/register",
            Some(json!({"username": "alice", "password": PASSWORD})),
        )
        .await;
    assert_eq!(r.status.as_u16(), 201);
    let session = s.session("alice", PASSWORD).await;
    let r = s
        .call(
            &session,
            "POST",
            "/v1/repos",
            Some(json!({"starter_policy": false, "owner": "alice", "name": "game"})),
        )
        .await;
    assert!(
        r.status.is_success(),
        "{}",
        String::from_utf8_lossy(&r.body)
    );
    let r = s
        .call(&session, "POST", "/v1/tokens", Some(token_body("t")))
        .await;
    assert_eq!(
        r.status.as_u16(),
        200,
        "{}",
        String::from_utf8_lossy(&r.body)
    );
    let token = Cred::token(&json::<api::CreatedToken>(&r).token);
    s.store
        .set_password_change_required(&UserId::new("alice"), true)
        .await
        .unwrap();

    for cred in [&session, &token] {
        refused(&s.call(cred, "GET", "/v1/announcements", None).await);
        refused(&s.call(cred, "GET", "/v1/repos", None).await);
        refused(
            &s.call(cred, "POST", "/v1/tokens", Some(token_body("u")))
                .await,
        );
        let me = s.call(cred, "GET", "/v1/me", None).await;
        assert_eq!(me.status.as_u16(), 200);
        assert!(json::<api::Account>(&me).password_change_required);
    }
    git_lfs_is_refused(&s, &token).await;
    let r = s.call(&session, "GET", "/v1/session", None).await;
    assert!(json::<api::SessionInfo>(&r).password_change_required);
    let r = s.session("alice", PASSWORD).await;
    assert!(matches!(r, Cred::Session { .. }), "sign-in still works");

    let r = s
        .call(
            &session,
            "PUT",
            "/v1/me/password",
            Some(json!({"current": PASSWORD, "new": "a brand new passphrase"})),
        )
        .await;
    assert_eq!(
        r.status.as_u16(),
        204,
        "{}",
        String::from_utf8_lossy(&r.body)
    );
    for cred in [&token] {
        assert_eq!(
            s.call(cred, "GET", "/v1/announcements", None)
                .await
                .status
                .as_u16(),
            200
        );
        let me = s.call(cred, "GET", "/v1/me", None).await;
        assert!(!json::<api::Account>(&me).password_change_required);
    }
}
