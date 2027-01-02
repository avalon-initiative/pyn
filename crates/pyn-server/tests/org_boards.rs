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
    assert_eq!(
        after["statuses"][1],
        json!({"id": doing, "name": "Review", "closes_as": null})
    );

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
    assert_eq!(
        after["statuses"],
        json!([{"id": doing, "name": "Review", "closes_as": null}])
    );

    let audit = w.get(&w.alice, "/v1/orgs/acme/audit").await.to_string();
    assert!(audit.contains("board_changed"), "{audit}");
}

#[tokio::test]
async fn members_read_sprints_and_the_boards_managers_run_them() {
    let w = world().await;
    let sprints = format!("{BOARDS}/2/sprints");
    let new =
        |from: &str, to: &str| Some(json!({"title": "One", "starts_on": from, "ends_on": to}));
    let first = || new("2027-01-01", "2027-01-14");
    w.refused(&w.bob, Method::POST, &sprints, first(), "not_org_owner")
        .await;
    let other = format!("{BOARDS}/1/sprints");
    w.refused(&w.lena, Method::POST, &other, first(), "not_org_owner")
        .await;
    w.refused(&w.olive, Method::GET, &sprints, None, "board_not_found")
        .await;
    let made = w.ok(&w.lena, Method::POST, &sprints, first()).await;
    assert_eq!(
        (&made["number"], &made["state"], &made["started_at"]),
        (&json!(1), &json!("planned"), &Value::Null)
    );
    let over = new("2027-01-14", "2027-01-20");
    w.refused(
        &w.alice,
        Method::POST,
        &sprints,
        over,
        "sprint_dates_overlap",
    )
    .await;
    let bad = new("2027-02-02", "2027-02-01");
    w.refused(&w.alice, Method::POST, &sprints, bad, "invalid_request")
        .await;
    w.ok(
        &w.alice,
        Method::POST,
        &sprints,
        new("2027-02-01", "2027-02-14"),
    )
    .await;

    let one = format!("{sprints}/1");
    let edit = Some(json!({"title": "First"}));
    let after = w.ok(&w.lena, Method::PATCH, &one, edit).await;
    assert_eq!(
        (&after["title"], &after["ends_on"]),
        (&json!("First"), &json!("2027-01-14"))
    );
    let (start, complete) = (format!("{one}/start"), format!("{one}/complete"));
    w.refused(&w.bob, Method::POST, &start, None, "not_org_owner")
        .await;
    w.refused(&w.lena, Method::POST, &complete, None, "sprint_not_started")
        .await;
    let running = w.ok(&w.lena, Method::POST, &start, None).await;
    assert_eq!(running["state"], "running");
    let second = format!("{sprints}/2/start");
    w.refused(&w.alice, Method::POST, &second, None, "sprint_running")
        .await;
    let to = format!("{complete}?move_to=backlog");
    let done = w.ok(&w.alice, Method::POST, &to, None).await;
    assert_eq!(done["state"], "completed");
    w.refused(&w.alice, Method::POST, &start, None, "sprint_completed")
        .await;

    let listed = w.get(&w.bob, &sprints).await;
    assert_eq!(listed["sprints"].as_array().unwrap().len(), 2);
    assert_eq!(w.get(&w.bob, &one).await["title"], "First");
    w.refused(&w.bob, Method::DELETE, &one, None, "not_org_owner")
        .await;
    w.ok(&w.lena, Method::DELETE, &one, None).await;
    w.refused(&w.bob, Method::GET, &one, None, "sprint_not_found")
        .await;
    let audit = w.get(&w.alice, "/v1/orgs/acme/audit").await.to_string();
    let completed = "completed, open issues to the backlog";
    for what in ["created", "edited", "started", completed, "deleted"] {
        let detail = format!("board 2 sprint 1 {what}: ");
        assert!(audit.contains(&detail), "{what}: {audit}");
    }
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

/// `acme/game` with a public and an internal issue, `acme/secret` with one, both statuses of board 1, and the items.
async fn items(w: &World) -> (u64, u64) {
    let settings = Some(json!({"base_permission": "none"}));
    w.ok(&w.alice, Method::PUT, "/v1/orgs/acme/settings", settings)
        .await;
    for name in ["game", "secret"] {
        let new = json!({"owner": "acme", "name": name, "starter_policy": false});
        w.ok(&w.alice, Method::POST, "/v1/repos", Some(new)).await;
    }
    for (repo, internal) in [("game", false), ("game", true), ("secret", false)] {
        let uri = format!("/v1/repos/acme/{repo}/issues");
        let new = Some(json!({"title": "t", "internal": internal}));
        w.ok(&w.alice, Method::POST, &uri, new).await;
    }
    let mut ids = Vec::new();
    for name in ["Todo", "Done"] {
        let uri = format!("{BOARDS}/1/statuses");
        let new = Some(json!({"name": name}));
        let board = w.ok(&w.alice, Method::POST, &uri, new).await;
        ids.push(board["statuses"][ids.len()]["id"].as_u64().unwrap());
    }
    let (todo, done) = (ids[0], ids[1]);
    for (item, status) in [
        ("game/1", json!(todo)),
        ("game/2", json!(done)),
        ("secret/1", Value::Null),
    ] {
        let uri = format!("{BOARDS}/1/items/{item}");
        let body = Some(json!({"status": status}));
        let set = w.ok(&w.alice, Method::PUT, &uri, body).await;
        assert_eq!(set["status"], status);
    }
    (todo, done)
}

#[tokio::test]
async fn board_items_name_teams_only_to_a_token_that_may_read_them() {
    let w = world().await;
    items(&w).await;
    let grant = Some(json!({"role": "writer"}));
    let uri = "/v1/repos/acme/game/teams/art";
    w.ok(&w.alice, Method::PUT, uri, grant).await;
    let uri = "/v1/repos/acme/game/issues/1/team-assignees/art";
    w.ok(&w.alice, Method::PUT, uri, None).await;
    let teams = async |who: &Cred| {
        let page = w.get(who, &format!("{BOARDS}/1/items")).await;
        let items = page["items"].as_array().unwrap();
        let of = items.iter().map(|i| i["issue"]["team_assignees"].clone());
        of.filter_map(|t| t.as_array().cloned()).flatten().count()
    };
    let issues = json!({"resource": "issues", "level": "read"});
    let without = w.token(json!([issues]), "all").await;
    let grant = json!({"resource": "org_teams", "level": "read"});
    let with = w.token(json!([issues, grant]), "all").await;
    assert_eq!(teams(&w.alice).await, 1);
    assert_eq!(teams(&with).await, 1);
    assert_eq!(teams(&without).await, 0);
}

/// `(repository/number, status)` of the items, and the counts.
async fn shown(w: &World, who: &Cred, query: &str) -> (Vec<String>, Value) {
    let page = w.get(who, &format!("{BOARDS}/1/items{query}")).await;
    let items: Vec<String> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| format!("{}/{}", i["name"].as_str().unwrap(), i["issue"]["number"]))
        .collect();
    assert_eq!(page["total"], items.len(), "{page}");
    (items, page["counts"].clone())
}

#[tokio::test]
async fn board_items_show_and_count_only_what_the_reader_may_read() {
    let w = world().await;
    let (todo, done) = items(&w).await;
    let counts = |none: u64, t: u64, d: u64| {
        json!([{"status": null, "count": none}, {"status": todo, "count": t},
            {"status": done, "count": d}])
    };
    let all = shown(&w, &w.alice, "").await;
    assert_eq!(all.0, ["game/1", "game/2", "secret/1"]);
    assert_eq!(all.1, counts(1, 1, 1));
    let none = shown(&w, &w.alice, "?status=none").await;
    assert_eq!((none.0, none.1), (vec!["secret/1".into()], counts(1, 1, 1)));

    assert_eq!(shown(&w, &w.bob, "").await, (Vec::new(), counts(0, 0, 0)));
    let reader = Some(json!({"role": "reader"}));
    let uri = "/v1/repos/acme/game/members/bob";
    w.ok(&w.alice, Method::PUT, uri, reader).await;
    let seen = shown(&w, &w.bob, "").await;
    assert_eq!(
        seen,
        (vec!["game/1".into(), "game/2".into()], counts(0, 1, 1))
    );
    let seen = shown(&w, &w.bob, &format!("?status={done}")).await;
    assert_eq!(seen.0, ["game/2"]);

    let uri = format!("{BOARDS}/1/items?status=999");
    w.refused(&w.bob, Method::GET, &uri, None, "board_status_not_found")
        .await;
    let uri = format!("{BOARDS}/1/items?status=open");
    w.refused(&w.bob, Method::GET, &uri, None, "invalid_request")
        .await;
    let uri = format!("{BOARDS}/1/items");
    w.refused(&w.olive, Method::GET, &uri, None, "board_not_found")
        .await;
}

#[tokio::test]
async fn moving_an_item_needs_checkin_on_its_repository_not_management_of_the_board() {
    let w = world().await;
    let (_, done) = items(&w).await;
    let game = format!("{BOARDS}/1/items/game/1");
    let hidden = format!("{BOARDS}/1/items/secret/1");
    let missing = format!("{BOARDS}/1/items/nothing/1");
    let body = || Some(json!({"status": done}));
    for uri in [&hidden, &missing] {
        w.refused(&w.bob, Method::PUT, uri, body(), "repo_not_found")
            .await;
        w.refused(&w.bob, Method::DELETE, uri, None, "repo_not_found")
            .await;
    }
    let uri = "/v1/repos/acme/game/members/bob";
    let reader = Some(json!({"role": "reader"}));
    w.ok(&w.alice, Method::PUT, uri, reader).await;
    w.refused(&w.bob, Method::PUT, &game, body(), "forbidden")
        .await;
    let writer = Some(json!({"role": "writer"}));
    w.ok(&w.alice, Method::PUT, uri, writer).await;
    let moved = w.ok(&w.bob, Method::PUT, &game, body()).await;
    assert_eq!(moved["status"], done);
    let cleared = w.ok(&w.bob, Method::PUT, &game, Some(json!({}))).await;
    assert_eq!(cleared["status"], Value::Null);
    let other = Some(json!({"status": 999}));
    w.refused(&w.bob, Method::PUT, &game, other, "board_status_not_found")
        .await;
    let uri = format!("{BOARDS}/1/items/game/9");
    w.refused(&w.bob, Method::PUT, &uri, body(), "issue_not_found")
        .await;
    for _ in 0..2 {
        w.ok(&w.bob, Method::DELETE, &game, None).await;
    }
    assert_eq!(shown(&w, &w.alice, "").await.0, ["game/2", "secret/1"]);
}

/// `repo/number` of the items `query` takes.
async fn queried(w: &World, who: &Cred, query: &str) -> Vec<String> {
    shown(w, who, query).await.0
}

async fn values(w: &World, who: &Cred, key: &str) -> Value {
    let uri = format!("{BOARDS}/1/filter-values?key={key}");
    w.get(who, &uri).await["values"].clone()
}

#[tokio::test]
async fn filters_groups_and_values_tell_nothing_of_what_the_reader_cannot_read() {
    let w = world().await;
    items(&w).await;
    for (repo, label) in [("game", "bug"), ("secret", "plans")] {
        let uri = format!("/v1/repos/acme/{repo}/labels");
        let new = Some(json!({"name": label, "color": "ff0000"}));
        let made = w.ok(&w.alice, Method::POST, &uri, new).await;
        let uri = format!("/v1/repos/acme/{repo}/issues/1/labels/{}", made["id"]);
        w.ok(&w.alice, Method::PUT, &uri, None).await;
    }
    let uri = "/v1/repos/acme/game/issues/1/assignees/alice";
    w.ok(&w.alice, Method::PUT, uri, None).await;
    let uri = "/v1/repos/acme/game/issues/1/comments";
    let comment = Some(json!({"body": "sesame", "internal": true}));
    w.ok(&w.alice, Method::POST, uri, comment).await;

    assert_eq!(
        queried(&w, &w.alice, "?q=label:BUG,plans").await,
        ["game/1", "secret/1"]
    );
    assert_eq!(
        queried(&w, &w.alice, "?q=-status:%22Todo%22").await,
        ["game/2", "secret/1"]
    );
    assert_eq!(queried(&w, &w.alice, "?q=assignee:@me").await, ["game/1"]);
    assert_eq!(
        queried(&w, &w.alice, "?q=no:status+repo:acme/secret").await,
        ["secret/1"]
    );
    assert!(queried(&w, &w.alice, "?q=sesame").await.is_empty());
    assert_eq!(
        values(&w, &w.alice, "repo").await,
        json!(["game", "secret"])
    );
    assert_eq!(values(&w, &w.alice, "label").await, json!(["bug", "plans"]));
    assert_eq!(values(&w, &w.alice, "nothing").await, json!([]));

    let reader = Some(json!({"role": "reader"}));
    let uri = "/v1/repos/acme/game/members/bob";
    w.ok(&w.alice, Method::PUT, uri, reader).await;
    // A hidden name answers as one that does not exist.
    for name in ["secret", "nothing"] {
        assert!(
            queried(&w, &w.bob, &format!("?q=repo:{name}"))
                .await
                .is_empty()
        );
        let kept = queried(&w, &w.bob, &format!("?q=-repo:{name}")).await;
        assert_eq!(kept, ["game/1", "game/2"]);
    }
    assert!(queried(&w, &w.bob, "?q=label:plans").await.is_empty());
    assert_eq!(values(&w, &w.bob, "repo").await, json!(["game"]));
    assert_eq!(values(&w, &w.bob, "label").await, json!(["bug"]));
    assert_eq!(
        values(&w, &w.bob, "assignee").await,
        json!(["@me", "alice"])
    );
    let page = w.get(&w.bob, &format!("{BOARDS}/1/items?group=repo")).await;
    assert_eq!(page["groups"], json!([{"value": "game", "count": 2}]));
    assert_eq!(page["items"][0]["can_edit"], false);
    let page = w
        .get(&w.alice, &format!("{BOARDS}/1/items?group=repo"))
        .await;
    assert_eq!(page["items"][0]["can_edit"], true);
    let uri = format!("{BOARDS}/1/items?limit=2");
    let next = w.get(&w.alice, &uri).await["next_after"].clone();
    let next = next.as_str().unwrap();
    let uri = format!("{BOARDS}/1/items?after={next}");
    assert_eq!(w.get(&w.alice, &uri).await["items"][0]["name"], "secret");
    let secret = w
        .get(&w.alice, &format!("{BOARDS}/1/items?q=repo:secret&limit=1"))
        .await;
    assert_eq!(secret["next_after"], Value::Null);
    let uri = format!("{BOARDS}/1/filter-values?key=repo");
    w.refused(&w.olive, Method::GET, &uri, None, "board_not_found")
        .await;
    for bad in ["sort=rank", "group=team", "after=nonsense"] {
        let uri = format!("{BOARDS}/1/items?{bad}");
        w.refused(&w.alice, Method::GET, &uri, None, "invalid_request")
            .await;
    }
}

#[tokio::test]
async fn team_assignees_filter_and_group_only_for_who_may_see_them() {
    let w = world().await;
    items(&w).await;
    let grant = Some(json!({"role": "writer"}));
    let uri = "/v1/repos/acme/game/teams/art";
    w.ok(&w.alice, Method::PUT, uri, grant).await;
    let uri = "/v1/repos/acme/game/issues/1/team-assignees/art";
    w.ok(&w.alice, Method::PUT, uri, None).await;
    let issues = json!({"resource": "issues", "level": "read"});
    let without = w.token(json!([issues]), "all").await;
    let query = "?q=assignee:@acme/art";
    assert_eq!(queried(&w, &w.alice, query).await, ["game/1"]);
    assert!(queried(&w, &without, query).await.is_empty());
    assert_eq!(
        values(&w, &w.alice, "assignee").await,
        json!(["@me", "@acme/art"])
    );
    assert_eq!(values(&w, &without, "assignee").await, json!(["@me"]));
    let uri = format!("{BOARDS}/1/items?group=assignee");
    let groups = w.get(&without, &uri).await["groups"].clone();
    assert_eq!(groups, json!([{"value": null, "count": 3}]));
}

#[tokio::test]
async fn moving_an_item_in_the_order_needs_what_a_status_change_needs() {
    let w = world().await;
    let (_, done) = items(&w).await;
    let game = format!("{BOARDS}/1/items/game/1/move");
    let after = || Some(json!({"after": {"repo": "game", "issue": 2}}));
    let uri = "/v1/repos/acme/game/members/bob";
    let reader = Some(json!({"role": "reader"}));
    w.ok(&w.alice, Method::PUT, uri, reader).await;
    w.refused(&w.bob, Method::POST, &game, after(), "forbidden")
        .await;
    let writer = Some(json!({"role": "writer"}));
    w.ok(&w.alice, Method::PUT, uri, writer).await;
    let hidden = Some(json!({"after": {"repo": "secret", "issue": 1}}));
    w.refused(&w.bob, Method::POST, &game, hidden, "repo_not_found")
        .await;
    let moved = w.ok(&w.bob, Method::POST, &game, after()).await;
    assert!(moved["status"].is_u64(), "an omitted status stays: {moved}");
    assert!(moved.get("rank").is_none());
    assert_eq!(
        queried(&w, &w.alice, "").await,
        ["game/2", "game/1", "secret/1"]
    );
    let body = Some(json!({"status": done}));
    let moved = w.ok(&w.bob, Method::POST, &game, body).await;
    assert_eq!(moved["status"], done);
    assert_eq!(
        queried(&w, &w.alice, "").await,
        ["game/1", "game/2", "secret/1"]
    );
    let moved = w
        .ok(&w.bob, Method::POST, &game, Some(json!({"status": null})))
        .await;
    assert_eq!(moved["status"], Value::Null);
}

#[tokio::test]
async fn an_issue_names_its_boards_only_to_who_may_read_them() {
    let w = world().await;
    let (todo, _) = items(&w).await;
    let uri = "/v1/repos/acme/game/issues/1/boards";
    let on = w.get(&w.alice, uri).await;
    assert_eq!(
        on["boards"],
        json!([{"number": 1, "title": "all", "status": {"id": todo, "name": "Todo", "closes_as": null}}])
    );
    let public = Some(json!({"visibility": "public"}));
    w.ok(&w.alice, Method::PATCH, "/v1/repos/acme/game", public)
        .await;
    for who in [&w.olive, &Cred::SignedOut] {
        assert_eq!(w.get(who, uri).await["boards"], json!([]));
    }
    let uri = "/v1/repos/acme/game/issues/2/boards";
    w.refused(&w.olive, Method::GET, uri, None, "issue_not_found")
        .await;
}

#[tokio::test]
async fn a_closing_status_closes_and_reopens_issues_unless_owners_turn_it_off() {
    let w = world().await;
    let (todo, done) = items(&w).await;
    let status = format!("{BOARDS}/1/statuses/{done}");
    let closing = Some(json!({"closes_as": "not_planned"}));
    let board = w.ok(&w.alice, Method::PATCH, &status, closing).await;
    assert_eq!(board["statuses"][1]["closes_as"], "not_planned");
    assert_eq!(board["statuses"][1]["name"], "Done");

    let item = format!("{BOARDS}/1/items/game/1");
    let to = |status: u64| Some(json!({"status": status}));
    let set = w.ok(&w.alice, Method::PUT, &item, to(done)).await;
    assert_eq!(set["issue"]["state"], "closed");
    assert_eq!(set["issue"]["state_reason"], "not_planned");
    let set = w.ok(&w.alice, Method::PUT, &item, to(todo)).await;
    assert_eq!(set["issue"]["state"], "open");

    let settings = "/v1/orgs/acme/board-settings";
    let off = || Some(json!({"move_changes_state": false}));
    w.refused(&w.bob, Method::PUT, settings, off(), "not_org_owner")
        .await;
    w.refused(&w.olive, Method::GET, settings, None, "org_not_found")
        .await;
    let after = w.ok(&w.alice, Method::PUT, settings, off()).await;
    assert_eq!(after, w.get(&w.bob, settings).await);
    assert_eq!(
        after,
        json!({"move_changes_state": false, "reopen_restores_status": true})
    );
    let set = w.ok(&w.alice, Method::PUT, &item, to(done)).await;
    assert_eq!(set["issue"]["state"], "open");

    let kept = Some(json!({"name": "Dropped"}));
    let board = w.ok(&w.alice, Method::PATCH, &status, kept).await;
    assert_eq!(board["statuses"][1]["closes_as"], "not_planned");
    let never = Some(json!({"closes_as": null}));
    let board = w.ok(&w.alice, Method::PATCH, &status, never).await;
    assert_eq!(board["statuses"][1]["closes_as"], Value::Null);
}

#[tokio::test]
async fn reopening_by_a_card_unassigns_who_lost_access_while_it_was_closed() {
    let w = world().await;
    let (todo, done) = items(&w).await;
    let status = format!("{BOARDS}/1/statuses/{done}");
    let closing = Some(json!({"closes_as": "completed"}));
    w.ok(&w.alice, Method::PATCH, &status, closing).await;
    let member = "/v1/repos/acme/game/members/lena";
    let team = "/v1/repos/acme/game/teams/art";
    for uri in [member, team] {
        let role = Some(json!({"role": "writer"}));
        w.ok(&w.alice, Method::PUT, uri, role).await;
    }
    let issue = "/v1/repos/acme/game/issues/1";
    for tail in ["assignees/lena", "team-assignees/art"] {
        w.ok(&w.alice, Method::PUT, &format!("{issue}/{tail}"), None)
            .await;
    }

    let item = format!("{BOARDS}/1/items/game/1");
    let to = |status: u64| Some(json!({"status": status}));
    let set = w.ok(&w.alice, Method::PUT, &item, to(done)).await;
    assert_eq!(set["issue"]["state"], "closed");
    for uri in [member, team] {
        w.ok(&w.alice, Method::DELETE, uri, None).await;
    }
    let closed = w.get(&w.alice, issue).await;
    assert_eq!(closed["assignees"][0]["user"], "lena");
    assert_eq!(closed["team_assignees"][0]["slug"], "art");

    let set = w.ok(&w.alice, Method::PUT, &item, to(todo)).await;
    assert_eq!(set["issue"]["state"], "open");
    for found in [set["issue"].clone(), w.get(&w.alice, issue).await] {
        assert_eq!(found["assignees"], json!([]));
        assert!(found["team_assignees"].as_array().is_none_or(Vec::is_empty));
    }
}

#[tokio::test]
async fn sprints_hold_issues_count_hidden_ones_and_carry_open_ones_over() {
    let w = world().await;
    items(&w).await;
    let sprints = format!("{BOARDS}/1/sprints");
    for (from, to) in [("01", "14"), ("15", "28")] {
        let new = json!({"title": "s", "starts_on": format!("2027-01-{from}"),
            "ends_on": format!("2027-01-{to}")});
        w.ok(&w.alice, Method::POST, &sprints, Some(new)).await;
    }
    for item in ["game/1", "game/2", "secret/1"] {
        let uri = format!("{sprints}/1/items/{item}");
        let set = w.ok(&w.alice, Method::PUT, &uri, None).await;
        assert_eq!(set["sprint"], 1, "{set}");
    }
    let public = Some(json!({"visibility": "public"}));
    w.ok(&w.alice, Method::PATCH, "/v1/repos/acme/game", public)
        .await;

    // bob has no role: the public issue of `game` is all he reads, and the rest is a bare number.
    let one = format!("{sprints}/1");
    let found = w.get(&w.bob, &one).await;
    assert_eq!(
        found["issues"],
        json!({"open": 1, "closed": 0, "hidden": 2})
    );
    let found = w.get(&w.alice, &one).await;
    assert_eq!(
        found["issues"],
        json!({"open": 3, "closed": 0, "hidden": 0})
    );
    let team = format!("{BOARDS}/2/sprints");
    let new = json!({"title": "t", "starts_on": "2027-01-01", "ends_on": "2027-01-02"});
    let made = w.ok(&w.alice, Method::POST, &team, Some(new)).await;
    assert_eq!(made["issues"]["hidden"], Value::Null);
    let other = format!("{team}/1/items/game/1");
    w.refused(&w.alice, Method::PUT, &other, None, "issue_in_sprint")
        .await;

    let items = format!("{BOARDS}/1/items");
    let page = w.get(&w.alice, &format!("{items}?sprint=current")).await;
    assert_eq!(page["total"], 0);
    w.ok(&w.alice, Method::POST, &format!("{one}/start"), None)
        .await;
    let page = w.get(&w.bob, &format!("{items}?sprint=current")).await;
    assert_eq!(page["total"], 1);
    assert_eq!(page["items"][0]["sprint"], 1);
    let query = format!("{items}?sprint=soon");
    w.refused(&w.alice, Method::GET, &query, None, "invalid_request")
        .await;

    let complete = format!("{one}/complete");
    w.refused(&w.alice, Method::POST, &complete, None, "invalid_request")
        .await;
    let bad = format!("{complete}?move_to=later");
    w.refused(&w.alice, Method::POST, &bad, None, "invalid_request")
        .await;
    let next = format!("{complete}?move_to=2");
    let done = w.ok(&w.alice, Method::POST, &next, None).await;
    assert_eq!(done["issues"], json!({"open": 3, "closed": 0, "hidden": 0}));
    let page = w.get(&w.alice, &format!("{items}?sprint=1")).await;
    assert_eq!(page["total"], 3);
    assert_eq!(page["items"][0]["carried_over"], true);

    // The completed sprint keeps the record, named by `sprint=` or by the filter alone.
    let close = "/v1/repos/acme/game/issues/1/close";
    w.ok(&w.alice, Method::POST, close, Some(json!({}))).await;
    for query in ["sprint=1", "q=sprint:1", "q=sprint:@previous%20is:open"] {
        let page = w.get(&w.alice, &format!("{items}?{query}")).await;
        assert_eq!(page["total"], 3, "{query}");
        let states = page["items"].as_array().unwrap();
        assert!(states.iter().all(|i| i["issue"]["state"] == "open"));
    }
    let now = w
        .get(&w.alice, &format!("{items}?sprint=2&q=is:closed"))
        .await;
    assert_eq!(now["total"], 1);

    let two = format!("{sprints}/2");
    w.refused(&w.alice, Method::DELETE, &two, None, "invalid_request")
        .await;
    let item = format!("{two}/items/game/1");
    w.ok(&w.alice, Method::DELETE, &item, None).await;
    let page = w.get(&w.alice, &format!("{items}?sprint=none")).await;
    assert_eq!(page["total"], 1);
    let back = format!("{two}?move_to=backlog");
    w.ok(&w.alice, Method::DELETE, &back, None).await;
    let page = w.get(&w.alice, &format!("{items}?sprint=none")).await;
    assert_eq!(page["total"], 3);
}

#[tokio::test]
async fn ending_a_team_sprint_answers_the_same_whether_or_not_it_holds_hidden_issues() {
    let w = world().await;
    items(&w).await;
    let sprints = format!("{BOARDS}/2/sprints");
    for (from, to) in [("01", "14"), ("15", "28")] {
        let new = json!({"title": "s", "starts_on": format!("2027-01-{from}"),
            "ends_on": format!("2027-01-{to}")});
        w.ok(&w.alice, Method::POST, &sprints, Some(new)).await;
    }
    let (one, two) = (format!("{sprints}/1"), format!("{sprints}/2"));
    let hidden = format!("{one}/items/secret/1");
    w.ok(&w.alice, Method::PUT, &hidden, None).await;
    w.ok(&w.alice, Method::POST, &format!("{one}/start"), None)
        .await;

    // lena manages the board of her team and cannot read `secret`; sprint 2 is empty.
    assert_eq!(w.get(&w.lena, &one).await["issues"]["open"], 0);
    let complete = format!("{one}/complete");
    for (method, uri) in [
        (Method::POST, &complete),
        (Method::DELETE, &one),
        (Method::DELETE, &two),
    ] {
        w.refused(&w.lena, method, uri, None, "invalid_request")
            .await;
    }
    let back = format!("{complete}?move_to=backlog");
    w.ok(&w.lena, Method::POST, &back, None).await;
    let back = format!("{two}?move_to=backlog");
    w.ok(&w.lena, Method::DELETE, &back, None).await;
    let page = w
        .get(&w.alice, &format!("{BOARDS}/2/items?sprint=none"))
        .await;
    assert_eq!(page["total"], 1);
}

#[tokio::test]
async fn a_sprint_completes_into_a_new_sprint_or_nothing_changes() {
    let w = world().await;
    items(&w).await;
    let sprints = format!("{BOARDS}/1/sprints");
    let new = json!({"title": "s", "starts_on": "2027-01-01", "ends_on": "2027-01-14"});
    w.ok(&w.alice, Method::POST, &sprints, Some(new)).await;
    let item = format!("{sprints}/1/items/game/1");
    w.ok(&w.alice, Method::PUT, &item, None).await;
    let one = format!("{sprints}/1");
    w.ok(&w.alice, Method::POST, &format!("{one}/start"), None)
        .await;

    let complete = format!("{one}/complete?move_to=new");
    let next = format!("{complete}&title=Two&starts_on=2027-01-15&ends_on=2027-01-28");
    for (uri, code) in [
        (complete.clone(), "invalid_request"),
        (next.replace("=new", "=backlog"), "invalid_request"),
        (next.replace("=Two", "=%20"), "invalid_request"),
        (next.replace("01-28", "01-01"), "invalid_request"),
        (next.replace("01-15", "01-14"), "sprint_dates_overlap"),
    ] {
        w.refused(&w.alice, Method::POST, &uri, None, code).await;
    }
    w.refused(&w.bob, Method::POST, &next, None, "not_org_owner")
        .await;
    let listed = w.get(&w.alice, &sprints).await;
    assert_eq!(listed["sprints"].as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(listed["sprints"][0]["state"], "running");

    let done = w.ok(&w.alice, Method::POST, &next, None).await;
    assert_eq!(done["number"], 1, "{done}");
    assert_eq!(done["state"], "completed");
    assert_eq!(done["created"]["number"], 2);
    assert_eq!(done["created"]["title"], "Two");
    assert_eq!(done["created"]["issues"]["open"], 1);
}

/// `repo/number` of every item of `/v1/me/sprint-items`, walking pages of one.
async fn my_items(w: &World, who: &Cred, query: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut after = String::new();
    loop {
        let uri = format!("/v1/me/sprint-items?limit=1{query}{after}");
        let page = w.get(who, &uri).await;
        for i in page["items"].as_array().unwrap() {
            let name = i["name"].as_str().unwrap();
            found.push(format!("{name}/{}", i["issue"]["number"]));
        }
        let Some(next) = page["next_after"].as_str() else {
            return found;
        };
        after = format!("&after={}", next.replace('+', "%2B").replace('/', "%2F"));
    }
}

/// `(board, sprint titles)` of `/v1/me/boards`.
async fn my_boards(w: &World, who: &Cred, query: &str) -> Vec<(u64, Vec<String>)> {
    let list = w.get(who, &format!("/v1/me/boards{query}")).await;
    list["boards"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| {
            let titles = b["sprints"].as_array().unwrap().iter();
            let titles = titles.map(|s| s["title"].as_str().unwrap().to_string());
            (b["board"]["number"].as_u64().unwrap(), titles.collect())
        })
        .collect()
}

#[tokio::test]
async fn my_sprint_work_holds_only_what_the_board_routes_show_the_caller() {
    let w = world().await;
    items(&w).await;
    for (board, title) in [(1, "One"), (2, "Two")] {
        let uri = format!("{BOARDS}/{board}/sprints");
        let new = json!({"title": title, "starts_on": "2027-01-01", "ends_on": "2027-01-14"});
        w.ok(&w.alice, Method::POST, &uri, Some(new)).await;
    }
    for item in ["game/1", "game/2", "secret/1"] {
        let uri = format!("{BOARDS}/1/sprints/1/items/{item}");
        w.ok(&w.alice, Method::PUT, &uri, None).await;
    }
    let uri = format!("{BOARDS}/1/sprints/1/start");
    w.ok(&w.alice, Method::POST, &uri, None).await;

    let both = vec![(1, vec!["One".to_string()]), (2, vec!["Two".to_string()])];
    assert_eq!(my_boards(&w, &w.alice, "").await, both);
    assert_eq!(my_boards(&w, &w.bob, "").await, both);
    assert_eq!(my_boards(&w, &w.alice, "?sprint=current").await, both[..1]);
    assert_eq!(my_boards(&w, &w.alice, "?sprint=two").await, both[1..]);
    assert_eq!(my_boards(&w, &w.alice, "?board=ART").await, both[1..]);
    assert!(my_boards(&w, &w.alice, "?org=other").await.is_empty());
    let all = ["secret/1", "game/2", "game/1"];
    assert_eq!(my_items(&w, &w.alice, "").await, all);
    assert_eq!(my_items(&w, &w.alice, "&sprint=current").await, all);
    assert_eq!(my_items(&w, &w.alice, "&sprint=one&state=open").await, all);
    assert!(my_items(&w, &w.alice, "&state=closed").await.is_empty());
    assert_eq!(
        my_items(&w, &w.alice, "&repo=acme/secret").await,
        ["secret/1"]
    );
    let uri = "/v1/repos/acme/game/issues/1/assignees/alice";
    w.ok(&w.alice, Method::PUT, uri, None).await;
    assert_eq!(my_items(&w, &w.alice, "&assignee=alice").await, ["game/1"]);

    // bob reads no repository yet: the boards, and not one issue, repository or count of one.
    assert!(my_items(&w, &w.bob, "").await.is_empty());
    let hidden = w.get(&w.bob, "/v1/me/boards?repo=acme/secret").await;
    let absent = w.get(&w.bob, "/v1/me/boards?repo=acme/nothing").await;
    assert_eq!(hidden, absent);
    let reader = Some(json!({"role": "reader"}));
    let uri = "/v1/repos/acme/game/members/bob";
    w.ok(&w.alice, Method::PUT, uri, reader).await;
    assert_eq!(my_items(&w, &w.bob, "").await, ["game/2", "game/1"]);

    // Nothing for an outsider, and for a token that cannot read the organization's boards.
    assert!(my_boards(&w, &w.olive, "").await.is_empty());
    assert!(my_items(&w, &w.olive, "&org=acme").await.is_empty());
    let issues = json!([{"resource": "issues", "level": "read"}]);
    let reader = w.token(issues.clone(), "all").await;
    assert_eq!(my_items(&w, &reader, "").await, all);
    let contents = json!([{"resource": "contents", "level": "read"}]);
    let req = json!({"name": "narrow", "owner": "acme", "permissions": issues,
        "repository_access": {"mode": "selected", "repos": ["acme/game"]}});
    let v = w.ok(&w.alice, Method::POST, "/v1/tokens", Some(req)).await;
    let narrow = Cred::token(v["token"].as_str().unwrap());
    for who in [&w.token(contents, "all").await, &narrow] {
        assert!(my_boards(&w, who, "").await.is_empty());
        assert!(my_items(&w, who, "").await.is_empty());
    }
    // Boards come a page at a time, and without their sprints when asked.
    let first = w.get(&w.alice, "/v1/me/boards?limit=1&sprints=false").await;
    assert_eq!(first["boards"][0]["board"]["number"], 1);
    assert_eq!(first["boards"][0]["sprints"], json!([]));
    let after = first["next_after"].as_str().unwrap();
    let uri = format!("/v1/me/boards?limit=1&after={after}");
    let rest = w.get(&w.alice, &uri).await;
    assert_eq!(rest["boards"][0]["board"]["number"], 2);
    assert_eq!(rest["next_after"], Value::Null);
    let uri = "/v1/me/boards?limit=1&sprint=two";
    let only = w.get(&w.alice, uri).await;
    assert_eq!(only["next_after"], Value::Null);
    assert_eq!(my_items(&w, &w.alice, "&sprint=open").await, all);
    let refused = "/v1/me/boards?after=nonsense";
    w.refused(&w.alice, Method::GET, refused, None, "invalid_request")
        .await;

    // Boards are the organization's: an agent token bound to one repository is not in it.
    let req = json!({"name": "worker", "agent": true,
        "permissions": [{"resource": "issues", "level": "read"}],
        "repository_access": {"mode": "selected", "repos": ["acme/game"]}});
    let v = w.ok(&w.alice, Method::POST, "/v1/tokens", Some(req)).await;
    let agent = Cred::token(v["token"].as_str().unwrap());
    assert!(my_boards(&w, &agent, "").await.is_empty());
    assert!(my_items(&w, &agent, "").await.is_empty());

    // A removed member gets nothing.
    let uri = "/v1/orgs/acme/members/bob";
    w.ok(&w.alice, Method::DELETE, uri, None).await;
    assert!(my_boards(&w, &w.bob, "").await.is_empty());
    assert!(my_items(&w, &w.bob, "").await.is_empty());

    let uri = "/v1/me/sprint-items?after=nonsense";
    w.refused(&w.alice, Method::GET, uri, None, "invalid_request")
        .await;
    let uri = "/v1/me/boards?repo=acme";
    w.refused(&w.alice, Method::GET, uri, None, "invalid_request")
        .await;
    let (status, _) = w
        .send(&Cred::SignedOut, Method::GET, "/v1/me/boards", None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn saved_views_are_read_by_members_written_by_managers_and_name_nothing_unreadable() {
    let w = world().await;
    items(&w).await;
    for (repo, label) in [("game", "bug"), ("secret", "plans")] {
        let uri = format!("/v1/repos/acme/{repo}/labels");
        let new = Some(json!({"name": label, "color": "ff0000"}));
        w.ok(&w.alice, Method::POST, &uri, new).await;
    }
    let uri = "/v1/repos/acme/game/members/bob";
    let reader = Some(json!({"role": "reader"}));
    w.ok(&w.alice, Method::PUT, uri, reader).await;
    let views = format!("{BOARDS}/1/views");
    assert_eq!(w.get(&w.bob, &views).await["views"], json!([]));
    w.refused(&w.olive, Method::GET, &views, None, "board_not_found")
        .await;
    let filter = "repo:game,secret -label:plans label:bug sprint:@current assignee:@me";
    let new = || Some(json!({"name": "Mine", "filter": filter, "layout": "board"}));
    w.refused(&w.bob, Method::POST, &views, new(), "not_org_owner")
        .await;
    let made = w.ok(&w.alice, Method::POST, &views, new()).await;
    assert_eq!(made["filter"], filter);
    assert_eq!(
        (&made["version"], &made["layout"]),
        (&json!(1), &json!("board"))
    );

    let shown = w.get(&w.bob, &views).await["views"][0]["filter"].clone();
    let hidden = "repo:game,@hidden -label:@hidden label:bug sprint:@current assignee:@me";
    assert_eq!(shown, hidden);
    // A name that does not exist reads the same as one that is hidden.
    for (name, unknown) in [("secret", "nothing"), ("plans", "nothing")] {
        let body = Some(json!({"name": name, "filter": format!("repo:{unknown} label:{unknown}")}));
        let typo = w.ok(&w.alice, Method::POST, &views, body).await;
        assert_eq!(typo["filter"], "repo:@hidden label:@hidden");
    }

    let one = format!("{views}/{}", made["id"]);
    let sort = Some(json!({"version": 1, "sort": "-updated", "group": "repo"}));
    let saved = w.ok(&w.alice, Method::PATCH, &one, sort).await;
    assert_eq!(
        (&saved["version"], &saved["filter"]),
        (&json!(2), &json!(filter))
    );
    let stale = Some(json!({"version": 1, "name": "Old"}));
    w.refused(&w.alice, Method::PATCH, &one, stale, "board_view_stale")
        .await;
    for bad in [
        json!({"version": 2, "sort": "rank"}),
        json!({"version": 2, "group": "team"}),
        json!({"version": 2, "hidden_fields": ["rank"]}),
        json!({"version": 2, "column_order": ["title", "title"]}),
        json!({"version": 2, "filter": "repo:@hidden"}),
    ] {
        w.refused(&w.alice, Method::PATCH, &one, Some(bad), "invalid_request")
            .await;
    }

    // A lead who reads less saves the filter back as shown, and copies it, without losing the names.
    let lead = Some(json!({"name": "Art"}));
    let theirs = format!("{BOARDS}/2/views");
    let art = w.ok(&w.lena, Method::POST, &theirs, lead).await;
    let art = format!("{theirs}/{}", art["id"]);
    let named = Some(json!({"version": 1, "filter": "repo:secret"}));
    w.ok(&w.alice, Method::PATCH, &art, named).await;
    let seen = w.get(&w.lena, &theirs).await["views"][0].clone();
    assert_eq!(seen["filter"], "repo:@hidden");
    let back = Some(json!({"version": seen["version"], "filter": seen["filter"], "name": "Kept"}));
    w.ok(&w.lena, Method::PATCH, &art, back).await;
    let copy = Some(json!({"name": "Copy", "from": seen["id"], "filter": seen["filter"]}));
    w.ok(&w.lena, Method::POST, &theirs, copy).await;
    let held = w.get(&w.alice, &theirs).await["views"].clone();
    assert_eq!(held[0]["filter"], "repo:secret");
    assert_eq!(held[1]["filter"], "repo:secret");

    // A right guess at a hidden name answers as a wrong one does.
    for view in [&held[0], &held[1]] {
        let uri = format!("{theirs}/{}", view["id"]);
        for guess in ["repo:secret", "repo:nothing"] {
            let before = w.get(&w.alice, &theirs).await["views"].clone();
            let found = before.as_array().unwrap().iter();
            let version = found.clone().find(|v| v["id"] == view["id"]).unwrap()["version"]
                .as_u64()
                .unwrap();
            let body = Some(json!({"version": version, "filter": guess}));
            let answer = w.ok(&w.lena, Method::PATCH, &uri, body).await;
            assert_eq!(
                (&answer["version"], &answer["filter"]),
                (&json!(version + 1), &json!("repo:@hidden")),
                "{guess}"
            );
            let back = json!({"version": version + 1, "filter": "repo:secret"});
            w.ok(&w.alice, Method::PATCH, &uri, Some(back)).await;
        }
    }

    let order = Some(json!({"views": [held[1]["id"], held[0]["id"]]}));
    let uri = format!("{theirs}/order");
    w.refused(&w.bob, Method::PUT, &uri, order.clone(), "not_org_owner")
        .await;
    let ordered = w.ok(&w.lena, Method::PUT, &uri, order).await;
    assert_eq!(ordered["views"][0]["name"], "Copy");
    w.refused(&w.bob, Method::DELETE, &art, None, "not_org_owner")
        .await;
    w.ok(&w.lena, Method::DELETE, &art, None).await;
    w.refused(&w.lena, Method::DELETE, &art, None, "board_view_not_found")
        .await;
}
