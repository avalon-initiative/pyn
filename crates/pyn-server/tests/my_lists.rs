//! `/v1/me/issues` and `/v1/me/pulls` hold exactly what the repositories' own lists show the same credential.

use std::collections::BTreeSet;
use std::sync::Arc;

use crate::cred;
use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use chrono::Utc;
use cred::{Cred, WithCred};
use http_body_util::BodyExt;
use pyn_core::memory::{
    MemoryAccessStore, MemoryAuditStore, MemoryMetadataStore, MemoryObjectStore,
};
use pyn_core::pull::{NewPull, PullTransition};
use pyn_core::{
    AccessConfig, AccessMode, AccessService, Actor, AuthProvider, ManualClock, MetadataStore,
    ObjectId, REPO_ALGORITHM, RegistrationMode, RepoRestriction, RepoUpdate, Repositories,
    RestrictionMode, Rules, UserId,
};
use pyn_server::auth::{BearerAuth, DevHeaderAuth};
use pyn_server::{AppState, router};
use serde_json::{Value, json};
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";
const REPOS: [&str; 3] = ["open", "vault", "closed"];

async fn call(
    app: &Router,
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
    let r = app.clone().oneshot(b.body(body).unwrap()).await.unwrap();
    let status = r.status();
    let bytes = r.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn ok(app: &Router, who: &Cred, method: Method, uri: &str, body: Option<Value>) -> Value {
    let (status, v) = call(app, who, method.clone(), uri, body).await;
    assert!(status.is_success(), "{method} {uri}: {status} {v}");
    v
}

struct World {
    app: Router,
    meta: Arc<MemoryMetadataStore>,
    alice: Cred,
    rita: Cred,
}

impl World {
    async fn token(&self, who: &Cred, owner: &str, access: Value, resources: &[&str]) -> Cred {
        let permissions: Vec<_> = resources
            .iter()
            .map(|r| json!({"resource": r, "level": "read"}))
            .collect();
        let req = json!({"name": format!("{resources:?}{access}"), "owner": owner,
            "repository_access": access, "permissions": permissions});
        let v = ok(&self.app, who, Method::POST, "/v1/tokens", Some(req)).await;
        Cred::token(v["token"].as_str().unwrap())
    }

    /// `repo#number` of each item of `/v1/me/{what}`, walking pages of one.
    async fn mine(&self, who: &Cred, what: &str, query: &str) -> (Vec<String>, u64) {
        let (key, item) = match what {
            "issues" => ("issues", "issue"),
            _ => ("pulls", "pull"),
        };
        let mut found = Vec::new();
        let mut after = String::new();
        loop {
            let uri = format!("/v1/me/{what}?limit=1{query}{after}");
            let page = ok(&self.app, who, Method::GET, &uri, None).await;
            for x in page[key].as_array().unwrap() {
                let name = x["name"].as_str().unwrap();
                found.push(format!("{name}#{}", x[item]["number"]));
            }
            let total = page["total"].as_u64().unwrap();
            match page["next_after"].as_str() {
                Some(next) => {
                    let next = next.replace('+', "%2B").replace('/', "%2F");
                    after = format!("&after={next}");
                }
                None => return (found, total),
            }
        }
    }

    /// The same from each repository's own list, a refused repository giving nothing.
    async fn listed(&self, who: &Cred, what: &str, query: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for name in REPOS {
            let uri = format!("/v1/repos/alice/{name}/{what}?{query}");
            let (status, v) = call(&self.app, who, Method::GET, &uri, None).await;
            if status.is_success() {
                let items = v[what].as_array().unwrap();
                out.extend(items.iter().map(|i| format!("{name}#{}", i["number"])));
            }
        }
        out
    }
}

/// Alice owns a public repository, a private one rita reads, and a private one rita has been removed from. Each has a
/// public and an internal issue and a pull request assigned to rita; the pull request is hers and waits for her review.
async fn world() -> World {
    let clock = Arc::new(ManualClock::new(Utc::now()));
    let objects = Arc::new(MemoryObjectStore::new());
    let audit = Arc::new(MemoryAuditStore::new());
    let meta = Arc::new(MemoryMetadataStore::new());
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
        meta.clone(),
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
        dev_auth: Some(Arc::new(DevHeaderAuth) as Arc<dyn AuthProvider>),
        trusted_proxies: Default::default(),
        updates: None,
        storage: Default::default(),
        certificate: Default::default(),
        ready: Default::default(),
    });
    let mut creds = Vec::new();
    for user in ["alice", "rita"] {
        let body = json!({"username": user, "password": PASSWORD});
        let out = Cred::SignedOut;
        ok(&app, &out, Method::POST, "/v1/register", Some(body.clone())).await;
        let v = ok(&app, &out, Method::POST, "/v1/login", Some(body)).await;
        creds.push(Cred::token(v["token"].as_str().unwrap()));
    }
    let [alice, rita] = <[Cred; 2]>::try_from(creds).ok().unwrap();
    for name in REPOS {
        let visibility = if name == "open" { "public" } else { "private" };
        let new = json!({"name": name, "visibility": visibility, "starter_policy": false});
        ok(&app, &alice, Method::POST, "/v1/repos", Some(new)).await;
        let base = format!("/v1/repos/alice/{name}");
        let member = format!("{base}/members/rita");
        let role = json!({"role": "reader"});
        ok(&app, &alice, Method::PUT, &member, Some(role)).await;
        for internal in [false, true] {
            let new = json!({"title": "t", "internal": internal});
            let uri = format!("{base}/issues");
            let made = ok(&app, &alice, Method::POST, &uri, Some(new)).await;
            let uri = format!("{base}/issues/{}/assignees/rita", made["number"]);
            ok(&app, &alice, Method::PUT, &uri, None).await;
        }
        let owner = UserId::new("alice");
        let record = meta.find_repo(&owner, name).await.unwrap().unwrap();
        let pull = NewPull {
            title: "t".into(),
            body: String::new(),
            draft: false,
            base: "main".into(),
            head: "f".into(),
            author: UserId::new("rita"),
            acting_admin: None,
            now: Utc::now(),
        };
        meta.pulls()
            .create_pull(&record.id, pull, None)
            .await
            .unwrap();
        // Straight to the store: the API never asks the author for a review.
        meta.pulls()
            .request_reviews(&record.id, 1, &[UserId::new("rita")], &owner, Utc::now())
            .await
            .unwrap();
        let uri = format!("{base}/pulls/1/assignees/rita");
        ok(&app, &alice, Method::PUT, &uri, None).await;
    }
    let removed = "/v1/repos/alice/closed/members/rita";
    ok(&app, &alice, Method::DELETE, removed, None).await;
    World {
        app,
        meta,
        alice,
        rita,
    }
}

#[tokio::test]
async fn my_lists_match_the_repository_lists_for_every_credential() {
    let w = world().await;
    let all = json!({"mode": "all"});
    let selected = json!({"mode": "selected", "repos": ["alice/vault"]});
    let public = json!({"mode": "public"});
    // Alice is assigned too, so her tokens have something of her own to show.
    for name in REPOS {
        for number in [1, 2] {
            let uri = format!("/v1/repos/alice/{name}/issues/{number}/assignees/alice");
            ok(&w.app, &w.alice, Method::PUT, &uri, None).await;
        }
        let uri = format!("/v1/repos/alice/{name}/pulls/1/assignees/alice");
        ok(&w.app, &w.alice, Method::PUT, &uri, None).await;
    }
    let creds = [
        ("rita", "rita", w.rita.clone()),
        ("alice", "alice", w.alice.clone()),
        (
            "rita",
            "rita public token",
            w.token(&w.rita, "rita", public.clone(), &[]).await,
        ),
        (
            "alice",
            "issues token",
            w.token(&w.alice, "alice", all.clone(), &["issues"]).await,
        ),
        (
            "alice",
            "contents token",
            w.token(&w.alice, "alice", all.clone(), &["contents"]).await,
        ),
        (
            "alice",
            "selected token",
            w.token(&w.alice, "alice", selected, &["issues", "contents"])
                .await,
        ),
        (
            "alice",
            "public token",
            w.token(&w.alice, "alice", public, &[]).await,
        ),
    ];
    for (user, label, cred) in &creds {
        for (what, query, per_repo) in [
            ("issues", "", format!("assignee={user}")),
            ("pulls", "&relation=authored", format!("author={user}")),
            (
                "pulls",
                "&relation=assigned_or_review_requested",
                format!("assignee={user}"),
            ),
        ] {
            let (found, total) = w.mine(cred, what, query).await;
            let expected = w.listed(cred, what, &per_repo).await;
            assert_eq!(total as usize, found.len(), "{label} {what}");
            let found: BTreeSet<_> = found.into_iter().collect();
            assert_eq!(found, expected, "{label} {what}");
        }
    }
    let of = |v: &[&str]| v.iter().map(ToString::to_string).collect::<BTreeSet<_>>();
    let (found, _) = w.mine(&w.rita, "issues", "").await;
    let seen: BTreeSet<_> = found.into_iter().collect();
    assert_eq!(seen, of(&["open#1", "open#2", "vault#1", "vault#2"]));
    let (found, _) = w.mine(&w.rita, "pulls", "").await;
    let seen: BTreeSet<_> = found.into_iter().collect();
    assert_eq!(seen, of(&["open#1", "vault#1"]));
    let (found, _) = w.mine(&creds[2].2, "issues", "").await;
    assert_eq!(found, ["open#1"]);
}

#[tokio::test]
async fn my_lists_leave_out_a_disabled_repository() {
    let w = world().await;
    let owner = UserId::new("alice");
    let record = w.meta.find_repo(&owner, "vault").await.unwrap().unwrap();
    let restriction = RepoRestriction {
        mode: RestrictionMode::Disabled,
        reason: "policy report".into(),
        at: Utc::now(),
    };
    let update = RepoUpdate {
        restriction: Some(Some(restriction)),
        ..RepoUpdate::default()
    };
    w.meta.update_repo(&record.id, update).await.unwrap();
    let (found, total) = w.mine(&w.rita, "issues", "").await;
    assert_eq!((found, total), (vec!["open#2".into(), "open#1".into()], 2));
    let (found, total) = w.mine(&w.rita, "pulls", "").await;
    assert_eq!((found, total), (vec!["open#1".into()], 1));
}

#[tokio::test]
async fn waiting_reviews_are_the_open_ones_unless_a_state_is_asked() {
    let w = world().await;
    let owner = UserId::new("alice");
    let record = w.meta.find_repo(&owner, "vault").await.unwrap().unwrap();
    // Straight to the store: the pull request's branches do not exist.
    let head = ObjectId::from_hex(REPO_ALGORITHM, &"0".repeat(64)).unwrap();
    let close = PullTransition::Close { base: head, head };
    let actor = Actor {
        user: &owner,
        acting_admin: None,
        agent: None,
    };
    w.meta
        .pulls()
        .transition_pull(&record.id, 1, close, actor, Utc::now(), None)
        .await
        .unwrap();
    let (found, total) = w.mine(&w.rita, "pulls", "").await;
    assert_eq!((found, total), (vec!["open#1".into()], 1));
    let (found, _) = w.mine(&w.rita, "pulls", "&state=closed").await;
    assert_eq!(found, ["vault#1"]);
    let (_, total) = w.mine(&w.rita, "pulls", "&relation=authored").await;
    assert_eq!(total, 2);
}

#[tokio::test]
async fn an_assignment_counts_only_while_the_person_holds_a_role() {
    let w = world().await;
    let mine = "&relation=assigned_or_review_requested";
    let both = vec!["vault#1".to_string(), "open#1".to_string()];
    assert_eq!(w.mine(&w.rita, "pulls", mine).await, (both.clone(), 2));

    // The public repository stays readable to her without the role.
    let member = "/v1/repos/alice/open/members/rita";
    ok(&w.app, &w.alice, Method::DELETE, member, None).await;
    let owner = UserId::new("alice");
    let record = w.meta.find_repo(&owner, "open").await.unwrap().unwrap();
    w.meta
        .pulls()
        .remove_review_request(&record.id, 1, &UserId::new("rita"), &owner, Utc::now())
        .await
        .unwrap();
    assert_eq!(
        w.mine(&w.rita, "pulls", mine).await,
        (vec!["vault#1".into()], 1)
    );
    let uri = "/v1/repos/alice/open/pulls/1";
    let pull = ok(&w.app, &w.alice, Method::GET, uri, None).await;
    assert_eq!(pull["assignees"], json!([]));
    let uri = "/v1/repos/alice/open/pulls?assignee=rita";
    let page = ok(&w.app, &w.alice, Method::GET, uri, None).await;
    assert_eq!((&page["pulls"], &page["total"]), (&json!([]), &json!(0)));
    let (_, authored) = w.mine(&w.rita, "pulls", "&relation=authored").await;
    assert_eq!(authored, 2);
    let uri = "/v1/repos/alice/open/pulls/1/assignees/rita";
    let (status, v) = call(&w.app, &w.alice, Method::PUT, uri, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{v}");
}

#[tokio::test]
async fn assignees_are_set_by_writers_and_show_in_the_timeline() {
    let w = world().await;
    let base = "/v1/repos/alice/vault/pulls/1";
    let uri = format!("{base}/assignees/alice");
    let (status, v) = call(&w.app, &w.rita, Method::PUT, &uri, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{v}");
    let pull = ok(&w.app, &w.alice, Method::PUT, &uri, None).await;
    let names: Vec<_> = pull["assignees"].as_array().unwrap().iter().collect();
    assert_eq!(
        names.iter().map(|a| &a["user"]).collect::<Vec<_>>(),
        ["rita", "alice"]
    );
    let pull = ok(&w.app, &w.alice, Method::DELETE, &uri, None).await;
    assert_eq!(pull["assignees"].as_array().unwrap().len(), 1);
    // A client that does not ask gets none of the kinds it may not know.
    for (query, expected) in [
        ("", vec!["review_requested"]),
        (
            "?assignments=true",
            vec!["review_requested", "assigned", "assigned", "unassigned"],
        ),
    ] {
        let uri = format!("{base}/events{query}");
        let events = ok(&w.app, &w.alice, Method::GET, &uri, None).await;
        let kinds: Vec<_> = events
            .as_array()
            .unwrap()
            .iter()
            .map(|e| &e["kind"])
            .collect();
        assert_eq!(kinds, expected, "{query}");
    }
    let events = format!("{base}/events?assignments=true");
    let events = ok(&w.app, &w.rita, Method::GET, &events, None).await;
    let seen: Vec<_> = events
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["kind"].clone(), e["subject"]["user"].clone()))
        .collect();
    assert_eq!(
        seen,
        [
            (json!("review_requested"), json!("rita")),
            (json!("assigned"), json!("rita")),
            (json!("assigned"), json!("alice")),
            (json!("unassigned"), json!("alice")),
        ]
    );
    let uri = format!("{base}/assignee-candidates?q=ri");
    let found = ok(&w.app, &w.alice, Method::GET, &uri, None).await;
    assert_eq!(found["assignees"][0]["user"], "rita");
    let (status, _) = call(&w.app, &w.rita, Method::GET, &uri, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn my_lists_need_a_sign_in_and_refuse_bad_queries() {
    let w = world().await;
    for uri in ["/v1/me/issues", "/v1/me/pulls"] {
        let (status, _) = call(&w.app, &Cred::SignedOut, Method::GET, uri, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
        let nul = "after=2026-01-01T00:00:00Z%2F1%2Fr%00";
        for query in ["state=ajar", "after=nope", nul] {
            let uri = format!("{uri}?{query}");
            let (status, v) = call(&w.app, &w.rita, Method::GET, &uri, None).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {v}");
        }
    }
    let uri = "/v1/me/pulls?relation=mentioned";
    let (status, _) = call(&w.app, &w.rita, Method::GET, uri, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
