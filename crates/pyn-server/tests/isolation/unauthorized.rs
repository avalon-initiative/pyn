//! Every route under every bad credential, and the classification of every route.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Public,
    Authenticated,
    Repository,
    Owner,
    Admin,
}

fn class(reach: Reach) -> Class {
    match reach {
        Reach::Open | Reach::Public | Reach::OptionalSignIn | Reach::OptionalFullScope => {
            Class::Public
        }
        Reach::Session
        | Reach::AnyCredential
        | Reach::FullScope
        | Reach::FullScopePending
        | Reach::FullScopeEnrolment
        | Reach::Namespace => Class::Authenticated,
        Reach::RepoScoped(_) | Reach::PublicRepoRead(_) | Reach::PublicLfsRead(_) => {
            Class::Repository
        }
        Reach::OrgScoped(_) | Reach::AccountScoped(_) => Class::Owner,
        Reach::AdminOnly
        | Reach::AdminSession
        | Reach::Service(_)
        | Reach::FullScopeOrService(_) => Class::Admin,
    }
}

const PUBLIC: &[(&str, &str)] = &[
    (
        "/v1/repos/{owner}/{name}/info/lfs/objects/{oid}/tus",
        "OPTIONS",
    ),
    ("/healthz", "GET"),
    ("/readyz", "GET"),
    ("/v1/capabilities", "GET"),
    ("/v1/explore/repos", "GET"),
    ("/v1/login", "POST"),
    ("/v1/oidc/authorize", "GET"),
    ("/v1/oidc/callback", "GET"),
    ("/v1/orgs/{org}/avatar", "GET"),
    ("/v1/orgs/{org}/milestones", "GET"),
    ("/v1/orgs/{org}/milestones/{milestone}", "GET"),
    ("/v1/orgs/{org}/milestones/{milestone}/issues", "GET"),
    ("/v1/owners/{owner}", "GET"),
    ("/v1/password-reset", "POST"),
    ("/v1/password-reset/confirm", "POST"),
    ("/v1/register", "POST"),
    ("/v1/register/resend", "POST"),
    ("/v1/register/verify", "POST"),
    ("/v1/registration", "GET"),
    ("/v1/session", "POST DELETE"),
    ("/v1/session/access", "DELETE"),
    ("/v1/session/passkey/begin", "POST"),
    ("/v1/session/passkey/finish", "POST"),
    ("/v1/setup", "GET POST"),
    ("/v1/sign-in-options", "GET"),
    ("/v1/users", "GET"),
    ("/v1/users/{user}", "GET"),
    ("/v1/users/{user}/avatar", "GET"),
    ("/v1/users/{user}/starred", "GET"),
];

const AUTHENTICATED: &[(&str, &str)] = &[
    ("/v1/account/deletion", "GET POST"),
    ("/v1/account/deletion/restore", "POST"),
    ("/v1/announcements", "GET"),
    ("/v1/announcements/{id}", "GET"),
    ("/v1/me", "GET"),
    ("/v1/me/access-sessions", "GET"),
    ("/v1/me/activity", "GET"),
    ("/v1/me/audit/verify", "GET"),
    ("/v1/me/commit-email", "GET PUT"),
    ("/v1/me/emails", "GET POST"),
    ("/v1/me/emails/{address}", "DELETE"),
    ("/v1/me/emails/{address}/primary", "PUT"),
    ("/v1/me/emails/{address}/resend", "POST"),
    ("/v1/me/identities", "GET"),
    ("/v1/me/identities/{id}", "DELETE"),
    ("/v1/me/invitations", "GET"),
    ("/v1/me/invitations/{org}/accept", "POST"),
    ("/v1/me/invitations/{org}/decline", "POST"),
    ("/v1/me/issues", "GET"),
    ("/v1/me/locks", "GET"),
    ("/v1/me/locks/summary", "GET"),
    ("/v1/me/notices", "GET"),
    ("/v1/me/notices/{id}", "DELETE"),
    ("/v1/me/orgs", "GET"),
    ("/v1/me/passkeys", "GET"),
    ("/v1/me/passkeys/register/begin", "POST"),
    ("/v1/me/passkeys/register/finish", "POST"),
    ("/v1/me/passkeys/verify/begin", "POST"),
    ("/v1/me/passkeys/verify/finish", "POST"),
    ("/v1/me/passkeys/{id}", "DELETE PATCH"),
    ("/v1/me/password", "PUT"),
    ("/v1/me/preferences", "GET PATCH"),
    ("/v1/me/pulls", "GET"),
    ("/v1/me/boards", "GET"),
    ("/v1/me/sprint-items", "GET"),
    ("/v1/me/sessions", "GET DELETE"),
    ("/v1/me/sessions/{id}", "DELETE"),
    ("/v1/me/two-factor", "GET"),
    ("/v1/me/two-factor/recovery-codes", "POST"),
    ("/v1/me/two-factor/totp", "POST"),
    ("/v1/me/two-factor/totp/{id}/confirm", "POST"),
    ("/v1/me/two-factor/verify", "POST"),
    ("/v1/me/two-factor/{id}", "DELETE"),
    ("/v1/me/username", "PUT"),
    ("/v1/me/watching", "GET"),
    ("/v1/oidc/link", "POST"),
    ("/v1/orgs", "GET POST"),
    ("/v1/orgs/{org}", "GET"),
    ("/v1/orgs/{org}/profile", "GET"),
    ("/v1/owners/{owner}/force-unlock", "POST"),
    ("/v1/owners/{owner}/locks", "GET"),
    ("/v1/repos", "GET POST"),
    ("/v1/repos/{owner}/{name}/forks", "POST"),
    ("/v1/repos/{owner}/{name}/star", "GET PUT DELETE"),
    ("/v1/repos/{owner}/{name}/watch", "GET PUT DELETE"),
    ("/v1/session", "GET"),
    ("/v1/tokens", "GET POST"),
    ("/v1/tokens/{id}", "DELETE"),
];

const OWNER: &[(&str, &str)] = &[
    ("/v1/orgs/{org}/milestones", "POST"),
    ("/v1/orgs/{org}/milestones/{milestone}", "DELETE PATCH"),
    ("/v1/orgs/{org}/board-settings", "GET PUT"),
    ("/v1/orgs/{org}/boards", "GET POST"),
    ("/v1/orgs/{org}/boards/{number}", "GET DELETE PATCH"),
    ("/v1/orgs/{org}/boards/{number}/statuses", "POST"),
    ("/v1/orgs/{org}/boards/{number}/statuses/order", "PUT"),
    ("/v1/orgs/{org}/boards/{number}/items", "GET"),
    ("/v1/orgs/{org}/boards/{number}/filter-values", "GET"),
    (
        "/v1/orgs/{org}/boards/{number}/items/{repo}/{issue}/move",
        "POST",
    ),
    (
        "/v1/orgs/{org}/boards/{number}/items/{repo}/{issue}",
        "PUT DELETE",
    ),
    (
        "/v1/orgs/{org}/boards/{number}/statuses/{status}",
        "DELETE PATCH",
    ),
    ("/v1/orgs/{org}/boards/{number}/views", "GET POST"),
    ("/v1/orgs/{org}/boards/{number}/views/order", "PUT"),
    (
        "/v1/orgs/{org}/boards/{number}/views/{view}",
        "DELETE PATCH",
    ),
    ("/v1/orgs/{org}/boards/{number}/sprints", "GET POST"),
    (
        "/v1/orgs/{org}/boards/{number}/sprints/{sprint}",
        "GET DELETE PATCH",
    ),
    (
        "/v1/orgs/{org}/boards/{number}/sprints/{sprint}/start",
        "POST",
    ),
    (
        "/v1/orgs/{org}/boards/{number}/sprints/{sprint}/complete",
        "POST",
    ),
    (
        "/v1/orgs/{org}/boards/{number}/sprints/{sprint}/items/{repo}/{issue}",
        "PUT DELETE",
    ),
    ("/v1/keys", "GET POST"),
    ("/v1/keys/{id}", "DELETE"),
    ("/v1/me/avatar", "PUT DELETE"),
    ("/v1/me/contact", "GET PUT"),
    ("/v1/me/profile", "PUT"),
    ("/v1/orgs/{org}", "DELETE"),
    ("/v1/orgs/{org}/audit", "GET"),
    ("/v1/orgs/{org}/audit/verify", "GET"),
    ("/v1/orgs/{org}/avatar", "PUT DELETE"),
    ("/v1/orgs/{org}/invitations", "GET"),
    ("/v1/orgs/{org}/invitations/{user}", "DELETE"),
    ("/v1/orgs/{org}/members", "GET POST"),
    ("/v1/orgs/{org}/members/{user}", "DELETE PATCH"),
    ("/v1/orgs/{org}/profile", "PUT"),
    ("/v1/orgs/{org}/repo-policy", "GET PUT"),
    (
        "/v1/orgs/{org}/repo-policy/rules/{effect}/{kind}/{subject}",
        "PUT DELETE",
    ),
    ("/v1/orgs/{org}/settings", "GET PUT"),
    ("/v1/orgs/{org}/directory/people", "GET"),
    ("/v1/orgs/{org}/directory/people/{user}", "GET"),
    ("/v1/orgs/{org}/directory/teams", "GET"),
    ("/v1/orgs/{org}/directory/teams/{team}", "GET"),
    ("/v1/orgs/{org}/teams", "GET POST"),
    ("/v1/orgs/{org}/teams/{team}", "GET DELETE PATCH"),
    ("/v1/orgs/{org}/teams/{team}/members/{user}", "PUT DELETE"),
    ("/v1/orgs/{org}/teams/{team}/members/{user}/role", "PUT"),
    ("/v1/orgs/{org}/two-factor", "GET PUT"),
    ("/v1/orgs/{org}/webhooks", "GET POST"),
    ("/v1/orgs/{org}/webhooks/event-types", "GET"),
    ("/v1/orgs/{org}/webhooks/{id}", "GET DELETE PATCH"),
    ("/v1/orgs/{org}/webhooks/{id}/deliveries", "GET"),
    (
        "/v1/orgs/{org}/webhooks/{id}/deliveries/{delivery_id}/redeliver",
        "POST",
    ),
    ("/v1/orgs/{org}/webhooks/{id}/ping", "POST"),
    ("/v1/orgs/{org}/webhooks/{id}/secrets", "POST"),
    ("/v1/orgs/{org}/webhooks/{id}/secrets/{secret_id}", "DELETE"),
];

const ADMIN: &[(&str, &str)] = &[
    ("/v1/admin/access", "PUT"),
    ("/v1/admin/access-sessions", "GET"),
    ("/v1/admin/access-sessions/{id}/end", "POST"),
    ("/v1/admin/announcements", "GET POST"),
    ("/v1/admin/announcements/{id}", "DELETE PATCH"),
    ("/v1/admin/audit", "GET"),
    ("/v1/admin/audit/verify", "GET"),
    ("/v1/admin/email/test", "POST"),
    ("/v1/admin/invitations", "GET POST"),
    ("/v1/admin/invitations/{id}", "DELETE"),
    ("/v1/admin/limits", "GET"),
    ("/v1/admin/organizations", "GET"),
    ("/v1/admin/orgs", "POST"),
    ("/v1/admin/orgs/{org}", "DELETE"),
    ("/v1/admin/owners/{owner}/freeze", "PUT DELETE"),
    ("/v1/admin/owners/{owner}/limits", "PATCH"),
    ("/v1/admin/registration", "GET PUT"),
    (
        "/v1/admin/repos/{owner}/{name}/restriction",
        "GET PUT DELETE",
    ),
    ("/v1/admin/repositories", "GET"),
    ("/v1/admin/resource-owners", "GET POST"),
    ("/v1/admin/resource-owners/{name}", "GET DELETE"),
    ("/v1/admin/resource-owners/{name}/limits", "PATCH"),
    (
        "/v1/admin/resource-owners/{name}/members/{owner}",
        "PUT DELETE",
    ),
    ("/v1/admin/resource-owners/{name}/usage", "GET"),
    ("/v1/admin/revoke-all-sessions", "POST"),
    ("/v1/admin/service-credentials", "GET POST"),
    ("/v1/admin/service-credentials/{name}", "DELETE"),
    ("/v1/admin/settings", "GET"),
    ("/v1/admin/two-factor", "GET PUT"),
    ("/v1/admin/update", "GET"),
    ("/v1/admin/users", "GET POST"),
    ("/v1/admin/users/{user}/access-sessions", "POST"),
    ("/v1/admin/users/{user}/admin", "PUT DELETE"),
    ("/v1/admin/users/{user}/approve", "POST"),
    ("/v1/admin/users/{user}/delete", "POST"),
    ("/v1/admin/users/{user}/disable", "POST"),
    ("/v1/admin/users/{user}/enable", "POST"),
    ("/v1/admin/users/{user}/resend-confirmation", "POST"),
    ("/v1/admin/users/{user}/two-factor/reset", "POST"),
    ("/v1/admin/webhooks", "GET POST"),
    ("/v1/admin/webhooks/event-types", "GET"),
    ("/v1/admin/webhooks/{id}", "GET DELETE PATCH"),
    ("/v1/admin/webhooks/{id}/deliveries", "GET"),
    (
        "/v1/admin/webhooks/{id}/deliveries/{delivery_id}/redeliver",
        "POST",
    ),
    ("/v1/admin/webhooks/{id}/secrets", "POST"),
    ("/v1/admin/webhooks/{id}/secrets/{secret_id}", "DELETE"),
    ("/v1/owners/{owner}/freeze", "GET"),
    ("/v1/owners/{owner}/limits", "GET"),
    ("/v1/owners/{owner}/usage", "GET"),
    ("/v1/repos/{owner}/{name}/storage-cap", "PUT"),
];

/// A new route fails here until someone decides its class; repository routes are pinned by level in `reach.rs`.
#[test]
fn every_route_is_classified() {
    let mut pinned = BTreeMap::new();
    for (wanted, table) in [
        (Class::Public, PUBLIC),
        (Class::Authenticated, AUTHENTICATED),
        (Class::Owner, OWNER),
        (Class::Admin, ADMIN),
    ] {
        for (path, methods) in table {
            for method in methods.split(' ') {
                let again = pinned.insert((method.to_string(), path.to_string()), wanted);
                assert!(again.is_none(), "{method} {path} is classified twice");
            }
        }
    }
    for (method, suffix, _) in crate::reach::REPOSITORY_ROUTES {
        let path = format!("/v1/repos/{{owner}}/{{name}}{suffix}").replace("{*", "{");
        pinned.insert((method.to_string(), path), Class::Repository);
    }
    let mut problems = Vec::new();
    for r in routes() {
        let path = pyn_server::routes::openapi_path(r.path);
        match pinned.remove(&(r.method.to_string(), path)) {
            None => problems.push(format!("{}: not classified", r.label())),
            Some(c) if c != class(r.reach) => {
                problems.push(format!("{}: classified {c:?}", r.label()))
            }
            Some(_) => {}
        }
    }
    problems.extend(pinned.keys().map(|k| format!("{k:?}: no such route")));
    assert_none(&problems);
}

/// The administrator `root`, a second one, and `alice` with a repository and an organization.
async fn world(backend: Backend) -> (Env, Person, Person) {
    let env = env(backend, false).await;
    let root_person = root(&env).await;
    let alice = person(&env, "alice").await;
    repo(&env, &alice.token, "alice", "game").await;
    ok(
        &env.app,
        &alice.token,
        Method::POST,
        "/v1/orgs",
        json!({"name": "acme"}),
    )
    .await;
    (env, root_person, alice)
}

async fn what_exists(env: &Env, admin: &Cred) -> Vec<Value> {
    let mut seen = Vec::new();
    for uri in [
        "/v1/admin/repositories",
        "/v1/admin/organizations",
        "/v1/admin/service-credentials",
        "/v1/admin/invitations",
        "/v1/admin/webhooks",
        "/v1/repos/alice/game/locks",
        "/v1/repos/alice/game/branches",
    ] {
        let r = get(&env.app, admin, uri).await;
        seen.push(json!([uri, r.status.as_u16(), r.value()]));
    }
    seen
}

/// Calls every route that reads a credential with `cred`; all must answer `expected` for that route.
async fn refused_everywhere(
    env: &Env,
    who: &str,
    cred: &Cred,
    expected: impl Fn(&Route) -> Option<(StatusCode, &'static str)>,
) -> Vec<String> {
    let mut failures = Vec::new();
    let mut calls = 0;
    for r in routes() {
        if r.reach == Reach::Open {
            continue;
        }
        let Some((status, code)) = expected(&r) else {
            continue;
        };
        let reply = r.call(&env.app, cred).await;
        calls += 1;
        // HEAD answers have no body, and LFS errors carry a message instead of a code.
        let coded = r.method != Method::HEAD && !is_lfs(r.path);
        if reply.status != status || (coded && reply.code() != code) {
            failures.push(format!(
                "{who}: {}: expected {status} {code}, got {}",
                r.label(),
                reply.describe()
            ));
        }
    }
    assert!(calls >= 100, "{who}: only {calls} calls");
    failures
}

const UNAUTHENTICATED: (StatusCode, &str) = (StatusCode::UNAUTHORIZED, "unauthenticated");

async fn no_credential_an_expired_session_or_a_revoked_token_is_refused(backend: Backend) {
    let (env, root, _) = world(backend).await;
    repo(&env, &root.token, "root", "own").await;
    let made = ok(
        &env.app,
        &root.token,
        Method::POST,
        "/v1/tokens",
        cred::token_body("gone", ["root/own"], ["read"]),
    )
    .await;
    let revoked = Cred::token(made["token"].as_str().unwrap());
    assert_eq!(
        get(&env.app, &revoked, "/v1/me").await.status,
        StatusCode::OK
    );
    let id = made["info"]["id"].as_str().unwrap();
    let uri = format!("/v1/tokens/{id}");
    ok(&env.app, &root.token, Method::DELETE, &uri, Value::Null).await;
    let before = what_exists(&env, &root.token).await;

    let mut failures = refused_everywhere(&env, "no credential", &Cred::SignedOut, |r| {
        // A private server answers a signed-out repository read as it does for a private repository.
        Some(match r.reach {
            Reach::PublicRepoRead(_) => (StatusCode::NOT_FOUND, "repo_not_found"),
            _ => UNAUTHENTICATED,
        })
    })
    .await;
    failures.extend(
        refused_everywhere(&env, "revoked token", &revoked, |_| Some(UNAUTHENTICATED)).await,
    );
    env.clock.advance(chrono::Duration::days(31));
    failures.extend(
        refused_everywhere(&env, "expired session", &root.session, |_| {
            Some(UNAUTHENTICATED)
        })
        .await,
    );
    assert_eq!(what_exists(&env, &root.token).await, before);
    assert_none(&failures);
}
on_both_stores!(no_credential_an_expired_session_or_a_revoked_token_is_refused);

async fn a_disabled_account_is_refused(backend: Backend) {
    let (env, root, alice) = world(backend).await;
    let admin = "/v1/admin/users/alice/admin";
    ok(&env.app, &root.token, Method::PUT, admin, Value::Null).await;
    let disable = "/v1/admin/users/alice/disable";
    ok(&env.app, &root.token, Method::POST, disable, json!({})).await;
    let before = what_exists(&env, &root.token).await;
    let mut failures = Vec::new();
    for (who, cred) in [
        ("disabled token", &alice.token),
        ("disabled session", &alice.session),
    ] {
        // Disabling ends web sessions; a token is refused by name, except where only a cookie is read.
        let expected = |r: &Route| {
            Some(match (cred, r.reach) {
                (Cred::Token(_), reach) if reach != Reach::Session => {
                    (StatusCode::FORBIDDEN, "account_disabled")
                }
                _ => UNAUTHENTICATED,
            })
        };
        failures.extend(refused_everywhere(&env, who, cred, expected).await);
    }
    assert_eq!(what_exists(&env, &root.token).await, before);
    assert_none(&failures);
}
on_both_stores!(a_disabled_account_is_refused);

async fn a_cookie_write_with_a_wrong_csrf_token_is_refused(backend: Backend) {
    let (env, root, _) = world(backend).await;
    let Cred::Session { cookie, .. } = &root.session else {
        unreachable!("root has a web session");
    };
    let before = what_exists(&env, &root.token).await;
    let mut failures = Vec::new();
    for (who, cred) in [
        ("wrong CSRF token", Cred::session(cookie, "wrong")),
        ("no CSRF token", Cred::session_read(cookie)),
    ] {
        failures.extend(
            refused_everywhere(&env, who, &cred, |r| {
                (!r.method.is_safe()).then_some((StatusCode::FORBIDDEN, "csrf_failed"))
            })
            .await,
        );
    }
    // The open routes that act on a cookie are sign-out and leaving an access session.
    for path in ["/v1/session", "/v1/session/access"] {
        let cred = Cred::session(cookie, "wrong");
        let r = call(&env.app, &cred, &Method::DELETE, path, None, &[]).await;
        if r.status != StatusCode::FORBIDDEN || r.code() != "csrf_failed" {
            failures.push(format!("DELETE {path}: {}", r.describe()));
        }
    }
    assert_eq!(what_exists(&env, &root.token).await, before);
    assert_none(&failures);
}
on_both_stores!(a_cookie_write_with_a_wrong_csrf_token_is_refused);
