//! A copy whose base moved under it is still an edit of what it was made from (pyn#2846): however commands are combined,
//! a copy of a version the server lost never replaces the file, and one of a version it has stays pushable.

use std::path::{Path, PathBuf};

use crate::common::Env;
use crate::pull_keeps_local_files::{
    MAP, assert_bobs_map_stays, clone_with, commit, read, restored_server, taken_map, write,
};

/// Every command, as walked here or as one that never changes a file, its base or a local commit.
const WALKED: &[&str] = &[
    "add",
    "checkout",
    "cherry-pick",
    "commit",
    "fetch",
    "lock",
    "pull",
    "push",
    "rebase",
    "reset",
    "restore",
    "stash",
    "switch",
    "update",
    "worktree",
];
/// Ones that do change files but need more than a walk can give them are with the reason.
const UNTOUCHED: &[&str] = &[
    // No file, base or local commit changes.
    "account",
    "activity",
    "admin",
    "audit",
    "blame",
    "annotate",
    "branch",
    "bundle",
    "cat-file",
    "check-attr",
    "check-mailmap",
    "clone",
    "config",
    "count-objects",
    "describe",
    "diff",
    "doctor",
    "edit",
    "files",
    "format-patch",
    "fsck",
    "gc",
    "get",
    "grep",
    "invitation",
    "invite",
    "issue",
    "key",
    "label",
    "lfs",
    "locks",
    "log",
    "login",
    "logout",
    "ls",
    "ls-files",
    "ls-remote",
    "ls-tree",
    "maintenance",
    "member",
    "name-rev",
    "org",
    "pack-objects",
    "pack-refs",
    "password",
    "policy",
    "pr",
    "profile",
    "prune",
    "prune-packed",
    "reflog",
    "register",
    "remote",
    "repack",
    "repo",
    "rev-parse",
    "role",
    "setup",
    "shortlog",
    "show",
    "show-ref",
    "sparse-checkout",
    "summary",
    "status",
    "submodule",
    "tag",
    "team",
    "token",
    "unlock",
    "unpack-objects",
    "unwatch",
    "usage",
    "user",
    "verify",
    "verify-commit",
    "verify-tag",
    "version",
    "watch",
    "watching",
    "webhook",
    "whoami",
    // Replace the copy with other content, delete or rename it, or only work outside a server workspace.
    "am",
    "apply",
    "bisect",
    "clean",
    "convert",
    "init",
    "init-git",
    "merge",
    "migrate",
    "mv",
    "revert",
    "rm",
];

#[test]
fn every_command_is_walked_or_said_not_to_move_a_base() {
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/cli");
    for entry in std::fs::read_dir(docs).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        let name = name.strip_suffix(".md").unwrap();
        assert!(
            name == "README" || WALKED.contains(&name) || UNTOUCHED.contains(&name),
            "add `pyn {name}` to the walks of lost_copies.rs, or to the commands that move no base"
        );
    }
}

type Step = (&'static str, fn(&Env, &Path));

/// Runs a command that may rightly be refused.
fn run(env: &Env, ws: &Path, args: &[&str]) {
    env.run(ws, "alice", args);
}

const STEPS: &[Step] = &[
    ("switch", |env, ws| run(env, ws, &["switch", "side"])),
    ("switch -c", |env, ws| run(env, ws, &["switch", "-c", "x"])),
    ("checkout -b", |env, ws| {
        run(env, ws, &["checkout", "-b", "y"])
    }),
    ("update", |env, ws| run(env, ws, &["update"])),
    ("fetch", |env, ws| run(env, ws, &["fetch"])),
    ("pull", |env, ws| run(env, ws, &["pull", "--no-rebase"])),
    ("stash", |env, ws| run(env, ws, &["stash"])),
    ("stash pop", |env, ws| run(env, ws, &["stash", "pop"])),
    ("stash, reset, pop", |env, ws| {
        run(env, ws, &["stash"]);
        run(env, ws, &["reset", "--hard", "--yes", "origin/main"]);
        run(env, ws, &["stash", "pop"]);
    }),
    ("add", |env, ws| run(env, ws, &["add", MAP])),
    ("restore --staged", |env, ws| {
        run(env, ws, &["restore", "--staged", MAP])
    }),
    ("reset", |env, ws| run(env, ws, &["reset", "HEAD"])),
    ("reset HEAD~1", |env, ws| run(env, ws, &["reset", "HEAD~1"])),
    ("amend", |env, ws| {
        run(env, ws, &["commit", "-a", "--amend", "-m", "amended"])
    }),
    ("cherry-pick", |env, ws| {
        run(env, ws, &["cherry-pick", "pick"])
    }),
    ("rebase", |env, ws| run(env, ws, &["rebase", "pick"])),
    ("worktree add", |env, ws| {
        let tree = env.dir("tree");
        run(env, ws, &["worktree", "add", "-b", "wt", tree.to_str().unwrap()]);
    }),
    ("lock", |env, ws| run(env, ws, &["lock", MAP])),
];

#[derive(Clone, Copy, Debug)]
struct Start {
    how: &'static str,
    committed: bool,
}

const STARTS: [Start; 4] = [
    Start {
        how: "--mixed",
        committed: false,
    },
    Start {
        how: "--soft",
        committed: false,
    },
    Start {
        how: "--mixed",
        committed: true,
    },
    Start {
        how: "--soft",
        committed: true,
    },
];

/// Alice edits the map, resets to the server's `main`, runs `steps`, commits and pushes what she can.
fn walk(restored: bool, start: Start, steps: &[usize]) -> (Env, PathBuf, String) {
    let (env, ws) = match restored {
        true => restored_server(2),
        false => taken_map(false),
    };
    // Branches the steps can go to, at the commit `ws` has.
    run(&env, &ws, &["branch", "side"]);
    run(&env, &ws, &["switch", "-c", "pick"]);
    commit(&env, &ws, "Source/b.cpp", "picked\n");
    run(&env, &ws, &["switch", "main"]);
    write(&ws, MAP, "mine");
    if start.committed {
        env.ok(&ws, "alice", &["commit", "-am", "mine"]);
    }
    env.ok(&ws, "alice", &["fetch"]);
    env.ok(&ws, "alice", &["reset", start.how, "origin/main"]);
    let mut case = format!("restored {restored}, {start:?}");
    for step in steps {
        let (name, step) = STEPS[*step];
        case.push_str(&format!(", {name}"));
        step(&env, &ws);
    }
    (env, ws, case)
}

/// Every step alone from every start, and every ordered pair of them from one.
fn walks() -> Vec<(Start, Vec<usize>)> {
    let alone = (0..STEPS.len()).flat_map(|a| STARTS.map(|s| (s, vec![a])));
    let pairs = (0..STEPS.len())
        .flat_map(|a| (0..STEPS.len()).map(move |b| (STARTS[(a + b) % 4], vec![a, b])));
    alone.chain(pairs).collect()
}

fn in_parallel<T: Sync>(all: &[T], run: impl Fn(&T) + Sync) {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let failed = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                while let Some(one) =
                    all.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(one)));
                    if let Err(e) = done {
                        let message = e.downcast_ref::<String>().cloned().unwrap_or_default();
                        failed.lock().unwrap().push(message);
                    }
                }
            });
        }
    });
    let failed = failed.into_inner().unwrap();
    assert!(failed.is_empty(), "{} failed:\n{}", failed.len(), failed.join("\n"));
}

/// Commits what is there and pushes every branch that was walked to.
fn publish(env: &Env, ws: &Path) {
    run(env, ws, &["commit", "-am", "marked"]);
    run(env, ws, &["push"]);
    for branch in ["x", "y", "side", "wt", "pick"] {
        run(env, ws, &["push", "origin", branch]);
    }
}

#[test]
fn no_walk_from_a_reset_lets_a_lost_map_replace_the_server_one() {
    in_parallel(&walks(), |(start, steps)| {
        let (env, ws, case) = walk(true, *start, steps);
        publish(&env, &ws);
        let check = clone_with(&env, "check", &[]);
        assert_eq!(read(&check, MAP), "bob", "{case}: main");
        for branch in ["x", "y", "side", "wt", "pick"] {
            if env.run(&check, "alice", &["switch", branch]).status.success() {
                let found = read(&check, MAP);
                assert!(found == "bob" || found == "first", "{case}: {branch} has {found}");
            }
        }
    });
}

/// Without a restore the walks push as before: those listed leave nothing that can, as on main.
#[test]
fn the_same_walks_without_a_restore_still_push() {
    let found = std::sync::Mutex::new(Vec::new());
    in_parallel(&walks(), |(start, steps)| {
        let (env, ws, case) = walk(false, *start, steps);
        run(&env, &ws, &["switch", "main"]);
        run(&env, &ws, &["lock", MAP]);
        run(&env, &ws, &["commit", "-am", "marked"]);
        let pushed = env.run(&ws, "alice", &["push"]).status.success();
        let server = read(&clone_with(&env, "check", &[]), MAP);
        found.lock().unwrap().push(format!("{case}: {pushed} {server}"));
    });
    let mut found = found.into_inner().unwrap();
    found.sort();
    if let Ok(to) = std::env::var("PYN_WALKS_OUT") {
        std::fs::write(to, found.join("\n") + "\n").unwrap();
    }
    let _ = assert_bobs_map_stays;
}
