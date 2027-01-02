//! Cherry-pick, revert and rebase steps that change nothing on a git repository; what is expected is what git 2.56 does
//! on the same history.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

use tempfile::{TempDir, tempdir};

struct Repo {
    _tmp: TempDir,
    home: PathBuf,
    dir: PathBuf,
}

impl Repo {
    /// `side` holds `change`, `was-empty` and `after`; `main`, checked out, already has the change.
    fn new() -> Self {
        let tmp = tempdir().unwrap();
        let root = pyn_git::canonicalize(tmp.path()).unwrap();
        let (home, dir) = (root.join("home"), root.join("w"));
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&dir).unwrap();
        let repo = Repo {
            _tmp: tmp,
            home,
            dir,
        };
        repo.ok(&["init-git", "-b", "main"]);
        repo.commit("f", "1\n", "base");
        repo.ok(&["switch", "-c", "side"]);
        repo.commit("f", "2\n", "change");
        repo.ok(&["commit", "--allow-empty", "-m", "was-empty"]);
        repo.commit("g", "3\n", "after");
        repo.ok(&["switch", "main"]);
        repo.commit("f", "2\n", "same");
        repo
    }

    fn run(&self, args: &[&str]) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_pyn"));
        cmd.args(args)
            .current_dir(&self.dir)
            .env_clear()
            .env("HOME", &self.home)
            .env("PYN_CONFIG_DIR", self.home.join("pyn"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_EDITOR", "true")
            .env("GIT_AUTHOR_NAME", "T")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "C")
            .env("GIT_COMMITTER_EMAIL", "c@example.com");
        if let Some(path) = std::env::var_os("PATH") {
            cmd.env("PATH", path);
        }
        cmd.output().unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{args:?}: {err}");
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn code(&self, args: &[&str]) -> i32 {
        self.run(args).status.code().unwrap()
    }

    fn commit(&self, path: &str, text: &str, message: &str) {
        fs::write(self.dir.join(path), text).unwrap();
        self.ok(&["add", path]);
        self.ok(&["commit", "-m", message]);
    }

    /// The subjects of `range`, newest first.
    fn subjects(&self, range: &str) -> Vec<String> {
        let out = self.ok(&["log", "--format=%s", range]);
        out.lines().map(str::to_string).collect()
    }

    fn state(&self, name: &str) -> bool {
        self.dir.join(".git").join(name).exists()
    }
}

#[test]
fn a_redundant_pick_stops_until_it_is_committed_or_skipped() {
    let repo = Repo::new();
    assert_eq!(repo.code(&["cherry-pick", "side~2", "side"]), 1);
    assert!(repo.state("CHERRY_PICK_HEAD"));
    assert_eq!(repo.code(&["commit"]), 1);
    assert_eq!(repo.code(&["cherry-pick", "--continue"]), 1);
    assert_eq!(repo.subjects("side..main"), ["same"]);
    repo.ok(&["commit", "--allow-empty", "--no-edit"]);
    assert!(!repo.state("CHERRY_PICK_HEAD"));
    repo.ok(&["cherry-pick", "--continue"]);
    assert_eq!(repo.subjects("side..main"), ["after", "change", "same"]);
    assert!(!repo.state("sequencer"));
}

#[test]
fn the_empty_options_keep_or_drop_as_git_does() {
    let all = ["side~2", "side~1", "side"];
    let pick = |flags: &[&str]| {
        let repo = Repo::new();
        let args = [&["cherry-pick"][..], flags, &all].concat();
        let code = repo.code(&args);
        (code, repo)
    };
    for keep in ["--keep-redundant-commits", "--empty=keep"] {
        let (code, repo) = pick(&[keep]);
        assert_eq!(code, 0, "{keep}");
        let want = ["after", "was-empty", "change", "same"];
        assert_eq!(repo.subjects("side..main"), want, "{keep}");
    }
    let (code, repo) = pick(&["--empty=drop", "--allow-empty"]);
    assert_eq!(code, 0);
    assert_eq!(repo.subjects("side..main"), ["after", "was-empty", "same"]);
    // A commit that was empty to begin with is not one `--empty` drops.
    let (code, repo) = pick(&["--empty=drop"]);
    assert_eq!(code, 1);
    assert_eq!(repo.subjects("side..main"), ["same"]);
    let opts = fs::read_to_string(repo.dir.join(".git/sequencer/opts")).unwrap();
    assert_eq!(opts, "[options]\n\tdrop-redundant-commits = true\n");
    // `--allow-empty` alone does not keep one that becomes empty.
    let (code, repo) = pick(&["--allow-empty"]);
    assert_eq!(code, 1);
    assert_eq!(repo.subjects("side..main"), ["same"]);
}

#[test]
fn a_redundant_revert_is_committed_only_with_allow_empty() {
    let repo = Repo::new();
    repo.commit("f", "1\n", "undone");
    assert_eq!(repo.code(&["revert", "HEAD~1"]), 1);
    assert!(!repo.state("REVERT_HEAD"));
    assert_eq!(repo.code(&["commit"]), 1);
    repo.ok(&["commit", "--allow-empty", "--no-edit"]);
    assert_eq!(repo.subjects("HEAD~1..HEAD"), ["Revert \"same\""]);
    for flag in ["--allow-empty", "--keep-redundant-commits", "--empty=drop"] {
        assert_eq!(repo.code(&["revert", flag, "HEAD"]), 129, "{flag}");
    }
}

#[test]
fn skip_passes_a_step_that_stopped_without_a_head_file() {
    // The first of the two reverts is of a commit already undone.
    let undone = || {
        let repo = Repo::new();
        repo.commit("g", "g\n", "add-g");
        repo.commit("h", "h\n", "add-h");
        repo.ok(&["revert", "--no-edit", "HEAD~1"]);
        assert_eq!(repo.code(&["revert", "HEAD~2", "HEAD~1"]), 1);
        assert!(!repo.state("REVERT_HEAD"));
        repo
    };
    let repo = undone();
    assert_eq!(repo.code(&["cherry-pick", "--skip"]), 128);
    repo.ok(&["revert", "--skip"]);
    assert_eq!(repo.subjects("HEAD~1..HEAD"), ["Revert \"add-h\""]);
    assert!(!repo.state("sequencer"));

    let repo = undone();
    repo.ok(&["commit", "--allow-empty", "-m", "moved"]);
    assert_eq!(repo.code(&["revert", "--skip"]), 128);
    assert!(repo.state("sequencer"));

    // A pick blocked by an untracked file writes no head file either.
    let repo = Repo::new();
    repo.ok(&["switch", "-c", "more", "main"]);
    for name in ["d", "e", "i"] {
        repo.commit(name, name, name);
    }
    repo.ok(&["switch", "main"]);
    fs::write(repo.dir.join("e"), "mine\n").unwrap();
    assert_eq!(repo.code(&["cherry-pick", "more~2", "more~1", "more"]), 128);
    assert!(!repo.state("CHERRY_PICK_HEAD"));
    repo.ok(&["cherry-pick", "--skip"]);
    assert_eq!(repo.subjects("HEAD~3..HEAD"), ["i", "d", "same"]);
}

/// `topic` makes in one commit what `up` made in two, so replaying it changes nothing; `more` follows it.
fn rebasing() -> Repo {
    let repo = Repo::new();
    repo.ok(&["switch", "-c", "up", "main~1"]);
    repo.commit("f", "5\n", "five");
    repo.commit("f", "2\n", "two");
    repo.ok(&["switch", "-c", "topic", "main~1"]);
    repo.commit("f", "2\n", "direct");
    repo.commit("g", "3\n", "more");
    repo
}

#[test]
fn rebase_drops_keeps_or_stops_at_a_commit_that_becomes_empty() {
    let run = |flags: &[&str]| {
        let repo = rebasing();
        let args = [&["rebase"][..], flags, &["up"]].concat();
        let code = repo.code(&args);
        (code, repo)
    };
    for (flags, want) in [
        (&[][..], &["more"][..]),
        (&["--empty=drop"], &["more"]),
        (&["--empty=keep"], &["more", "direct"]),
        (&["--exec", "true"], &["more", "direct"]),
    ] {
        let (code, repo) = run(flags);
        assert_eq!(code, 0, "{flags:?}");
        assert_eq!(repo.subjects("up..topic"), want, "{flags:?}");
    }
    for flags in [&["--empty=stop"][..], &["--empty=ask"], &["-i"]] {
        let (code, repo) = run(flags);
        assert_eq!(code, 1, "{flags:?}");
        assert!(repo.state("CHERRY_PICK_HEAD"), "{flags:?}");
        assert_eq!(repo.code(&["commit"]), 1, "{flags:?}");
        repo.ok(&["rebase", "--continue"]);
        assert!(!repo.state("CHERRY_PICK_HEAD"));
        assert_eq!(repo.subjects("up..topic"), ["more"], "{flags:?}");
    }
    let (_, repo) = run(&["--empty=stop"]);
    repo.ok(&["commit", "--allow-empty", "--no-edit"]);
    repo.ok(&["rebase", "--continue"]);
    assert_eq!(repo.subjects("up..topic"), ["more", "direct"]);
    assert_eq!(run(&["--empty=bogus"]).0, 128);
}

#[test]
fn skip_refuses_a_stop_of_the_other_command() {
    let repo = Repo::new();
    repo.commit("f", "9\n", "ours");
    assert_eq!(repo.code(&["revert", "side~2"]), 1);
    assert!(repo.state("REVERT_HEAD"));
    assert_eq!(repo.code(&["cherry-pick", "--skip"]), 128);
    assert!(repo.state("REVERT_HEAD"));

    let repo = Repo::new();
    repo.commit("f", "9\n", "ours");
    assert_eq!(repo.code(&["cherry-pick", "side~2"]), 1);
    assert_eq!(repo.code(&["revert", "--skip"]), 128);
    assert!(repo.state("CHERRY_PICK_HEAD"));
}

#[test]
fn rebase_no_keep_empty_drops_the_commits_that_started_empty() {
    let run = |flags: &[&str]| {
        let repo = Repo::new();
        repo.ok(&["switch", "side"]);
        let args = [&["rebase"][..], flags, &["main"]].concat();
        repo.ok(&args);
        repo.subjects("main..side")
    };
    assert_eq!(run(&[]), ["after", "was-empty"]);
    for flags in [
        &["--no-keep-empty"][..],
        &["--keep-empty", "--no-keep-empty"],
    ] {
        assert_eq!(run(flags), ["after"], "{flags:?}");
    }
    assert_eq!(
        run(&["--no-keep-empty", "--keep-empty"]),
        ["after", "was-empty"]
    );
    assert_eq!(run(&["--no-keep-empty", "--exec", "true"]), ["after"]);

    // A merge that changes nothing against its first parent goes too, and a branch left with nothing moves to the base.
    let repo = Repo::new();
    repo.ok(&["switch", "-c", "t", "main~1"]);
    repo.commit("g", "1\n", "topic");
    repo.ok(&["switch", "-c", "s", "main~1"]);
    repo.ok(&["commit", "--allow-empty", "-m", "nothing"]);
    repo.ok(&["switch", "t"]);
    repo.ok(&["merge", "--no-ff", "-m", "empty-merge", "s"]);
    repo.ok(&["rebase", "--rebase-merges", "--no-keep-empty", "main"]);
    assert_eq!(repo.subjects("main..t"), ["topic"]);
    repo.ok(&["switch", "-c", "only", "main~1"]);
    repo.ok(&["commit", "--allow-empty", "-m", "nothing"]);
    repo.ok(&["rebase", "--no-keep-empty", "main"]);
    assert_eq!(repo.subjects("main..only"), Vec::<String>::new());
    assert_eq!(repo.subjects("only..main"), Vec::<String>::new());

    // A root with an empty tree started empty too.
    for flags in [&[][..], &["--rebase-merges"]] {
        let repo = Repo::new();
        repo.ok(&["switch", "--orphan", "fresh"]);
        repo.ok(&["commit", "--allow-empty", "-m", "root"]);
        repo.commit("r", "1\n", "one");
        let args = [&["rebase", "--root", "--no-keep-empty"][..], flags].concat();
        repo.ok(&args);
        assert_eq!(repo.subjects("fresh"), ["one"], "{flags:?}");
    }
}

/// The facts git 2.43 reports on the same history at each kind of stop.
#[test]
fn status_reports_a_rebase_in_progress() {
    let has = |text: &str, parts: &[&str]| {
        for part in parts {
            assert!(text.contains(part), "{part:?} not in:\n{text}");
        }
    };
    let repo = Repo::new();
    repo.ok(&["switch", "side"]);
    repo.commit("f", "3\n", "clash");
    repo.commit("h", "4\n", "last");
    repo.ok(&["switch", "main"]);
    repo.commit("f", "9\n", "onmain");
    repo.ok(&["switch", "side"]);
    let onto = repo.ok(&["rev-parse", "--short", "main"]);
    let onto = onto.trim();
    assert_eq!(repo.code(&["rebase", "main"]), 1);
    let text = repo.ok(&["status"]);
    has(
        &text,
        &[
            &format!("interactive rebase in progress; onto {onto}\n"),
            "(3 commands done)",
            " clash\n",
            "(1 remaining command)",
            " last\n",
            &format!("rebasing branch 'side' on '{onto}'"),
            "fix conflicts",
        ],
    );
    assert!(!text.contains("HEAD detached"), "{text}");
    // With HEAD on a branch, the header is left out.
    let head = repo.dir.join(".git/HEAD");
    let detached = fs::read(&head).unwrap();
    fs::write(&head, "ref: refs/heads/main\n").unwrap();
    let named = repo.ok(&["status"]);
    has(&named, &["On branch main\nLast commands done"]);
    assert!(!named.contains("rebase in progress"), "{named}");
    fs::write(&head, detached).unwrap();
    has(
        &repo.ok(&["status", "-sb"]),
        &["## HEAD (no branch)\nUU f\n"],
    );
    fs::write(repo.dir.join("f"), "r\n").unwrap();
    repo.ok(&["add", "f"]);
    has(&repo.ok(&["status"]), &["all conflicts fixed"]);
    repo.ok(&["rebase", "--abort"]);
    assert!(!repo.ok(&["status"]).contains("rebas"));

    assert_eq!(repo.code(&["rebase", "-f", "-x", "false", "HEAD~1"]), 1);
    has(
        &repo.ok(&["status"]),
        &["editing a commit while rebasing branch 'side'"],
    );
    repo.ok(&["reset", "HEAD~1"]);
    fs::write(repo.dir.join("f"), "split\n").unwrap();
    repo.ok(&["rebase", "--quit"]);
    assert!(!repo.ok(&["status"]).contains("rebas"));
}
