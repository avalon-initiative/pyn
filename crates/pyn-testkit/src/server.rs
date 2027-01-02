//! Servers for tests: an axum app on a fresh port, and the address a spawned `pyn-server` took on port 0.

use std::ffi::OsStr;
use std::net::SocketAddr;
use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use axum::Router;

const LISTENING: &str = "pyn-server listening on ";

/// How a test reaches its database, which a developer's settings may still say.
const KEPT: &[&str] = &[
    "PYN_DATABASE_ALLOW_PLAINTEXT",
    "PYN_DATABASE_ALLOW_TLS12",
    "PYN_DATABASE_ALLOW_UNVERIFIED",
];

/// A command for `program` that inherits no `PYN_*` setting, so a local `.env` cannot change what a test sees.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    for (name, _) in std::env::vars_os() {
        let text = name.to_string_lossy();
        if text.starts_with("PYN_") && !KEPT.contains(&text.as_ref()) {
            command.env_remove(&name);
        }
    }
    command
}

/// Serves `app` on a fresh port of 127.0.0.1 from the current runtime, with the peer address as connect info.
pub async fn spawn(app: Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let app = app.into_make_service_with_connect_info::<SocketAddr>();
        axum::serve(listener, app).await.unwrap()
    });
    addr
}

/// An app served by a runtime of its own, which stops when this is dropped.
pub struct Served {
    pub addr: SocketAddr,
    _rt: tokio::runtime::Runtime,
}

impl Served {
    pub fn start(app: Router) -> Self {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let addr = rt.block_on(spawn(app));
        Self { addr, _rt: rt }
    }
}

/// Waits until `child` logs its listening line to `log` and returns the bound address, or `None` once it exits
/// without binding. The deadline only guards against a hang.
pub fn bound_addr(child: &mut Child, log: &Path) -> Option<String> {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let exited = child.try_wait().unwrap().is_some();
        let text = std::fs::read_to_string(log).unwrap_or_default();
        if let Some((_, rest)) = text.split_once(LISTENING) {
            return Some(rest.split_whitespace().next().unwrap().to_string());
        }
        if exited {
            return None;
        }
        assert!(
            Instant::now() < deadline,
            "pyn-server never started: {text}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::process::Stdio;

    use super::*;

    fn sh(script: &str, log: &Path) -> Child {
        Command::new("/bin/sh")
            .args(["-c", script])
            .stdout(std::fs::File::create(log).unwrap())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    }

    #[test]
    fn the_address_comes_from_the_listening_line() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let mut child = sh(
            "echo starting; echo 'pyn-server listening on 127.0.0.1:4321 (private)'; sleep 5",
            &log,
        );
        assert_eq!(
            bound_addr(&mut child, &log).as_deref(),
            Some("127.0.0.1:4321")
        );
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn a_process_that_exits_without_binding_has_no_address() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let mut child = sh("echo 'address in use'; exit 1", &log);
        assert_eq!(bound_addr(&mut child, &log), None);
    }

    #[test]
    fn a_served_app_answers_until_dropped() {
        // Only the app holds the other reference, so it is gone once the server has let go of the app.
        let app = std::sync::Arc::new(());
        let held = app.clone();
        let served = Served::start(Router::new().fallback(move || {
            let _held = held.clone();
            async { "hello" }
        }));
        let mut tcp = std::net::TcpStream::connect(served.addr).unwrap();
        tcp.write_all(b"GET / HTTP/1.0\r\n\r\n").unwrap();
        let mut reply = String::new();
        tcp.read_to_string(&mut reply).unwrap();
        assert!(reply.starts_with("HTTP/1.0 200"), "{reply}");
        assert!(reply.ends_with("hello"), "{reply}");
        drop(served);
        assert_eq!(std::sync::Arc::strong_count(&app), 1);
    }
}
