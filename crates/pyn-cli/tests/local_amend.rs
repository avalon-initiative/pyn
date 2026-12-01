//! `pyn commit --amend` on a pyn server workspace replaces the tip when it is an unpublished local commit, and is refused
//! when the tip is published, there is no local commit, or a merge is in progress. Real git reads the store as an oracle.

use crate::common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::{Env, REPO, start};

fn clone_with(env: &Env, name: &str, extra: &[&str]) -> PathBuf {
    let ws = env.dir(name);
    let source = env.source(REPO);
    let mut args = vec!["clone"];
    args.extend(extra);
    args.extend([source.as_str(), ws.to_str().unwrap()]);
    env.ok(&env.dir("home"), "alice", &args);
    pyn_git::canonicalize(&ws).unwrap()
}

fn seeded() -> (Env, PathBuf) {
    let env = start();
    env.seed("alice", "Source/a.cpp", "one\ntwo\nthree\n", None);
    env.seed("alice", "Source/b.cpp", "bee", None);
    let ws = clone_with(&env, "ws", &[]);
    (env, ws)
}

fn git(ws: &Path, args: &[&str]) -> String {
    let out = Command::new(crate::gitsrv::program("git"))
        .arg("--git-dir")
        .arg(ws.join(".pyn/local_only/store"))
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn commit(env: &Env, ws: &Path, path: &str, text: &str, message: &str) {
    std::fs::write(ws.join(path), text).unwrap();
    env.ok(ws, "alice", &["add", path]);
    env.ok(ws, "alice", &["commit", "-m", message]);
}

fn code(env: &Env, ws: &Path, args: &[&str]) -> Option<i32> {
    let out = env.run(ws, "alice", args);
    assert!(!out.stderr.is_empty(), "pyn {args:?} explains itself");
    out.status.code()
}

#[test]
fn amend_with_a_message_replaces_the_tip_on_the_same_parent() {
    let (env, ws) = seeded();
    let published = git(&ws, &["rev-parse", "main"]);
    commit(&env, &ws, "Source/a.cpp", "changed\n", "first try");
    let before = git(&ws, &["rev-parse", "main"]);
    let out = env.ok(&ws, "alice", &["commit", "--amend", "-m", "better words"]);
    assert!(
        out.contains("better words") && out.contains("not yet published"),
        "{out}"
    );

    let after = git(&ws, &["rev-parse", "main"]);
    assert_ne!(after, before);
    assert_eq!(git(&ws, &["rev-parse", "main~1"]), published);
    assert_eq!(
        git(&ws, &["log", "-1", "--format=%B", "main"]),
        "better words"
    );
    assert_eq!(git(&ws, &["show", "main:Source/a.cpp"]), "changed");
    assert_eq!(
        git(&ws, &["rev-parse", "refs/remotes/origin/main"]),
        published
    );
    let log = env.ok(&ws, "alice", &["log", "--commits"]);
    assert_eq!(log.matches("(local)").count(), 1, "{log}");
    git(&ws, &["fsck", "--strict"]);
}

#[test]
fn amend_no_edit_takes_in_the_staged_changes_and_keeps_message_and_author() {
    let (env, ws) = seeded();
    commit(&env, &ws, "Source/a.cpp", "changed\n", "the change");
    let author = git(&ws, &["log", "-1", "--format=%an <%ae> %at", "main"]);
    std::fs::write(ws.join("Source/b.cpp"), "bee2").unwrap();
    std::fs::write(ws.join("Source/c.cpp"), "sea").unwrap();
    env.ok(&ws, "alice", &["add", "Source/b.cpp", "Source/c.cpp"]);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    env.ok(&ws, "alice", &["commit", "--amend", "--no-edit"]);

    assert_eq!(
        git(&ws, &["log", "-1", "--format=%B", "main"]),
        "the change"
    );
    assert_eq!(
        git(&ws, &["log", "-1", "--format=%an <%ae> %at", "main"]),
        author,
        "the author and the author date are the amended commit's"
    );
    assert_eq!(
        git(&ws, &["diff-tree", "-r", "--name-status", "main~1", "main"]),
        "M\tSource/a.cpp\nM\tSource/b.cpp\nA\tSource/c.cpp"
    );
    let status = env.ok(&ws, "alice", &["status"]);
    assert!(
        status.contains("1 local commit(s) not yet published") && status.contains("0 staged"),
        "{status}"
    );

    env.ok(&ws, "alice", &["push"]);
    let log = env.ok(&ws, "alice", &["log", "--commits"]);
    assert!(
        log.contains("the change") && !log.contains("(local)"),
        "{log}"
    );
}

#[test]
fn amend_takes_f_author_and_the_editor() {
    let (env, ws) = seeded();
    commit(&env, &ws, "Source/a.cpp", "changed\n", "subject");
    let file = env.dir("msg").join("message.txt");
    std::fs::write(&file, "from a file\n\nwith a body\n").unwrap();
    env.ok(
        &ws,
        "alice",
        &["commit", "--amend", "-F", file.to_str().unwrap()],
    );
    assert_eq!(
        git(&ws, &["log", "-1", "--format=%B", "main"]),
        "from a file\n\nwith a body"
    );

    env.ok(
        &ws,
        "alice",
        &[
            "commit",
            "--amend",
            "--no-edit",
            "--author",
            "Carol <carol@example.com>",
        ],
    );
    assert_eq!(
        git(&ws, &["log", "-1", "--format=%an <%ae>|%cn", "main"]),
        "Carol <carol@example.com>|alice"
    );

    let out = env.run_with_vars(
        &ws,
        "alice",
        &["commit", "--amend"],
        "UTC",
        &[("PYN_EDITOR", "sed -i -e 1s/from/edited/")],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        git(&ws, &["log", "-1", "--format=%B", "main"]),
        "edited a file\n\nwith a body",
        "the editor opens on the commit's message"
    );
}

#[test]
fn amend_is_refused_without_an_unpublished_tip() {
    let (env, ws) = seeded();
    let tip = git(&ws, &["rev-parse", "main"]);
    assert_eq!(
        code(&env, &ws, &["commit", "--amend", "-m", "x"]),
        Some(128)
    );
    commit(&env, &ws, "Source/a.cpp", "changed\n", "local");
    env.ok(&ws, "alice", &["push"]);
    let pushed = git(&ws, &["rev-parse", "main"]);
    assert_ne!(pushed, tip);
    let err = env.fails(&ws, "alice", &["commit", "--amend", "-m", "x"]);
    assert!(err.contains("published"), "{err}");
    assert_eq!(
        code(&env, &ws, &["commit", "--amend", "--no-edit"]),
        Some(128)
    );
    assert_eq!(git(&ws, &["rev-parse", "main"]), pushed, "nothing moved");
}

#[test]
fn amend_is_refused_during_a_merge_and_with_paths() {
    let (env, ws) = seeded();
    let other = clone_with(&env, "other", &[]);
    commit(&env, &other, "Source/a.cpp", "theirs\ntwo\nthree\n", "t");
    env.ok(&other, "alice", &["push"]);
    commit(&env, &ws, "Source/a.cpp", "mine\ntwo\nthree\n", "m");
    let local = git(&ws, &["rev-parse", "main"]);
    env.fails(&ws, "alice", &["pull"]);
    let err = env.fails(&ws, "alice", &["commit", "--amend", "-m", "x"]);
    assert!(err.contains("merge"), "{err}");
    assert_eq!(
        code(&env, &ws, &["commit", "--amend", "--no-edit"]),
        Some(128)
    );
    env.ok(&ws, "alice", &["pull", "--abort"]);
    assert_eq!(git(&ws, &["rev-parse", "main"]), local);

    assert_eq!(
        code(&env, &ws, &["commit", "--amend", "-m", "x", "Source/a.cpp"]),
        Some(129)
    );
    assert_eq!(git(&ws, &["rev-parse", "main"]), local);
}

#[test]
fn amend_that_would_leave_the_commit_empty_is_refused() {
    let (env, ws) = seeded();
    commit(&env, &ws, "Source/b.cpp", "bee2", "b");
    let tip = git(&ws, &["rev-parse", "main"]);
    std::fs::write(ws.join("Source/b.cpp"), "bee").unwrap();
    env.ok(&ws, "alice", &["add", "Source/b.cpp"]);
    assert_eq!(
        code(&env, &ws, &["commit", "--amend", "--no-edit"]),
        Some(1)
    );
    assert_eq!(git(&ws, &["rev-parse", "main"]), tip);
}

#[test]
fn amend_needs_the_local_store() {
    let (env, _) = seeded();
    let ws = clone_with(&env, "plain", &["--no-local-store"]);
    assert_eq!(
        code(&env, &ws, &["commit", "--amend", "-m", "x"]),
        Some(128)
    );
}
