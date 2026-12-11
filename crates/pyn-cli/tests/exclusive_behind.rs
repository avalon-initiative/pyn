//! A local-store workspace whose exclusive copy was edited on an older revision than the commit it would land on:
//! every commit form refuses it before writing anything, and push refuses a local commit that already holds one
//! (issue #1692).

use crate::common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::{Env, REPO, start};

const MAP: &str = "Content/m.umap";
const NOTES: &str = "Source/a.cpp";

/// Alice's local-store workspace holds revision 1 of the map with her edit on it; bob has published revision 2 and
/// `pyn update` has moved her local branch to it, leaving the edited copy behind.
fn edited_behind() -> (Env, PathBuf) {
    let env = start();
    env.seed("alice", MAP, "map one", None);
    env.seed("alice", NOTES, "notes one", None);
    let ws = env.dir("ws");
    env.ok(
        &env.dir("home"),
        "alice",
        &[
            "clone",
            "--local-store",
            &env.source(REPO),
            ws.to_str().unwrap(),
        ],
    );
    let ws = pyn_git::canonicalize(&ws).unwrap();
    env.seed("bob", MAP, "map two", Some(1));
    env.ok(&ws, "alice", &["edit", MAP]);
    std::fs::write(ws.join(MAP), "map mine").unwrap();
    let out = env.ok(&ws, "alice", &["update"]);
    assert!(out.contains(&format!("skipped {MAP}")), "{out}");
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

fn refused(env: &Env, ws: &Path, args: &[&str]) -> String {
    let out = env.run(ws, "alice", args);
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(out.status.code(), Some(128), "pyn {args:?}: {err}");
    err
}

fn index_is_empty(ws: &Path) -> bool {
    std::fs::read_to_string(ws.join(".pyn/local_only/state/index.toml"))
        .map_or(true, |text| !text.contains(MAP))
}

/// What a fresh clone sees of the map on the server.
fn published_map(env: &Env, name: &str) -> String {
    let other = env.dir(name);
    env.ok(
        &env.dir("home"),
        "bob",
        &["clone", &env.source(REPO), other.to_str().unwrap()],
    );
    std::fs::read_to_string(other.join(MAP)).unwrap()
}

fn assert_names_the_revisions(err: &str) {
    assert!(
        err.contains(&format!("{MAP}: your changes are on revision 1"))
            && err.contains("has revision 2"),
        "{err}"
    );
}

fn assert_names_the_way_out(err: &str) {
    assert_names_the_revisions(err);
    assert!(
        err.contains("--keep-mine") && err.contains("--take-theirs"),
        "{err}"
    );
}

#[test]
fn the_issue_steps_no_longer_overwrite_the_newer_revision() {
    let (env, ws) = edited_behind();
    let tip = git(&ws, &["rev-parse", "main"]);

    let err = refused(&env, &ws, &["commit", "-a", "-m", "mine"]);
    assert_names_the_way_out(&err);
    assert_eq!(git(&ws, &["rev-parse", "main"]), tip, "no commit was made");
    assert!(index_is_empty(&ws), "nothing was staged");
    assert_eq!(std::fs::read_to_string(ws.join(MAP)).unwrap(), "map mine");

    let out = env.ok(&ws, "alice", &["push"]);
    assert!(out.contains("Everything up-to-date"), "{out}");
    assert_eq!(published_map(&env, "other"), "map two");
}

#[test]
fn a_staged_edit_and_the_staged_and_untracked_forms_are_refused() {
    let (env, ws) = edited_behind();
    let tip = git(&ws, &["rev-parse", "main"]);
    env.ok(&ws, "alice", &["add", MAP]);
    for args in [
        &["commit", "-m", "mine"][..],
        &["commit", "-u", "-m", "mine"],
        &["commit", "-a", "-u", "-m", "mine"],
    ] {
        assert_names_the_way_out(&refused(&env, &ws, args));
    }
    assert_eq!(git(&ws, &["rev-parse", "main"]), tip);
    assert!(!index_is_empty(&ws), "the staged edit stays staged");
}

#[test]
fn amending_with_the_edit_is_refused_and_keeps_the_tip() {
    let (env, ws) = edited_behind();
    std::fs::write(ws.join(NOTES), "notes two").unwrap();
    env.ok(&ws, "alice", &["commit", NOTES, "-m", "notes"]);
    std::fs::write(ws.join(NOTES), "notes three").unwrap();
    env.ok(&ws, "alice", &["add", NOTES]);
    env.ok(&ws, "alice", &["commit", "-m", "notes"]);
    let tip = git(&ws, &["rev-parse", "main"]);

    assert_names_the_way_out(&refused(
        &env,
        &ws,
        &["commit", "--amend", "-a", "--no-edit"],
    ));
    env.ok(&ws, "alice", &["add", MAP]);
    assert_names_the_way_out(&refused(&env, &ws, &["commit", "--amend", "--no-edit"]));
    assert_eq!(git(&ws, &["rev-parse", "main"]), tip);
}

#[test]
fn the_path_form_is_refused_like_the_staged_form() {
    let (env, ws) = edited_behind();
    env.ok(&ws, "alice", &["lock", "--base", "2", MAP]);
    let tip = git(&ws, &["rev-parse", "main"]);
    let err = refused(&env, &ws, &["commit", MAP, "-m", "mine"]);
    assert_names_the_way_out(&err);
    assert_eq!(git(&ws, &["rev-parse", "main"]), tip);
    assert_eq!(published_map(&env, "other"), "map two");
}

#[test]
fn a_deletion_staged_on_an_older_revision_is_refused() {
    let env = start();
    env.seed("alice", MAP, "map one", None);
    let ws = env.dir("ws");
    env.ok(
        &env.dir("home"),
        "alice",
        &[
            "clone",
            "--local-store",
            &env.source(REPO),
            ws.to_str().unwrap(),
        ],
    );
    let ws = pyn_git::canonicalize(&ws).unwrap();
    env.ok(&ws, "alice", &["lock", MAP]);
    env.ok(&ws, "alice", &["rm", MAP]);
    env.ok(&ws, "alice", &["unlock", MAP]);
    env.seed("bob", MAP, "map two", Some(1));
    env.ok(&ws, "alice", &["update"]);
    let tip = git(&ws, &["rev-parse", "main"]);

    let err = refused(&env, &ws, &["commit", "-m", "drop the map"]);
    assert_names_the_way_out(&err);
    assert_eq!(git(&ws, &["rev-parse", "main"]), tip);
}

#[test]
fn push_refuses_a_local_commit_that_holds_an_edit_of_an_older_revision() {
    let (env, ws) = edited_behind();
    std::fs::write(ws.join(MAP), "map one").unwrap();
    env.ok(&ws, "alice", &["update"]);
    env.ok(&ws, "alice", &["lock", MAP]);
    std::fs::write(ws.join(MAP), "map mine").unwrap();
    env.ok(&ws, "alice", &["commit", "-a", "-m", "mine"]);
    // What an older pyn left: the edit committed on the head while the copy is still recorded at revision 1.
    let state = ws.join(".pyn/local_only/state/files.toml");
    let text = std::fs::read_to_string(&state).unwrap();
    let at = text.find(&format!("\"{MAP}\"]")).expect(&text);
    let (head, tail) = text.split_at(at);
    let tail = tail.replacen("revision = 2", "revision = 1", 1);
    std::fs::write(&state, format!("{head}{tail}")).unwrap();
    let tip = git(&ws, &["rev-parse", "refs/remotes/origin/main"]);

    let err = refused(&env, &ws, &["push"]);
    assert!(
        err.contains("rejected") && err.contains("nothing was pushed"),
        "{err}"
    );
    assert_names_the_revisions(&err);
    assert!(err.contains("pyn reset HEAD~1"), "{err}");
    assert_eq!(git(&ws, &["rev-parse", "refs/remotes/origin/main"]), tip);
    assert_eq!(published_map(&env, "other"), "map two");

    env.ok(&ws, "alice", &["reset", "HEAD~1"]);
    assert_eq!(std::fs::read_to_string(ws.join(MAP)).unwrap(), "map mine");
    env.ok(&ws, "alice", &["checkout", "--yes", "--", MAP]);
    assert_eq!(std::fs::read_to_string(ws.join(MAP)).unwrap(), "map two");
    let out = env.ok(&ws, "alice", &["push"]);
    assert!(out.contains("Everything up-to-date"), "{out}");
}
