//! Paging loops against a stub server whose cursors never make progress: the command stops with an error.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Past this many requests the stub answers 500, so a loop the guard misses fails instead of hanging.
const CAP: usize = 20;

struct Stub {
    url: String,
    requests: Arc<AtomicUsize>,
}

/// A server that answers every request with `body`.
fn stub(body: &'static str) -> Stub {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(AtomicUsize::new(0));
    let count = requests.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let n = count.fetch_add(1, Ordering::SeqCst) + 1;
            answer(conn, if n > CAP { None } else { Some(body) });
        }
    });
    Stub { url, requests }
}

fn answer(mut conn: TcpStream, body: Option<&str>) {
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
        match conn.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
        }
    }
    let (status, body) = match body {
        Some(b) => ("200 OK", b),
        None => (
            "500 X",
            r#"{"code":"internal","message":"too many requests"}"#,
        ),
    };
    let _ = write!(
        conn,
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
}

fn pyn(server: &str, args: &[&str]) -> std::process::Output {
    let config = tempfile::tempdir().unwrap();
    std::process::Command::new(env!("CARGO_BIN_EXE_pyn"))
        .args(args)
        .current_dir(config.path())
        .env("PYN_SERVER", server)
        .env("PYN_USER", "alice")
        .env("PYN_REPO", "o/r")
        .env("PYN_CONFIG_DIR", config.path())
        .env_remove("PYN_TOKEN")
        .env_remove("PYN_DIR")
        .output()
        .unwrap()
}

#[test]
fn an_empty_page_with_a_next_cursor_stops_a_listing() {
    let server = stub(r#"{"repos":[],"next_after":"o/r"}"#);
    let out = pyn(&server.url, &["repo", "explore", "--limit", "500"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(err.contains("empty repository page"), "{err}");
    assert_eq!(server.requests.load(Ordering::SeqCst), 1);
}

#[test]
fn a_cursor_that_does_not_advance_stops_the_history() {
    let server = stub(
        r#"{"revisions":[{"id":1,"path":"a","content":"c","author":"u","message":"m",
        "created_at":"2026-10-08T09:00:00Z","commit":"c","hash":"h","file_mode":"100644",
        "hash_version":2,"deleted":false}],"next_cursor":"1",
        "ref":{"kind":"branch","name":"main","commit":"c"}}"#,
    );
    let out = pyn(&server.url, &["history", "a"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(err.contains("repeated a history cursor"), "{err}");
    assert!(server.requests.load(Ordering::SeqCst) < CAP);
}
