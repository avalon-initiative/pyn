//! A signed-in account with no role in a public repository clones it whole, sees which paths are locked but not by
//! whom, and cannot lock.

use crate::common;

use common::{REPO, start_with_repo_and_accounts};

#[test]
fn an_account_with_no_role_clones_a_public_repository_and_sees_no_lock_holder() {
    let env = start_with_repo_and_accounts(&["alice", "bob"]);
    let home = env.dir("home");
    env.seed("alice", "Source/a.txt", "shared\n", None);
    env.seed("alice", "Content/m.umap", "map\n", None);
    env.ok(&home, "alice", &["repo", "visibility", REPO, "public"]);
    env.ok(
        &env.dir("seed"),
        "alice",
        &["lock", "Content/m.umap", "--base", "1"],
    );
    let member = env.ok(&home, "alice", &["locks"]);
    assert!(member.contains("alice"), "{member}");

    let login = env.run_stdin(
        &home,
        "-",
        &["login", "bob", "--password-stdin"],
        "correct horse battery\n",
    );
    assert!(
        login.status.success(),
        "{}",
        String::from_utf8_lossy(&login.stderr)
    );

    let ws = env.dir("ws");
    let source = env.source(REPO);
    let out = env.run(&home, "-", &["clone", &source, ws.to_str().unwrap()]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(ws.join("Source/a.txt")).unwrap(),
        "shared\n"
    );
    assert_eq!(
        std::fs::read_to_string(ws.join("Content/m.umap")).unwrap(),
        "map\n"
    );

    let out = env.run(&ws, "-", &["locks"]);
    let listed = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        listed.contains("Content/m.umap") && listed.contains("someone"),
        "{listed}"
    );
    assert!(!listed.contains("alice"), "{listed}");

    let out = env.run(&ws, "-", &["lock", "Content/n.umap"]);
    let refused = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && refused.contains("forbidden"),
        "{refused}"
    );
}
