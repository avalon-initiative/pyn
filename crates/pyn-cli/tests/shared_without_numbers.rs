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
    // An older commit is behind the workspace, not ahead of it.
    let older = status_of(&env, &ws, A, &["--revision", &cloned]);
    assert_eq!(states(&older), ["ahead"], "{older}");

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

#[test]
fn a_copy_from_a_merged_line_is_older_than_the_merge() {
    let env = start_without_shared_numbers();
    let ws = clone_with(&env, &["--local-store"]);
    let commit = |text: &str| {
        std::fs::write(ws.join(A), text).unwrap();
        env.ok(&ws, "alice", &["commit", "-a", "-m", text]);
    };

    env.ok(&ws, "alice", &["switch", "-c", "f"]);
    commit("f1");
    let first = head_of(&env, &ws);
    commit("f2");
    env.ok(&ws, "alice", &["push", "-u", "origin", "f"]);
    env.ok(&ws, "alice", &["switch", "main"]);
    env.ok(&ws, "alice", &["merge", "--no-ff", "-m", "merge f", "f"]);
    env.ok(&ws, "alice", &["push"]);

    let other = env.dir("other");
    let source = env.source(REPO);
    env.ok(
        &env.dir("home"),
        "alice",
        &["clone", "--local-store", &source, other.to_str().unwrap()],
    );
    let other = pyn_git::canonicalize(&other).unwrap();
    env.ok(&other, "alice", &["update", "--revision", &first, A]);
    assert_eq!(states(&status_of(&env, &other, A, &[])), ["behind"]);

    std::fs::write(other.join(A), "f1 edited").unwrap();
    let refused = env.fails(&other, "alice", &["commit", "-a", "-m", "over f2"]);
    assert!(refused.contains(A), "{refused}");
}

#[test]
fn a_newer_copy_with_content_from_earlier_in_history_can_be_committed() {
    let env = start_without_shared_numbers();
    env.seed("alice", A, "one", None);
    env.seed("alice", A, "two", Some(1));
    let ws = env.dir("ws");
    let source = env.source(REPO);
    env.ok(
        &env.dir("home"),
        "alice",
        &["clone", "--local-store", &source, ws.to_str().unwrap()],
    );
    let ws = pyn_git::canonicalize(&ws).unwrap();

    env.seed("alice", "Source/b.cpp", "b", None);
    env.seed("alice", A, "one", Some(2));
    env.ok(&ws, "alice", &["update", A]);
    assert_eq!(std::fs::read_to_string(ws.join(A)).unwrap(), "one");
    std::fs::write(ws.join(A), "one edited").unwrap();
    env.ok(&ws, "alice", &["commit", "-a", "-m", "on the newer one"]);
}
