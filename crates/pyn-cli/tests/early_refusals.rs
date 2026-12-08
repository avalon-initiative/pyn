//! Refusals that come before any prompt or server lookup, and with the server's own answer.

use crate::common;

use std::process::{Command, Stdio};

use common::{REPO, start, start_uninitialised};

#[test]
fn clone_reports_a_server_that_is_not_set_up() {
    let env = start_uninitialised("0123456789abcdef0123456789abcdef");
    let out = env.run(&env.dir("home"), "-", &["clone", &env.source(REPO)]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("not_initialised"), "{err}");
}

#[test]
fn restore_of_a_shared_path_is_refused_before_it_asks() {
    let env = start();
    env.seed("alice", "Source/a.cpp", "one", None);
    env.seed("alice", "Source/a.cpp", "two", Some(1));
    let ws = env.dir("ws");
    env.ok(
        &env.dir("home"),
        "alice",
        &["clone", &env.source(REPO), ws.to_str().unwrap()],
    );
    let out = env.run(&ws, "alice", &["restore", "Source/a.cpp", "r1"]);
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
}

#[test]
fn git_only_commands_outside_a_repository_need_no_server() {
    let tmp = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_pyn"));
        cmd.args(args)
            .current_dir(tmp.path())
            .env_clear()
            .env("PYN_CONFIG_DIR", tmp.path().join("config"))
            .stdin(Stdio::null());
        // Winsock fails to start without it.
        if let Some(root) = std::env::var_os("SYSTEMROOT") {
            cmd.env("SYSTEMROOT", root);
        }
        cmd.output().unwrap().status.code()
    };
    assert_eq!(run(&["stash"]), Some(1));
    assert_eq!(run(&["blame", "a"]), Some(1));
    assert_eq!(run(&["ls-files"]), Some(128));
}
