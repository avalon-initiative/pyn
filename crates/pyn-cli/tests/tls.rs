//! The key exchange the real `pyn` binary offers, from the API client and from the clone probe.

use std::process::{Command, Stdio};

use pyn_testkit::tls::{Before, HelloServer};

fn pyn_fails(args: &[&str]) {
    let home = tempfile::tempdir().unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_pyn"))
        .args(args)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home.path())
        .env("PYN_CONFIG_DIR", home.path())
        // Windows cannot open sockets without it.
        .envs(std::env::var_os("SystemRoot").map(|v| ("SystemRoot", v)))
        .current_dir(home.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(!status.success());
}

#[test]
fn the_api_client_offers_the_hybrid_group_first() {
    let server = HelloServer::start(Before::Nothing);
    let url = format!("https://127.0.0.1:{}", server.port);
    pyn_fails(&["--server", &url, "--token", "pyn_1_x", "repo", "list"]);
    server.assert_hybrid_first();
}

#[test]
fn the_clone_probe_offers_the_hybrid_group_first() {
    let server = HelloServer::start(Before::Nothing);
    let url = format!("https://127.0.0.1:{}/owner/repo", server.port);
    pyn_fails(&["clone", &url, "dir"]);
    server.assert_hybrid_first();
}
