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
    Absent,
}

fn put(dir: &Path, lib: Lib) {
    let file = dir.join(".git/index");
    let mut index = pyn_git::Index::read(&file, Algorithm::Sha1).unwrap();
    index.entries.retain(|e| e.path != b"lib");
    if let Lib::Entry(id) = lib {
        let id = ObjectId::from_hex(Algorithm::Sha1, id).unwrap();
        index.entries.push(IndexEntry::new("lib", 0o160000, id));
        index.entries.sort_by(|a, b| a.path.cmp(&b.path));
        std::fs::create_dir_all(dir.join("lib")).unwrap();
    }
    index.write(&file, Algorithm::Sha1).unwrap();
    if lib == Lib::Absent {
        let _ = std::fs::remove_dir(dir.join("lib"));
    }
}

fn commit(env: &Env, dir: &Path, message: &str) {
    env.ok(dir, "alice", &["add", "-u"]);
    env.ok(dir, "alice", &["commit", "-m", message]);
}

/// A clone of a server history where `main` and `side` part from a commit holding `base` at `lib`.
fn cloned(base: Lib, ours: Lib, theirs: Lib) -> (Env, PathBuf) {
    let env = start_empty();
    let dir = env.dir("git");
    env.ok(&dir, "alice", &["init-git", "-b", "main"]);
    env.ok(&dir, "alice", &["config", "user.name", "alice"]);
    env.ok(
        &dir,
        "alice",
        &["config", "user.email", "alice@example.com"],
    );
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    env.ok(&dir, "alice", &["add", "a.txt"]);
    put(&dir, base);
    commit(&env, &dir, "base");
    env.ok(&dir, "alice", &["switch", "-c", "side"]);
    put(&dir, theirs);
    std::fs::write(dir.join("side.txt"), "side\n").unwrap();
    env.ok(&dir, "alice", &["add", "side.txt"]);
    commit(&env, &dir, "theirs");
    env.ok(&dir, "alice", &["switch", "main"]);
    put(&dir, ours);
    std::fs::write(dir.join("a.txt"), "ours\n").unwrap();
    commit(&env, &dir, "ours");
    let convert = ["--repo", NEW, "convert", "--home", "pyn", "--yes"];
    let branch = ["--default-branch", "main"];
    env.ok(&dir, "alice", &[&convert[..], &branch[..]].concat());
    let root = env.dir("clones");
    let from = format!("{}/{NEW}", env.url);
    env.ok(&root, "alice", &["clone", &from, "ws"]);
    (env, root.join("ws"))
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
