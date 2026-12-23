//! A server that gives shared versions no revision number (decision #2646): files are compared by content and commit.

use crate::common;

use std::path::{Path, PathBuf};

use common::{Env, REPO, start_without_shared_numbers};
use serde_json::Value;

const A: &str = "Source/a.cpp";

fn clone_with(env: &Env, extra: &[&str]) -> PathBuf {
    env.seed("alice", A, "one", None);
    env.seed("alice", "Content/m.umap", "map", None);
    let ws = env.dir("ws");
    let source = env.source(REPO);
    let mut args = vec!["clone"];
    args.extend(extra);
    args.extend([source.as_str(), ws.to_str().unwrap()]);
    env.ok(&env.dir("home"), "alice", &args);
    pyn_git::canonicalize(&ws).unwrap()
}

fn json(env: &Env, ws: &Path, args: &[&str]) -> Value {
    serde_json::from_str(&env.ok(ws, "alice", args)).unwrap()
}

/// The `status --json` entry of `path`; null when it is clean and unlisted.
fn status_of(env: &Env, ws: &Path, path: &str, extra: &[&str]) -> Value {
    let mut args = vec!["status", "--json"];
    args.extend(extra);
    let all = json(env, ws, &args);
    let files = all["files"].as_array().unwrap();
    files
        .iter()
        .find(|f| f["path"] == path)
        .cloned()
        .unwrap_or_default()
}

fn states(entry: &Value) -> Vec<String> {
    let all = entry["states"].as_array().into_iter().flatten();
    all.map(|s| s.as_str().unwrap().to_string()).collect()
}

fn head_of(env: &Env, ws: &Path) -> String {
    let log = json(env, ws, &["log", "--json"]);
    log["entries"][0]["commit"].as_str().unwrap().to_string()
}

#[test]
fn a_workspace_without_local_commits_follows_shared_files_by_content() {
    let env = start_without_shared_numbers();
    let ws = clone_with(&env, &["--no-local-store"]);
    let cloned = head_of(&env, &ws);

    env.seed("alice", A, "two", Some(1));
    env.seed("alice", "Source/new.cpp", "new", None);
    let behind = status_of(&env, &ws, A, &[]);
    assert_eq!(states(&behind), ["behind"], "{behind}");
    assert_eq!(behind["revision"], Value::Null);
    assert_eq!(behind["base_commit"], cloned.as_str());
    let new = status_of(&env, &ws, "Source/new.cpp", &[]);
    assert_eq!(states(&new), ["new"], "{new}");

    env.ok(&ws, "alice", &["update"]);
    assert_eq!(std::fs::read_to_string(ws.join(A)).unwrap(), "two");
    assert_eq!(status_of(&env, &ws, A, &[]), Value::Null);
    assert_eq!(status_of(&env, &ws, "Source/new.cpp", &[]), Value::Null);
    // With no numbers the order is unknown: other content is listed as behind.
    let older = status_of(&env, &ws, A, &["--revision", &cloned]);
    assert_eq!(states(&older), ["behind"], "{older}");

    std::fs::write(ws.join(A), "three").unwrap();
    env.ok(&ws, "alice", &["commit", A, "-m", "edit"]);
    assert_eq!(status_of(&env, &ws, A, &[]), Value::Null);

    env.ok(&ws, "alice", &["update", "--revision", &cloned]);
    assert_eq!(std::fs::read_to_string(ws.join(A)).unwrap(), "one");
    assert_eq!(states(&status_of(&env, &ws, A, &[])), ["behind"]);
    env.ok(&ws, "alice", &["verify"]);
}

#[test]
fn local_commits_of_shared_files_are_not_behind_and_log_marks_what_head_lacks() {
    let env = start_without_shared_numbers();
    let ws = clone_with(&env, &["--local-store"]);

    std::fs::write(ws.join(A), "mine").unwrap();
    env.ok(&ws, "alice", &["commit", "-a", "-m", "mine"]);
    let entry = status_of(&env, &ws, A, &[]);
    assert_eq!(states(&entry), ["local_commit"], "{entry}");
    env.ok(&ws, "alice", &["push"]);
    assert_eq!(status_of(&env, &ws, A, &[]), Value::Null);

    env.seed("alice", A, "theirs", Some(2));
    env.ok(&ws, "alice", &["fetch"]);
    let entry = status_of(&env, &ws, A, &[]);
    assert_eq!(states(&entry), ["behind"], "{entry}");
    let log = json(&env, &ws, &["log", "--json"]);
    let in_head: Vec<_> = log["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["in_head"].as_bool().unwrap())
        .collect();
    assert_eq!(in_head[..2], [false, true], "{log}");

    env.ok(&ws, "alice", &["update"]);
    assert_eq!(std::fs::read_to_string(ws.join(A)).unwrap(), "theirs");
    assert_eq!(status_of(&env, &ws, A, &[]), Value::Null);
    env.ok(&ws, "alice", &["pull"]);
    assert_eq!(status_of(&env, &ws, A, &[]), Value::Null);
    env.ok(&ws, "alice", &["verify"]);
}
