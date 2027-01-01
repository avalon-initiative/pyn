//! Teams as issue assignees over HTTP: candidates, who reads them, and a member's team list.

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::org_milestones::{World, world};

const GAME: &str = "/v1/repos/acme/game";
const TEAM_LIST: &str = "/v1/me/issues?relation=team_assigned";

/// `art` holds writer on the public `game` with bob in it; `ops` holds nothing.
async fn with_teams() -> World {
    let w = world().await;
    for name in ["art", "ops"] {
        let team = Some(json!({"name": name}));
        w.ok(&w.alice, Method::POST, "/v1/orgs/acme/teams", team)
            .await;
    }
    let member = "/v1/orgs/acme/teams/art/members/bob";
    w.ok(&w.alice, Method::PUT, member, None).await;
    let role = Some(json!({"role": "writer"}));
    w.ok(&w.alice, Method::PUT, &format!("{GAME}/teams/art"), role)
        .await;
    w
}

fn slugs(v: &Value) -> Vec<&str> {
    v.as_array()
        .map(|teams| teams.iter().filter_map(|t| t["slug"].as_str()).collect())
        .unwrap_or_default()
}

#[tokio::test]
async fn a_team_with_access_is_offered_assigned_and_hidden_from_outsiders() {
    let w = with_teams().await;
    let found = w.get(&w.walt, &format!("{GAME}/assignees")).await;
    assert_eq!(slugs(&found["teams"]), ["art"]);
    let found = w.get(&w.walt, &format!("{GAME}/assignees?q=zz")).await;
    assert!(found.get("teams").is_none());
    let (status, _) = w
        .send(&w.olive, Method::GET, &format!("{GAME}/assignees"), None)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let art = format!("{GAME}/issues/1/team-assignees/art");
    w.refused(&w.olive, Method::PUT, &art, None, "forbidden")
        .await;
    let ops = format!("{GAME}/issues/1/team-assignees/ops");
    w.refused(&w.walt, Method::PUT, &ops, None, "invalid_request")
        .await;
    let issue = w.ok(&w.walt, Method::PUT, &art, None).await;
    assert_eq!(slugs(&issue["team_assignees"]), ["art"]);
    assert_eq!(issue["assignees"], json!([]));

    for outsider in [&w.olive, &crate::cred::Cred::SignedOut] {
        for tail in ["issues/1", "issues", "issues/1/events"] {
            let seen = w.get(outsider, &format!("{GAME}/{tail}")).await;
            let seen = seen.to_string();
            assert!(
                !seen.contains("\"art\"") && !seen.contains("team_"),
                "{seen}"
            );
        }
    }

    // A credential without org_teams read learns nothing of teams.
    let token = w.token("acme", json!({"mode": "all"})).await;
    let found = w.get(&token, &format!("{GAME}/assignees")).await;
    assert!(found.get("teams").is_none(), "{found}");
    for slug in ["art", "ops", "nobody"] {
        let uri = format!("{GAME}/issues/1/team-assignees/{slug}");
        for method in [Method::PUT, Method::DELETE] {
            w.refused(&token, method, &uri, None, "invalid_request")
                .await;
        }
    }
    for tail in ["issues/1", "issues", "issues/1/events?limit=1"] {
        let seen = w.get(&token, &format!("{GAME}/{tail}")).await.to_string();
        assert!(
            !seen.contains("\"art\"") && !seen.contains("team_assigned"),
            "{seen}"
        );
    }
    // A team member's token is held to the same.
    let member = "/v1/orgs/acme/teams/art/members/alice";
    w.ok(&w.alice, Method::PUT, member, None).await;
    assert_eq!(w.get(&w.alice, TEAM_LIST).await["total"], 1);
    assert_eq!(w.get(&token, TEAM_LIST).await["total"], 0);

    let mine = w.get(&w.bob, TEAM_LIST).await;
    assert_eq!(mine["total"], 1);
    assert_eq!(
        slugs(&mine["issues"][0]["issue"]["team_assignees"]),
        ["art"]
    );
    assert_eq!(w.get(&w.bob, "/v1/me/issues").await["total"], 0);
    assert_eq!(w.get(&w.walt, TEAM_LIST).await["total"], 0);
    let wrong = "/v1/me/issues?relation=teams";
    w.refused(&w.bob, Method::GET, wrong, None, "invalid_request")
        .await;

    w.ok(&w.alice, Method::DELETE, &format!("{GAME}/teams/art"), None)
        .await;
    assert_eq!(w.get(&w.bob, TEAM_LIST).await["total"], 0);
    let events = w.get(&w.walt, &format!("{GAME}/issues/1/events")).await;
    let last = events["events"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(
        (&last["kind"], &last["from"]),
        (&json!("team_unassigned"), &json!("art"))
    );
}
