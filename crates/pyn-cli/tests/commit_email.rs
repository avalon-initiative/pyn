//! Local-store commits take the account's commit email from the server, or the workspace's `email` setting, and a
//! push keeps that author.

use crate::common;

use common::{REPO, start_with_repo_and_accounts};

fn clone(env: &common::Env, name: &str, extra: &[&str]) -> std::path::PathBuf {
    let ws = env.dir(name);
    let mut args = vec!["clone"];
    args.extend(extra);
    let source = env.source(REPO);
    args.extend([source.as_str(), ws.to_str().unwrap()]);
    env.ok(&env.dir("home"), "alice", &args);
    pyn_git::canonicalize(&ws).unwrap()
}

fn last_emails(env: &common::Env, ws: &std::path::Path) -> String {
    env.ok(ws, "alice", &["log", "-n", "1", "--format=%ae|%ce"])
        .trim()
        .to_string()
}

#[test]
fn server_and_local_commits_carry_the_commit_email_or_the_email_setting() {
    let env = start_with_repo_and_accounts(&["alice"]);
    env.seed("alice", "Source/a.txt", "one\n", None);
    let ws = clone(&env, "ws", &["--no-local-store"]);
    std::fs::write(ws.join("Source/a.txt"), "two\n").unwrap();
    env.ok(&ws, "alice", &["commit", "Source/a.txt", "-m", "two"]);
    let author = last_emails(&env, &ws);
    let (private, committer) = author.split_once('|').unwrap();
    assert_eq!(private, committer);
    let (id, domain) = private.split_once("+alice@").expect("a private address");
    assert!(
        id.starts_with('u') && domain.starts_with("users.noreply."),
        "the server records the private address: {author}"
    );

    let ws = clone(&env, "local", &["--local-store"]);
    std::fs::write(ws.join("Source/a.txt"), "three\n").unwrap();
    env.ok(&ws, "alice", &["add", "Source/a.txt"]);
    env.ok(&ws, "alice", &["commit", "-m", "three"]);
    assert_eq!(last_emails(&env, &ws), format!("{private}|{private}"));

    env.ok(
        &ws,
        "alice",
        &["config", "set", "email", "alice@example.org"],
    );
    std::fs::write(ws.join("Source/a.txt"), "four\n").unwrap();
    env.ok(&ws, "alice", &["add", "Source/a.txt"]);
    env.ok(&ws, "alice", &["commit", "-m", "four"]);
    assert_eq!(
        last_emails(&env, &ws),
        "alice@example.org|alice@example.org"
    );

    env.ok(&ws, "alice", &["push"]);
    let fresh = clone(&env, "fresh", &["--no-local-store"]);
    assert_eq!(
        env.ok(&fresh, "alice", &["log", "-n", "2", "--format=%ae"]),
        format!("alice@example.org\n{private}\n"),
        "a push keeps the author the client wrote"
    );
}

#[test]
fn the_email_setting_must_be_an_address() {
    let env = start_with_repo_and_accounts(&["alice"]);
    let ws = clone(&env, "ws", &[]);
    env.fails(
        &ws,
        "alice",
        &["config", "set", "email", "Alice <a@example.org>"],
    );
    env.fails(&ws, "alice", &["config", "set", "email", "nobody"]);
}

#[test]
fn the_ways_out_of_a_refused_private_address_work() {
    let env = start_with_repo_and_accounts(&["alice"]);
    env.seed("alice", "Source/a.txt", "one\n", None);
    let ws = clone(&env, "ws", &["--local-store"]);
    let commit = |text: &str, extra: &[&str]| {
        std::fs::write(ws.join("Source/a.txt"), text).unwrap();
        env.ok(&ws, "alice", &["add", "Source/a.txt"]);
        let mut args = vec!["commit", "-m", text];
        args.extend(extra);
        env.ok(&ws, "alice", &args);
    };
    commit("two\n", &[]);
    let emails = last_emails(&env, &ws);
    let domain = emails.rsplit_once('@').unwrap().1;
    let other = format!("Bob <u000+bob@{domain}>");
    let me = "Alice <alice@example.org>";

    commit("three\n", &["--author", &other]);
    env.fails(&ws, "alice", &["push"]);
    env.ok(
        &ws,
        "alice",
        &["commit", "--amend", "--no-edit", "--author", me],
    );
    env.ok(&ws, "alice", &["push"]);

    commit("four\n", &["--author", &other]);
    commit("five\n", &[]);
    env.fails(&ws, "alice", &["push"]);
    env.ok(&ws, "alice", &["reset", "--soft", "HEAD~2"]);
    env.ok(&ws, "alice", &["commit", "-m", "four and five"]);
    env.ok(&ws, "alice", &["push"]);
}
