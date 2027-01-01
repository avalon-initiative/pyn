//! Organization boards over HTTP: who reads them and who manages them.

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
const BOARDS: &str = "/v1/orgs/acme/boards";

struct World {
    app: Router,
    /// Owner of `acme`.
    alice: Cred,
    /// Member of `acme` and of the team `art`.
    bob: Cred,
    /// Member of `acme`, lead of `art`.
    lena: Cred,
    /// Not a member.
    olive: Cred,
}

impl World {
    async fn send(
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

    async fn ok(&self, who: &Cred, method: Method, uri: &str, body: Option<Value>) -> Value {
        let (status, v) = self.send(who, method.clone(), uri, body).await;
        assert!(status.is_success(), "{method} {uri}: {status} {v}");
        v
    }

    async fn get(&self, who: &Cred, uri: &str) -> Value {
        self.ok(who, Method::GET, uri, None).await
    }

    async fn refused(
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

    async fn token(&self, permissions: Value, mode: &str) -> Cred {
        let req = json!({"name": format!("t-{mode}-{permissions}"), "owner": "acme",
            "repository_access": {"mode": mode}, "permissions": permissions});
        let v = self
            .ok(&self.alice, Method::POST, "/v1/tokens", Some(req))
            .await;
        Cred::token(v["token"].as_str().unwrap())
    }

    /// The titles listed to `who`, with whether they may manage each.
    async fn listed(&self, who: &Cred) -> Vec<(String, bool)> {
        let page = self.get(who, BOARDS).await;
        page["boards"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| {
                let title = b["title"].as_str().unwrap().to_string();
                (title, b["can_manage"].as_bool().unwrap())
            })
            .collect()
    }
}

/// `acme` with alice as owner, lena leading and bob in the team `art`, and the boards `all` (1) and `art` (2).
async fn world() -> World {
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
        lena: Cred::SignedOut,
        olive: Cred::SignedOut,
    };
    let mut creds = Vec::new();
    for user in ["alice", "bob", "lena", "olive"] {
        let body = Some(json!({"username": user, "password": PASSWORD}));
        w.ok(&Cred::SignedOut, Method::POST, "/v1/register", body.clone())
            .await;
        let v = w
            .ok(&Cred::SignedOut, Method::POST, "/v1/login", body)
            .await;
        creds.push(Cred::token(v["token"].as_str().unwrap()));
    }
    [w.alice, w.bob, w.lena, w.olive] = creds.try_into().ok().unwrap();
    let post =
        async |who: &Cred, uri: &str, body: Value| w.ok(who, Method::POST, uri, Some(body)).await;
    post(&w.alice, "/v1/orgs", json!({"name": "acme"})).await;
    for (user, cred) in [("bob", &w.bob), ("lena", &w.lena)] {
        post(&w.alice, "/v1/orgs/acme/members", json!({"user": user})).await;
        w.ok(cred, Method::POST, "/v1/me/invitations/acme/accept", None)
            .await;
    }
    post(&w.alice, "/v1/orgs/acme/teams", json!({"name": "art"})).await;
    for user in ["bob", "lena"] {
        let uri = format!("/v1/orgs/acme/teams/art/members/{user}");
        w.ok(&w.alice, Method::PUT, &uri, None).await;
    }
    let lead = Some(json!({"role": "lead"}));
    let uri = "/v1/orgs/acme/teams/art/members/lena/role";
    w.ok(&w.alice, Method::PUT, uri, lead).await;
    post(&w.alice, BOARDS, json!({"title": "all"})).await;
    post(&w.lena, BOARDS, json!({"title": "art", "team": "art"})).await;
    w
}

fn pairs(of: &[(&str, bool)]) -> Vec<(String, bool)> {
    of.iter().map(|(t, m)| (t.to_string(), *m)).collect()
}

#[tokio::test]
async fn members_read_boards_and_outsiders_find_none() {
    let w = world().await;
    let all = w.get(&w.bob, &format!("{BOARDS}/1")).await;
    assert_eq!(
        (&all["scope"], &all["team"]),
        (&json!("organization"), &Value::Null)
    );
    assert_eq!(all["statuses"], json!([]));
    assert_eq!(
        w.listed(&w.alice).await,
        pairs(&[("all", true), ("art", true)])
    );
    assert_eq!(
        w.listed(&w.lena).await,
        pairs(&[("all", false), ("art", true)])
    );
    assert_eq!(
        w.listed(&w.bob).await,
        pairs(&[("all", false), ("art", false)])
    );
    w.refused(&w.olive, Method::GET, BOARDS, None, "org_not_found")
        .await;
    for number in [1, 9] {
        let uri = format!("{BOARDS}/{number}");
        w.refused(&w.olive, Method::GET, &uri, None, "board_not_found")
            .await;
        let edit = Some(json!({"title": "mine"}));
        w.refused(&w.olive, Method::PATCH, &uri, edit, "board_not_found")
            .await;
    }
    let new = Some(json!({"title": "mine", "team": "art"}));
    w.refused(&w.olive, Method::POST, BOARDS, new, "org_not_found")
        .await;
    let (status, _) = w.send(&Cred::SignedOut, Method::GET, BOARDS, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn owners_manage_every_board_and_leads_their_teams() {
    let w = world().await;
    for new in [json!({"title": "x"}), json!({"title": "x", "team": "art"})] {
        w.refused(&w.bob, Method::POST, BOARDS, Some(new), "not_org_owner")
            .await;
    }
    let new = Some(json!({"title": "x"}));
    w.refused(&w.lena, Method::POST, BOARDS, new, "not_org_owner")
        .await;
    let new = Some(json!({"title": "x", "team": "gone"}));
    w.refused(&w.alice, Method::POST, BOARDS, new, "team_not_found")
        .await;
    let status = Some(json!({"name": "Todo"}));
    let uri = format!("{BOARDS}/1/statuses");
    w.refused(&w.lena, Method::POST, &uri, status.clone(), "not_org_owner")
        .await;
    let uri = format!("{BOARDS}/2/statuses");
    w.refused(&w.bob, Method::POST, &uri, status.clone(), "not_org_owner")
        .await;
    w.ok(&w.lena, Method::POST, &uri, status).await;

    // Without its team, only owners manage the board, and it stays a team board.
    w.ok(&w.alice, Method::DELETE, "/v1/orgs/acme/teams/art", None)
        .await;
    let board = w.get(&w.lena, &format!("{BOARDS}/2")).await;
    assert_eq!(
        (&board["scope"], &board["team"]),
        (&json!("teams"), &Value::Null)
    );
    assert_eq!(board["can_manage"], false);
    let uri = format!("{BOARDS}/2");
    w.refused(&w.lena, Method::DELETE, &uri, None, "not_org_owner")
        .await;
    w.ok(&w.alice, Method::DELETE, &uri, None).await;
    w.refused(&w.alice, Method::GET, &uri, None, "board_not_found")
        .await;
}

#[tokio::test]
async fn statuses_are_added_renamed_reordered_and_removed_with_a_destination() {
    let w = world().await;
    let statuses = format!("{BOARDS}/1/statuses");
    let mut board = Value::Null;
    for name in ["Todo", "Doing", "Done"] {
        let new = Some(json!({"name": name}));
        board = w.ok(&w.alice, Method::POST, &statuses, new).await;
    }
    let id = |i: usize| board["statuses"][i]["id"].as_u64().unwrap();
    let (todo, doing, done) = (id(0), id(1), id(2));
    let new = Some(json!({"name": "done"}));
    w.refused(
        &w.alice,
        Method::POST,
        &statuses,
        new,
        "board_status_exists",
    )
    .await;
    let new = Some(json!({"name": "  "}));
    w.refused(&w.alice, Method::POST, &statuses, new, "invalid_request")
        .await;

    let uri = format!("{statuses}/{doing}");
    let renamed = Some(json!({"name": "Review"}));
    let after = w.ok(&w.alice, Method::PATCH, &uri, renamed).await;
    assert_eq!(after["statuses"][1], json!({"id": doing, "name": "Review"}));

    let order = Some(json!({"statuses": [done, doing, todo]}));
    let uri = format!("{statuses}/order");
    let after = w.ok(&w.alice, Method::PUT, &uri, order).await;
    assert_eq!(after["statuses"][0]["id"], done);

    for query in ["", "?move_to=elsewhere", &format!("?move_to={todo}")] {
        let uri = format!("{statuses}/{todo}{query}");
        w.refused(&w.alice, Method::DELETE, &uri, None, "invalid_request")
            .await;
    }
    let uri = format!("{statuses}/{todo}?move_to=999");
    w.refused(
        &w.alice,
        Method::DELETE,
        &uri,
        None,
        "board_status_not_found",
    )
    .await;
    let uri = format!("{statuses}/{todo}?move_to={done}");
    w.ok(&w.alice, Method::DELETE, &uri, None).await;
    let uri = format!("{statuses}/{done}?move_to=none");
    let after = w.ok(&w.alice, Method::DELETE, &uri, None).await;
    assert_eq!(after["statuses"], json!([{"id": doing, "name": "Review"}]));

    let audit = w.get(&w.alice, "/v1/orgs/acme/audit").await.to_string();
    assert!(audit.contains("board_changed"), "{audit}");
}

#[tokio::test]
async fn a_token_needs_the_issues_grant_for_the_whole_organization() {
    let w = world().await;
    let issues = |level: &str| json!([{"resource": "issues", "level": level}]);
    let reader = w.token(issues("read"), "all").await;
    let writer = w.token(issues("write"), "all").await;
    let new = json!({"owner": "acme", "name": "game", "starter_policy": false});
    w.ok(&w.alice, Method::POST, "/v1/repos", Some(new)).await;
    let req = json!({"name": "narrow", "owner": "acme", "permissions": issues("write"),
        "repository_access": {"mode": "selected", "repos": ["acme/game"]}});
    let v = w.ok(&w.alice, Method::POST, "/v1/tokens", Some(req)).await;
    let narrow = Cred::token(v["token"].as_str().unwrap());
    let new = || Some(json!({"title": "x"}));
    w.get(&reader, BOARDS).await;
    w.refused(&reader, Method::POST, BOARDS, new(), "forbidden")
        .await;
    assert_eq!(
        w.listed(&reader).await,
        pairs(&[("all", false), ("art", false)])
    );
    w.refused(&narrow, Method::GET, BOARDS, None, "org_not_found")
        .await;
    w.refused(&narrow, Method::POST, BOARDS, new(), "forbidden")
        .await;
    let uri = format!("{BOARDS}/1");
    for who in [&narrow, &reader] {
        let (status, v) = w.send(who, Method::PATCH, &uri, new()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{v}");
    }
    w.ok(&writer, Method::POST, BOARDS, new()).await;
}
