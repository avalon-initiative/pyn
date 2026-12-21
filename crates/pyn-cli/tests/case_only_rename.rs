//! A rename of only the case works as in git, whether or not the disk ignores case (#2584).

use crate::common::{self, Env, REPO, start};

use std::path::{Path, PathBuf};

fn clone(env: &Env, name: &str, user: &str) -> PathBuf {
    let ws = env.dir(name);
    let source = env.source(REPO);
    env.ok(
        &env.dir("home"),
        user,
        &["clone", source.as_str(), ws.to_str().unwrap()],
    );
    ws
}

fn write(ws: &Path, path: &str, text: &str) {
    let target = ws.join(path);
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    if target.exists() {
        common::make_writable(&target);
    }
    std::fs::write(target, text).unwrap();
}

fn status(env: &Env, ws: &Path) -> Vec<String> {
    let out = env.ok(ws, "alice", &["status", "--porcelain"]);
    out.lines().map(str::to_string).collect()
}

/// Whether the disk ignores case, as the workspace probed it. Where it does not, the two names are two files and the
/// other tests have nothing to say.
fn ignores_case(ws: &Path) -> bool {
    std::fs::read_to_string(ws.join(".pyn/local_only/state/case_insensitive"))
        .is_ok_and(|v| v == "true")
}

/// The names in the folder, as the disk spells them.
fn names(ws: &Path) -> Vec<String> {
    let mut found: Vec<_> = std::fs::read_dir(ws)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n != ".pyn")
        .collect();
    found.sort();
    found
}

#[test]
fn mv_renames_to_the_same_name_in_another_case_and_status_shows_it_once() {
    let env = start();
    env.seed("alice", "Arena.txt", "one", None);
    let ws = clone(&env, "ws", "alice");
    env.ok(&ws, "alice", &["mv", "Arena.txt", "arena.txt"]);
    assert_eq!(
        std::fs::read_to_string(ws.join("arena.txt")).unwrap(),
        "one"
    );
    assert_eq!(status(&env, &ws), ["D  Arena.txt", "A  arena.txt"]);
    env.ok(&ws, "alice", &["commit", "-m", "case"]);
    assert!(status(&env, &ws).is_empty());
}

#[test]
fn a_pull_merges_a_server_rename_of_the_case_with_a_local_edit() {
    let env = start();
    env.seed("alice", "Arena.txt", "one\ntwo\nthree\n", None);
    let ws = clone(&env, "ws", "alice");
    if !ignores_case(&ws) {
        return;
    }
    let bob = clone(&env, "bob", "bob");
    env.ok(&bob, "bob", &["mv", "Arena.txt", "arena.txt"]);
    env.ok(&bob, "bob", &["commit", "-m", "case"]);
    env.ok(&bob, "bob", &["push"]);
    write(&ws, "Arena.txt", "ONE\ntwo\nthree\n");
    env.ok(&ws, "alice", &["add", "Arena.txt"]);
    env.ok(&ws, "alice", &["commit", "-m", "edit"]);
    let out = env.run(&ws, "alice", &["pull", "--no-rebase"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    assert_eq!(names(&ws), ["arena.txt"]);
    assert_eq!(
        std::fs::read_to_string(ws.join("arena.txt")).unwrap(),
        "ONE\ntwo\nthree\n"
    );
    assert!(status(&env, &ws).is_empty());
}

const OLD: &str = "Content/Map.umap";
const NEW: &str = "Content/map.umap";

/// Alice has edited `OLD`, which the server renamed to `NEW` with content "two".
fn renamed_exclusive() -> (Env, PathBuf) {
    let env = start();
    env.seed("alice", OLD, "one", None);
    let ws = clone(&env, "ws", "alice");
    let bob = clone(&env, "bob", "bob");
    env.ok(&bob, "bob", &["lock", OLD]);
    env.ok(&bob, "bob", &["rm", OLD]);
    env.ok(&bob, "bob", &["commit", "-m", "remove"]);
    write(&bob, NEW, "two");
    env.ok(&bob, "bob", &["add", NEW]);
    env.ok(&bob, "bob", &["commit", "-m", "add"]);
    env.ok(&bob, "bob", &["push"]);
    for lock in [OLD, NEW] {
        env.run(&bob, "bob", &["unlock", lock]);
    }
    write(&ws, OLD, "mine");
    (env, ws)
}

#[test]
fn a_lock_of_the_new_case_before_the_pull_keeps_the_copy_as_an_edit_of_it() {
    let (env, ws) = renamed_exclusive();
    if !ignores_case(&ws) {
        return;
    }
    let out = env.run(&ws, "alice", &["lock", NEW]);
    let text = [out.stdout, out.stderr].concat();
    assert!(!String::from_utf8_lossy(&text).contains("revision 0"));
    env.ok(&ws, "alice", &["lock", NEW, "--keep-mine"]);
    let found = status(&env, &ws);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].ends_with(NEW), "{found:?}");
    env.ok(&ws, "alice", &["commit", NEW, "-m", "mine"]);
    env.ok(&ws, "alice", &["push"]);
    let bob = clone(&env, "bob2", "bob");
    assert_eq!(std::fs::read_to_string(bob.join(NEW)).unwrap(), "mine");
}
