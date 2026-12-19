//! Bringing server files into the work tree refuses before anything changes when an untracked file is in the way,
//! as git does (#2553), and `pull --abort` refuses to drop edits made after the merge (#2554).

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

const MODES: [&[&str]; 2] = [&[], &["--no-local-store"]];

fn write(ws: &Path, path: &str, text: &str) {
    let target = ws.join(path);
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir).unwrap();
    }
    if target.exists() {
        make_writable(&target);
    }
    std::fs::write(target, text).unwrap();
}

fn read(ws: &Path, path: &str) -> String {
    std::fs::read_to_string(ws.join(path)).unwrap()
}

fn refused(env: &Env, ws: &Path, args: &[&str]) -> String {
    let out = env.run(ws, "alice", args);
    assert_eq!(
        out.status.code(),
        Some(1),
        "pyn {args:?} should exit 1: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn seeded(extra: &[&str]) -> (Env, PathBuf) {
    let env = start();
    env.seed("alice", "Source/a.cpp", "one\n", None);
    env.seed("alice", "Source/b.cpp", "bee\n", None);
    let ws = clone_with(&env, "ws", extra);
    (env, ws)
}

#[test]
fn an_untracked_file_in_the_way_stops_pull_and_update_before_anything_changes() {
    for extra in MODES {
        for cmd in ["pull", "update"] {
            let (env, ws) = seeded(extra);
            env.seed("alice", "u.txt", "theirs\n", None);
            env.seed("alice", "other.txt", "other\n", None);
            write(&ws, "u.txt", "mine\n");
            let err = refused(&env, &ws, &[cmd]);
            assert!(err.contains("u.txt") && !err.contains("other.txt"), "{err}");
            assert_eq!(read(&ws, "u.txt"), "mine\n");
            assert!(!ws.join("other.txt").exists(), "{extra:?} {cmd}");
            let status = env.ok(&ws, "alice", &["status", "--porcelain"]);
            assert!(status.contains("?? u.txt"), "{status}");

            std::fs::remove_file(ws.join("u.txt")).unwrap();
            env.ok(&ws, "alice", &[cmd]);
            assert_eq!(read(&ws, "u.txt"), "theirs\n");
            assert_eq!(read(&ws, "other.txt"), "other\n");
        }
    }
}

#[test]
fn a_diverged_pull_and_a_rebase_refuse_over_an_untracked_file_too() {
    for pull in [&["pull", "--no-rebase"][..], &["pull", "--rebase"][..]] {
        let (env, ws) = seeded(&[]);
        write(&ws, "Source/b.cpp", "local\n");
        env.ok(&ws, "alice", &["add", "Source/b.cpp"]);
        env.ok(&ws, "alice", &["commit", "-m", "local"]);
        env.seed("alice", "u.txt", "theirs\n", None);
        write(&ws, "u.txt", "mine\n");
        let err = refused(&env, &ws, pull);
        assert!(err.contains("u.txt"), "{err}");
        assert_eq!(read(&ws, "u.txt"), "mine\n");
        assert_eq!(read(&ws, "Source/b.cpp"), "local\n");
        let status = env.ok(&ws, "alice", &["status"]);
        assert!(
            !status.contains("merge") && !status.contains("rebase"),
            "{status}"
        );
    }
}

#[test]
fn a_copy_with_the_same_content_and_an_ignored_file_are_no_obstacle() {
    for extra in MODES {
        let (env, ws) = seeded(extra);
        env.seed("alice", "same.txt", "s\n", None);
        env.seed("alice", "x.log", "theirs\n", None);
        write(&ws, "same.txt", "s\n");
        write(&ws, ".pyn/ignore", "*.log\n");
        write(&ws, "x.log", "mine\n");
        env.ok(&ws, "alice", &["pull"]);
        assert_eq!(read(&ws, "same.txt"), "s\n");
        assert_eq!(read(&ws, "x.log"), "theirs\n");
        let status = env.ok(&ws, "alice", &["status", "--porcelain"]);
        assert!(
            !status.contains("same.txt") && !status.contains("x.log"),
            "{status}"
        );
    }
}

#[test]
fn a_file_where_a_folder_goes_and_a_folder_where_a_file_goes_lose_nothing() {
    for extra in MODES {
        let (env, ws) = seeded(extra);
        env.seed("alice", "d/f.txt", "in\n", None);
        write(&ws, "d", "a file\n");
        let err = refused(&env, &ws, &["pull"]);
        assert!(err.contains('d'), "{err}");
        assert_eq!(read(&ws, "d"), "a file\n");

        let (env, ws) = seeded(extra);
        env.seed("alice", "e", "file\n", None);
        write(&ws, "e/keep.txt", "mine\n");
        let err = refused(&env, &ws, &["pull"]);
        assert!(err.contains("e/keep.txt") || err.contains('e'), "{err}");
        assert_eq!(read(&ws, "e/keep.txt"), "mine\n");
    }
}

/// A merge stopped on a conflict in `Source/a.cpp` that brought `Source/b.cpp` in cleanly and added `new.txt`, and the
/// command that gives it up: `pull --abort` with the local store, `merge --abort` without.
fn stopped_merge(stored: bool) -> (Env, PathBuf, &'static [&'static str]) {
    let (env, ws) = seeded(if stored { &[] } else { &["--no-local-store"] });
    let theirs = |ws: &Path| {
        write(ws, "Source/a.cpp", "from the server\n");
        write(ws, "Source/b.cpp", "bee from the server\n");
        write(ws, "new.txt", "new\n");
        env.ok(
            ws,
            "alice",
            &[
                "commit",
                "Source/a.cpp",
                "Source/b.cpp",
                "new.txt",
                "-m",
                "theirs",
            ],
        );
    };
    if stored {
        let other = clone_with(&env, "other", &["--no-local-store"]);
        theirs(&other);
        write(&ws, "Source/a.cpp", "from here\n");
        env.ok(&ws, "alice", &["add", "Source/a.cpp"]);
        env.ok(&ws, "alice", &["commit", "-m", "local"]);
        refused(&env, &ws, &["pull", "--no-rebase"]);
        return (env, ws, &["pull", "--abort"]);
    }
    env.ok(&ws, "alice", &["switch", "-c", "feature"]);
    theirs(&ws);
    env.ok(&ws, "alice", &["switch", "main"]);
    write(&ws, "Source/a.cpp", "from here\n");
    env.ok(&ws, "alice", &["commit", "Source/a.cpp", "-m", "local"]);
    refused(&env, &ws, &["merge", "feature"]);
    (env, ws, &["merge", "--abort"])
}

#[test]
fn an_abort_refuses_to_drop_an_edit_made_after_the_merge() {
    for stored in [true, false] {
        for (path, staged) in [
            ("Source/b.cpp", false),
            ("Source/b.cpp", true),
            ("new.txt", false),
            ("new.txt", true),
        ] {
            let (env, ws, abort) = stopped_merge(stored);
            let merged = read(&ws, path);
            write(&ws, path, "my edit\n");
            if staged {
                env.ok(&ws, "alice", &["add", path]);
            }
            let err = env.fails(&ws, "alice", abort);
            assert!(err.contains(path), "{stored} {path} {staged}: {err}");
            assert!(err.contains("nothing was changed"), "{err}");
            assert_eq!(read(&ws, path), "my edit\n");
            assert!(
                read(&ws, "Source/a.cpp").contains("<<<<<<<"),
                "still stopped"
            );

            // Putting the merged content back goes on.
            write(&ws, path, &merged);
            if staged {
                env.ok(&ws, "alice", &["restore", "--staged", path]);
            }
            env.ok(&ws, "alice", abort);
            assert_eq!(read(&ws, "Source/a.cpp"), "from here\n");
            assert_eq!(read(&ws, "Source/b.cpp"), "bee\n");
            assert!(!ws.join("new.txt").exists());
        }
    }
}

#[test]
fn an_abort_without_edits_after_the_merge_and_over_a_conflicted_file_works_as_before() {
    for stored in [true, false] {
        let (env, ws, abort) = stopped_merge(stored);
        write(&ws, "Source/a.cpp", "my resolution\n");
        write(&ws, "unrelated.txt", "untracked\n");
        env.ok(&ws, "alice", abort);
        assert_eq!(read(&ws, "Source/a.cpp"), "from here\n");
        assert_eq!(read(&ws, "Source/b.cpp"), "bee\n");
        assert_eq!(read(&ws, "unrelated.txt"), "untracked\n");
    }
}

#[test]
fn a_locally_changed_shared_file_stops_pull_and_update_so_a_teammates_change_survives() {
    for extra in MODES {
        for cmd in ["pull", "update"] {
            for staged in [false, true] {
                let (env, ws) = seeded(extra);
                env.seed("alice", "Source/a.cpp", "one\nbob\n", Some(1));
                env.seed("alice", "other.txt", "other\n", None);
                write(&ws, "Source/a.cpp", "alice\none\n");
                if staged {
                    env.ok(&ws, "alice", &["add", "Source/a.cpp"]);
                }
                if staged && cmd == "pull" && extra.is_empty() {
                    let out = env.run(&ws, "alice", &[cmd]);
                    assert!(!out.status.success());
                } else {
                    let err = refused(&env, &ws, &[cmd]);
                    assert!(
                        err.contains("Source/a.cpp") && !err.contains("other.txt"),
                        "{err}"
                    );
                }
                assert_eq!(read(&ws, "Source/a.cpp"), "alice\none\n");
                assert!(!ws.join("other.txt").exists(), "{extra:?} {cmd} {staged}");

                env.ok(&ws, "alice", &["restore", "--staged", "Source/a.cpp"]);
                env.ok(&ws, "alice", &["checkout", "--", "Source/a.cpp"]);
                env.ok(&ws, "alice", &[cmd]);
                assert_eq!(read(&ws, "Source/a.cpp"), "one\nbob\n");
            }
        }
    }
}

#[test]
fn an_exclusive_copy_update_skips_cannot_be_published_over_the_newer_revision() {
    for extra in MODES {
        for modified in [true, false] {
            let env = start();
            env.seed("alice", "Content/m.umap", "map one", None);
            let ws = clone_with(&env, "ws", extra);
            env.seed("bob", "Content/m.umap", "map two", Some(1));
            if modified {
                env.ok(&ws, "alice", &["edit", "Content/m.umap"]);
            } else {
                env.seed("bob", "Content/n.umap", "bob", None);
            }
            let path = if modified {
                "Content/m.umap"
            } else {
                "Content/n.umap"
            };
            write(&ws, path, "alice's map");
            let out = env.ok(&ws, "alice", &["update"]);
            assert!(out.contains(&format!("skipped {path}")), "{out}");
            env.run(&ws, "alice", &["lock", path]);
            env.run(&ws, "alice", &["add", path]);
            let commit = env.run(&ws, "alice", &["commit", "-m", "mine"]);
            let push = env.run(&ws, "alice", &["push"]);
            let fresh = clone_with(&env, "check", &[]);
            assert_eq!(
                read(&fresh, path),
                if modified { "map two" } else { "bob" },
                "{extra:?} modified={modified} commit={:?} {} push={:?} {}",
                commit.status.code(),
                String::from_utf8_lossy(&commit.stderr),
                push.status.code(),
                String::from_utf8_lossy(&push.stderr)
            );
        }
    }
}
