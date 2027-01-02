//! `pyn sprint`, `pyn board` and `pyn issue list --sprint` on a pyn server.

use crate::common;

use common::{Env, cell_rows, start_with_accounts};
use serde_json::{Value, json};

fn parsed(out: &str) -> Value {
    serde_json::from_str(out.trim()).unwrap_or_else(|e| panic!("not JSON ({e}): {out}"))
}

/// Boards and statuses have no command.
fn post(env: &Env, path: &str, body: Value) {
    let reply = reqwest::blocking::Client::new()
        .post(format!("{}{path}", env.url))
        .header("x-pyn-user", "alice")
        .json(&body)
        .send()
        .unwrap();
    assert!(reply.status().is_success(), "{path}: {}", reply.status());
}

/// `acme/game` with two issues and the boards `Plan` and `Ship`, each with the status `Doing`.
fn world() -> Env {
    let env = start_with_accounts(&["alice"]);
    let home = env.dir("home");
    env.ok(&home, "alice", &["org", "create", "acme"]);
    env.ok(&home, "alice", &["repo", "create", "acme/game"]);
    for title in ["first", "second"] {
        env.ok(
            &home,
            "alice",
            &["issue", "create", "-t", title, "--repo", "acme/game"],
        );
    }
    for (number, title) in [(1, "Plan"), (2, "Ship")] {
        post(&env, "/v1/orgs/acme/boards", json!({"title": title}));
        let uri = format!("/v1/orgs/acme/boards/{number}/statuses");
        post(&env, &uri, json!({"name": "Doing"}));
    }
    env
}

#[test]
fn a_sprint_is_planned_filled_run_and_completed() {
    let env = world();
    let home = env.dir("home");
    let ok = |args: &[&str]| env.ok(&home, "alice", args);
    let fails = |args: &[&str]| env.fails(&home, "alice", args);
    let dates = ["--starts", "2027-01-04", "--ends", "2027-01-15"];

    // Two boards could take it: nothing is chosen for the caller.
    let args = [&["sprint", "create", "One", "--org", "acme"], &dates[..]].concat();
    let err = fails(&args);
    assert!(err.contains("Plan") && err.contains("Ship"), "{err}");
    ok(&[&args[..], &["--board", "plan"]].concat());
    let args = [&["sprint", "create", "Other", "--org", "acme"], &dates[..]].concat();
    ok(&[&args[..], &["--board", "2"]].concat());

    let err = fails(&["sprint", "start", "--repo", "acme/game"]);
    assert!(err.contains("more than one"), "{err}");
    ok(&["sprint", "start", "--org", "acme", "--board", "Plan"]);
    ok(&["sprint", "add", "1", "--repo", "acme/game"]);
    ok(&["sprint", "add", "#2", "--repo", "acme/game"]);

    let listed = cell_rows(&ok(&["sprint", "list"]));
    assert_eq!(listed[0][..3], ["OWNER", "BOARD", "SPRINT"]);
    assert_eq!(listed.len(), 3);
    let one = cell_rows(&ok(&["sprint", "list", "--board", "Plan"]));
    assert_eq!(
        one[1],
        ["1", "running", "2027-01-04", "2027-01-15", "2", "0", "One"]
    );

    let shown = ok(&["sprint", "view"]);
    assert!(shown.contains("sprint 1 \"One\", running"), "{shown}");
    let rows = cell_rows(&shown);
    assert_eq!(rows.last().unwrap(), &["#1", "open", "first"]);
    let mine = ok(&["sprint", "view", "--assignee", "@me"]);
    assert!(mine.contains("no issues"), "{mine}");

    ok(&[
        "board",
        "move",
        "2",
        "doing",
        "--board",
        "Plan",
        "--repo",
        "acme/game",
    ]);
    let doc = parsed(&ok(&["sprint", "view", "--sprint", "one", "--json"]));
    assert_eq!(doc["sprints"][0]["sprint"]["number"], 1);
    assert_eq!(doc["items"][0]["status"]["name"], "Doing", "{doc}");
    // The issue is on one board, so a move needs no `--board`.
    ok(&["board", "move", "2", "none", "--repo", "acme/game"]);

    let listed = ok(&[
        "issue",
        "list",
        "--sprint",
        "current",
        "--repo",
        "acme/game",
    ]);
    assert_eq!(cell_rows(&listed).len(), 3, "{listed}");
    let board = cell_rows(&ok(&["board", "view", "--board", "Plan"]));
    assert_eq!(board.len(), 3, "{board:?}");
    let boards = parsed(&ok(&["board", "list", "--json"]));
    assert_eq!(boards["boards"][1]["board"]["title"], "Ship");

    ok(&["sprint", "remove", "1", "--repo", "acme/game"]);
    fails(&["sprint", "remove", "1", "--repo", "acme/game"]);
    let err = fails(&["sprint", "complete", "--org", "acme"]);
    assert!(err.contains("--move-to"), "{err}");
    let complete = ["sprint", "complete", "--org", "acme", "--new-sprint", "Two"];
    fails(&complete);
    let backlog = [
        "sprint",
        "complete",
        "--org",
        "acme",
        "--move-to",
        "backlog",
    ];
    fails(
        &[
            &backlog[..],
            &["--starts", "2027-01-18", "--ends", "2027-01-29"],
        ]
        .concat(),
    );
    let next = ["--starts", "2027-01-18", "--ends", "2027-01-29", "--json"];
    let done = parsed(&ok(&[&complete[..], &next[..]].concat()));
    assert_eq!(done["sprint"]["state"], "completed", "{done}");
    assert_eq!(done["created"]["title"], "Two");
    assert_eq!(done["created"]["issues"]["open"], 1);
    ok(&[
        "sprint",
        "delete",
        "--org",
        "acme",
        "--sprint",
        "Two",
        "--move-to",
        "backlog",
        "--yes",
    ]);
    let err = fails(&[
        "sprint", "delete", "--org", "acme", "--sprint", "Other", "--yes",
    ]);
    assert!(err.contains("--move-to"), "{err}");
    ok(&[
        "sprint",
        "delete",
        "--org",
        "acme",
        "--sprint",
        "Other",
        "--move-to",
        "backlog",
        "--yes",
    ]);
    let left = parsed(&ok(&["sprint", "list", "--json"]));
    assert_eq!(left["sprints"].as_array().unwrap().len(), 1, "{left}");
}

#[test]
fn a_move_stays_on_the_boards_that_hold_the_issue() {
    let env = world();
    let home = env.dir("home");
    post(
        &env,
        "/v1/orgs/acme/boards/2/statuses",
        json!({"name": "Done"}),
    );
    let repo = ["--repo", "acme/game"];
    let args = [
        &["board", "move", "1", "doing", "--board", "Plan"],
        &repo[..],
    ]
    .concat();
    env.ok(&home, "alice", &args);
    let args = [&["board", "move", "1", "Done"], &repo[..]].concat();
    let err = env.fails(&home, "alice", &args);
    assert!(err.contains("holding #1"), "{err}");
    let args = [&["board", "view", "--board", "Ship", "--json"], &repo[..]].concat();
    let ship = parsed(&env.ok(&home, "alice", &args));
    assert_eq!(ship["items"], json!([]));
}

#[test]
fn a_sprint_change_stays_with_the_current_repositorys_owner() {
    let env = world();
    let home = env.dir("home");
    env.ok(&home, "alice", &["org", "create", "other"]);
    env.ok(&home, "alice", &["repo", "create", "other/tool"]);
    post(&env, "/v1/orgs/other/boards", json!({"title": "Far"}));
    let create = |board: &str| {
        let dates = ["--starts", "2027-01-04", "--ends", "2027-01-15"];
        let args = [
            "sprint", "create", "One", "--org", "other", "--board", board,
        ];
        let args = [&args[..], &dates[..]].concat();
        env.ok(&home, "alice", &args);
    };
    create("Far");
    // Typed nowhere, `other`'s only planned sprint would be the match.
    let args = ["sprint", "start", "--repo", "acme/game"];
    let err = env.fails(&home, "alice", &args);
    assert!(err.contains("no planned sprint"), "{err}");
    env.ok(&home, "alice", &["clone", &env.source("acme/game"), "ws"]);
    let dir = home.join("ws");
    let err = env.fails(&dir, "alice", &["sprint", "start"]);
    assert!(err.contains("no planned sprint"), "{err}");
    // `--board` names no owner: board 1 is `acme`'s here, though `other` has one too.
    let err = env.fails(&dir, "alice", &["sprint", "start", "--board", "1"]);
    assert!(err.contains("no planned sprint"), "{err}");
    let err = env.fails(&home, "alice", &["sprint", "start", "--board", "1"]);
    assert!(
        err.contains("--org or --repo") && err.contains("acme") && err.contains("other"),
        "{err}"
    );
    env.ok(&dir, "alice", &["sprint", "start", "--org", "other"]);
}
