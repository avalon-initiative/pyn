//! Existing colliding pairs show in `status` and `audit --collisions` (decision #1827).

use crate::common::start;

#[test]
fn status_and_audit_name_colliding_pairs() {
    let env = start();
    env.seed("alice", "Art/solo.txt", "s", None);
    env.seed("alice", "Source/Arena.txt", "one", None);
    let ws = env.dir("ws");
    env.ok(
        &env.dir("home"),
        "alice",
        &[
            "clone",
            &env.source(crate::common::REPO),
            ws.to_str().unwrap(),
        ],
    );
    let quiet = env.ok(&ws, "alice", &["status"]);
    assert!(!quiet.contains("GROUP"), "{quiet}");
    let none = env.ok(&ws, "alice", &["audit", "--collisions"]);
    assert!(none.contains("no colliding paths"), "{none}");

    env.seed("alice", "Source/arena.txt", "two", None);
    for args in [&["status"][..], &["audit", "--collisions"]] {
        let out = env.ok(&ws, "bob", args);
        for path in ["Source/Arena.txt", "Source/arena.txt"] {
            let row = out
                .lines()
                .find(|l| l.ends_with(path) && l.starts_with('1'));
            assert!(row.is_some_and(|r| r.contains("separate name")), "{out}");
        }
    }
    let elsewhere = env.ok(&ws, "alice", &["status", "Art"]);
    assert!(!elsewhere.contains("GROUP"), "{elsewhere}");

    for args in [
        &["status", "--json"][..],
        &["audit", "--collisions", "--json"],
    ] {
        let doc: serde_json::Value = serde_json::from_str(&env.ok(&ws, "alice", args)).unwrap();
        assert_eq!(
            doc["collisions"],
            serde_json::json!([{
                "key": "source/arena.txt",
                "names": [["Source/Arena.txt"], ["Source/arena.txt"]],
            }]),
        );
    }
}
