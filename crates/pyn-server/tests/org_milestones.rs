//! Organization milestones over HTTP: who manages them, and what each caller reads across repositories.

use std::sync::Arc;

use crate::cred::{Cred, WithCred};
use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use pyn_core::memory::{
    MemoryAccessStore, MemoryAuditStore, MemoryMetadataStore, MemoryObjectStore,
};
use pyn_core::{
    AccessConfig, AccessMode, AccessService, RegistrationMode, Repositories, Rules, SystemClock,
};
use pyn_server::auth::BearerAuth;
use pyn_server::{AppState, router};
use serde_json::{Value, json};
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";
const MILESTONES: &str = "/v1/orgs/acme/milestones";

pub(crate) struct World {
    app: Router,
    /// Owner of `acme`.
    pub(crate) alice: Cred,
    /// Member of `acme` with no repository role.
    pub(crate) bob: Cred,
    /// Member of `acme`, writer on `game`.
    pub(crate) walt: Cred,
    /// Not a member.
    pub(crate) olive: Cred,
}

impl World {
    pub(crate) async fn send(
        &self,
        who: &Cred,
        method: Method,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut b = Request::builder().method(method).uri(uri).cred(who);
        if body.is_some() {
            b = b.header("content-type", "application/json");
        }
        let body = body.map_or_else(Body::empty, |v| Body::from(v.to_string()));
        let r = self
            .app
            .clone()
            .oneshot(b.body(body).unwrap())
            .await
            .unwrap();
        let status = r.status();
        let bytes = r.into_body().collect().await.unwrap().to_bytes();
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, value)
    }

    pub(crate) async fn ok(
        &self,
        who: &Cred,
        method: Method,
        uri: &str,
        body: Option<Value>,
    ) -> Value {
        let (status, v) = self.send(who, method.clone(), uri, body).await;
        assert!(status.is_success(), "{method} {uri}: {status} {v}");
        v
    }

    pub(crate) async fn get(&self, who: &Cred, uri: &str) -> Value {
        self.ok(who, Method::GET, uri, None).await
    }

    pub(crate) async fn refused(
        &self,
        who: &Cred,
        method: Method,
        uri: &str,
        body: Option<Value>,
        code: &str,
    ) {
        let (status, v) = self.send(who, method.clone(), uri, body).await;
        assert_eq!(v["code"], code, "{method} {uri}: {status} {v}");
    }

    /// `(number, open, closed)` of each milestone listed to `who`.
    async fn listed(&self, who: &Cred) -> Vec<(u64, u64, u64)> {
        let page = self.get(who, &format!("{MILESTONES}?state=all")).await;
        let found: Vec<_> = page["milestones"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| {
                assert_eq!(m["scope"], "organization");
                let n = |k: &str| m[k].as_u64().unwrap();
                (n("number"), n("open_issues"), n("closed_issues"))
            })
            .collect();
        assert_eq!(page["total"], found.len());
        found
    }

    /// The repositories of the issues of milestone 1 listed to `who`.
    async fn issues_of(&self, who: &Cred) -> Vec<String> {
        let page = self.get(who, &format!("{MILESTONES}/1/issues")).await;
        let mut found: Vec<String> = page["issues"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["name"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(page["total"], found.len());
        found.sort();
        found
    }

    pub(crate) async fn token(&self, owner: &str, access: Value) -> Cred {
        let req = json!({"name": format!("t-{owner}-{access}"), "owner": owner, "repository_access": access,
            "permissions": [{"resource": "issues", "level": "write"}]});
        let v = self
            .ok(&self.alice, Method::POST, "/v1/tokens", Some(req))
            .await;
        Cred::token(v["token"].as_str().unwrap())
    }
}

/// `game` is public and `vault` private, each with issue 1 in the organization's milestone 1; milestone 2 is empty.
pub(crate) async fn world() -> World {
    let audit = Arc::new(MemoryAuditStore::new());
    let meta = Arc::new(MemoryMetadataStore::new());
    let objects = Arc::new(MemoryObjectStore::new());
    let clock = Arc::new(SystemClock);
    let access = Arc::new(
        AccessService::new(
            Arc::new(MemoryAccessStore::new()),
            clock.clone(),
            Arc::new(pyn_core::MemoryLimitEvents::new()),
        )
        .with_config(AccessConfig {
            registration: RegistrationMode::Open,
            require_email_verification: false,
            access_mode: AccessMode::Public,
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
        Rules::from_toml("[meta]\ndefault = \"shared\"\n").unwrap(),
    ));
    let app = router(AppState {
        repos,
        objects,
        access: access.clone(),
        auth: Arc::new(BearerAuth { access }),
        dev_auth: None,
        trusted_proxies: Default::default(),
        updates: None,
        storage: Default::default(),
        certificate: Default::default(),
        ready: Default::default(),
    });
    let mut w = World {
        app,
        alice: Cred::SignedOut,
        bob: Cred::SignedOut,
        walt: Cred::SignedOut,
        olive: Cred::SignedOut,
    };
    let mut creds = Vec::new();
    for user in ["alice", "bob", "walt", "olive"] {
        let body = Some(json!({"username": user, "password": PASSWORD}));
        w.ok(&Cred::SignedOut, Method::POST, "/v1/register", body.clone())
            .await;
        let v = w
            .ok(&Cred::SignedOut, Method::POST, "/v1/login", body)
            .await;
        creds.push(Cred::token(v["token"].as_str().unwrap()));
    }
    [w.alice, w.bob, w.walt, w.olive] = creds.try_into().ok().unwrap();
    let post =
        async |who: &Cred, uri: &str, body: Value| w.ok(who, Method::POST, uri, Some(body)).await;
    post(&w.alice, "/v1/orgs", json!({"name": "acme"})).await;
    for (user, cred) in [("bob", &w.bob), ("walt", &w.walt)] {
        post(&w.alice, "/v1/orgs/acme/members", json!({"user": user})).await;
        w.ok(cred, Method::POST, "/v1/me/invitations/acme/accept", None)
            .await;
    }
    for (name, visibility) in [("game", "public"), ("vault", "private")] {
        let new = json!({"owner": "acme", "name": name, "visibility": visibility, "starter_policy": false});
        post(&w.alice, "/v1/repos", new).await;
        post(
            &w.alice,
            &format!("/v1/repos/acme/{name}/issues"),
            json!({"title": "t"}),
        )
        .await;
    }
    let member = Some(json!({"role": "writer"}));
    w.ok(
        &w.alice,
        Method::PUT,
        "/v1/repos/acme/game/members/walt",
        member,
    )
    .await;
    for title in ["v1", "later"] {
        post(&w.alice, MILESTONES, json!({"title": title})).await;
    }
    for (who, name) in [(&w.walt, "game"), (&w.alice, "vault")] {
        let uri = format!("/v1/repos/acme/{name}/issues/1/organization-milestone/1");
        let issue = w.ok(who, Method::PUT, &uri, None).await;
        assert_eq!(issue["milestone"]["scope"], "organization");
    }
    w
}

#[tokio::test]
async fn a_reader_sees_only_the_milestones_and_issues_they_may() {
    let w = world().await;
    assert_eq!(w.listed(&w.alice).await, [(1, 2, 0), (2, 0, 0)]);
    assert_eq!(w.issues_of(&w.alice).await, ["game", "vault"]);
    for who in [&w.olive, &Cred::SignedOut] {
        assert_eq!(w.listed(who).await, [(1, 1, 0)]);
        assert_eq!(w.issues_of(who).await, ["game"]);
        let one = w.get(who, &format!("{MILESTONES}/1")).await;
        assert_eq!(one["open_issues"], 1);
        for uri in [format!("{MILESTONES}/2"), format!("{MILESTONES}/2/issues")] {
            w.refused(who, Method::GET, &uri, None, "milestone_not_found")
                .await;
        }
    }
    // A member reads every milestone, counting nothing of a repository they cannot open.
    for who in [&w.bob, &w.walt] {
        assert_eq!(w.listed(who).await, [(1, 1, 0), (2, 0, 0)]);
        assert_eq!(w.issues_of(who).await, ["game"]);
    }
    w.get(&w.bob, &format!("{MILESTONES}/2")).await;

    // Nothing is left to read of it without an issue the caller can see.
    let uri = "/v1/repos/acme/game/issues/1/milestone";
    w.ok(&w.walt, Method::DELETE, uri, None).await;
    assert_eq!(w.listed(&w.olive).await, []);
    let uri = format!("{MILESTONES}/1");
    w.refused(&w.olive, Method::GET, &uri, None, "milestone_not_found")
        .await;
    w.refused(
        &w.olive,
        Method::GET,
        "/v1/orgs/nobody/milestones",
        None,
        "org_not_found",
    )
    .await;
}

#[tokio::test]
async fn only_owners_manage_them_and_checkin_assigns_them() {
    let w = world().await;
    let one = format!("{MILESTONES}/1");
    for who in [&w.bob, &w.walt, &w.olive] {
        let new = Some(json!({"title": "v9"}));
        w.refused(who, Method::POST, MILESTONES, new, "not_org_owner")
            .await;
        let edit = Some(json!({"state": "closed"}));
        w.refused(who, Method::PATCH, &one, edit, "not_org_owner")
            .await;
        w.refused(who, Method::DELETE, &one, None, "not_org_owner")
            .await;
    }
    let (status, _) = w.send(&Cred::SignedOut, Method::DELETE, &one, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let assign = "/v1/repos/acme/game/issues/1/organization-milestone/2";
    let (status, _) = w.send(&w.olive, Method::PUT, assign, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    w.ok(&w.walt, Method::PUT, assign, None).await;

    // A repository no organization owns has no such milestones.
    let new = json!({"name": "own", "starter_policy": false});
    w.ok(&w.alice, Method::POST, "/v1/repos", Some(new)).await;
    let issue = Some(json!({"title": "t"}));
    w.ok(&w.alice, Method::POST, "/v1/repos/alice/own/issues", issue)
        .await;
    let uri = "/v1/repos/alice/own/issues/1/organization-milestone/1";
    w.refused(&w.alice, Method::PUT, uri, None, "milestone_not_found")
        .await;

    let theirs = w.token("alice", json!({"mode": "all"})).await;
    let some = w
        .token("acme", json!({"mode": "selected", "repos": ["acme/game"]}))
        .await;
    for token in [&theirs, &some] {
        let (status, v) = w.send(token, Method::DELETE, &one, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{v}");
    }
    assert_eq!(w.listed(&some).await, [(2, 1, 0)]);
    let all = w.token("acme", json!({"mode": "all"})).await;
    assert_eq!(w.listed(&all).await, [(1, 1, 0), (2, 1, 0)]);
    w.ok(&all, Method::DELETE, &one, None).await;

    let log = w.get(&w.alice, "/v1/orgs/acme/audit").await;
    let details: Vec<_> = log["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["action"] == "org_milestone_changed")
        .map(|e| e["detail"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        details,
        [
            "milestone 1 deleted: v1",
            "milestone 2 created: later",
            "milestone 1 created: v1"
        ]
    );
}

#[tokio::test]
async fn they_outlive_a_repository_and_go_with_the_organization() {
    let w = world().await;
    w.ok(&w.alice, Method::DELETE, "/v1/repos/acme/vault", None)
        .await;
    assert_eq!(w.listed(&w.alice).await, [(1, 1, 0), (2, 0, 0)]);
    w.ok(&w.alice, Method::DELETE, "/v1/repos/acme/game", None)
        .await;
    w.ok(&w.alice, Method::DELETE, "/v1/orgs/acme", None).await;
    let org = Some(json!({"name": "acme"}));
    w.ok(&w.alice, Method::POST, "/v1/orgs", org).await;
    assert_eq!(w.listed(&w.alice).await, []);
}
