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

const B: &str = "Source/b.cpp";

/// A workspace with local commits, cloned when `A` holds "one" and `B` holds "b".
fn local_clone(env: &Env) -> PathBuf {
    env.seed("alice", B, "b", None);
    clone_with(env, &["--local-store"])
}

fn commit(env: &Env, ws: &Path, path: &str, text: &str) {
    std::fs::write(ws.join(path), text).unwrap();
    env.ok(ws, "alice", &["commit", "-a", "-m", text]);
}

fn read(ws: &Path, path: &str) -> String {
    std::fs::read_to_string(ws.join(path)).unwrap()
}

#[test]
fn a_server_revert_is_judged_against_the_local_commits() {
    let env = start_without_shared_numbers();
    let ws = local_clone(&env);
    env.seed("alice", A, "two", Some(1));
    env.ok(&ws, "alice", &["pull"]);
    env.seed("alice", A, "one", Some(2));
    assert_eq!(states(&status_of(&env, &ws, A, &[])), ["behind"]);

    commit(&env, &ws, B, "unpushed");
    assert_eq!(states(&status_of(&env, &ws, A, &[])), ["behind"]);

    commit(&env, &ws, A, "three");
    commit(&env, &ws, A, "two");
    // Put back to what it was, the local commits change nothing and the server's revert is what is missing.
    assert_eq!(states(&status_of(&env, &ws, A, &[])), ["behind"]);

    commit(&env, &ws, A, "three");
    assert!(states(&status_of(&env, &ws, A, &[])).contains(&"behind".to_string()));
    env.ok(&ws, "alice", &["update"]);
    assert_eq!(read(&ws, A), "three");
}

#[test]
fn an_old_version_is_refused_until_the_newer_one_is_brought() {
    let env = start_without_shared_numbers();
    let ws = local_clone(&env);
    let cloned = head_of(&env, &ws);
    env.seed("alice", A, "two", Some(1));
    env.ok(&ws, "alice", &["pull"]);

    env.ok(&ws, "alice", &["update", "--revision", &cloned, A]);
    // Unedited there is nothing to commit.
    env.fails(&ws, "alice", &["commit", "-a", "-m", "nothing"]);
    std::fs::write(ws.join(A), "one edited").unwrap();
    env.fails(&ws, "alice", &["commit", "-a", "-m", "over two"]);
    // Bringing another path leaves what `A` is based on alone.
    env.ok(&ws, "alice", &["update", "--revision", &cloned, B]);
    env.fails(&ws, "alice", &["commit", "-a", "-m", "still over two"]);

    env.ok(&ws, "alice", &["checkout", "--yes", "HEAD", "--", A]);
    commit(&env, &ws, A, "on two");
}

#[test]
fn update_names_the_newer_commit_that_has_the_same_content() {
    let env = start_without_shared_numbers();
    let ws = local_clone(&env);
    let cloned = head_of(&env, &ws);
    env.seed("alice", A, "two", Some(1));
    env.ok(&ws, "alice", &["pull"]);
    env.ok(&ws, "alice", &["update", "--revision", &cloned, A]);
    env.seed("alice", A, "one", Some(2));
    env.ok(&ws, "alice", &["update", A]);
    commit(&env, &ws, A, "on the revert");
}

#[test]
fn a_copy_from_another_branch_of_a_path_head_changed_too_is_put_back_and_redone() {
    let env = start_without_shared_numbers();
    let ws = local_clone(&env);
    env.ok(&ws, "alice", &["switch", "-c", "f"]);
    commit(&env, &ws, A, "theirs");
    let theirs = head_of(&env, &ws);
    env.ok(&ws, "alice", &["push", "-u", "origin", "f"]);
    env.ok(&ws, "alice", &["switch", "main"]);
    commit(&env, &ws, A, "mine");
    env.ok(&ws, "alice", &["push"]);
    env.ok(&ws, "alice", &["update", "--revision", &theirs, A]);
    assert_eq!(states(&status_of(&env, &ws, A, &[])), ["behind"]);

    std::fs::write(ws.join(A), "edit of theirs").unwrap();
    env.fails(&ws, "alice", &["commit", "-a", "-m", "over mine"]);
    env.ok(&ws, "alice", &["stash"]);
    env.ok(&ws, "alice", &["stash", "drop"]);
    env.ok(&ws, "alice", &["checkout", "--yes", "HEAD", "--", A]);
    assert_eq!(read(&ws, A), "mine");
    commit(&env, &ws, A, "redone on mine");
}

#[test]
fn a_stash_keeps_a_version_the_local_commits_do_not_build_on() {
    let env = start_without_shared_numbers();
    let ws = local_clone(&env);
    env.seed("alice", A, "two", Some(1));
    env.ok(&ws, "alice", &["pull"]);
    commit(&env, &ws, B, "unpushed");
    env.seed("alice", A, "one", Some(2));
    env.ok(&ws, "alice", &["update", A]);
    assert_eq!(read(&ws, A), "one");

    std::fs::write(ws.join(B), "work").unwrap();
    env.ok(&ws, "alice", &["stash"]);
    assert_eq!(read(&ws, A), "one");
    env.ok(&ws, "alice", &["stash", "pop"]);
    commit(&env, &ws, A, "on the revert");
}

#[test]
fn staged_and_reset_edits_are_committed_as_in_git() {
    let env = start_without_shared_numbers();
    let ws = local_clone(&env);
    std::fs::write(ws.join(A), "staged").unwrap();
    env.ok(&ws, "alice", &["add", A]);
    std::fs::write(ws.join(A), "later").unwrap();
    env.ok(&ws, "alice", &["checkout", "--yes", "--", A]);
    assert_eq!(read(&ws, A), "staged");
    env.ok(&ws, "alice", &["commit", "-m", "staged"]);

    env.ok(&ws, "alice", &["reset", "--soft", "HEAD~1"]);
    env.ok(&ws, "alice", &["commit", "-m", "again"]);
    env.ok(&ws, "alice", &["reset", "HEAD~1"]);
    env.ok(&ws, "alice", &["commit", "-a", "-m", "and again"]);
    env.ok(&ws, "alice", &["reset", "--hard", "--yes", "HEAD~1"]);
    env.ok(&ws, "alice", &["checkout", "--yes", "HEAD~1", "--", A]);
    commit(&env, &ws, A, "restored");
}

#[test]
fn a_refused_commit_names_what_it_would_undo_and_its_hints_work() {
    let env = start_without_shared_numbers();
    let ws = local_clone(&env);
    let cloned = head_of(&env, &ws);
    for n in 1..=7 {
        env.seed("alice", A, &format!("v{n}"), Some(n));
    }
    env.ok(&ws, "alice", &["pull"]);
    let newest = head_of(&env, &ws);
    env.ok(&ws, "alice", &["update", "--revision", &cloned, A]);
    std::fs::write(ws.join(A), "old edit").unwrap();
    env.ok(&ws, "alice", &["add", A]);

    let refused = env.fails(&ws, "alice", &["commit", "-m", "over"]);
    assert!(refused.contains(&newest[..10]), "{refused}");
    assert!(refused.contains("and 2 more"), "{refused}");

    env.ok(&ws, "alice", &["restore", "--staged", A]);
    env.ok(&ws, "alice", &["checkout", "--yes", "HEAD", "--", A]);
    assert_eq!(read(&ws, A), "v7");
    commit(&env, &ws, A, "on the newest");

    env.ok(&ws, "alice", &["checkout", "--yes", &cloned, "--", A]);
    env.ok(&ws, "alice", &["commit", "-a", "-m", "back on purpose"]);
    assert_eq!(read(&ws, A), "one");
}
