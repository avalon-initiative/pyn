//! What a narrow credential gets by calling the API directly.

use super::*;
use pyn_core::ServiceScope;

/// `alice` with private repositories `game` and `side`, and the administrator `root`.
async fn world(backend: Backend) -> (Env, Person, Person) {
    let env = env(backend, false).await;
    let root = root(&env).await;
    let alice = person(&env, "alice").await;
    repo(&env, &alice.token, "alice", "game").await;
    repo(&env, &alice.token, "alice", "side").await;
    (env, root, alice)
}

async fn a_token_for_one_repository_finds_no_other(backend: Backend) {
    let (env, _, alice) = world(backend).await;
    let grants: Vec<_> = pyn_core::TokenResource::ALL
        .into_iter()
        .filter(|r| r.scope() == pyn_core::GrantScope::Repository)
        .map(|r| (r.as_str(), r.max_level().as_str()))
        .collect();
    let body = cred::grants_body("side", "alice", &["side"], &grants);
    let made = ok(&env.app, &alice.token, Method::POST, "/v1/tokens", body).await;
    let token = Cred::token(made["token"].as_str().unwrap());
    assert_eq!(
        get(&env.app, &token, "/v1/repos/alice/side").await.status,
        StatusCode::OK
    );
    let mut failures = Vec::new();
    for r in routes() {
        if r.reach == Reach::Open || !r.path.starts_with("/v1/repos/{owner}/{name}") {
            continue;
        }
        let reply = r.call(&env.app, &token).await;
        // Star and watch need full scope and say so before looking the repository up.
        let (status, code) = match r.reach {
            Reach::FullScope | Reach::FullScopeOrService(_) => (StatusCode::FORBIDDEN, "forbidden"),
            Reach::Namespace => (StatusCode::FORBIDDEN, "forbidden"),
            _ => (StatusCode::NOT_FOUND, "repo_not_found"),
        };
        let coded = r.method != Method::HEAD && !is_lfs(r.path);
        if reply.status != status || (coded && reply.code() != code) {
            failures.push(format!("{}: {}", r.label(), reply.describe()));
        }
    }
    assert_none(&failures);
}
on_both_stores!(a_token_for_one_repository_finds_no_other);

async fn a_service_credential_reaches_only_the_service_routes(backend: Backend) {
    let (env, root, _) = world(backend).await;
    let scopes: Vec<_> = ServiceScope::ALL.iter().map(|s| s.as_str()).collect();
    let made = ok(
        &env.app,
        &root.token,
        Method::POST,
        "/v1/admin/service-credentials",
        json!({"name": "svc", "scopes": scopes}),
    )
    .await;
    let service = Cred::service(made["secret"].as_str().unwrap());
    let mut failures = Vec::new();
    for r in routes() {
        if matches!(
            r.reach,
            Reach::Open | Reach::Service(_) | Reach::FullScopeOrService(_)
        ) {
            continue;
        }
        let reply = r.call(&env.app, &service).await;
        // Administrator routes say who may call them; a session route reads the cookie alone.
        let (status, code) = match r.reach {
            Reach::AdminOnly | Reach::AdminSession => {
                (StatusCode::FORBIDDEN, "server_admin_required")
            }
            Reach::Session => (StatusCode::UNAUTHORIZED, "unauthenticated"),
            _ => (StatusCode::FORBIDDEN, "service_credential_not_allowed"),
        };
        let coded = r.method != Method::HEAD && !is_lfs(r.path);
        if reply.status != status || (coded && reply.code() != code) {
            failures.push(format!("{}: {}", r.label(), reply.describe()));
        }
    }
    assert_none(&failures);
}
on_both_stores!(a_service_credential_reaches_only_the_service_routes);

async fn a_sign_in_token_reaches_no_service_or_administrator_route(backend: Backend) {
    let (env, root, alice) = world(backend).await;
    let before = ok(
        &env.app,
        &root.token,
        Method::GET,
        "/v1/admin/repositories",
        Value::Null,
    )
    .await;
    let mut failures = Vec::new();
    for r in routes() {
        if !matches!(
            r.reach,
            Reach::AdminOnly | Reach::AdminSession | Reach::Service(_)
        ) {
            continue;
        }
        for (who, cred) in [("token", &alice.token), ("session", &alice.session)] {
            let reply = r.call(&env.app, cred).await;
            if reply.status != StatusCode::FORBIDDEN || reply.code() != "server_admin_required" {
                failures.push(format!("{who}: {}: {}", r.label(), reply.describe()));
            }
        }
    }
    let after = ok(
        &env.app,
        &root.token,
        Method::GET,
        "/v1/admin/repositories",
        Value::Null,
    )
    .await;
    assert_eq!(after, before);
    assert_none(&failures);
}
on_both_stores!(a_sign_in_token_reaches_no_service_or_administrator_route);
