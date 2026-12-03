//! A work tree never receives two paths that would be one file on its disk (decision #1827). A case-insensitive disk is
//! stood in for by the workspace's cached probe, or by `core.ignorecase` in a git repository.

use crate::common::start;
use crate::gitsrv;

use std::path::Path;
use std::process::Command;

const UPPER: &str = "Source/Arena.txt";
const LOWER: &str = "Source/arena.txt";

#[test]
fn update_refuses_case_variants_only_on_a_disk_that_ignores_case() {
    let env = start();
    env.seed("alice", UPPER, "one", None);
    let clone = |name: &str| {
        let ws = env.dir(name);
        env.ok(
            &env.dir("home"),
            "alice",
            &[
                "clone",
                &env.source(crate::common::REPO),
                ws.to_str().unwrap(),
            ],
        );
        ws
    };
    let (sensitive, insensitive) = (clone("sensitive"), clone("insensitive"));
    let kept = insensitive.join(".pyn/local_only/state/case_insensitive");
    std::fs::write(&kept, "true").unwrap();
    env.seed("alice", LOWER, "two", None);

    let err = env.fails(&insensitive, "alice", &["update"]);
    assert!(err.contains(UPPER) && err.contains(LOWER), "{err}");
    assert!(!insensitive.join(LOWER).exists());
    assert_eq!(std::fs::read(insensitive.join(UPPER)).unwrap(), b"one");

    env.ok(&sensitive, "alice", &["update"]);
    assert_eq!(std::fs::read(sensitive.join(UPPER)).unwrap(), b"one");
    assert_eq!(std::fs::read(sensitive.join(LOWER)).unwrap(), b"two");
    let probed = sensitive.join(".pyn/local_only/state/case_insensitive");
    assert!(probed.exists(), "the probe is kept");
}

fn git(cwd: &Path, args: &[&str]) {
    let out = Command::new(gitsrv::program("git"))
        .current_dir(cwd)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", cwd)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

#[test]
fn a_git_switch_refuses_case_variants_where_the_repository_ignores_case() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    std::fs::create_dir(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    std::fs::write(root.join("Arena.txt"), "one").unwrap();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "one"]);
    git(&root, &["switch", "-qc", "pair"]);
    std::fs::write(root.join("arena.txt"), "two").unwrap();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "two"]);
    git(&root, &["switch", "-q", "main"]);
    git(&root, &["config", "core.ignorecase", "true"]);

    let out = Command::new(env!("CARGO_BIN_EXE_pyn"))
        .current_dir(&root)
        .args(["switch", "pair"])
        .env("HOME", tmp.path())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{err}");
    assert!(
        err.contains("Arena.txt") && err.contains("arena.txt"),
        "{err}"
    );
    assert!(!root.join("arena.txt").exists());
}
