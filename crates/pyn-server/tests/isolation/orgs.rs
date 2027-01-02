//! One organization's people get nothing of another's, and cannot tell it exists beyond its public name.

use super::*;

/// Every private name in the other organization starts with this.
const SECRET: &str = "zz";

struct World {
    env: Env,
    /// Owner and member of organization `xorg`, which has the repository `mine` and the team `ours`.
    outsiders: Vec<(&'static str, Cred)>,
    xena: Cred,
    /// Owner of `yorg`.
    yara: Cred,
    repo_hook: Hook,
    org_hook: Hook,
}

/// The ids of one of `yorg`'s webhooks, its signing secret and one delivery.
struct Hook {
    id: String,
    secret: String,
    delivery: String,
}

/// An id no webhook or secret has.
const NO_ID: &str = "999999";

/// The names a request aims at in `yorg`.
#[derive(Clone, Copy)]
struct Target<'a> {
    repo: &'a str,
    team: &'a str,
    real: bool,
}

const REAL: Target<'static> = Target {
    repo: "zzrepo",
    team: "zzteam",
    real: true,
};

async fn join(env: &Env, owner: &Cred, org: &str, name: &str, who: &Cred) {
    let uri = format!("/v1/orgs/{org}/members");
    ok(&env.app, owner, Method::POST, &uri, json!({"user": name})).await;
    let uri = format!("/v1/me/invitations/{org}/accept");
    ok(&env.app, who, Method::POST, &uri, Value::Null).await;
}

async fn hooked(env: &Env, owner: &Cred, hooks: &str, created: &Value) -> Hook {
    let number = |v: &Value| {
        let id = v.as_u64().unwrap_or_else(|| panic!("no id in {created}"));
        id.to_string()
    };
    let id = number(&created["webhook"]["id"]);
    let uri = format!("{hooks}/{id}/ping");
    let ping = ok(&env.app, owner, Method::POST, &uri, Value::Null).await;
    Hook {
        secret: number(&created["webhook"]["secrets"][0]["id"]),
        delivery: ping["id"].as_str().unwrap().to_string(),
        id,
    }
}

async fn world(backend: Backend) -> World {
    let env = env(backend, false).await;
    let xena = person(&env, "xena").await;
    let xavier = person(&env, "xavier").await;
    let yara = person(&env, "yara").await;
    let zzmember = person(&env, "zzmember").await;
    person(&env, "zzinvited").await;
    let (x, y) = (&xena.token, &yara.token);
    let app = &env.app;
    for (who, org) in [(x, "xorg"), (y, "yorg")] {
        ok(app, who, Method::POST, "/v1/orgs", json!({"name": org})).await;
    }
    join(&env, x, "xorg", "xavier", &xavier.token).await;
    join(&env, y, "yorg", "zzmember", &zzmember.token).await;
    let invited = json!({"user": "zzinvited"});
    ok(app, y, Method::POST, "/v1/orgs/yorg/members", invited).await;
    repo(&env, x, "xorg", "mine").await;
    repo(&env, y, "yorg", "zzrepo").await;
    for (who, org, team) in [(x, "xorg", "ours"), (y, "yorg", "zzteam")] {
        let uri = format!("/v1/orgs/{org}/teams");
        ok(app, who, Method::POST, &uri, json!({"name": team})).await;
    }
    let member = "/v1/orgs/yorg/teams/zzteam/members/zzmember";
    ok(app, y, Method::PUT, member, Value::Null).await;
    let grant = "/v1/repos/yorg/zzrepo/teams/zzteam";
    ok(app, y, Method::PUT, grant, json!({"role": "writer"})).await;
    let hook = json!({"name": "zzhook", "url": "https://example.com/zzhook"});
    let uri = "/v1/repos/yorg/zzrepo/webhooks";
    let repo_hook = ok(app, y, Method::POST, uri, hook.clone()).await;
    let org_hook = ok(app, y, Method::POST, "/v1/orgs/yorg/webhooks", hook).await;
    for branch in ["zzbranch", "zzother"] {
        let uri = "/v1/repos/yorg/zzrepo/objects";
        let put = call(app, y, &Method::PUT, uri, Some(branch.into()), &[]).await;
        let checkin = json!({"path": format!("{branch}.txt"), "content": put.value()["content"], "message": branch});
        ok(
            app,
            y,
            Method::POST,
            "/v1/repos/yorg/zzrepo/checkin",
            checkin,
        )
        .await;
    }
    let uri = "/v1/repos/yorg/zzrepo/branches";
    ok(app, y, Method::POST, uri, json!({"name": "zzbranch"})).await;
    let checkout = json!({"path": "Content/zzlocked.bin"});
    let uri = "/v1/repos/yorg/zzrepo/checkout";
    ok(app, y, Method::POST, uri, checkout).await;

    let repo_hook = hooked(&env, y, "/v1/repos/yorg/zzrepo/webhooks", &repo_hook).await;
    let org_hook = hooked(&env, y, "/v1/orgs/yorg/webhooks", &org_hook).await;
    World {
        outsiders: vec![
            ("xorg owner", xena.token.clone()),
            ("xorg owner session", xena.session.clone()),
            ("xorg member", xavier.token.clone()),
        ],
        xena: xena.token,
        yara: yara.token,
        repo_hook,
        org_hook,
        env,
    }
}

impl World {
    /// The route's path naming `org` and the target's repository, team, user, webhook, secret and delivery.
    fn uri(&self, route: &Route, org: &str, t: Target) -> String {
        let hook = if route.path.starts_with("/v1/repos") {
            &self.repo_hook
        } else {
            &self.org_hook
        };
        let pick = |real: &str, missing: &str| (if t.real { real } else { missing }).to_string();
        let user = if route.path.contains("/invitations/{user}") {
            "zzinvited"
        } else {
            "zzmember"
        };
        let path = route
            .path
            .replace("{owner}", org)
            .replace("{org}", org)
            .replace("{name}", t.repo)
            .replace("{team}", t.team)
            .replace("{id}", &pick(&hook.id, NO_ID))
            .replace("{secret_id}", &pick(&hook.secret, NO_ID))
            .replace("{delivery_id}", &pick(&hook.delivery, "ghost"))
            .replace("{branch}", "zzbranch")
            .replace("{*branch}", "zzbranch")
            .replace("{user}", &pick(user, "ghost"))
            .replace("{subject}", &pick("zzmember", "ghost"));
        // Numbers and status ids parse as integers.
        let path = match path.contains("/boards/") {
            true => path
                .replace("{number}", "1")
                .replace("{status}", "1")
                .replace("{sprint}", "1")
                .replace("{issue}", "1")
                .replace("{repo}", t.repo),
            false => path,
        };
        let mut uri = fill(&path, t.repo);
        if route.path.ends_with("/verify") && route.method == Method::GET {
            uri.push_str("?path=a");
        }
        if route.path.ends_with("/statuses/{status}") && route.method == Method::DELETE {
            uri.push_str("?move_to=none");
        }
        uri
    }

    /// Sends the route's request with a body its handler accepts, so only authorization can refuse it.
    async fn send(&self, route: &Route, cred: &Cred, org: &str, t: Target<'_>) -> Reply {
        let user = if t.real { "zzmember" } else { "ghost" };
        let body = body_for(&route.method, route.path).map(|body| {
            let valid = match (route.method.as_str(), route.path) {
                ("POST", "/v1/orgs/{org}/members") => json!({"user": user}),
                ("PATCH", "/v1/orgs/{org}/members/{user}") => json!({"role": "member"}),
                ("POST", "/v1/orgs/{org}/teams") => json!({"name": "newteam"}),
                ("PUT", "/v1/orgs/{org}/repo-policy") => json!({"member_creation": "both"}),
                ("PUT", p) if p.contains("/repo-policy/rules/") => json!({"scope": "both"}),
                ("PUT", "/v1/orgs/{org}/two-factor") => json!({"required": true}),
                ("POST", p) if p.ends_with("/webhooks") => {
                    json!({"name": "new", "url": "https://example.com/new"})
                }
                ("PUT", "/v1/repos/{owner}/{name}/watch") => json!({"level": "all"}),
                _ => return body,
            };
            valid.to_string()
        });
        let uri = self.uri(route, org, t);
        let headers = headers_for(route.path);
        call(&self.env.app, cred, &route.method, &uri, body, &headers).await
    }

    /// What the owner of `yorg` sees of it.
    async fn yorg(&self) -> Vec<Value> {
        let mut seen = Vec::new();
        for uri in [
            "/v1/orgs/yorg",
            "/v1/orgs/yorg/members",
            "/v1/orgs/yorg/invitations",
            "/v1/orgs/yorg/teams",
            "/v1/orgs/yorg/webhooks",
            "/v1/orgs/yorg/settings",
            "/v1/orgs/yorg/repo-policy",
            "/v1/repos?owner=yorg",
            "/v1/repos/yorg/zzrepo",
            "/v1/repos/yorg/zzrepo/members",
            "/v1/repos/yorg/zzrepo/teams",
            "/v1/repos/yorg/zzrepo/branches",
            "/v1/repos/yorg/zzrepo/commits",
            "/v1/repos/yorg/zzrepo/locks",
            "/v1/repos/yorg/zzrepo/webhooks",
        ] {
            let r = get(&self.env.app, &self.yara, uri).await;
            assert_eq!(r.status, StatusCode::OK, "{uri}: {}", r.describe());
            seen.push(r.value());
        }
        seen
    }
}

/// Routes about an owner that any signed-in user may read: its public profile and its empty-for-strangers listings.
fn public_to_members_of_other_organizations(route: &Route) -> bool {
    route.method.is_safe()
        && matches!(
            route.reach,
            Reach::AnyCredential | Reach::Public | Reach::OptionalSignIn
        )
}

/// How an outsider is refused at this route.
fn refusal(route: &Route) -> (StatusCode, &'static str) {
    // Reading members and teams asks for membership; the storage cap asks for the namespace before the repository.
    let member_read = route.method.is_safe()
        && (route.path.starts_with("/v1/orgs/{org}/teams")
            || route.path == "/v1/orgs/{org}/members");
    let lists_boards = route.path == "/v1/orgs/{org}/boards"
        || (route.path == "/v1/orgs/{org}/board-settings" && route.method.is_safe());
    if lists_boards || route.path.starts_with("/v1/orgs/{org}/directory/") {
        (StatusCode::NOT_FOUND, "org_not_found")
    } else if route.path.starts_with("/v1/orgs/{org}/boards/") {
        (StatusCode::NOT_FOUND, "board_not_found")
    } else if member_read {
        (StatusCode::FORBIDDEN, "not_org_member")
    } else if route.path == "/v1/repos/{owner}/{name}/storage-cap" {
        (StatusCode::FORBIDDEN, "not_namespace_owner")
    } else if route.path.starts_with("/v1/repos/{owner}/{name}") {
        (StatusCode::NOT_FOUND, "repo_not_found")
    } else if route.path.starts_with("/v1/me/invitations/") {
        (StatusCode::NOT_FOUND, "org_invitation_not_found")
    } else if route.path.starts_with("/v1/owners/{owner}/") {
        (StatusCode::FORBIDDEN, "not_namespace_owner")
    } else {
        (StatusCode::FORBIDDEN, "not_org_owner")
    }
}

const OWNER_FORCE_UNLOCK: &str = "/v1/owners/{owner}/force-unlock";

async fn another_organization_gets_nothing_and_learns_nothing(backend: Backend) {
    let w = world(backend).await;
    let before = w.yorg().await;
    let mut failures = Vec::new();
    for r in routes() {
        let repo_route = r.path.contains("{name}") && r.path.contains("{owner}");
        let owner_route = r.path.contains("{org}") || r.path.contains("{owner}");
        if !owner_route || r.reach == Reach::Open || r.path.starts_with("/v1/admin/") {
            continue;
        }
        // Answers 200 to anyone, with what they may release: its own case below.
        if r.path == OWNER_FORCE_UNLOCK {
            continue;
        }
        for (who, cred) in &w.outsiders {
            let real = w.send(&r, cred, "yorg", REAL).await;
            let label = format!("{who}: {}", r.label());
            if public_to_members_of_other_organizations(&r) {
                if real.text().contains(SECRET) && !real.status.is_client_error() {
                    failures.push(format!("{label}: leaks {}", real.describe()));
                }
                continue;
            }
            // HEAD answers have no body, and LFS errors carry a message instead of a code.
            let (status, code) = refusal(&r);
            let coded = r.method != Method::HEAD && !is_lfs(r.path);
            if real.status != status || (coded && real.code() != code) {
                failures.push(format!(
                    "{label}: expected {status} {code}, got {}",
                    real.describe()
                ));
                continue;
            }
            // Organization names are public, so what is compared is what does not exist there.
            let ghost = Target {
                repo: if repo_route { "ghost" } else { "zzrepo" },
                team: "ghost",
                real: false,
            };
            let ghost = w.send(&r, cred, "yorg", ghost).await;
            let normal = |mut t: String| {
                for name in ["zzrepo", "zzteam", "zzmember", "zzinvited"] {
                    t = t.replace(name, "ghost");
                }
                t
            };
            if (real.status, normal(real.text())) != (ghost.status, normal(ghost.text())) {
                failures.push(format!(
                    "{label}: {} for a real name, {} for a missing one",
                    real.describe(),
                    ghost.describe()
                ));
            }
        }
    }
    assert_eq!(w.yorg().await, before);
    assert_none(&failures);
}
on_both_stores!(another_organization_gets_nothing_and_learns_nothing);

/// The owner-wide force-unlock answers an outsider with nothing to release, and every lock stays.
async fn another_organization_cannot_force_unlock(backend: Backend) {
    let w = world(backend).await;
    let before = w.yorg().await;
    let locks = "/v1/repos/yorg/zzrepo/locks";
    let held = get(&w.env.app, &w.yara, locks).await.text();
    assert!(held.contains("Content/zzlocked.bin"), "{held}");
    for (who, cred) in &w.outsiders {
        for (key, value) in [
            ("repo", json!("zzrepo")),
            ("repo", json!("ghost")),
            ("holder", json!("yara")),
            ("older_than_minutes", json!(0)),
        ] {
            let body = json!({"reason": "r", key: value}).to_string();
            let uri = "/v1/owners/yorg/force-unlock";
            let r = call(&w.env.app, cred, &Method::POST, uri, Some(body), &[]).await;
            assert_eq!(
                (r.status, r.value()),
                (StatusCode::OK, json!({"released": [], "refused": []})),
                "{who}: {key}"
            );
        }
    }
    assert_eq!(get(&w.env.app, &w.yara, locks).await.text(), held);
    assert_eq!(w.yorg().await, before);
}
on_both_stores!(another_organization_cannot_force_unlock);

async fn no_listing_shows_another_organizations_private_names(backend: Backend) {
    let w = world(backend).await;
    let mut failures = Vec::new();
    let mut calls = 0;
    for r in routes() {
        let named = r.path.contains('{') || r.reach == Reach::Open;
        if named || r.method != Method::GET || r.path.starts_with("/v1/admin/") {
            continue;
        }
        for (who, cred) in &w.outsiders {
            let reply = r.call(&w.env.app, cred).await;
            calls += 1;
            if reply.status.is_server_error() || reply.text().contains(SECRET) {
                // The people directory names every account, so only the other names count there.
                let listed = reply
                    .text()
                    .replace("zzmember", "")
                    .replace("zzinvited", "");
                if r.path != "/v1/users" || listed.contains(SECRET) {
                    failures.push(format!("{who}: {}: {}", r.label(), reply.describe()));
                }
            }
        }
    }
    for uri in [
        "/v1/repos?owner=yorg",
        "/v1/repos?owner=yorg&include=public",
        "/v1/users/yorg/starred",
    ] {
        for (who, cred) in &w.outsiders {
            let reply = get(&w.env.app, cred, uri).await;
            if reply.text().contains(SECRET) {
                failures.push(format!("{who}: {uri}: {}", reply.describe()));
            }
        }
    }
    assert!(calls >= 40, "only {calls} calls");
    assert_none(&failures);
}
on_both_stores!(no_listing_shows_another_organizations_private_names);

/// Grants, memberships and invitations cannot be used to join the two organizations from one side.
async fn teams_invitations_and_renames_do_not_cross_organizations(backend: Backend) {
    let w = world(backend).await;
    let (app, xena) = (&w.env.app, &w.xena);
    let before = w.yorg().await;
    let grant = |team: &str| format!("/v1/repos/xorg/mine/teams/{team}");
    let body = Some(json!({"role": "writer"}).to_string());
    let real = call(app, xena, &Method::PUT, &grant("zzteam"), body.clone(), &[]).await;
    let ghost = call(app, xena, &Method::PUT, &grant("ghost"), body, &[]).await;
    assert!(real.status.is_client_error(), "{}", real.describe());
    assert_eq!(
        (real.status, real.text().replace("zzteam", "ghost")),
        (ghost.status, ghost.text())
    );
    // Organization names are public; another account's invitation is not there to answer.
    for answer in ["accept", "decline"] {
        let uri = format!("/v1/me/invitations/yorg/{answer}");
        let r = call(app, xena, &Method::POST, &uri, None, &[]).await;
        assert_eq!(
            r.code(),
            "org_invitation_not_found",
            "{uri}: {}",
            r.describe()
        );
        assert!(!r.text().contains(SECRET), "{uri}: {}", r.describe());
    }
    // Removing through one's own organization what belongs to the other changes nothing.
    for uri in [
        format!("/v1/orgs/xorg/webhooks/{}", w.org_hook.id),
        format!("/v1/repos/xorg/mine/webhooks/{}", w.repo_hook.id),
        "/v1/orgs/xorg/invitations/zzinvited".to_string(),
        "/v1/orgs/xorg/teams/zzteam".to_string(),
    ] {
        let r = call(app, xena, &Method::DELETE, &uri, None, &[]).await;
        assert!(r.status.is_client_error(), "{uri}: {}", r.describe());
    }
    assert_eq!(w.yorg().await, before);

    let rename = json!({"name": "zzrenamed"});
    ok(app, &w.yara, Method::PATCH, "/v1/repos/yorg/zzrepo", rename).await;
    let ghost = get(app, xena, "/v1/repos/yorg/ghost").await;
    for name in ["zzrepo", "zzrenamed"] {
        let r = get(app, xena, &format!("/v1/repos/yorg/{name}")).await;
        assert_eq!(
            (r.status, r.text().replace(name, "ghost")),
            (ghost.status, ghost.text()),
            "{name}"
        );
    }
}
on_both_stores!(teams_invitations_and_renames_do_not_cross_organizations);
