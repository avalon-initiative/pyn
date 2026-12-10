//! `pyn merge` and `pyn restore` in a workspace with local commits publish nothing until `pyn push` (decision #2213).

use crate::common;

use std::path::{Path, PathBuf};

use common::{Env, REPO, make_writable, start};

fn clone_with(env: &Env, name: &str, extra: &[&str]) -> PathBuf {
    let ws = env.dir(name);
    let source = env.source(REPO);
    let mut args = vec!["clone"];
    args.extend(extra);
    args.extend([source.as_str(), ws.to_str().unwrap()]);
    env.ok(&env.dir("home"), "alice", &args);
    pyn_git::canonicalize(&ws).unwrap()
}

fn seeded() -> (Env, PathBuf, PathBuf) {
    let env = start();
    env.seed("alice", "Source/a.cpp", "one\ntwo\nthree\n", None);
    env.seed("alice", "Source/b.cpp", "bee\n", None);
    env.seed("alice", "Content/m.umap", "map one", None);
    let ws = clone_with(&env, "ws", &[]);
    // Publishes at once, to make server branches and look at what the server holds.
    let direct = clone_with(&env, "direct", &["--no-local-store"]);
    (env, ws, direct)
}

fn write(ws: &Path, path: &str, text: &str) {
    let target = ws.join(path);
    if target.exists() {
        make_writable(&target);
    }
    std::fs::write(target, text).unwrap();
}

fn read(ws: &Path, path: &str) -> String {
    std::fs::read_to_string(ws.join(path)).unwrap()
}

fn commit(env: &Env, ws: &Path, path: &str, text: &str) {
    write(ws, path, text);
    env.ok(ws, "alice", &["add", path]);
    env.ok(
        ws,
        "alice",
        &["commit", "-m", &format!("edit {path}: {text}")],
    );
}

/// A branch made on the server with one commit per file.
fn server_branch(env: &Env, direct: &Path, name: &str, files: &[(&str, &str)]) {
    env.ok(direct, "alice", &["switch", "-c", name]);
    for (path, text) in files {
        if path.starts_with("Content/") {
            env.ok(direct, "alice", &["lock", path]);
        }
        write(direct, path, text);
        env.ok(
            direct,
            "alice",
            &["commit", path, "-m", &format!("{name}: {path}")],
        );
    }
    env.ok(direct, "alice", &["switch", "main"]);
}

/// The newest commit of the server's default branch.
fn head(env: &Env, direct: &Path) -> String {
    let log = env.ok(direct, "alice", &["log", "--commits", "--limit", "1"]);
    log.lines()
        .nth(1)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .to_string()
}

fn published(env: &Env, direct: &Path, path: &str) -> String {
    env.ok(direct, "alice", &["get", path])
}

fn status(env: &Env, ws: &Path) -> String {
    env.ok(ws, "alice", &["status", "--porcelain"])
}

fn parents(env: &Env, ws: &Path, rev: &str) -> bool {
    env.run(ws, "alice", &["show", &format!("{rev}^2"), "--stat"])
        .status
        .success()
}

#[test]
fn a_fast_forward_of_a_server_branch_is_published_by_push_without_new_locks() {
    let (env, ws, direct) = seeded();
    server_branch(
        &env,
        &direct,
        "feature",
        &[
            ("Source/b.cpp", "from feature\n"),
            ("Content/m.umap", "map two"),
        ],
    );
    let before = head(&env, &direct);

    let out = env.ok(&ws, "alice", &["merge", "feature"]);
    assert!(out.contains("Fast-forward"), "{out}");
    assert_eq!(read(&ws, "Source/b.cpp"), "from feature\n");
    assert_eq!(read(&ws, "Content/m.umap"), "map two");
    assert_eq!(head(&env, &direct), before, "merge publishes nothing");
    assert_eq!(status(&env, &ws), "");

    env.ok(&ws, "alice", &["push"]);
    assert_ne!(head(&env, &direct), before);
    assert_eq!(published(&env, &direct, "Content/m.umap"), "map two");
    assert!(!parents(&env, &ws, "HEAD"), "no merge commit");
    assert_eq!(env.ok(&ws, "alice", &["push"]), "Everything up-to-date\n");
}

#[test]
fn a_push_that_no_merge_made_still_needs_the_lock() {
    let (env, ws, direct) = seeded();
    server_branch(&env, &direct, "feature", &[("Content/m.umap", "map two")]);
    env.ok(&ws, "alice", &["fetch"]);
    env.ok(&ws, "alice", &["switch", "feature"]);
    let before = head(&env, &direct);

    let refused = env.fails(&ws, "alice", &["push", "origin", "feature:main"]);
    assert!(refused.contains("lock required"), "{refused}");
    assert_eq!(head(&env, &direct), before);
}

#[test]
fn a_commit_on_a_fast_forward_is_pushed_with_it() {
    let (env, ws, direct) = seeded();
    server_branch(&env, &direct, "feature", &[("Content/m.umap", "map two")]);
    env.ok(&ws, "alice", &["merge", "feature"]);
    commit(&env, &ws, "Source/a.cpp", "mine\n");
    let before = head(&env, &direct);

    env.ok(&ws, "alice", &["push"]);
    assert_ne!(head(&env, &direct), before);
    assert_eq!(published(&env, &direct, "Content/m.umap"), "map two");
    assert_eq!(published(&env, &direct, "Source/a.cpp"), "mine\n");
    assert_eq!(status(&env, &ws), "");
}

#[test]
fn a_merge_commit_of_a_server_branch_stays_local_until_push() {
    let (env, ws, direct) = seeded();
    server_branch(
        &env,
        &direct,
        "feature",
        &[
            ("Source/b.cpp", "from feature\n"),
            ("Content/m.umap", "map two"),
        ],
    );
    commit(&env, &ws, "Source/a.cpp", "ONE\ntwo\nthree\n");
    let before = head(&env, &direct);

    let preview = env.ok(&ws, "alice", &["merge", "--preview", "feature"]);
    assert!(preview.contains("Merge commit"), "{preview}");
    assert_eq!(read(&ws, "Source/b.cpp"), "bee\n");

    let out = env.ok(&ws, "alice", &["merge", "feature"]);
    assert!(out.contains("Merge made"), "{out}");
    assert_eq!(read(&ws, "Source/a.cpp"), "ONE\ntwo\nthree\n");
    assert_eq!(read(&ws, "Source/b.cpp"), "from feature\n");
    assert_eq!(read(&ws, "Content/m.umap"), "map two");
    assert_eq!(head(&env, &direct), before);
    assert_eq!(status(&env, &ws), "");
    assert!(parents(&env, &ws, "HEAD"));

    env.ok(&ws, "alice", &["push"]);
    assert_eq!(
        published(&env, &direct, "Source/a.cpp"),
        "ONE\ntwo\nthree\n"
    );
    assert_eq!(published(&env, &direct, "Source/b.cpp"), "from feature\n");
    assert_eq!(published(&env, &direct, "Content/m.umap"), "map two");
}

#[test]
fn a_local_branch_fast_forward_is_pushed_in_one_step_under_the_lock() {
    let (env, ws, direct) = seeded();
    env.ok(&ws, "alice", &["switch", "-c", "topic"]);
    env.ok(&ws, "alice", &["lock", "Content/m.umap"]);
    commit(&env, &ws, "Content/m.umap", "map two");
    env.ok(&ws, "alice", &["switch", "main"]);
    assert_eq!(read(&ws, "Content/m.umap"), "map one");
    let before = head(&env, &direct);

    let out = env.ok(&ws, "alice", &["merge", "topic"]);
    assert!(out.contains("Fast-forward"), "{out}");
    assert_eq!(read(&ws, "Content/m.umap"), "map two");
    assert_eq!(head(&env, &direct), before);

    env.ok(&ws, "alice", &["push"]);
    assert_eq!(published(&env, &direct, "Content/m.umap"), "map two");
}

#[test]
fn a_merge_of_an_unpushed_local_branch_asks_for_that_branch_to_be_pushed_first() {
    let (env, ws, direct) = seeded();
    env.ok(&ws, "alice", &["switch", "-c", "topic"]);
    commit(&env, &ws, "Source/b.cpp", "topic\n");
    env.ok(&ws, "alice", &["switch", "main"]);
    let before = head(&env, &direct);

    let out = env.run(&ws, "alice", &["merge", "--no-ff", "topic"]);
    assert!(out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("pyn push origin topic"),
        "{out:?}"
    );
    assert!(parents(&env, &ws, "HEAD"));
    assert_eq!(head(&env, &direct), before);

    let refused = env.fails(&ws, "alice", &["push"]);
    assert!(refused.contains("pyn push origin topic"), "{refused}");
    assert_eq!(head(&env, &direct), before);
    env.ok(&ws, "alice", &["push", "origin", "topic"]);
    env.ok(&ws, "alice", &["push"]);
    assert_eq!(published(&env, &direct, "Source/b.cpp"), "topic\n");
}

#[test]
fn a_conflict_is_resolved_and_concluded_locally() {
    let (env, ws, direct) = seeded();
    server_branch(&env, &direct, "feature", &[("Source/b.cpp", "theirs\n")]);
    commit(&env, &ws, "Source/b.cpp", "ours\n");
    let before = head(&env, &direct);

    let out = env.run(&ws, "alice", &["merge", "feature"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("Source/b.cpp"),
        "{out:?}"
    );
    assert!(read(&ws, "Source/b.cpp").contains("<<<<<<< HEAD"));
    assert!(status(&env, &ws).contains("UU Source/b.cpp"));
    env.fails(&ws, "alice", &["commit", "-m", "too soon"]);

    env.ok(&ws, "alice", &["merge", "--abort"]);
    assert_eq!(read(&ws, "Source/b.cpp"), "ours\n");
    assert_eq!(status(&env, &ws), "");

    env.run(&ws, "alice", &["merge", "feature"]);
    write(&ws, "Source/b.cpp", "both\n");
    env.ok(&ws, "alice", &["add", "Source/b.cpp"]);
    env.ok(&ws, "alice", &["merge", "--continue"]);
    assert!(parents(&env, &ws, "HEAD"));
    assert_eq!(head(&env, &direct), before, "concluding publishes nothing");
    assert_eq!(status(&env, &ws), "");

    env.ok(&ws, "alice", &["push"]);
    assert_eq!(published(&env, &direct, "Source/b.cpp"), "both\n");
}

#[test]
fn an_exclusive_file_both_changed_needs_the_lock_even_when_held_before() {
    let (env, ws, direct) = seeded();
    server_branch(&env, &direct, "feature", &[("Content/m.umap", "theirs")]);
    env.ok(&ws, "alice", &["lock", "Content/m.umap"]);
    commit(&env, &ws, "Content/m.umap", "ours");
    let before = head(&env, &direct);

    let out = env.run(&ws, "alice", &["merge", "feature"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(read(&ws, "Content/m.umap"), "ours");
    env.ok(
        &ws,
        "alice",
        &["checkout", "--theirs", "--", "Content/m.umap"],
    );
    env.ok(&ws, "alice", &["add", "Content/m.umap"]);
    env.ok(&ws, "alice", &["unlock", "Content/m.umap"]);
    let refused = env.fails(&ws, "alice", &["commit", "-m", "merged"]);
    assert!(refused.contains("pyn lock Content/m.umap"), "{refused}");
    env.ok(&ws, "alice", &["lock", "Content/m.umap"]);
    env.ok(&ws, "alice", &["commit", "-m", "merged"]);
    assert_eq!(head(&env, &direct), before);
}

#[test]
fn no_commit_stops_before_the_merge_commit() {
    let (env, ws, direct) = seeded();
    server_branch(&env, &direct, "feature", &[("Source/b.cpp", "theirs\n")]);
    commit(&env, &ws, "Source/a.cpp", "mine\n");
    let before = head(&env, &direct);

    env.ok(&ws, "alice", &["merge", "--no-commit", "feature"]);
    assert_eq!(read(&ws, "Source/b.cpp"), "theirs\n");
    assert!(!parents(&env, &ws, "HEAD"));
    env.ok(&ws, "alice", &["commit", "-m", "joined"]);
    assert!(parents(&env, &ws, "HEAD"));
    assert_eq!(head(&env, &direct), before);
    env.ok(&ws, "alice", &["push"]);
    assert_eq!(published(&env, &direct, "Source/b.cpp"), "theirs\n");
}

#[test]
fn a_merge_keeps_unrelated_edits_and_refuses_to_overwrite_the_others() {
    let (env, ws, direct) = seeded();
    server_branch(&env, &direct, "feature", &[("Source/b.cpp", "theirs\n")]);
    write(&ws, "Source/b.cpp", "edited");
    let refused = env.fails(&ws, "alice", &["merge", "feature"]);
    assert!(refused.contains("Source/b.cpp"), "{refused}");
    assert_eq!(read(&ws, "Source/b.cpp"), "edited");

    env.ok(&ws, "alice", &["checkout", "--", "Source/b.cpp"]);
    write(&ws, "Source/a.cpp", "work in progress");
    env.ok(&ws, "alice", &["merge", "feature"]);
    assert_eq!(read(&ws, "Source/a.cpp"), "work in progress");
    assert_eq!(status(&env, &ws), " M Source/a.cpp\n");
}

#[test]
fn a_criss_cross_merges_over_a_virtual_base() {
    let (env, ws, direct) = seeded();
    env.ok(&ws, "alice", &["switch", "-c", "topic"]);
    commit(&env, &ws, "Source/a.cpp", "one\ntwo\nTHREE\n");
    env.ok(&ws, "alice", &["switch", "main"]);
    commit(&env, &ws, "Source/a.cpp", "ONE\ntwo\nthree\n");
    env.ok(&ws, "alice", &["branch", "old-main"]);
    env.ok(&ws, "alice", &["merge", "topic"]);
    env.ok(&ws, "alice", &["switch", "topic"]);
    env.ok(&ws, "alice", &["merge", "old-main"]);
    commit(&env, &ws, "Source/b.cpp", "topic\n");
    env.ok(&ws, "alice", &["switch", "main"]);
    commit(&env, &ws, "Source/a.cpp", "ONE\nTWO\nTHREE\n");
    let before = head(&env, &direct);

    env.ok(&ws, "alice", &["merge", "topic"]);
    assert_eq!(read(&ws, "Source/a.cpp"), "ONE\nTWO\nTHREE\n");
    assert_eq!(read(&ws, "Source/b.cpp"), "topic\n");
    assert_eq!(head(&env, &direct), before);
}

#[test]
fn restore_changes_the_working_copy_and_publishes_nothing() {
    let (env, ws, direct) = seeded();
    env.ok(&direct, "alice", &["lock", "Content/m.umap"]);
    write(&direct, "Content/m.umap", "map two");
    env.ok(&direct, "alice", &["commit", "Content/m.umap", "-m", "two"]);
    env.ok(&ws, "alice", &["pull"]);
    let before = head(&env, &direct);

    env.ok(&ws, "alice", &["lock", "Content/m.umap"]);
    env.ok(&ws, "alice", &["restore", "Content/m.umap", "1"]);
    assert_eq!(read(&ws, "Content/m.umap"), "map one");
    assert_eq!(status(&env, &ws), " M Content/m.umap\n");
    assert_eq!(head(&env, &direct), before);

    env.ok(
        &ws,
        "alice",
        &["restore", "--staged", "--source", "1", "Content/m.umap"],
    );
    assert_eq!(status(&env, &ws), "M  Content/m.umap\n");
    env.fails(&ws, "alice", &["restore", "Content/m.umap", "1", "-m", "x"]);

    env.ok(&ws, "alice", &["commit", "-m", "back to the first map"]);
    assert_eq!(head(&env, &direct), before);
    env.ok(&ws, "alice", &["push"]);
    assert_eq!(published(&env, &direct, "Content/m.umap"), "map one");
}

#[test]
fn restore_with_staged_and_source_leaves_the_working_copy() {
    let (env, ws, direct) = seeded();
    env.ok(&direct, "alice", &["lock", "Content/m.umap"]);
    write(&direct, "Content/m.umap", "map two");
    env.ok(&direct, "alice", &["commit", "Content/m.umap", "-m", "two"]);
    env.ok(&ws, "alice", &["pull"]);

    env.ok(
        &ws,
        "alice",
        &["restore", "--staged", "--source", "1", "Content/m.umap"],
    );
    assert_eq!(read(&ws, "Content/m.umap"), "map two");
    assert_eq!(status(&env, &ws), "MM Content/m.umap\n");
    let before = head(&env, &direct);
    env.ok(&ws, "alice", &["commit", "-m", "unlocked"]);
    let refused = env.fails(&ws, "alice", &["push"]);
    assert!(refused.contains("lock required"), "{refused}");
    assert_eq!(head(&env, &direct), before);
}
