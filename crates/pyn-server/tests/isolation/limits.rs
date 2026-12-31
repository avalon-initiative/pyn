//! Limits and freezes refuse writes on both stores, and a role change applies to tokens already issued.

use super::*;
use crate::{freeze, push};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

async fn a_frozen_owner_refuses_every_write(backend: Backend) {
    let f = freeze::fixture_on(env(backend, true).await.app).await;
    freeze::every_write_route_is_refused_for_a_frozen_user_and_organization_and_works_again_after_on(
        f,
    )
    .await;
}
on_both_stores!(a_frozen_owner_refuses_every_write);

async fn reads_continue_under_a_freeze(backend: Backend) {
    let f = freeze::fixture_on(env(backend, true).await.app).await;
    freeze::reads_sign_in_and_releasing_a_lock_continue_under_a_freeze_on(f).await;
}
on_both_stores!(reads_continue_under_a_freeze);

/// Each write that would take an owner past a limit is refused with that limit's code; reads keep working.
async fn an_owner_at_its_limits_refuses_more_and_still_reads(backend: Backend) {
    let env = env(backend, false).await;
    let root = root(&env).await;
    let alice = person(&env, "alice").await;
    person(&env, "carol").await;
    let bob = person(&env, "bob").await;
    let (app, a) = (&env.app, &alice.token);
    ok(app, a, Method::POST, "/v1/orgs", json!({"name": "acme"})).await;
    repo(&env, a, "alice", "game").await;
    repo(&env, a, "acme", "game").await;
    let uri = "/v1/repos/alice/game/objects";
    let put = call(app, a, &Method::PUT, uri, Some("12345".into()), &[]).await;
    let content = put.value()["content"].clone();
    let checkin = json!({"path": "a", "content": content, "message": "m"});
    ok(
        app,
        a,
        Method::POST,
        "/v1/repos/alice/game/checkin",
        checkin,
    )
    .await;
    // A private repository's forks are off by default; a public one is refused by the limit alone.
    let public = json!({"visibility": "public"});
    ok(app, a, Method::PATCH, "/v1/repos/alice/game", public).await;
    for (owner, limits) in [
        (
            "alice",
            json!({"repositories": 1, "owned_orgs": 1, "storage_bytes": 5}),
        ),
        ("acme", json!({"repositories": 1, "members": 1})),
    ] {
        let uri = format!("/v1/admin/owners/{owner}/limits");
        ok(app, &root.token, Method::PATCH, &uri, limits).await;
    }
    for (uri, body, code) in [
        (
            "/v1/repos",
            json!({"name": "more", "starter_policy": false}),
            "repo_limit_reached",
        ),
        (
            "/v1/repos",
            json!({"owner": "acme", "name": "more", "starter_policy": false}),
            "repo_limit_reached",
        ),
        (
            "/v1/repos/alice/game/forks",
            json!({"name": "copy"}),
            "repo_limit_reached",
        ),
        (
            "/v1/orgs",
            json!({"name": "second"}),
            "owned_org_limit_reached",
        ),
        (
            "/v1/orgs/acme/members",
            json!({"user": "carol"}),
            "member_limit_reached",
        ),
    ] {
        let r = call(app, a, &Method::POST, uri, Some(body.to_string()), &[]).await;
        assert_eq!(
            (r.status, r.code().as_str()),
            (StatusCode::CONFLICT, code),
            "{uri}: {}",
            r.describe()
        );
    }
    let uri = "/v1/repos/alice/game/objects";
    let put = call(app, a, &Method::PUT, uri, Some("67890".into()), &[]).await;
    let r = if put.status.is_success() {
        let checkin = json!({"path": "b", "content": put.value()["content"], "message": "m"});
        let uri = "/v1/repos/alice/game/checkin";
        call(app, a, &Method::POST, uri, Some(checkin.to_string()), &[]).await
    } else {
        put
    };
    assert_eq!(r.code(), "storage_limit_reached", "{}", r.describe());
    for uri in [
        "/v1/repos/alice/game",
        "/v1/repos/alice/game/files",
        "/v1/repos/acme/game",
        "/v1/owners/alice/usage",
    ] {
        assert_eq!(get(app, a, uri).await.status, StatusCode::OK, "{uri}");
    }
    assert_eq!(get(app, &bob.token, "/v1/me").await.status, StatusCode::OK);
}
on_both_stores!(an_owner_at_its_limits_refuses_more_and_still_reads);

const LFS: &str = "application/vnd.git-lfs+json";

/// Every other way of adding content is refused at the storage limit, and accepted once the limit is raised.
async fn an_owner_at_its_storage_limit_can_add_no_content(backend: Backend) {
    let env = env(backend, false).await;
    let root = root(&env).await;
    let w = push::world_on(env.app.clone()).await;
    let alice = Cred::token(&w.alice);
    let (app, a) = (&env.app, &alice);
    let game = "/v1/repos/alice/game";
    repo(&env, a, "alice", "full").await;
    let uri = "/v1/repos/alice/full/objects";
    let put = call(app, a, &Method::PUT, uri, Some("12345".into()), &[]).await;
    let checkin = json!({"path": "a", "content": put.value()["content"], "message": "m"});
    let uri = "/v1/repos/alice/full/checkin";
    ok(app, a, Method::POST, uri, checkin).await;
    let pushed = push::upload(&w, "pushed content").await;
    let built = push::build(
        &BTreeMap::from([("Source/a.txt", pushed)]),
        None,
        "first",
        1,
    );
    let limits = "/v1/admin/owners/alice/limits";
    let body = json!({"storage_bytes": 5});
    ok(app, &root.token, Method::PATCH, limits, body).await;
    let usage = async || get(app, a, "/v1/owners/alice/usage").await.value();
    let before = usage().await;
    let refused = |what: &str, r: &Reply| {
        assert_eq!(
            (r.status, r.code().as_str()),
            (StatusCode::CONFLICT, "storage_limit_reached"),
            "{what}: {}",
            r.describe()
        );
    };

    let r = push::push(&w, &w.alice, push::push_body(&[&built])).await;
    assert_eq!(
        r.status,
        StatusCode::CONFLICT,
        "push: {}",
        String::from_utf8_lossy(&r.body)
    );
    assert!(String::from_utf8_lossy(&r.body).contains("storage_limit_reached"));

    // Uploads no commit names yet are under their own cap, so a piece is taken; naming the object is not.
    let piece = "chunked content";
    let uri = format!("{game}/objects/chunk");
    let octets = [("content-type", "application/octet-stream")];
    let r = call(app, a, &Method::PUT, &uri, Some(piece.into()), &octets).await;
    assert_eq!(r.status, StatusCode::OK, "chunk: {}", r.describe());
    let chunks = json!({"chunks": [r.value()["content"]]});
    let assembled = ok(
        app,
        a,
        Method::POST,
        &format!("{game}/objects/assemble"),
        chunks,
    )
    .await;
    let changeset = json!({
        "entries": [{"path": "Source/b.bin", "content": assembled["content"], "base_revision": null}],
        "message": "m",
    });
    let uri = format!("{game}/changesets");
    let r = call(
        app,
        a,
        &Method::POST,
        &uri,
        Some(changeset.to_string()),
        &[],
    )
    .await;
    refused("changeset", &r);

    let large = "lfs content";
    let oid = hex::encode(Sha256::digest(large));
    let object = format!("{game}/info/lfs/objects/{oid}");
    let batch = json!({"operation": "upload", "objects": [{"oid": oid, "size": large.len()}]});
    let ask = async || {
        let uri = format!("{game}/info/lfs/objects/batch");
        let headers = [("content-type", LFS), ("host", "pyn.example")];
        let body = Some(batch.to_string());
        call(app, a, &Method::POST, &uri, body, &headers).await
    };
    let put = async || call(app, a, &Method::PUT, &object, Some(large.into()), &octets).await;
    let start = async || {
        let uri = format!("{object}/tus");
        let length = large.len().to_string();
        let headers = [
            ("tus-resumable", "1.0.0"),
            ("upload-length", &length),
            ("host", "pyn.example"),
        ];
        call(app, a, &Method::POST, &uri, None, &headers).await
    };
    let r = ask().await;
    let error = &r.value()["objects"][0]["error"];
    assert_eq!(error["code"], 413, "batch: {}", r.describe());
    let message = error["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("storage limit reached"),
        "batch: {message}"
    );
    for (what, r) in [("LFS upload", put().await), ("tus upload", start().await)] {
        assert_eq!(
            r.status,
            StatusCode::PAYLOAD_TOO_LARGE,
            "{what}: {}",
            r.describe()
        );
    }
    assert_eq!(usage().await, before);

    let body = json!({"storage_bytes": 1000});
    ok(app, &root.token, Method::PATCH, limits, body).await;
    let r = push::push(&w, &w.alice, push::push_body(&[&built])).await;
    assert_eq!(
        r.status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&r.body)
    );
    ok(app, a, Method::POST, &uri, changeset).await;
    assert!(ask().await.value()["objects"][0]["error"].is_null());
    let r = start().await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.describe());
    let r = put().await;
    assert!(r.status.is_success(), "{}", r.describe());
}
on_both_stores!(an_owner_at_its_storage_limit_can_add_no_content);

async fn a_role_change_applies_to_a_live_token_at_once(backend: Backend) {
    let env = env(backend, false).await;
    let alice = person(&env, "alice").await;
    let bob = person(&env, "bob").await;
    repo(&env, &alice.token, "alice", "game").await;
    let app = &env.app;
    let member = "/v1/repos/alice/game/members/bob";
    ok(
        app,
        &alice.token,
        Method::PUT,
        member,
        json!({"role": "writer"}),
    )
    .await;
    let token = bob.token;
    let checkout = async |path: &str| {
        let body = json!({"path": path}).to_string();
        let uri = "/v1/repos/alice/game/checkout";
        call(app, &token, &Method::POST, uri, Some(body), &[]).await
    };
    let r = checkout("Content/one.bin").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.describe());
    ok(
        app,
        &alice.token,
        Method::PUT,
        member,
        json!({"role": "reader"}),
    )
    .await;
    let r = checkout("Content/two.bin").await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.describe());
    ok(app, &alice.token, Method::DELETE, member, Value::Null).await;
    let r = checkout("Content/two.bin").await;
    assert_eq!(r.code(), "repo_not_found", "{}", r.describe());
    let r = get(app, &token, "/v1/repos/alice/game").await;
    assert_eq!(r.code(), "repo_not_found", "{}", r.describe());
}
on_both_stores!(a_role_change_applies_to_a_live_token_at_once);
