//! A repository `pyn init` starts with no server: the whole workflow of one person, with no account and no network.

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;
use tempfile::{TempDir, tempdir};

const DEAD: &str = "http://127.0.0.1:1";

struct Solo {
    _tmp: TempDir,
    root: PathBuf,
    w: PathBuf,
}

impl Solo {
    /// A folder with no configuration anywhere.
    fn empty() -> Self {
        let tmp = tempdir().unwrap();
        let root = pyn_git::canonicalize(tmp.path()).unwrap();
        let w = root.join("w");
        for dir in ["home", "cfg", "w"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        Solo { _tmp: tmp, root, w }
    }

    /// A repository with an identity and no commit.
    fn new() -> Self {
        let s = Self::empty();
        s.ok(&["init"]);
        s.ok(&["config", "user.name", "Sol Reyes"]);
        s.ok(&["config", "user.email", "sol@example.com"]);
        s
    }

    fn run_with(&self, vars: &[(&str, &str)], args: &[&str]) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_pyn"));
        cmd.args(args)
            .current_dir(&self.w)
            .env_clear()
            .env("HOME", self.root.join("home"))
            .env("USERPROFILE", self.root.join("home"))
            .env("PYN_CONFIG_DIR", self.root.join("cfg"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("TZ", "UTC")
            .stdin(Stdio::null());
        for name in ["PATH", "SYSTEMROOT"] {
            if let Some(value) = std::env::var_os(name) {
                cmd.env(name, value);
            }
        }
        cmd.envs(vars.iter().copied()).output().unwrap()
    }

    fn run(&self, args: &[&str]) -> Output {
        self.run_with(&[], args)
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(out.status.success(), "{args:?}: {}", text(&out.stderr));
        text(&out.stdout)
    }

    /// The exit code and the error text of a command that must fail.
    fn fails(&self, args: &[&str]) -> (i32, String) {
        let out = self.run(args);
        assert!(!out.status.success(), "{args:?}: {}", text(&out.stdout));
        (out.status.code().unwrap(), text(&out.stderr))
    }

    fn write(&self, path: &str, content: &str) {
        let file = self.w.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.w.join(path)).unwrap()
    }

    /// Writes `path`, stages it and commits; returns the commit's id.
    fn commit(&self, path: &str, content: &str, message: &str) -> String {
        self.write(path, content);
        self.ok(&["add", path]);
        self.ok(&["commit", "-m", message]);
        self.head()
    }

    fn json(&self, args: &[&str]) -> Value {
        let all: Vec<&str> = std::iter::once("--json")
            .chain(args.iter().copied())
            .collect();
        serde_json::from_str(&self.ok(&all)).unwrap()
    }

    fn head(&self) -> String {
        self.json(&["status"])["head"].as_str().unwrap().to_string()
    }

    /// The paths `status` lists.
    fn changed(&self) -> Vec<String> {
        let status = self.json(&["status"]);
        let files = status["files"].as_array().unwrap();
        let path = |f: &Value| f["path"].as_str().unwrap().to_string();
        files.iter().map(path).collect()
    }

    /// `log` of `what` in the format `%<field>`, newest first.
    fn log(&self, field: &str, what: &[&str]) -> Vec<String> {
        let format = format!("--format=%{field}");
        let args: Vec<&str> = ["log", &format]
            .into_iter()
            .chain(what.iter().copied())
            .collect();
        self.ok(&args).lines().map(str::to_string).collect()
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn writable(path: &Path) -> bool {
    !fs::metadata(path).unwrap().permissions().readonly()
}

#[test]
fn one_person_works_from_init_to_a_merge_with_a_conflict_and_no_server() {
    let s = Solo::new();
    assert_eq!(s.ok(&["branch", "--show-current"]).trim(), "main");
    assert!(
        s.json(&["status"])["head"].is_null(),
        "the branch is unborn"
    );
    assert_eq!(s.ok(&["branch"]), "");

    s.write("story.txt", "one\ntwo\nthree\n");
    s.write("notes/todo.txt", "write\n");
    s.write(".pyn/ignore", "*.log\n");
    s.write("debug.log", "noise\n");
    s.ok(&["add", "."]);
    s.ok(&["commit", "-m", "First"]);
    let first = s.head();
    assert_eq!(first.len(), 64, "ids are SHA-256");
    assert!(s.changed().is_empty(), "{:?}", s.changed());
    assert_eq!(
        s.ok(&["show", "--format=", "--name-only"])
            .trim()
            .lines()
            .collect::<Vec<_>>(),
        [
            ".pyn/ignore",
            ".pyn/pyn.toml",
            "notes/todo.txt",
            "story.txt"
        ]
    );

    s.write("story.txt", "one\ntwo\nthree\nfour\n");
    assert_eq!(s.changed(), ["story.txt"]);
    assert_eq!(s.ok(&["diff", "--numstat"]).trim(), "1\t0\tstory.txt");
    s.ok(&["commit", "-am", "Fuorth line"]);
    s.ok(&["commit", "--amend", "-m", "Fourth line"]);
    assert_eq!(s.log("s", &[]), ["Fourth line", "First"]);
    assert_eq!(s.log("P", &[])[0], first);
    assert_eq!(s.ok(&["show", "HEAD~1:story.txt"]), "one\ntwo\nthree\n");
    assert_eq!(
        s.ok(&["diff", "--numstat", &first, "HEAD"]).trim(),
        "1\t0\tstory.txt"
    );

    s.ok(&["switch", "-c", "idea"]);
    s.commit("story.txt", "one\nTWO (idea)\nthree\nfour\n", "Idea");
    let idea = s.commit("extra.txt", "more\n", "Extra");
    s.ok(&["switch", "main"]);
    assert!(!s.w.join("extra.txt").exists());
    let main = s.commit("story.txt", "one\nTWO (main)\nthree\nfour\n", "Main");

    assert_eq!(s.fails(&["merge", "idea"]).0, 1);
    let marked = s.read("story.txt");
    assert!(
        marked.contains("<<<<<<<") && marked.contains("TWO (idea)"),
        "{marked}"
    );
    assert_eq!(s.json(&["status"])["counts"]["unmerged"], 1);
    assert_eq!(s.fails(&["commit", "-m", "too early"]).0, 128);
    s.ok(&["merge", "--abort"]);
    assert_eq!(s.read("story.txt"), "one\nTWO (main)\nthree\nfour\n");
    assert!(s.changed().is_empty());

    assert_eq!(s.fails(&["merge", "idea"]).0, 1);
    s.write("story.txt", "one\nTWO (both)\nthree\nfour\n");
    s.ok(&["add", "story.txt"]);
    s.ok(&["commit", "-m", "Merge the idea"]);
    assert_eq!(s.log("P", &[])[0], format!("{main} {idea}"));
    assert_eq!(s.read("extra.txt"), "more\n");
    assert!(s.changed().is_empty());
    assert_eq!(s.log("s", &[]).len(), 6, "merged commits are listed");
    s.ok(&["branch", "-d", "idea"]);
    assert_eq!(
        s.ok(&["show", "--format=%s", "--no-patch", &idea]).trim(),
        "Extra"
    );
}

#[test]
fn every_commit_can_be_rewritten_moved_and_undone() {
    let s = Solo::new();
    let one = s.commit("a.txt", "1\n", "one");
    s.ok(&["tag", "start"]);
    s.ok(&["tag", "-a", "noted", "-m", "a note"]);
    s.commit("a.txt", "2\n", "two");
    s.ok(&["switch", "-c", "topic", "start"]);
    let topic = s.commit("b.txt", "b\n", "topic");
    s.ok(&["rebase", "main"]);
    assert_eq!(s.log("s", &[]), ["topic", "two", "one"]);
    assert_eq!(
        s.fails(&["rebase"]).0,
        128,
        "there is no upstream to assume"
    );
    assert_eq!(s.log("s", &["main..topic"]), ["topic"]);
    assert_eq!(s.log("s", &["a.txt"]), ["two", "one"]);
    assert_eq!(s.log("s", &["--author", "nobody"]), Vec::<String>::new());

    s.ok(&["switch", "main"]);
    s.ok(&["cherry-pick", &topic]);
    s.ok(&["revert", "--no-edit", "HEAD"]);
    assert!(!s.w.join("b.txt").exists());
    s.ok(&["reset", "--soft", "HEAD~1"]);
    assert_eq!(s.json(&["status"])["counts"]["staged"], 1);
    s.ok(&["restore", "--staged", "b.txt"]);
    s.ok(&["restore", "b.txt"]);
    assert_eq!(s.read("b.txt"), "b\n");
    // Nothing is published, so a reset reaches the first commit and comes back.
    let tip = s.head();
    s.ok(&["reset", "--hard", "--yes", &one]);
    assert_eq!((s.read("a.txt").as_str(), s.head()), ("1\n", one.clone()));
    s.ok(&["reset", "--hard", "--yes", &tip]);
    assert_eq!((s.read("a.txt").as_str(), s.head()), ("2\n", tip));

    s.write("a.txt", "scratch\n");
    s.ok(&["checkout", "--", "a.txt"]);
    assert_eq!(s.read("a.txt"), "2\n");
    for source in ["start", "noted", &one] {
        s.ok(&["checkout", source, "--", "a.txt"]);
        assert_eq!(s.read("a.txt"), "1\n", "{source}");
        s.ok(&["restore", "a.txt"]);
        s.ok(&["restore", "--source", source, "a.txt"]);
        assert_eq!(s.read("a.txt"), "1\n", "{source}");
        s.ok(&["restore", "a.txt"]);
    }
    s.ok(&["checkout", "topic", "--", "b.txt"]);
    s.ok(&["mv", "a.txt", "c.txt"]);
    s.ok(&["rm", "b.txt"]);
    s.ok(&["commit", "-m", "tidy"]);
    s.ok(&["checkout", "HEAD~1"]);
    assert_eq!(s.json(&["status"])["detached"], true);
    assert!(s.w.join("a.txt").exists());
    s.ok(&["switch", "-"]);
    assert!(s.w.join("c.txt").exists());
}

#[test]
fn a_rebase_conflict_and_a_folded_commit_are_resolved_locally() {
    let s = Solo::new();
    s.commit("a.png", "base\n", "base");
    s.ok(&["switch", "-c", "topic"]);
    s.commit("a.png", "topic\n", "topic");
    s.commit("b.txt", "b\n", "more");
    s.ok(&["switch", "main"]);
    s.commit("a.png", "main\n", "main");
    s.ok(&["switch", "topic"]);
    let before = s.head();
    assert_eq!(s.fails(&["rebase", "main"]).0, 1);
    s.ok(&["rebase", "--abort"]);
    assert_eq!(s.head(), before);
    assert_eq!(s.fails(&["rebase", "main"]).0, 1);
    s.write("a.png", "both\n");
    s.ok(&["add", "a.png"]);
    s.ok(&["rebase", "--continue"]);
    assert_eq!(s.log("s", &[]), ["more", "topic", "main", "base"]);

    s.commit("b.txt", "b2\n", "fixup! more");
    s.ok(&["rebase", "--autosquash", "HEAD~2"]);
    assert_eq!(s.log("s", &[]), ["more", "topic", "main", "base"]);
    assert_eq!(s.ok(&["show", "HEAD:b.txt"]), "b2\n");
}

#[test]
fn exclusive_rules_are_kept_and_block_nothing() {
    let s = Solo::new();
    s.commit("art/hero.png", "one\ntwo\nthree\n", "art");
    s.ok(&["add", "."]);
    s.ok(&["commit", "-m", "policy"]);
    assert!(s.read(".pyn/pyn.toml").contains("**/*.png"));
    let hero = s.w.join("art/hero.png");
    assert!(writable(&hero));

    s.write("art/hero.png", "ONE\ntwo\nthree\n");
    let status = s.json(&["status"]);
    assert_eq!(status["files"][0]["mode"], "exclusive");
    assert_eq!(status["counts"]["needs_lock"], 0);
    assert_eq!(status["exclusive_read_only"], false);
    s.ok(&["commit", "-am", "repaint"]);
    s.ok(&["switch", "-c", "side", "HEAD~1"]);
    assert!(writable(&hero), "a switch leaves it writable");
    s.commit("art/hero.png", "one\ntwo\nTHREE\n", "side");
    s.ok(&["switch", "main"]);
    s.ok(&["merge", "side"]);
    assert_eq!(s.read("art/hero.png"), "ONE\ntwo\nTHREE\n");
    assert!(writable(&hero));

    // A policy that makes everything exclusive changes nothing here either, and one that does not parse is refused.
    s.commit(
        ".pyn/pyn.toml",
        "[meta]\ndefault = \"exclusive\"\n",
        "all exclusive",
    );
    s.ok(&["switch", "-c", "next"]);
    s.commit("art/hero.png", "next\n", "next");
    s.ok(&["switch", "main"]);
    s.commit("art/hero.png", "main\n", "main");
    assert_eq!(s.fails(&["merge", "next"]).0, 1);
    s.ok(&["checkout", "--theirs", "--", "art/hero.png"]);
    s.ok(&["add", "art/hero.png"]);
    s.ok(&["commit", "-m", "merged"]);
    assert_eq!(s.read("art/hero.png"), "next\n");
    s.write(".pyn/pyn.toml", "not toml");
    assert_eq!(s.fails(&["commit", "-am", "broken"]).0, 128);
}

#[test]
fn a_commit_needs_an_identity_and_never_makes_one_up() {
    let s = Solo::empty();
    s.ok(&["init"]);
    s.write("a.txt", "a\n");
    s.ok(&["add", "a.txt"]);
    let refused = |s: &Solo| {
        let (code, err) = s.fails(&["commit", "-m", "x"]);
        assert_eq!(code, 128);
        assert!(
            err.contains("user.name") && err.contains("user.email"),
            "{err}"
        );
        let status = s.json(&["status"]);
        assert!(status["head"].is_null());
        assert_eq!(status["counts"]["staged"], 1);
    };
    refused(&s);
    s.ok(&["config", "--global", "user.name", "Sol"]);
    refused(&s);
    s.ok(&["config", "--global", "user.email", "sol@example.com"]);
    s.ok(&["commit", "-m", "x"]);
    s.ok(&["config", "user.name", "Local Sol"]);
    assert_eq!(s.ok(&["config", "user.name"]).trim(), "Local Sol");
    s.write("a.txt", "b\n");
    let vars = [
        ("GIT_AUTHOR_NAME", "Ana"),
        ("GIT_AUTHOR_EMAIL", "ana@example.com"),
    ];
    let out = s.run_with(&vars, &["commit", "-am", "y"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        s.log("an <%ae> %cn <%ce>", &[]),
        [
            "Ana <ana@example.com> Local Sol <sol@example.com>",
            "Sol <sol@example.com> Sol <sol@example.com>"
        ]
    );
}

#[test]
fn what_needs_a_server_says_so_without_asking() {
    let s = Solo::new();
    let head = s.commit("hero.png", "x", "one");
    for args in [
        &["push"][..],
        &["push", "-u", "origin", "main"],
        &["fetch"],
        &["pull"],
        &["update"],
        &["lock", "hero.png"],
        &["unlock", "hero.png"],
        &["locks"],
        &["files"],
        &["audit"],
        &["pr", "list"],
        &["tag", "--server"],
    ] {
        let (code, err) = s.fails(args);
        assert_eq!(code, 128, "{args:?}: {err}");
        assert!(err.contains("pyn config set repo"), "{args:?}: {err}");
    }
    assert_eq!(s.head(), head);
    assert!(
        !s.root.join("cfg/config.toml").exists(),
        "nothing was set up"
    );
}

#[test]
fn the_unborn_branch_can_be_renamed() {
    let s = Solo::new();
    s.ok(&["branch", "-m", "trunk"]);
    s.ok(&["switch", "-c", "dev"]);
    s.commit("a.txt", "a\n", "one");
    assert_eq!(s.ok(&["branch"]).trim(), "* dev");
    assert_eq!(s.fails(&["switch", "main"]).0, 128);
}

#[test]
fn the_only_copy_of_the_history_cannot_be_turned_off() {
    let s = Solo::new();
    s.commit("a.txt", "a\n", "one");
    assert_eq!(s.fails(&["config", "set", "local_store", "false"]).0, 128);
    assert_eq!(s.log("s", &[]), ["one"]);
}

#[test]
fn a_configured_server_that_is_down_does_not_disturb_a_repository_without_one() {
    let s = Solo::new();
    s.commit("a.txt", "1\n", "one");
    s.ok(&["config", "set", "--global", "server", DEAD]);
    s.ok(&["config", "set", "--global", "repo", "alice/game"]);
    let vars = [
        ("PYN_SERVER", DEAD),
        ("PYN_REPO", "alice/game"),
        ("PYN_TOKEN", "t"),
    ];
    let ok = |args: &[&str]| {
        let out = s.run_with(&vars, args);
        assert!(out.status.success(), "{args:?}: {}", text(&out.stderr));
    };
    s.write("a.txt", "2\n");
    for args in [
        &["status"][..],
        &["diff"],
        &["commit", "-am", "two"],
        &["switch", "-c", "side", "HEAD~1"],
        &["checkout", "main", "--", "a.txt"],
        &["commit", "-am", "same"],
        &["merge", "main"],
        &["log"],
        &["show"],
        &["branch", "-v"],
        &["tag", "v1"],
    ] {
        ok(args);
    }
    assert_eq!(s.run_with(&vars, &["push"]).status.code(), Some(128));
    assert_eq!(s.log("s", &["main"]), ["two", "one"]);
}

#[test]
fn a_folder_started_for_a_server_stays_one_when_the_server_is_down() {
    let s = Solo::empty();
    let vars = [("PYN_SERVER", DEAD), ("PYN_REPO", "alice/game")];
    assert!(s.run_with(&vars, &["init"]).status.success());
    let local = s.w.join(".pyn/local_only");
    let untouched = || !local.join("store").exists() && !local.join("config.toml").exists();
    assert!(untouched());
    s.write("a.txt", "a\n");
    s.ok(&["config", "--global", "user.name", "Sol"]);
    s.ok(&["config", "--global", "user.email", "sol@example.com"]);
    for vars in [&vars[..], &[]] {
        for args in [
            &["status"][..],
            &["commit", "-am", "x"],
            &["branch", "b"],
            &["log"],
        ] {
            let out = s.run_with(vars, args);
            assert_eq!(
                out.status.code(),
                Some(128),
                "{args:?}: {}",
                text(&out.stdout)
            );
            assert!(untouched(), "{args:?}");
        }
    }
}

#[test]
fn a_clone_whose_server_is_gone_is_still_a_clone() {
    let env = common::start();
    let dir = env.dir("w");
    env.ok(&dir, "alice", &["clone", &env.source(common::REPO), "g"]);
    let g = dir.join("g");
    env.ok(&g, "alice", &["config", "set", "server", DEAD]);
    let gone = [("PYN_SERVER", DEAD)];
    for args in [&["push"][..], &["status"], &["locks"]] {
        let out = env.run_with_vars(&g, "alice", args, "UTC", &gone);
        assert_eq!(out.status.code(), Some(128), "{args:?}");
        assert!(
            text(&out.stderr).contains(DEAD),
            "{args:?}: {}",
            text(&out.stderr)
        );
    }
    let store = fs::read_to_string(g.join(".pyn/local_only/store/config")).unwrap();
    assert!(!store.contains("standalone"), "{store}");
}

#[test]
fn a_server_named_later_takes_a_history_without_merges_with_the_same_ids() {
    let env = common::start_default_server();
    let s = Solo::new();
    s.ok(&["add", "."]);
    s.commit("hero.png", "1\n", "one");
    s.commit("hero.png", "2\n", "two");
    s.commit("notes.txt", "n\n", "three");
    let ids = s.log("H", &[]);

    env.ok(
        &s.w,
        "alice",
        &["repo", "create", "alice/notes", "--no-policy"],
    );
    s.ok(&["config", "set", "server", &env.url]);
    s.ok(&["config", "set", "repo", "alice/notes"]);
    env.ok(&s.w, "alice", &["push"]);

    let dir = env.dir("c");
    env.ok(&dir, "alice", &["clone", &env.source("alice/notes"), "n"]);
    let log = env.ok(&dir.join("n"), "alice", &["log", "--format=%H"]);
    assert_eq!(log.lines().collect::<Vec<_>>(), ids);
}
