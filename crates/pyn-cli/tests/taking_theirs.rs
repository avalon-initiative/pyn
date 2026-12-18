//! Taking the server's side of an exclusive file in a pull needs no lock and makes no new revision of it (issue #1679).

use crate::common;

use std::path::{Path, PathBuf};

use common::{Env, REPO, start};

const HERO: &str = "art/hero.png";
const SKY: &str = "art/sky.png";
const RULES: &str =
    "[meta]\ndefault = \"shared\"\nmax_locks_per_user = 1\n[exclusive]\npaths = [\"art/\"]\n";

fn clone(env: &Env, name: &str, user: &str) -> PathBuf {
    let ws = env.dir(name);
    env.ok(
        &env.dir("home"),
        user,
        &["clone", &env.source(REPO), ws.to_str().unwrap()],
    );
    pyn_git::canonicalize(&ws).unwrap()
}

fn write(ws: &Path, path: &str, text: &str) {
    let file = ws.join(path);
    if file.exists() {
        let mut perms = std::fs::metadata(&file).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        std::fs::set_permissions(&file, perms).unwrap();
    }
    std::fs::write(file, text).unwrap();
}

fn published(env: &Env, name: &str) -> PathBuf {
    clone(env, name, "alice")
}

/// Bob holds the one lock his limit allows, on the sky, with the hero edited and committed offline; alice then
/// publishes her own hero. Returns bob's workspace.
fn hero_changed_on_both_sides() -> (Env, PathBuf) {
    let env = start();
    env.seed("alice", ".pyn/pyn.toml", RULES, None);
    env.seed("alice", HERO, "hero one", None);
    env.seed("alice", SKY, "sky one", None);
    let bob = clone(&env, "bob", "bob");
    env.ok(&bob, "bob", &["edit", HERO]);
    write(&bob, HERO, "hero bob");
    env.ok(&bob, "bob", &["commit", "-a", "-m", "bob's hero"]);
    env.ok(&bob, "bob", &["lock", SKY]);
    write(&bob, SKY, "sky bob");
    env.ok(&bob, "bob", &["commit", "-a", "-m", "bob's sky"]);

    let alice = clone(&env, "alice", "alice");
    env.ok(&alice, "alice", &["lock", HERO]);
    write(&alice, HERO, "hero alice");
    env.ok(&alice, "alice", &["commit", "-a", "-m", "alice's hero"]);
    env.ok(&alice, "alice", &["push"]);
    (env, bob)
}

#[test]
fn taking_the_servers_hero_in_a_rebase_needs_no_lock_and_makes_no_revision() {
    let (env, bob) = hero_changed_on_both_sides();
    let err = env.fails(&bob, "bob", &["pull", "--rebase"]);
    assert!(err.contains("CONFLICT") && err.contains(HERO), "{err}");

    // In a rebase the server's side is "ours".
    env.ok(&bob, "bob", &["checkout", "--ours", "--", HERO]);
    env.ok(&bob, "bob", &["add", HERO]);
    let out = env.ok(&bob, "bob", &["pull", "--continue"]);
    assert!(!out.contains("lock"), "{out}");
    assert_eq!(
        std::fs::read_to_string(bob.join(HERO)).unwrap(),
        "hero alice"
    );

    env.ok(&bob, "bob", &["push"]);
    let seen = published(&env, "seen");
    assert_eq!(
        std::fs::read_to_string(seen.join(HERO)).unwrap(),
        "hero alice"
    );
    assert_eq!(std::fs::read_to_string(seen.join(SKY)).unwrap(), "sky bob");
    let history = env.ok(&seen, "alice", &["log"]);
    assert!(
        history.contains("alice's hero")
            && history.contains("bob's sky")
            && !history.contains("bob's hero"),
        "{history}"
    );
}

#[test]
fn keeping_my_own_hero_still_needs_the_lock() {
    let (env, bob) = hero_changed_on_both_sides();
    env.fails(&bob, "bob", &["pull", "--rebase"]);
    write(&bob, HERO, "hero bob and alice");
    env.ok(&bob, "bob", &["add", HERO]);
    let err = env.fails(&bob, "bob", &["pull", "--continue"]);
    assert!(err.contains(&format!("pyn lock {HERO}")), "{err}");
}

#[test]
fn taking_the_servers_hero_in_a_merge_commits_without_the_lock() {
    let (env, bob) = hero_changed_on_both_sides();
    let err = env.fails(&bob, "bob", &["pull"]);
    assert!(err.contains("CONFLICT") && err.contains(HERO), "{err}");
    env.ok(&bob, "bob", &["checkout", "--theirs", "--", HERO]);
    env.ok(&bob, "bob", &["add", HERO]);
    env.ok(&bob, "bob", &["commit", "-m", "Merge, keep alice's hero"]);
    assert_eq!(
        std::fs::read_to_string(bob.join(HERO)).unwrap(),
        "hero alice"
    );

    // The issue's case: the hero ends on the revision the server has, so the earlier commit of it needs no lock and
    // makes no revision, while bob keeps the one lock his limit allows, on the sky.
    env.ok(&bob, "bob", &["push"]);
    let seen = published(&env, "seen");
    assert_eq!(
        std::fs::read_to_string(seen.join(HERO)).unwrap(),
        "hero alice"
    );
    assert_eq!(std::fs::read_to_string(seen.join(SKY)).unwrap(), "sky bob");
    let history = env.ok(&seen, "alice", &["log", HERO]);
    assert!(!history.contains("bob's hero"), "{history}");
    assert!(!history.contains("r3"), "{history}");
    let out = env.ok(&bob, "bob", &["status"]);
    assert!(!out.contains(HERO), "{out}");
    let out = env.ok(&bob, "bob", &["update"]);
    assert!(!out.contains("skipped"), "{out}");
    assert_eq!(
        std::fs::read_to_string(bob.join(HERO)).unwrap(),
        "hero alice"
    );
    // The workspace records the revision the branch points at, not the one the dropped edit would have made.
    let state = std::fs::read_to_string(bob.join(".pyn/local_only/state/files.toml")).unwrap();
    let hero = state.split("[files.").find(|t| t.contains(HERO)).unwrap();
    assert!(hero.contains("revision = 2"), "{state}");
    let locks = env.ok(&bob, "bob", &["locks"]);
    assert!(!locks.contains(HERO), "{locks}");
}

#[test]
fn taking_the_servers_hero_over_my_deletion_keeps_the_file_after_the_push() {
    let env = start();
    env.seed("alice", ".pyn/pyn.toml", RULES, None);
    env.seed("alice", HERO, "hero one", None);
    env.seed("alice", SKY, "sky one", None);
    let bob = clone(&env, "bob", "bob");
    env.ok(&bob, "bob", &["lock", HERO]);
    env.ok(&bob, "bob", &["rm", HERO]);
    env.ok(&bob, "bob", &["commit", "-m", "bob drops the hero"]);
    env.ok(&bob, "bob", &["unlock", HERO]);
    env.ok(&bob, "bob", &["lock", SKY]);
    write(&bob, SKY, "sky bob");
    env.ok(&bob, "bob", &["commit", "-a", "-m", "bob's sky"]);

    let alice = clone(&env, "alice", "alice");
    env.ok(&alice, "alice", &["lock", HERO]);
    write(&alice, HERO, "hero alice");
    env.ok(&alice, "alice", &["commit", "-a", "-m", "alice's hero"]);
    env.ok(&alice, "alice", &["push"]);

    env.fails(&bob, "bob", &["pull"]);
    env.ok(&bob, "bob", &["checkout", "--theirs", "--", HERO]);
    env.ok(&bob, "bob", &["add", HERO]);
    env.ok(&bob, "bob", &["commit", "-m", "Merge, keep alice's hero"]);
    env.ok(&bob, "bob", &["push"]);
    let state = std::fs::read_to_string(bob.join(".pyn/local_only/state/files.toml")).unwrap();
    let hero = state.split("[files.").find(|t| t.contains(HERO)).unwrap();
    assert!(hero.contains("revision = 2"), "{state}");
    assert_eq!(
        std::fs::read_to_string(bob.join(HERO)).unwrap(),
        "hero alice"
    );
    let seen = clone(&env, "seen", "alice");
    assert_eq!(
        std::fs::read_to_string(seen.join(HERO)).unwrap(),
        "hero alice"
    );
}
