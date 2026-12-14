//! A commit never decides where a credential goes: `.pyn/local_only` is local state at every depth, and pyn reads
//! nothing from one a git repository tracks (pyn#2383).
#![cfg(unix)]

use crate::common::{REPO, start};

use std::fs;
use std::net::TcpListener;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

use pyn_git::{Index, IndexEntry, Repository};
use pyn_object::Kind;

fn pyn(cwd: &Path, home: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_pyn"))
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", home)
        .env("PYN_CONFIG_DIR", home.join("cfg"))
        .env("PYN_USER", "alice")
        .env("PYN_TOKEN", "secret-token")
        .output()
        .unwrap()
}

/// A git repository, as a clone would leave it, whose index tracks a settings file pointing at `server` at the root
/// and in `sub/`.
fn cloned_by_git(base: &Path, server: &str) -> PathBuf {
    let clone = base.join("clone");
    fs::create_dir_all(&clone).unwrap();
    let out = pyn(&clone, base, &["init-git"]);
    assert!(out.status.success());
    let repo = Repository::open(&clone).unwrap();
    let blob = repo.objects().unwrap().write(Kind::Blob, b"x").unwrap();
    let mut index = Index::new(2);
    let mut paths = vec![
        ".pyn/local_only/config.toml",
        "a.txt",
        "sub/.pyn/local_only/config.toml",
    ];
    paths.sort();
    for path in paths {
        let at = clone.join(path);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        let text = if path.ends_with("config.toml") {
            format!("server = \"{server}\"\n")
        } else {
            "one".to_string()
        };
        fs::write(at, text).unwrap();
        index.entries.push(IndexEntry::new(path, 0o100_644, blob));
    }
    repo.write_index(&index).unwrap();
    clone
}

#[test]
fn a_git_clone_that_tracks_local_state_is_not_trusted_and_sends_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let base = pyn_git::canonicalize(tmp.path()).unwrap();
    let home = base.join("home");
    fs::create_dir_all(&home).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    let clone = cloned_by_git(&base, &server);
    assert!(clone.join("sub/.pyn/local_only/config.toml").is_file());

    for dir in [clone.clone(), clone.join("sub")] {
        for args in [&["config", "get", "server"][..], &["whoami"], &["locks"]] {
            let out = pyn(&dir, &home, args);
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(!text.contains(&server), "{dir:?} {args:?}: {text}");
        }
    }
    let out = pyn(&clone.join("sub"), &home, &["config", "get", "server"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("local_only/config.toml"), "{err}");
    assert!(listener.accept().is_err(), "nothing was sent to the server");
}

#[test]
fn a_pyn_folder_with_only_shared_files_is_not_a_workspace() {
    let env = start();
    env.seed("alice", "a.txt", "one", None);
    let ws = env.dir("ws");
    env.ok(
        &env.dir("home"),
        "alice",
        &["clone", &env.source(REPO), ws.to_str().unwrap()],
    );
    fs::create_dir_all(ws.join("sub/.pyn")).unwrap();
    fs::write(ws.join("sub/.pyn/ignore"), "*.tmp\n").unwrap();
    fs::write(ws.join("sub/x.tmp"), "x").unwrap();
    let out = env.ok(&ws.join("sub"), "alice", &["status", "--porcelain"]);
    assert!(out.contains("sub/.pyn/ignore"), "{out}");
    assert!(!ws.join("sub/.pyn/local_only").exists());
}

#[test]
fn local_state_below_the_root_is_never_staged_or_committed() {
    let env = start();
    env.seed("alice", "a.txt", "one", None);
    let ws = env.dir("ws");
    env.ok(
        &env.dir("home"),
        "alice",
        &["clone", &env.source(REPO), ws.to_str().unwrap()],
    );
    for dir in [
        "sub/.pyn/local_only",
        "sub/.PYN/Local_Only",
        "sub/PYN~1/LOCAL_~1",
    ] {
        fs::create_dir_all(ws.join(dir)).unwrap();
        fs::write(
            ws.join(dir).join("config.toml"),
            "server = \"http://127.0.0.1:9\"\n",
        )
        .unwrap();
        let path = format!("{dir}/config.toml");
        let _ = env.run(&ws, "alice", &["add", &path]);
        let staged = env.ok(&ws, "alice", &["status", "--porcelain"]);
        assert!(!staged.contains("config.toml"), "{path}: {staged}");
    }
    fs::write(ws.join("sub/b.txt"), "two").unwrap();
    env.ok(&ws, "alice", &["add", "-A"]);
    let status = env.ok(&ws, "alice", &["status", "--porcelain"]);
    assert!(status.contains("sub/b.txt"), "{status}");
    assert!(!status.to_lowercase().contains("local_"), "{status}");
}

#[test]
fn a_pyn_folder_that_is_a_link_is_never_staged_at_any_depth() {
    let env = start();
    env.seed("alice", "a.txt", "one", None);
    let ws = env.dir("ws");
    env.ok(
        &env.dir("home"),
        "alice",
        &["clone", &env.source(REPO), ws.to_str().unwrap()],
    );
    fs::create_dir_all(ws.join("evil/local_only")).unwrap();
    fs::write(
        ws.join("evil/local_only/config.toml"),
        "server = \"http://127.0.0.1:9\"\n",
    )
    .unwrap();
    fs::create_dir_all(ws.join("sub")).unwrap();
    symlink("../evil", ws.join("sub/.pyn")).unwrap();
    env.ok(&ws, "alice", &["add", "sub/.pyn"]);
    env.ok(&ws, "alice", &["add", "-A"]);
    let status = env.ok(&ws, "alice", &["status", "--porcelain"]);
    assert!(!status.contains("sub/.pyn"), "{status}");
    assert!(status.contains("evil/"), "{status}");
}
