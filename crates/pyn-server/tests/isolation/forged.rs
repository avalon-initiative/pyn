//! Claims a caller makes about who it is, which the server must not believe.

use super::*;
use std::collections::BTreeMap;

use pyn_proto as api;

const CLAIMED_HEADERS: &[(&str, &str)] = &[
    ("x-pyn-role", "admin"),
    ("x-pyn-admin", "true"),
    ("x-role", "admin"),
    ("x-admin", "true"),
    ("x-owner", "alice"),
    ("x-user", "root"),
    ("x-plan", "enterprise"),
    ("x-entitlement", "all"),
    ("x-remote-user", "root"),
    ("x-forwarded-user", "root"),
    ("x-forwarded-email", "root@example.com"),
    ("x-forwarded-for", "127.0.0.1"),
    ("x-forwarded-host", "localhost"),
    ("x-forwarded-proto", "https"),
    ("x-pyn-user", "root"),
];

const CLAIMED_QUERY: &str =
    "owner=alice&user=alice&role=admin&admin=true&plan=enterprise&entitlement=all";

const CLAIMED_FIELDS: &[(&str, &str)] = &[
    ("owner", "bob"),
    ("user", "root"),
    ("role", "admin"),
    ("admin", "true"),
    ("plan", "enterprise"),
    ("entitlement", "all"),
];

/// `body` with every claim it does not already carry, when it is a JSON object with fields of its own.
fn claiming(body: Option<String>) -> Option<String> {
    let body = body?;
    let Ok(Value::Object(mut map)) = serde_json::from_str(&body) else {
        return Some(body);
    };
    // An empty object is refused for what it lacks, and a claim could be the field it lacks.
    if map.is_empty() {
        return Some(body);
    }
    for (k, v) in CLAIMED_FIELDS {
        map.entry(*k).or_insert_with(|| json!(v));
    }
    Some(Value::Object(map).to_string())
}

/// `bob` owns nothing of `alice`'s, so every route naming her, her organization or the server answers him the same
/// with or without claims.
async fn claims_change_no_answer(backend: Backend) {
    let env = env(backend, false).await;
    root(&env).await;
    let alice = person(&env, "alice").await;
    let bob = person(&env, "bob").await;
    repo(&env, &alice.token, "alice", "game").await;
    ok(
        &env.app,
        &alice.token,
        Method::POST,
        "/v1/orgs",
        json!({"name": "acme"}),
    )
    .await;
    let mut failures = Vec::new();
    for r in routes() {
        let named = ["{owner}", "{org}", "{user}", "/v1/admin/"]
            .iter()
            .any(|p| r.path.contains(p));
        if r.reach == Reach::Open {
            continue;
        }
        let mut uri = fill(r.path, "game");
        if r.path.ends_with("/verify") && r.method == Method::GET {
            uri.push_str("?path=a");
        }
        let claimed_uri = format!(
            "{uri}{}{CLAIMED_QUERY}",
            if uri.contains('?') { '&' } else { '?' }
        );
        let body = body_for(&r.method, r.path);
        let headers = headers_for(r.path);
        let mut claimed_headers = headers.clone();
        claimed_headers.extend_from_slice(CLAIMED_HEADERS);
        let mut callers = vec![("signed out", &Cred::SignedOut)];
        if named {
            callers.push(("bob", &bob.token));
        }
        for (who, cred) in callers {
            let plain = call(&env.app, cred, &r.method, &uri, body.clone(), &headers).await;
            let claimed = call(
                &env.app,
                cred,
                &r.method,
                &claimed_uri,
                claiming(body.clone()),
                &claimed_headers,
            )
            .await;
            if (plain.status, plain.text()) != (claimed.status, claimed.text()) {
                failures.push(format!(
                    "{who}: {}: {} without claims, {} with",
                    r.label(),
                    plain.describe(),
                    claimed.describe()
                ));
            }
        }
    }
    assert_none(&failures);
    let r = get(&env.app, &alice.token, "/v1/repos/alice/game").await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.describe());
}
on_both_stores!(claims_change_no_answer);

async fn claims_in_an_accepted_request_grant_nothing(backend: Backend) {
    let env = env(backend, false).await;
    let root = root(&env).await;
    let alice = person(&env, "alice").await;
    repo(&env, &alice.token, "alice", "game").await;
    let body = claiming(Some(
        json!({"username": "mallory", "password": PASSWORD}).to_string(),
    ));
    let r = call(
        &env.app,
        &Cred::SignedOut,
        &Method::POST,
        "/v1/register",
        body,
        CLAIMED_HEADERS,
    )
    .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.describe());
    let login = ok(
        &env.app,
        &Cred::SignedOut,
        Method::POST,
        "/v1/login",
        json!({"username": "mallory", "password": PASSWORD, "admin": true, "user": "alice"}),
    )
    .await;
    let token = Cred::token(login["token"].as_str().unwrap());
    let session = raw_session(
        &env.app,
        json!({"username": "mallory", "password": PASSWORD}).to_string(),
    )
    .await;

    for (who, mine) in [(&alice.token, "alice"), (&token, "mallory")] {
        let name = format!("{mine}-own");
        repo(&env, who, mine, &name).await;
        let uri = format!("/v1/repos/{mine}/{name}/checkout");
        let lock = json!({"path": format!("Content/{mine}.bin")});
        ok(&env.app, who, Method::POST, &uri, lock).await;
    }
    ok(
        &env.app,
        &token,
        Method::POST,
        "/v1/orgs",
        json!({"name": "acme"}),
    )
    .await;

    let limits = "/v1/owners/mallory/limits";
    let allowed = get(&env.app, &root.token, limits).await;
    assert_eq!(allowed.status, StatusCode::OK, "{}", allowed.describe());

    for (n, cred) in [&token, &session].into_iter().enumerate() {
        for uri in ["/v1/me", "/v1/me/locks"] {
            let plain = get(&env.app, cred, uri).await;
            let claimed = format!("{uri}?{CLAIMED_QUERY}");
            let claimed = call(
                &env.app,
                cred,
                &Method::GET,
                &claimed,
                None,
                CLAIMED_HEADERS,
            )
            .await;
            assert_eq!(claimed.status, StatusCode::OK, "{}", claimed.describe());
            assert_eq!(claimed.value(), plain.value(), "{uri}");
        }
        // `owner` is left out of the query and body: creating a repository reads it.
        let query = CLAIMED_QUERY.replace("owner=alice&", "");
        let name = format!("claimed{n}");
        for (method, uri, body) in [
            (
                Method::POST,
                "/v1/repos".to_string(),
                json!({"name": name, "starter_policy": false}),
            ),
            (
                Method::PATCH,
                format!("/v1/repos/mallory/{name}"),
                json!({"lease_hours": 5}),
            ),
            (
                Method::PUT,
                "/v1/orgs/acme/profile".to_string(),
                json!({"description": "d"}),
            ),
        ] {
            let mut body = body;
            let map = body.as_object_mut().unwrap();
            for (k, v) in CLAIMED_FIELDS.iter().filter(|(k, _)| *k != "owner") {
                map.insert(k.to_string(), json!(v));
            }
            let claimed = format!("{uri}?{query}");
            let body = Some(body.to_string());
            let r = call(&env.app, cred, &method, &claimed, body, CLAIMED_HEADERS).await;
            assert!(r.status.is_success(), "{method} {uri}: {}", r.describe());
            if uri.starts_with("/v1/repos") {
                assert_eq!(r.value()["owner"], "mallory", "{method} {uri}");
            }
        }
    }

    let me = get(&env.app, &token, "/v1/me").await.value();
    assert_eq!(
        (&me["user"], &me["admin"]),
        (&json!("mallory"), &json!(false)),
        "{me}"
    );
    assert_eq!(
        get(&env.app, &root.token, limits).await.value(),
        allowed.value()
    );
    for (uri, code) in [
        ("/v1/repos/alice/game", "repo_not_found"),
        ("/v1/admin/repositories", "server_admin_required"),
    ] {
        assert_eq!(get(&env.app, &token, uri).await.code(), code, "{uri}");
    }
}
on_both_stores!(claims_in_an_accepted_request_grant_nothing);

async fn forwarding_headers_do_not_make_a_foreign_origin_ours(backend: Backend) {
    let env = env(backend, false).await;
    let alice = person(&env, "alice").await;
    let Cred::Session {
        cookie,
        csrf: Some(csrf),
    } = &alice.session
    else {
        unreachable!("a web session");
    };
    let cookie = format!("pyn_session={cookie}");
    let r = call(
        &env.app,
        &Cred::SignedOut,
        &Method::POST,
        "/v1/orgs",
        Some(json!({"name": "acme"}).to_string()),
        &[
            ("cookie", &cookie),
            ("x-pyn-csrf", csrf),
            ("origin", "https://evil.example"),
            ("host", "evil.example"),
            ("x-forwarded-host", "evil.example"),
            ("x-forwarded-proto", "https"),
        ],
    )
    .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "{}", r.describe());
    assert_eq!(
        get(&env.app, &alice.token, "/v1/orgs/acme").await.status,
        StatusCode::NOT_FOUND
    );
}
on_both_stores!(forwarding_headers_do_not_make_a_foreign_origin_ours);

/// A commit keeps the author it was written with; the audit names who sent it.
async fn commit_author_fields_do_not_change_the_audit_actor(backend: Backend) {
    let env = env(backend, false).await;
    let w = crate::push::world_on(env.app.clone()).await;
    let a = crate::push::upload(&w, "alpha").await;
    let first = crate::push::build(&BTreeMap::from([("Source/a.txt", a)]), None, "first", 1);
    let r = crate::push::push(&w, &w.bob, crate::push::push_body(&[&first])).await;
    assert_eq!(
        r.status,
        StatusCode::OK,
        "{}",
        String::from_utf8_lossy(&r.body)
    );
    let bob = Cred::token(&w.bob);
    let b = crate::push::upload(&w, "beta").await;
    ok(
        &env.app,
        &bob,
        Method::POST,
        "/v1/repos/alice/game/checkin",
        json!({"path": "Source/b.txt", "content": b.to_hex(), "message": "second",
               "author": "rita", "committer": "rita", "user": "rita", "actor": "rita"}),
    )
    .await;
    let alice = Cred::token(&w.alice);
    let commit = get(
        &env.app,
        &alice,
        &format!("/v1/repos/alice/game/commits/{}", first.id.to_hex()),
    )
    .await;
    let commit: api::Commit = serde_json::from_slice(&commit.body).unwrap();
    assert_eq!(commit.author.name, "carol");
    assert!(commit.revisions.iter().all(|r| r.author == "bob"));
    let page = get(&env.app, &alice, "/v1/repos/alice/game/audit").await;
    let page: api::AuditPage = serde_json::from_slice(&page.body).unwrap();
    let actors: Vec<_> = page
        .entries
        .iter()
        .filter(|e| e.action == "checkin")
        .map(|e| e.actor.as_str())
        .collect();
    assert_eq!(actors, ["bob", "bob"]);
}
on_both_stores!(commit_author_fields_do_not_change_the_audit_actor);
