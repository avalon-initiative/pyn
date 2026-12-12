//! The reflogs of a pyn repository's local store: with no server they are compared with what real git writes for the
//! same steps; with one they record what fetch, pull and push do.

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};

use common::twin::{Twin, text};
use common::{Env, REPO, start};

const HEAD_LOG: &str = ".pyn/local_only/store/logs/HEAD";

fn same_logs(t: &Twin) {
    let (pyn, git) = t.logs();
    for (name, log) in &git {
        assert_eq!(pyn.get(name), Some(log), "{name}");
    }
    assert_eq!(pyn.len(), git.len());
}

/// `same_logs` but for the times: a branch moves once, when a replay that stopped is done.
fn same_moves(t: &Twin) {
    let (pyn, git) = t.logs();
    let timeless = |log: &String| -> Vec<(String, String)> {
        log.lines()
            .map(|l| {
                let (ids, rest) = l.split_once(" Sol").unwrap();
                let why = rest.split_once('\t').map_or("", |(_, why)| why);
                (ids.to_string(), why.to_string())
            })
            .collect()
    };
    for (name, log) in &git {
        assert_eq!(pyn.get(name).map(timeless), Some(timeless(log)), "{name}");
    }
    assert_eq!(pyn.len(), git.len());
}

/// What both tools say a revision is; `None` when neither knows it.
fn same_rev(t: &Twin, rev: &str) -> Option<String> {
    let args = ["show", "--no-patch", "--format=%H", rev];
    let (pyn, git) = (t.run_pyn(&args), t.run_git(&args));
    assert_eq!(
        pyn.status.success(),
        git.status.success(),
        "{rev}: {}",
        text(&pyn.stderr)
    );
    assert_eq!(text(&pyn.stdout), text(&git.stdout), "{rev}");
    git.status.success().then(|| text(&git.stdout))
}

fn three_commits() -> Twin {
    let t = Twin::new();
    for n in ["1", "2", "3"] {
        t.commit(&format!("f{n}"), n, &format!("c{n}"));
    }
    t
}

#[test]
fn every_move_is_recorded_as_git_records_it() {
    let t = three_commits();
    t.step(&["commit", "--amend", "-m", "c3b"]);
    same_logs(&t);
    for args in [
        &["branch", "b1"][..],
        &["branch", "b2", "HEAD~1"],
        &["switch", "-c", "b3"],
        &["switch", "main"],
        &["checkout", "b1"],
        &["checkout", "HEAD~1"],
        &["checkout", "main"],
        &["switch", "--detach"],
    ] {
        t.step(args);
        same_logs(&t);
    }
    t.commit("d", "d", "detached");
    t.step(&["branch", "kept"]);
    t.step(&["switch", "--detach", "main~1"]);
    t.step(&["checkout", "main"]);
    t.step(&["checkout", "main"]);
    t.step(&["switch", "-c", "feat", "HEAD~2"]);
    t.commit("x", "x", "fx");
    t.commit("y", "y", "fy");
    same_logs(&t);
    for args in [
        &["rebase", "main"][..],
        &["reset", "--hard", "HEAD~1"],
        &["reset", "--hard", "HEAD@{1}"],
        &["reset", "--soft", "HEAD~1"],
        &["reset", "--soft", "feat@{1}"],
        &["reset"],
        &["switch", "main"],
        &["merge", "feat"],
        &["switch", "-c", "f2", "HEAD~1"],
    ] {
        t.step(args);
        same_logs(&t);
    }
    t.commit("z", "z", "fz");
    for args in [
        &["merge", "main"][..],
        &["cherry-pick", "kept"],
        &["revert", "--no-edit", "HEAD"],
        &["branch", "-m", "b1", "b1x"],
        &["branch", "-m", "f3"],
        &["branch", "-D", "kept"],
        &["branch", "-M", "b1x", "b2"],
        &["switch", "-c", "ff", "b2~1"],
        &["rebase", "b2"],
        &["switch", "-c", "old", "main@{1}"],
        &["tag", "v1", "main@{2}"],
    ] {
        t.step(args);
        same_logs(&t);
    }
}

/// `mm` and `t` both change `a`; `t` has two more commits that apply anywhere.
fn diverged() -> Twin {
    let t = Twin::new();
    t.commit("a", "0\n", "base");
    t.commit("a", "1\n", "m1");
    t.commit("k", "k", "m2");
    t.step(&["branch", "mm"]);
    t.step(&["switch", "-c", "t", "HEAD~2"]);
    t.commit("a", "2\n", "t1");
    t.commit("n", "n", "t2");
    t.commit("o", "o", "t3");
    t
}

#[test]
fn a_replay_that_stops_is_recorded_as_git_records_it() {
    let t = diverged();
    t.step(&["switch", "-c", "cp", "mm"]);
    t.stops(&["cherry-pick", "t~2"]);
    t.write("a", "both\n");
    t.step(&["add", "a"]);
    t.step(&["cherry-pick", "--continue"]);
    t.step(&["cherry-pick", "t~1", "t"]);
    same_logs(&t);

    t.step(&["switch", "-c", "cp2", "mm"]);
    t.stops(&["cherry-pick", "t~1", "t~2"]);
    t.write("a", "both\n");
    t.step(&["add", "a"]);
    t.step(&["cherry-pick", "--continue"]);
    same_moves(&t);

    t.step(&["switch", "-c", "rb", "t"]);
    t.stops(&["rebase", "mm"]);
    t.write("a", "both\n");
    t.step(&["add", "a"]);
    t.step(&["rebase", "--continue"]);
    same_moves(&t);

    t.step(&["switch", "-c", "rb2", "t"]);
    t.stops(&["rebase", "mm"]);
    t.step(&["rebase", "--abort"]);
    t.step(&["switch", "-c", "rb3", "t"]);
    t.stops(&["rebase", "mm"]);
    t.step(&["rebase", "--skip"]);
    same_moves(&t);

    t.step(&["switch", "-c", "rb4", "t"]);
    *t.sheet.borrow_mut() = "sed -i -e '2s/pick/edit/' -e '3s/pick/squash/'".into();
    t.step(&["rebase", "-i", "t~3"]);
    t.commit("e", "e", "extra");
    t.step(&["rebase", "--continue"]);
    same_moves(&t);
    assert_eq!(
        same_rev(&t, "rb4@{1}"),
        same_rev(&t, "t"),
        "before the rebase"
    );

    t.step(&["switch", "-c", "mc", "mm"]);
    t.stops(&["merge", "t"]);
    t.write("a", "both\n");
    t.step(&["add", "a"]);
    t.step(&["commit", "-m", "merged"]);
    t.step(&["switch", "-c", "mc2", "mm"]);
    t.stops(&["merge", "t"]);
    t.step(&["merge", "--abort"]);
    same_moves(&t);
}

#[test]
fn a_cherry_pick_given_up_leaves_its_commits_in_the_log_of_head() {
    let t = diverged();
    t.step(&["switch", "-c", "cp", "mm"]);
    t.stops(&["cherry-pick", "t~1", "t~2"]);
    t.step(&["cherry-pick", "--abort"]);
    let (pyn, git) = t.logs();
    assert_eq!(pyn["HEAD"], git["HEAD"]);
    assert_eq!(same_rev(&t, "HEAD@{1}~1"), same_rev(&t, "mm"));
    same_rev(&t, "HEAD@{1}").unwrap();
}

#[test]
fn revisions_read_the_logs() {
    let t = three_commits();
    t.step(&["commit", "--amend", "-m", "c3b"]);
    t.step(&["switch", "-c", "side", "HEAD~1"]);
    t.commit("s", "s", "s1");
    for rev in [
        "HEAD@{0}",
        "HEAD@{1}",
        "HEAD@{2}",
        "HEAD@{3}~1",
        "main@{0}",
        "main@{1}",
        "main@{1}^",
        "refs/heads/main@{2}",
        "@{0}",
        "@{1}",
        "@{-1}",
    ] {
        same_rev(&t, rev).unwrap_or_else(|| panic!("{rev}"));
    }
    let range = ["log", "--format=%H", "main@{2}..main@{0}"];
    assert_eq!(t.pyn_ok(&range), t.git_ok(&range));
    for rev in ["HEAD@{99}", "main@{99}", "@{-9}", "none@{0}"] {
        assert_eq!(same_rev(&t, rev), None, "{rev}");
    }
    t.step(&["switch", "--detach", "main"]);
    same_rev(&t, "@{0}").unwrap();
    same_rev(&t, "@{1}").unwrap();

    for args in [
        &["show", "--no-patch", "main@{1}"][..],
        &["diff", "main@{1}", "main@{2}"],
        &["diff", "main@{1}"],
        &["restore", "--source", "main@{2}", "f2"],
        &["checkout", "main@{2}", "--", "f2"],
        &["log", "--ref", "main@{1}"],
    ] {
        t.pyn_ok(args);
    }
    assert_eq!(t.pyn_ok(&["show", "main@{0}:f3"]), "3");
}

#[test]
fn a_commit_that_was_reset_away_comes_back_and_survives_a_clean_up() {
    let t = three_commits();
    let lost = same_rev(&t, "HEAD").unwrap();
    t.step(&["commit", "--amend", "-m", "other"]);
    t.step(&["reset", "--hard", "HEAD~2"]);
    let keep = ["gc.reflogExpire=never", "gc.reflogExpireUnreachable=never"];
    t.on_store(&["-c", keep[0], "-c", keep[1], "gc", "-q", "--prune=now"]);
    assert_eq!(same_rev(&t, "HEAD@{2}").unwrap(), lost);
    t.step(&["reset", "--hard", "HEAD@{2}"]);
    assert_eq!(same_rev(&t, "HEAD").unwrap(), lost);
    t.same_trees();
}

#[test]
fn logs_are_shown_checked_and_pruned() {
    let t = three_commits();
    t.step(&["branch", "side", "HEAD~1"]);
    let numbers = |out: String| -> Vec<String> {
        out.lines()
            .filter_map(|l| Some(l.split_once(' ')?.1.to_string()))
            .collect()
    };
    for args in [
        &["reflog"][..],
        &["reflog", "show", "main"],
        &["reflog", "-n", "2"],
        &["reflog", "side"],
    ] {
        assert_eq!(numbers(t.pyn_ok(args)), numbers(t.git_ok(args)), "{args:?}");
    }
    assert_eq!(
        t.pyn_ok(&["reflog", "list"]).lines().collect::<Vec<_>>(),
        ["HEAD", "refs/heads/main", "refs/heads/side"]
    );
    t.step(&["reflog", "exists", "refs/heads/side"]);
    t.stops(&["reflog", "exists", "refs/heads/none"]);
    t.stops(&["reflog", "none"]);
    t.step(&["reflog", "delete", "HEAD@{1}"]);
    same_logs(&t);
    t.step(&["reflog", "delete", "--rewrite", "main@{1}"]);
    same_logs(&t);
    t.step(&["reflog", "expire", "--expire=all", "side"]);
    same_logs(&t);
    t.step(&["reflog", "expire", "--expire=all", "--all"]);
    same_logs(&t);
    t.commit("f4", "4", "c4");
    same_logs(&t);
}

#[test]
fn a_store_with_no_logs_starts_them_quietly() {
    let t = three_commits();
    fs::remove_dir_all(t.store().join("logs")).unwrap();
    fs::remove_dir_all(t.git.join(".git/logs")).unwrap();
    assert_eq!(t.pyn_ok(&["reflog"]), "");
    let out = t.run_pyn(&["status"]);
    assert!(out.status.success() && out.stderr.is_empty());
    same_rev(&t, "HEAD@{1}");
    t.commit("f4", "4", "c4");
    t.step(&["branch", "side"]);
    same_logs(&t);
    same_rev(&t, "HEAD@{1}").unwrap();
}

#[test]
fn a_write_that_was_cut_off_costs_only_its_own_line() {
    let t = three_commits();
    let path = t.pyn.join(HEAD_LOG);
    let before = t.pyn_ok(&["reflog"]).lines().count();
    let mut log = fs::read(&path).unwrap();
    log.extend_from_slice(&[b'a'; 70]);
    fs::write(&path, log).unwrap();
    assert_eq!(t.pyn_ok(&["reflog"]).lines().count(), before);
    t.write("f4", "4");
    t.pyn_ok(&["add", "f4"]);
    t.pyn_ok(&["commit", "-m", "c4"]);
    assert_eq!(t.pyn_ok(&["reflog"]).lines().count(), before + 1);
}

#[test]
fn turning_the_setting_off_keeps_no_new_logs() {
    let t = Twin::new();
    t.step(&["config", "core.logAllRefUpdates", "false"]);
    t.commit("a", "1", "one");
    same_logs(&t);
    assert_eq!(t.logs().0.len(), 0);
}

#[test]
fn commands_at_the_same_time_each_leave_their_line() {
    let t = three_commits();
    let names: Vec<String> = (0..12).map(|n| format!("b{n}")).collect();
    let mut running: Vec<_> = names
        .iter()
        .map(|n| t.pyn_command(&["branch", n, "HEAD~1"]).spawn().unwrap())
        .collect();
    assert!(running.iter_mut().all(|c| c.wait().unwrap().success()));
    for name in &names {
        assert_eq!(t.pyn_ok(&["reflog", name]).lines().count(), 1, "{name}");
    }

    let before = t.logs().0["HEAD"].lines().count();
    let mut running: Vec<_> = (0..6)
        .map(|n| {
            let message = format!("parallel {n}");
            t.pyn_command(&["commit", "--amend", "-m", &message])
                .spawn()
                .unwrap()
        })
        .collect();
    let made = running
        .iter_mut()
        .filter_map(|c| c.wait().unwrap().success().then_some(()))
        .count();
    let log = t.logs().0["HEAD"].clone();
    assert!(made > 0);
    assert_eq!(log.lines().count(), before + made);
    let ends: Vec<Vec<&str>> = log
        .lines()
        .map(|l| l.split(' ').take(2).collect())
        .collect();
    assert!(
        ends.windows(2).all(|w| w[0][1] == w[1][0]),
        "each line starts where the one before it ended"
    );
}

fn clone(env: &Env, name: &str) -> PathBuf {
    let ws = env.dir(name);
    let source = env.source(REPO);
    let target = ws.to_str().unwrap();
    env.ok(&env.dir("home"), "alice", &["clone", &source, target]);
    pyn_git::canonicalize(&ws).unwrap()
}

/// The messages of a reflog, newest first.
fn log(ws: &Path, name: &str) -> Vec<String> {
    let path = ws.join(".pyn/local_only/store/logs").join(name);
    let all = fs::read_to_string(path).unwrap_or_default();
    all.lines()
        .rev()
        .map(|l| l.split_once('\t').map_or("", |(_, m)| m).to_string())
        .collect()
}

fn commit(env: &Env, ws: &Path, path: &str, message: &str) {
    fs::create_dir_all(ws.join(path).parent().unwrap()).unwrap();
    fs::write(ws.join(path), message).unwrap();
    env.ok(ws, "alice", &["add", path]);
    env.ok(ws, "alice", &["commit", "-m", message]);
}

#[test]
fn fetch_pull_and_push_are_recorded() {
    let env = start();
    env.seed("alice", "Source/a.cpp", "a0\n", None);
    let (one, two) = (clone(&env, "one"), clone(&env, "two"));
    let start = log(&one, "HEAD");
    assert_eq!(start.len(), 1);
    assert!(start[0].starts_with("clone: from ") && start[0].ends_with(REPO));
    assert_eq!(log(&one, "refs/heads/main"), start);

    commit(&env, &two, "Source/b.cpp", "two");
    env.ok(&two, "alice", &["push"]);
    let tracking = "refs/remotes/origin/main";
    assert_eq!(log(&two, tracking)[0], "update by push");
    env.ok(&one, "alice", &["fetch"]);
    assert_eq!(log(&one, tracking)[0], "fetch: fast-forward");
    assert_eq!(log(&one, "HEAD"), start, "a fetch does not move HEAD");
    env.ok(&one, "alice", &["pull"]);
    assert_eq!(log(&one, "HEAD")[0], "pull: Fast-forward");
    assert_eq!(log(&one, "refs/heads/main")[0], "pull: Fast-forward");

    commit(&env, &two, "Source/c.cpp", "theirs");
    env.ok(&two, "alice", &["push"]);
    commit(&env, &one, "Source/d.cpp", "mine");
    env.ok(&one, "alice", &["pull", "--rebase"]);
    let head = log(&one, "HEAD");
    assert_eq!(
        head[0],
        "pull --rebase (finish): returning to refs/heads/main"
    );
    assert_eq!(head[1], "pull --rebase (pick): mine");
    assert!(head[2].starts_with("pull --rebase (start): checkout "));
    let main = log(&one, "refs/heads/main");
    assert!(main[0].starts_with("pull --rebase (finish): refs/heads/main onto "));
    assert_eq!(main[1], "commit: mine");

    commit(&env, &two, "Source/e.cpp", "theirs again");
    env.ok(&two, "alice", &["push"]);
    env.ok(&one, "alice", &["pull"]);
    assert_eq!(
        log(&one, "HEAD")[0],
        "pull: Merge made by the 'ort' strategy."
    );
}

#[test]
fn a_dropped_commit_is_found_and_restored_in_a_workspace_of_a_server() {
    let env = start();
    env.seed("alice", "Source/a.cpp", "a0\n", None);
    let ws = clone(&env, "ws");
    commit(&env, &ws, "Source/b.cpp", "first try");
    env.ok(&ws, "alice", &["reset", "--hard", "--yes", "HEAD~1"]);
    assert!(!ws.join("Source/b.cpp").exists());

    let shown = env.ok(&ws, "alice", &["show", "HEAD@{1}"]);
    assert!(shown.contains("first try") && shown.contains("Source/b.cpp"));
    let diff = env.ok(&ws, "alice", &["diff", "HEAD@{1}"]);
    assert!(diff.contains("Source/b.cpp"), "{diff}");
    env.ok(&ws, "alice", &["reset", "--hard", "--yes", "HEAD@{1}"]);
    assert_eq!(
        fs::read_to_string(ws.join("Source/b.cpp")).unwrap(),
        "first try"
    );

    // A commit that does not build on the published tip is still no place to reset to.
    commit(&env, &ws, "Source/c.cpp", "second");
    env.ok(&ws, "alice", &["push"]);
    env.fails(&ws, "alice", &["reset", "--hard", "--yes", "HEAD@{1}"]);
}

#[test]
fn deleting_a_remote_branch_takes_its_log() {
    let env = start();
    env.seed("alice", "Source/a.cpp", "a0\n", None);
    let ws = clone(&env, "ws");
    env.ok(&ws, "alice", &["switch", "-c", "side"]);
    commit(&env, &ws, "Source/b.cpp", "side");
    env.ok(&ws, "alice", &["push", "-u", "origin", "side"]);
    let tracking = "refs/remotes/origin/side";
    assert_eq!(log(&ws, tracking), ["update by push"]);
    env.ok(&ws, "alice", &["push", "origin", "--delete", "side"]);
    assert!(log(&ws, tracking).is_empty());
}
