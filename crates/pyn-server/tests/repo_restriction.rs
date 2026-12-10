//! The HTTP contract of a repository restriction: administrators and `manage_freeze` credentials disable one
//! repository or make it read-only, its readers see the reason, and every route of that repository is refused.

use axum::http::StatusCode;
use pyn_proto as api;
use serde_json::{Value, json};

use crate::freeze::{UPLOADS, fixture, put, repo_state, send, server, service, write_cases};

async fn restrict(app: &axum::Router, who: &str, repo: &str, mode: &str, reason: &str) -> u16 {
    let r = send(
        app,
        who,
        "PUT",
        &format!("/v1/admin/repos/{repo}/restriction"),
        Some(json!({"mode": mode, "reason": reason})),
    )
    .await;
    r.status.as_u16()
}

async fn lift(app: &axum::Router, who: &str, repo: &str) -> api::RepoRestrictionState {
    let r = send(
        app,
        who,
        "DELETE",
        &format!("/v1/admin/repos/{repo}/restriction"),
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.code());
    r.json()
}

fn reason(r: &crate::freeze::Reply) -> Option<String> {
    r.json::<api::ErrorBody>().reason
}

/// Routes that only read the repository at `repo`, each answering 200 while it works normally.
fn reads(repo: &str) -> Vec<(&'static str, String, Option<Value>)> {
    vec![
        ("GET", format!("/v1/repos/{repo}"), None),
        ("GET", format!("/v1/repos/{repo}/me"), None),
        ("GET", format!("/v1/repos/{repo}/files"), None),
        ("GET", format!("/v1/repos/{repo}/tree"), None),
        ("GET", format!("/v1/repos/{repo}/summary"), None),
        (
            "GET",
            format!("/v1/repos/{repo}/history?path=Source/a.cpp"),
            None,
        ),
        ("GET", format!("/v1/repos/{repo}/commits"), None),
        ("GET", format!("/v1/repos/{repo}/snapshot"), None),
        ("GET", format!("/v1/repos/{repo}/branches"), None),
        ("GET", format!("/v1/repos/{repo}/locks"), None),
        (
            "GET",
            format!("/v1/repos/{repo}/locks/events?after=0"),
            None,
        ),
        ("GET", format!("/v1/repos/{repo}/archive"), None),
        ("GET", format!("/v1/repos/{repo}/audit"), None),
        ("GET", format!("/v1/repos/{repo}/info/lfs/locks"), None),
        (
            "POST",
            format!("/v1/repos/{repo}/info/lfs/objects/batch"),
            Some(json!({"operation": "download", "objects": []})),
        ),
        (
            "POST",
            format!("/v1/repos/{repo}/fetch"),
            Some(json!({"wants": [], "haves": []})),
        ),
    ]
}

#[tokio::test]
async fn a_read_only_repository_refuses_every_write_and_keeps_reads_and_releasing_a_lock() {
    let f = fixture().await;
    let (repo, owner) = ("acme/game", "acme");
    let r = send(
        &f.app,
        &f.bob,
        "POST",
        &format!("/v1/repos/{repo}/checkout"),
        Some(json!({"path": "Content/held.umap"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.code());
    let can_delete = |app: axum::Router| {
        let alice = f.alice.clone();
        async move {
            let r = send(&app, &alice, "GET", &format!("/v1/repos/{repo}/me"), None).await;
            assert_eq!(r.status, StatusCode::OK, "{}", r.code());
            r.json::<api::Me>().can_delete
        }
    };
    assert!(
        can_delete(f.app.clone()).await,
        "the owner may delete before the restriction"
    );
    let moderation = service(&f.app, "moderation", &["manage_freeze"]).await;
    assert_eq!(
        restrict(&f.app, &moderation, repo, "read_only", "copyright notice").await,
        200
    );
    assert!(
        !can_delete(f.app.clone()).await,
        "a read-only repository answers can_delete false, not an error"
    );
    let before = repo_state(&f.app, &f.alice, owner).await;

    let prefix = format!("/v1/repos/{repo}");
    let cases = write_cases(owner, true, &f.content)
        .into_iter()
        .filter(|c| c.uri.starts_with(&prefix) && c.operation != "fork_repo");
    for c in cases {
        let r = send(&f.app, &f.alice, c.method, &c.uri, c.body.clone()).await;
        assert!(
            r.is(StatusCode::FORBIDDEN, "repo_read_only"),
            "{} {} {}: {} {}",
            c.operation,
            c.method,
            c.uri,
            r.status,
            r.code()
        );
        assert_eq!(reason(&r).as_deref(), Some("copyright notice"));
    }
    for route in UPLOADS {
        let uri = match route {
            "put_object" => format!("{prefix}/objects"),
            _ => format!("{prefix}/objects/chunk"),
        };
        let r = put(&f.app, &f.alice, &uri, "more").await;
        assert!(r.is(StatusCode::FORBIDDEN, "repo_read_only"), "{route}");
    }
    let r = send(
        &f.app,
        &f.bob,
        "POST",
        &format!("{prefix}/info/lfs/objects/batch"),
        Some(json!({"operation": "upload", "objects": [{"oid": "a".repeat(64), "size": 3}]})),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "an LFS upload");
    let r = send(
        &f.app,
        &f.bob,
        "POST",
        &format!("{prefix}/info/lfs/locks"),
        Some(json!({"path": "Content/other.umap"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "an LFS lock");
    assert_eq!(
        repo_state(&f.app, &f.alice, owner).await,
        before,
        "a refused write leaves nothing behind"
    );

    for (method, uri, body) in reads(repo) {
        let r = send(&f.app, &f.alice, method, &uri, body).await;
        assert_eq!(r.status, StatusCode::OK, "{method} {uri}: {}", r.code());
    }
    let info: api::RepoInfo = send(&f.app, &f.bob, "GET", &prefix, None).await.json();
    let shown = info.restriction.expect("members see the restriction");
    assert_eq!(
        (shown.mode, shown.reason.as_str()),
        (api::RepoRestrictionMode::ReadOnly, "copyright notice")
    );
    let r = send(
        &f.app,
        &f.alice,
        "POST",
        &format!("{prefix}/forks"),
        Some(json!({"owner": "alice", "name": "copy"})),
    )
    .await;
    assert!(
        r.is(StatusCode::FORBIDDEN, "fork_forbidden"),
        "forking reads the source, so only its own fork setting refuses it: {}",
        r.code()
    );
    let r = send(
        &f.app,
        &f.bob,
        "POST",
        &format!("{prefix}/release"),
        Some(json!({"path": "Content/held.umap"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.code());

    let state = lift(&f.app, &moderation, repo).await;
    assert_eq!(state.restriction, None);
    for c in write_cases(owner, true, &f.content) {
        let r = send(&f.app, &f.alice, c.method, &c.uri, c.body.clone()).await;
        assert_ne!(r.code(), "repo_read_only", "{}", c.operation);
    }
}

#[tokio::test]
async fn a_disabled_repository_refuses_reads_writes_and_the_lock_stream_and_shows_its_reason_in_listings()
 {
    let f = fixture().await;
    let repo = "alice/game";
    let r = send(
        &f.app,
        &f.alice,
        "POST",
        &format!("/v1/repos/{repo}/checkout"),
        Some(json!({"path": "Content/held.umap"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.code());
    assert_eq!(
        restrict(&f.app, "root", repo, "disabled", "policy report").await,
        200
    );

    for (method, uri, body) in reads(repo) {
        let r = send(&f.app, &f.alice, method, &uri, body).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{method} {uri}");
        if !uri.contains("/info/lfs/") {
            assert_eq!(r.code(), "repo_disabled", "{method} {uri}");
            assert_eq!(reason(&r).as_deref(), Some("policy report"), "{uri}");
        }
    }
    for c in write_cases("alice", false, &f.content)
        .into_iter()
        .filter(|c| c.uri.starts_with("/v1/repos/alice/game"))
    {
        let r = send(&f.app, &f.alice, c.method, &c.uri, c.body.clone()).await;
        assert!(
            r.is(StatusCode::FORBIDDEN, "repo_disabled"),
            "{}: {} {}",
            c.operation,
            r.status,
            r.code()
        );
    }
    for path in ["release", "force-unlock"] {
        let r = send(
            &f.app,
            &f.alice,
            "POST",
            &format!("/v1/repos/{repo}/{path}"),
            Some(json!({"path": "Content/held.umap", "reason": "r"})),
        )
        .await;
        assert!(r.is(StatusCode::FORBIDDEN, "repo_disabled"), "{path}");
    }
    let r = send(&f.app, &f.bob, "GET", &format!("/v1/repos/{repo}"), None).await;
    assert_eq!(
        r.status,
        StatusCode::NOT_FOUND,
        "a private repository stays hidden from outsiders"
    );

    let uri = "/v1/repos?owner=alice&include=public";
    let included = send(&f.app, &f.alice, "GET", uri, None)
        .await
        .json::<api::RepoPage>()
        .repos;
    let listed = send(&f.app, &f.alice, "GET", "/v1/repos?owner=alice", None)
        .await
        .json::<api::RepoPage>()
        .repos;
    assert_eq!(included, listed);
    let game = listed.iter().find(|r| r.name == "game").unwrap();
    let shown = game
        .restriction
        .as_ref()
        .expect("listed with its restriction");
    assert_eq!(
        (shown.mode, shown.reason.as_str()),
        (api::RepoRestrictionMode::Disabled, "policy report")
    );
    let r = send(&f.app, &f.alice, "GET", "/v1/repos/alice/other", None).await;
    assert_eq!(
        r.status,
        StatusCode::NOT_FOUND,
        "nothing else of the owner changes"
    );

    lift(&f.app, "root", repo).await;
    for (method, uri, body) in reads(repo) {
        let r = send(&f.app, &f.alice, method, &uri, body).await;
        assert_eq!(r.status, StatusCode::OK, "{method} {uri}: {}", r.code());
    }
    let r = send(
        &f.app,
        &f.alice,
        "GET",
        &format!("/v1/repos/{repo}/locks"),
        None,
    )
    .await;
    assert_eq!(r.json::<api::LockPage>().locks.len(), 1, "the lock is kept");
}

#[tokio::test]
async fn only_administrators_restrict_a_repository_and_each_change_is_audited() {
    let f = fixture().await;
    let app = &f.app;
    let uri = "/v1/admin/repos/alice/game/restriction";
    let body = json!({"mode": "disabled", "reason": "r"});

    let r = send(app, &f.alice, "PUT", uri, Some(body.clone())).await;
    assert!(
        r.is(StatusCode::FORBIDDEN, "server_admin_required"),
        "{}",
        r.code()
    );
    let r = send(app, &f.alice, "GET", uri, None).await;
    assert!(
        r.is(StatusCode::FORBIDDEN, "server_admin_required"),
        "{}",
        r.code()
    );
    let accounts = service(app, "accounts", &["manage_accounts"]).await;
    let r = send(app, &accounts, "PUT", uri, Some(body.clone())).await;
    assert!(
        r.is(StatusCode::FORBIDDEN, "service_scope_required"),
        "{}",
        r.code()
    );
    for reason in ["", " ", &"x".repeat(513)] {
        let r = send(
            app,
            "root",
            "PUT",
            uri,
            Some(json!({"mode": "read_only", "reason": reason})),
        )
        .await;
        assert!(
            r.is(StatusCode::BAD_REQUEST, "invalid_request"),
            "{reason:?}"
        );
    }
    let r = send(
        app,
        "root",
        "PUT",
        "/v1/admin/repos/alice/missing/restriction",
        Some(body.clone()),
    )
    .await;
    assert!(r.is(StatusCode::NOT_FOUND, "repo_not_found"));

    let state: api::RepoRestrictionState = send(app, "root", "GET", uri, None).await.json();
    assert_eq!(
        (state.repository.as_str(), state.restriction),
        ("alice/game", None)
    );
    let unchanged = lift(app, "root", "alice/game").await;
    assert_eq!(unchanged.restriction, None);

    assert_eq!(
        restrict(app, "root", "alice/game", "read_only", "first").await,
        200
    );
    assert_eq!(
        restrict(app, "root", "alice/game", "disabled", "second").await,
        200
    );
    let state: api::RepoRestrictionState = send(app, "root", "GET", uri, None).await.json();
    let set = state.restriction.unwrap();
    assert_eq!(
        (set.mode, set.reason.as_str()),
        (api::RepoRestrictionMode::Disabled, "second"),
        "a second restriction replaces the first"
    );
    lift(app, "root", "alice/game").await;
    lift(app, "root", "alice/game").await;

    let actions = |log: Value| -> Vec<String> {
        log["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["action"].as_str().unwrap().to_string())
            .filter(|a| {
                a.starts_with("repo_disabled")
                    || a.starts_with("repo_made")
                    || a.starts_with("repo_restriction")
            })
            .collect()
    };
    let expected = [
        "repo_restriction_lifted",
        "repo_disabled",
        "repo_made_read_only",
    ];
    let server_log: Value = send(app, "root", "GET", "/v1/admin/audit", None)
        .await
        .json();
    assert_eq!(
        actions(server_log),
        expected,
        "newest first, a no-op lift is not recorded"
    );
    let repo_log: Value = send(app, &f.alice, "GET", "/v1/repos/alice/game/audit", None)
        .await
        .json();
    assert_eq!(actions(repo_log), expected);
}

#[tokio::test]
async fn a_restriction_lists_its_routes_in_the_document() {
    let app = server().await;
    let doc: Value = send(&app, "root", "GET", "/openapi.json", None)
        .await
        .json();
    let item = &doc["paths"]["/v1/admin/repos/{owner}/{name}/restriction"];
    for method in ["get", "put", "delete"] {
        assert!(item[method].is_object(), "{method}");
    }
}
