//! What a workspace of a pyn server does with the submodule entries its history holds (pyn#2958, pyn#2959). The
//! histories are written in a git home of pyn's and moved to the server; git's behaviour is as recorded from git 2.43.

use std::path::{Path, PathBuf};

use pyn_git::IndexEntry;
use pyn_object::{Algorithm, ObjectId};

use crate::common::{Env, start_empty};

const BASE: &str = "1111111111111111111111111111111111111111";
const NEW: &str = "alice/moved";

/// What a side of the history has at `lib`.
#[derive(Clone, Copy, PartialEq)]
enum Lib {
    Entry(&'static str),
    File(&'static str),
    Folder(&'static str),
    Absent,
}

const OURS: &str = "3333333333333333333333333333333333333333";
const THEIRS: &str = "2222222222222222222222222222222222222222";

fn put(env: &Env, dir: &Path, lib: Lib) {
    let file = dir.join(".git/index");
    let mut index = pyn_git::Index::read(&file, Algorithm::Sha1).unwrap();
    index
        .entries
        .retain(|e| e.path != b"lib" && !e.path.starts_with(b"lib/"));
    if let Lib::Entry(id) = lib {
        let id = ObjectId::from_hex(Algorithm::Sha1, id).unwrap();
        index.entries.push(IndexEntry::new("lib", 0o160000, id));
        index.entries.sort_by(|a, b| a.path.cmp(&b.path));
    }
    index.write(&file, Algorithm::Sha1).unwrap();
    let at = dir.join("lib");
    if at.is_dir() {
        std::fs::remove_dir_all(&at).unwrap();
    } else if at.exists() {
        std::fs::remove_file(&at).unwrap();
    }
    match lib {
        Lib::Entry(_) => std::fs::create_dir(&at).unwrap(),
        Lib::File(text) => {
            std::fs::write(&at, text).unwrap();
            env.ok(dir, "alice", &["add", "lib"]);
        }
        Lib::Folder(text) => {
            std::fs::create_dir(&at).unwrap();
            std::fs::write(at.join("in.txt"), text).unwrap();
            env.ok(dir, "alice", &["add", "lib/in.txt"]);
        }
        Lib::Absent => {}
    }
}

fn commit(env: &Env, dir: &Path, message: &str) {
    env.ok(dir, "alice", &["add", "-u"]);
    env.ok(dir, "alice", &["commit", "-m", message]);
}

/// A git home on `main` whose first commit holds `base` at `lib`.
fn history(base: Lib) -> (Env, PathBuf) {
    let env = start_empty();
    let dir = env.dir("git");
    env.ok(&dir, "alice", &["init-git", "-b", "main"]);
    env.ok(&dir, "alice", &["config", "user.name", "alice"]);
    env.ok(&dir, "alice", &["config", "commit.gpgsign", "false"]);
    env.ok(
        &dir,
        "alice",
        &["config", "user.email", "alice@example.com"],
    );
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    env.ok(&dir, "alice", &["add", "a.txt"]);
    put(&env, &dir, base);
    commit(&env, &dir, "base");
    (env, dir)
}

/// Moves the history to a server and clones it.
fn served(env: Env, dir: &Path) -> (Env, PathBuf) {
    let convert = ["--repo", NEW, "convert", "--home", "pyn", "--yes"];
    let branch = ["--default-branch", "main"];
    env.ok(dir, "alice", &[&convert[..], &branch[..]].concat());
    let root = env.dir("clones");
    let from = format!("{}/{NEW}", env.url);
    env.ok(&root, "alice", &["clone", &from, "ws"]);
    (env, root.join("ws"))
}

/// A commit that sets `lib` and writes `file`, so that it is never empty.
fn change(env: &Env, dir: &Path, lib: Lib, (file, text): (&str, &str)) {
    put(env, dir, lib);
    std::fs::write(dir.join(file), text).unwrap();
    env.ok(dir, "alice", &["add", file]);
    commit(env, dir, file);
}

/// A clone of a server history where `main` and `side` part from a commit holding `base` at `lib`.
fn cloned(base: Lib, ours: Lib, theirs: Lib) -> (Env, PathBuf) {
    let (env, dir) = history(base);
    env.ok(&dir, "alice", &["switch", "-c", "side"]);
    change(&env, &dir, theirs, ("side.txt", "side\n"));
    env.ok(&dir, "alice", &["switch", "main"]);
    change(&env, &dir, ours, ("a.txt", "ours\n"));
    served(env, &dir)
}

/// `main` and `side` each merged the other's first commit (`x`, `y`) and kept `ours` and `theirs` at `lib`.
fn criss_crossed(base: Lib, [x, y]: [Lib; 2], ours: Lib, theirs: Lib) -> (Env, PathBuf) {
    let (env, dir) = history(base);
    env.ok(&dir, "alice", &["branch", "y"]);
    env.ok(&dir, "alice", &["switch", "-c", "x"]);
    change(&env, &dir, x, ("x.txt", "x\n"));
    env.ok(&dir, "alice", &["switch", "y"]);
    change(&env, &dir, y, ("y.txt", "y\n"));
    for (branch, from, merged, lib) in [("main", "x", "y", ours), ("side", "y", "x", theirs)] {
        if branch == "main" {
            env.ok(&dir, "alice", &["switch", "main"]);
            env.ok(&dir, "alice", &["merge", "--ff-only", from]);
        } else {
            env.ok(&dir, "alice", &["switch", "-c", branch, from]);
        }
        let stopped = ["merge", "--no-ff", "--no-commit", "-s", "ours", merged];
        env.ok(&dir, "alice", &stopped);
        let file = format!("{merged}.txt");
        std::fs::write(dir.join(&file), &file).unwrap();
        env.ok(&dir, "alice", &["add", &file]);
        put(&env, &dir, lib);
        commit(&env, &dir, "merged");
    }
    env.ok(&dir, "alice", &["switch", "main"]);
    served(env, &dir)
}

fn padded(id: &str) -> String {
    format!("{id}{}", "0".repeat(24))
}

fn other_clone(env: &Env, ws: &Path, name: &str) -> PathBuf {
    let root = ws.parent().unwrap().to_path_buf();
    let from = format!("{}/{NEW}", env.url);
    env.ok(&root, "alice", &["clone", &from, name]);
    root.join(name)
}

#[test]
fn a_file_moved_into_a_submodule_folder_replaces_the_entry() {
    let lib = Lib::Entry(BASE);
    // `lib/a.txt` is what `git mv` accepts and commits; deeper, git keeps the entry and its commit fails.
    for to in ["lib/a.txt", "lib", "lib/deep/a.txt"] {
        let (env, ws) = cloned(lib, lib, lib);
        if to.contains("deep") {
            std::fs::create_dir(ws.join("lib/deep")).unwrap();
        }
        env.ok(&ws, "alice", &["mv", "a.txt", to]);
        let moved = if to == "lib" { "lib/a.txt" } else { to };
        env.ok(&ws, "alice", &["status"]);
        let out = env.run(&ws, "alice", &["commit", "-m", "into lib"]);
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success() && !said.contains("rmdir"), "{said}");
        assert_eq!(env.ok(&ws, "alice", &["status", "--short"]), "", "{to}");
        env.ok(&ws, "alice", &["push"]);
        let other = other_clone(&env, &ws, "other");
        assert_eq!(
            std::fs::read_to_string(other.join(moved)).unwrap(),
            "ours\n"
        );
        let listed = env.ok(&other, "alice", &["ls"]);
        assert!(
            !listed.contains(&padded(BASE)) && !listed.contains(BASE),
            "{listed}"
        );
    }
}

fn said(env: &Env, ws: &Path, args: &[&str]) -> (bool, String) {
    let out = env.run(ws, "alice", args);
    let text = [out.stdout, out.stderr].concat();
    (
        out.status.success(),
        String::from_utf8_lossy(&text).into_owned(),
    )
}

/// Runs `args`, which has to stop on the conflict of `lib`, as git does.
fn stops(env: &Env, ws: &Path, args: &[&str]) {
    let (done, text) = said(env, ws, args);
    assert!(
        !done && text.contains("Merge conflict in lib"),
        "{args:?}: {text}"
    );
    let status = env.ok(ws, "alice", &["status"]);
    assert!(status.contains("unmerged"), "{status}");
    for refused in [&["commit", "-m", "no"][..], &["add", "lib"]] {
        let (done, text) = said(env, ws, refused);
        assert!(
            !done && text.contains("--ours|--theirs"),
            "{refused:?}: {text}"
        );
    }
}

fn pick(env: &Env, ws: &Path, side: &str) {
    env.ok(ws, "alice", &["checkout", side, "--", "lib"]);
}

/// What `lib` holds on the server's `main`, seen from a new clone.
fn pushed(env: &Env, ws: &Path, name: &str) -> (PathBuf, String) {
    env.ok(ws, "alice", &["push"]);
    assert_eq!(env.ok(ws, "alice", &["status", "--short"]), "");
    let other = other_clone(env, ws, name);
    let listed = env.ok(&other, "alice", &["ls"]);
    let lib = listed.lines().filter(|l| l.contains("lib")).collect();
    (other, lib)
}

#[test]
fn a_submodule_both_sides_moved_is_left_to_pick_a_side_of() {
    for (command, side, want) in [
        (&["merge", "origin/side"][..], "--theirs", THEIRS),
        (&["merge", "origin/side"], "--ours", OURS),
        (&["cherry-pick", "origin/side"], "--theirs", THEIRS),
    ] {
        let (env, ws) = cloned(Lib::Entry(BASE), Lib::Entry(OURS), Lib::Entry(THEIRS));
        stops(&env, &ws, command);
        pick(&env, &ws, side);
        match command[0] {
            "cherry-pick" => env.ok(&ws, "alice", &["cherry-pick", "--continue"]),
            _ => env.ok(&ws, "alice", &["commit", "-m", "picked"]),
        };
        assert!(ws.join("lib").is_dir(), "{command:?}");
        let (_, lib) = pushed(&env, &ws, "other");
        assert!(lib.contains(want), "{command:?}: {lib}");
    }
}

#[test]
fn a_pull_stops_on_a_submodule_like_a_merge_does() {
    // Only a merge moves an entry here, so the server's main moves by one and this clone removes the entry.
    let (env, ws) = cloned(Lib::Entry(BASE), Lib::Entry(OURS), Lib::Entry(THEIRS));
    let behind = other_clone(&env, &ws, "behind");
    stops(&env, &ws, &["merge", "origin/side"]);
    pick(&env, &ws, "--theirs");
    env.ok(&ws, "alice", &["commit", "-m", "picked"]);
    env.ok(&ws, "alice", &["push"]);
    env.ok(&behind, "alice", &["rm", "lib"]);
    env.ok(&behind, "alice", &["commit", "-m", "removed"]);
    stops(&env, &behind, &["pull", "--no-rebase"]);
    pick(&env, &behind, "--theirs");
    env.ok(&behind, "alice", &["commit", "-m", "kept"]);
    let (_, lib) = pushed(&env, &behind, "other");
    assert!(lib.contains(THEIRS), "{lib}");
}

#[test]
fn a_submodule_one_side_removed_is_dropped_by_rm_or_by_picking_that_side() {
    for drop in [&["rm", "lib"][..], &["checkout", "--theirs", "--", "lib"]] {
        let (env, ws) = cloned(Lib::Entry(BASE), Lib::Entry(OURS), Lib::Absent);
        stops(&env, &ws, &["merge", "origin/side"]);
        env.ok(&ws, "alice", drop);
        env.ok(&ws, "alice", &["commit", "-m", "dropped"]);
        assert!(!ws.join("lib").exists(), "{drop:?}");
        let (_, lib) = pushed(&env, &ws, "other");
        assert_eq!(lib, "", "{drop:?}");
    }
}

#[test]
fn a_file_that_replaced_a_submodule_can_be_picked_or_given_up() {
    let (env, ws) = cloned(Lib::Entry(BASE), Lib::Entry(OURS), Lib::File("theirs\n"));
    let file = || std::fs::read_to_string(ws.join("lib")).unwrap();
    stops(&env, &ws, &["merge", "origin/side"]);
    pick(&env, &ws, "--theirs");
    assert_eq!(file(), "theirs\n");
    env.ok(&ws, "alice", &["merge", "--abort"]);
    assert!(ws.join("lib").is_dir());
    assert_eq!(env.ok(&ws, "alice", &["status", "--short"]), "");
    stops(&env, &ws, &["merge", "origin/side"]);
    pick(&env, &ws, "--theirs");
    pick(&env, &ws, "--ours");
    assert!(ws.join("lib").is_dir());
    pick(&env, &ws, "--theirs");
    env.ok(&ws, "alice", &["commit", "-m", "the file"]);
    assert_eq!(file(), "theirs\n");
    let (other, _) = pushed(&env, &ws, "other");
    assert_eq!(
        std::fs::read_to_string(other.join("lib")).unwrap(),
        "theirs\n"
    );
}

#[test]
fn a_side_that_alone_replaced_a_submodule_with_a_file_is_taken() {
    let (env, ws) = cloned(Lib::Entry(BASE), Lib::Entry(BASE), Lib::File("theirs\n"));
    env.ok(&ws, "alice", &["merge", "origin/side"]);
    let (other, _) = pushed(&env, &ws, "other");
    assert_eq!(
        std::fs::read_to_string(other.join("lib")).unwrap(),
        "theirs\n"
    );
}

#[test]
fn a_folder_against_a_moved_submodule_is_merged_once_one_of_the_two_is_removed() {
    // The refusal names both ways.
    for (branch, removal, pick_side) in [
        ("side", &["rm", "-r", "lib"][..], Some("--ours")),
        ("main", &["rm", "lib"], None),
    ] {
        let (env, ws) = cloned(Lib::Entry(BASE), Lib::Entry(OURS), Lib::Folder("in\n"));
        for command in [
            &["merge", "origin/side"][..],
            &["cherry-pick", "origin/side"],
        ] {
            let (done, text) = said(&env, &ws, command);
            assert!(
                !done && text.contains("pyn rm -r lib"),
                "{command:?}: {text}"
            );
            assert_eq!(env.ok(&ws, "alice", &["status", "--short"]), "");
        }
        env.ok(&ws, "alice", &["switch", branch]);
        env.ok(&ws, "alice", removal);
        env.ok(&ws, "alice", &["commit", "-m", "removed"]);
        env.ok(&ws, "alice", &["push"]);
        env.ok(&ws, "alice", &["switch", "main"]);
        match pick_side {
            Some(side) => {
                stops(&env, &ws, &["merge", "side"]);
                pick(&env, &ws, side);
                env.ok(&ws, "alice", &["commit", "-m", "picked"]);
            }
            None => drop(env.ok(&ws, "alice", &["merge", "side"])),
        }
        let (other, lib) = pushed(&env, &ws, "other");
        match pick_side {
            Some(_) => assert!(lib.contains(OURS), "{lib}"),
            None => assert!(other.join("lib/in.txt").is_file(), "{lib}"),
        }
    }
}

#[test]
fn a_submodule_the_merge_bases_disagree_on_is_not_silently_picked() {
    for base in [Lib::Entry(BASE), Lib::Absent] {
        let sides = [Lib::Entry(OURS), Lib::Entry(THEIRS)];
        let (env, ws) = criss_crossed(base, sides, sides[0], sides[1]);
        stops(&env, &ws, &["merge", "origin/side"]);
    }
}

#[test]
fn rm_cached_on_a_conflicted_submodule_keeps_the_file_in_its_place() {
    let (env, ws) = cloned(Lib::Entry(BASE), Lib::File("ours\n"), Lib::Entry(THEIRS));
    let file = || std::fs::read_to_string(ws.join("lib")).unwrap();
    assert!(!said(&env, &ws, &["merge", "origin/side"]).0);
    env.ok(&ws, "alice", &["rm", "--cached", "lib"]);
    assert_eq!(file(), "ours\n");
    env.ok(&ws, "alice", &["commit", "-m", "untracked"]);
    assert_eq!(file(), "ours\n");
    assert!(
        env.ok(&ws, "alice", &["status", "--short"])
            .contains("?? lib")
    );
    env.ok(&ws, "alice", &["push"]);
    let other = other_clone(&env, &ws, "other");
    assert!(!other.join("lib").exists());
}

#[test]
fn a_refused_rm_leaves_the_conflicted_submodule_unresolved() {
    let (env, ws) = cloned(Lib::Entry(BASE), Lib::Entry(OURS), Lib::Entry(THEIRS));
    stops(&env, &ws, &["merge", "origin/side"]);
    std::fs::write(ws.join("a.txt"), "edited\n").unwrap();
    let (done, text) = said(&env, &ws, &["rm", "lib", "a.txt"]);
    assert!(!done && text.contains("local modifications"), "{text}");
    let (done, text) = said(&env, &ws, &["commit", "-m", "no"]);
    assert!(!done && text.contains("--ours|--theirs"), "{text}");
    assert!(ws.join("lib").is_dir());
}
