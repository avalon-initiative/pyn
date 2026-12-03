//! A work tree never receives two paths that would be one file on its disk (decision #1827). A case-insensitive disk is
//! stood in for by the workspace's cached probe, or by `core.ignorecase` in a git repository.

use crate::common::start;
use crate::gitsrv;

use std::path::Path;
use std::process::{Command, Stdio};

/// The names in `dir` as stored; `exists` would also answer to another case.
fn names(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n != ".git" && n != ".pyn")
        .collect();
    out.sort();
    out
}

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
    std::fs::write(env.dir("probe").join("lower"), "").unwrap();
    let disk_ignores_case = env.dir("probe").join("LOWER").exists();
    let kept = insensitive.join(".pyn/local_only/state/case_insensitive");
    std::fs::write(&kept, "true").unwrap();
    env.seed("alice", LOWER, "two", None);

    let err = env.fails(&insensitive, "alice", &["update"]);
    assert!(err.contains(UPPER) && err.contains(LOWER), "{err}");
    assert_eq!(names(&insensitive.join("Source")), ["Arena.txt"]);
    assert_eq!(std::fs::read(insensitive.join(UPPER)).unwrap(), b"one");

    let probed = sensitive.join(".pyn/local_only/state/case_insensitive");
    if disk_ignores_case {
        env.fails(&sensitive, "alice", &["update"]);
        assert_eq!(std::fs::read_to_string(probed).unwrap(), "true");
        return;
    }
    env.ok(&sensitive, "alice", &["update"]);
    assert_eq!(std::fs::read(sensitive.join(UPPER)).unwrap(), b"one");
    assert_eq!(std::fs::read(sensitive.join(LOWER)).unwrap(), b"two");
    assert_eq!(std::fs::read_to_string(probed).unwrap(), "false");
}

fn git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new(gitsrv::program("git"))
        .current_dir(cwd)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", cwd)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_string()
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
    // Built in the index: a disk that ignores case cannot hold both files.
    git(&root, &["config", "core.ignorecase", "false"]);
    let blob = git(&root, &["rev-parse", "HEAD:Arena.txt"]);
    let entry = format!("100644,{blob},arena.txt");
    git(&root, &["update-index", "--add", "--cacheinfo", &entry]);
    let tree = git(&root, &["write-tree"]);
    let pair = git(&root, &["commit-tree", &tree, "-p", "HEAD", "-m", "two"]);
    git(&root, &["branch", "pair", &pair]);
    git(&root, &["reset", "-q"]);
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
    assert_eq!(names(&root), ["Arena.txt"]);
}
