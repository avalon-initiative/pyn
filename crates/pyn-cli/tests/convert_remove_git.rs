//! `pyn convert --home pyn --remove-git`, and moving that `.git` aside on the way back. The repositories are made by
//! pyn itself.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Output;

use pyn_core::ObjectBackend;
use pyn_gitwork::Repo;
use pyn_object::{Algorithm, Kind, ObjectId, hash_object};

use crate::common::{Env, start_empty};

const NEW: &str = "alice/moved";
const CONVERT: [&str; 8] = [
    "--repo",
    NEW,
    "convert",
    "--home",
    "pyn",
    "--default-branch",
    "main",
    "--yes",
];
const FIRST: &[u8] = b"first version\n";

fn pyn(env: &Env, dir: &Path, args: &[&str]) -> String {
    env.ok(dir, "alice", args)
}

fn save(env: &Env, dir: &Path, path: &str, bytes: &[u8]) {
    let file = dir.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, bytes).unwrap();
    pyn(env, dir, &["add", path]);
    pyn(env, dir, &["commit", "-q", "-m", path]);
}

/// Two branches, a file with an earlier version, a lightweight and an annotated tag.
fn fixture(env: &Env, name: &str, format: &str) -> PathBuf {
    let dir = env.dir(name);
    pyn(
        env,
        &dir,
        &[
            "init-git",
            "-q",
            "-b",
            "main",
            &format!("--object-format={format}"),
        ],
    );
    let config = dir.join(".git/config");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("[user]\n\tname = Ann\n\temail = ann@example.com\n");
    std::fs::write(config, text).unwrap();
    save(env, &dir, "src/a.txt", FIRST);
    pyn(env, &dir, &["tag", "v1"]);
    pyn(env, &dir, &["switch", "-q", "-c", "feature"]);
    save(env, &dir, "src/f.txt", b"feature\n");
    pyn(env, &dir, &["switch", "-q", "main"]);
    save(env, &dir, "src/a.txt", b"second version\n");
    pyn(env, &dir, &["tag", "-a", "-m", "the second", "v2"]);
    dir
}

fn convert(env: &Env, dir: &Path, extra: &[&str]) -> Output {
    env.run(dir, "alice", &[&CONVERT[..], extra].concat())
}

fn remove(env: &Env, dir: &Path) -> Output {
    convert(env, dir, &["--remove-git"])
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            if e.file_type().unwrap().is_dir() {
                stack.push(e.path());
            } else {
                out.insert(e.path(), std::fs::read(e.path()).unwrap_or_default());
            }
        }
    }
    out
}

/// Every branch and tag with the ids under it.
fn refs(dir: &Path) -> Vec<(String, ObjectId)> {
    let repo = Repo::open(&dir.join(".git"), Some(dir), None).unwrap();
    repo.refs().list("refs/").unwrap()
}

fn status(env: &Env, route: &str) -> u16 {
    reqwest::blocking::Client::new()
        .get(format!("{}{route}", env.url))
        .header("x-pyn-user", "alice")
        .send()
        .unwrap()
        .status()
        .as_u16()
}

#[test]
fn git_is_deleted_after_the_server_gave_everything_back_and_returns_from_there() {
    let env = start_empty();
    let dir = fixture(&env, "w", "sha256");
    let before = refs(&dir);
    std::fs::write(dir.join("notes.txt"), "untracked\n").unwrap();
    let out = remove(&env, &dir);
    assert!(out.status.success(), "{}", text(&out));
    assert!(std::fs::symlink_metadata(dir.join(".git")).is_err());
    assert!(
        text(&out).contains("the git configuration"),
        "{}",
        text(&out)
    );
    assert_eq!(
        std::fs::read(dir.join("notes.txt")).unwrap(),
        b"untracked\n"
    );
    let left = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(".git."))
        .count();
    assert_eq!(left, 0);

    pyn(&env, &dir, &["convert", "--home", "git", "--yes"]);
    let after: BTreeMap<String, ObjectId> = refs(&dir).into_iter().collect();
    for (name, id) in before {
        // the server's policy commits sit on the default branch, and it keeps no tagger
        if name == "refs/heads/feature" || name == "refs/tags/v1" {
            assert_eq!(after[&name], id, "{name}");
        } else {
            assert!(after.contains_key(&name), "{name}");
        }
    }
}

/// The run is refused before the repository is created, and `.git` is as it was.
fn refused(env: &Env, dir: &Path, fix: &str) {
    let before = snapshot(&dir.join(".git"));
    let out = remove(env, dir);
    assert_eq!(out.status.code(), Some(128), "{}", text(&out));
    assert!(text(&out).contains(fix), "{fix}: {}", text(&out));
    assert_eq!(status(env, &format!("/v1/repos/{NEW}/branches")), 404);
    assert_eq!(snapshot(&dir.join(".git")), before, "{fix}");
}

#[test]
fn work_that_the_server_would_not_get_is_refused_with_the_fix() {
    let env = start_empty();

    let dir = fixture(&env, "stash", "sha1");
    std::fs::write(dir.join("src/a.txt"), "stashed\n").unwrap();
    pyn(&env, &dir, &["stash", "-q"]);
    refused(&env, &dir, "pyn stash");

    let dir = fixture(&env, "staged", "sha1");
    std::fs::write(dir.join("src/a.txt"), "staged\n").unwrap();
    pyn(&env, &dir, &["add", "src/a.txt"]);
    refused(&env, &dir, "pyn restore --staged");

    let dir = fixture(&env, "linked", "sha1");
    let other = env.dir("linked-other");
    pyn(
        &env,
        &dir,
        &["worktree", "add", other.to_str().unwrap(), "feature"],
    );
    refused(&env, &dir, "pyn worktree remove");

    for (name, file, fix) in [
        ("modules", ".git/modules/lib/HEAD", ".git/modules"),
        ("lfs", ".git/lfs/objects/aa/bb/aabb", "LFS files"),
        ("notes", ".git/refs/notes/commits", "refs/notes/commits"),
    ] {
        let dir = fixture(&env, name, "sha1");
        let tip = std::fs::read(dir.join(".git/refs/heads/main")).unwrap();
        std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
        std::fs::write(dir.join(file), tip).unwrap();
        refused(&env, &dir, fix);
    }

    let dir = fixture(&env, "left", "sha1");
    let repo = Repo::open(&dir.join(".git"), Some(&dir), None).unwrap();
    let blob = repo.objects().write(Kind::Blob, b"alone\n").unwrap();
    repo.refs().update("refs/tags/on-a-file", &blob).unwrap();
    drop(repo);
    refused(&env, &dir, "Delete or rename them");
}

/// A `.git` file, and on unix a link, is not deleted through.
#[test]
fn a_git_that_is_not_a_folder_is_refused() {
    let env = start_empty();
    let dir = fixture(&env, "file", "sha1");
    let kept = env.dir("kept").join("git");
    std::fs::rename(dir.join(".git"), &kept).unwrap();
    std::fs::write(dir.join(".git"), format!("gitdir: {}\n", kept.display())).unwrap();
    let before = snapshot(&kept);
    let out = remove(&env, &dir);
    assert_eq!(out.status.code(), Some(128), "{}", text(&out));
    assert!(
        text(&out).contains("not a folder of its own"),
        "{}",
        text(&out)
    );
    assert_eq!(snapshot(&kept), before);

    #[cfg(unix)]
    {
        std::fs::remove_file(dir.join(".git")).unwrap();
        std::os::unix::fs::symlink(&kept, dir.join(".git")).unwrap();
        let out = remove(&env, &dir);
        assert_eq!(out.status.code(), Some(128), "{}", text(&out));
        assert_eq!(snapshot(&kept), before);
    }
}

/// Writes an annotated tag, or a commit on `main`, carrying a signature block.
fn sign(dir: &Path, tag: bool) {
    let repo = Repo::open(&dir.join(".git"), Some(dir), None).unwrap();
    let tip = repo.refs().resolve("refs/heads/main").unwrap().unwrap();
    let tree = repo.commit(&tip).unwrap().tree;
    let who = "Ann <ann@example.com> 1700000000 +0000";
    let block = "-----BEGIN PGP SIGNATURE-----\n c2ln\n -----END PGP SIGNATURE-----";
    if tag {
        let body = format!(
            "object {}\ntype commit\ntag signed\ntagger {who}\n\nsigned\n{}\n",
            tip.to_hex(),
            block.replace("\n ", "\n")
        );
        let id = repo.objects().write(Kind::Tag, body.as_bytes()).unwrap();
        repo.refs().update("refs/tags/signed", &id).unwrap();
    } else {
        let body = format!(
            "tree {}\nparent {}\nauthor {who}\ncommitter {who}\ngpgsig {block}\n\nsigned\n",
            tree.to_hex(),
            tip.to_hex()
        );
        let id = repo.objects().write(Kind::Commit, body.as_bytes()).unwrap();
        repo.refs().update("refs/heads/main", &id).unwrap();
    }
}

#[test]
fn yes_does_not_answer_for_signatures_that_would_be_lost() {
    let env = start_empty();
    for (name, tag) in [("commit", false), ("tag", true)] {
        let dir = fixture(&env, name, "sha1");
        sign(&dir, tag);
        refused(&env, &dir, "does not answer for signatures");
    }
}

/// The run moved the history but did not delete `.git`.
fn kept(dir: &Path, out: &Output) {
    assert!(!out.status.success(), "{}", text(out));
    assert!(text(out).contains("`.git` was kept"), "{}", text(out));
    assert!(dir.join(".git/HEAD").is_file());
    assert!(dir.join(".pyn/local_only/state/files.toml").is_file());
}

/// Runs the conversion, stopping at the tags (after the push, before anything is read back) to run `meanwhile`.
fn during(env: &Env, dir: &Path, meanwhile: impl FnOnce()) -> Output {
    env.front.hold("/tags");
    std::thread::scope(|scope| {
        let run = scope.spawn(|| remove(env, dir));
        env.front.wait_held();
        meanwhile();
        env.front.let_go();
        run.join().unwrap()
    })
}

/// Deletes a file's content from the server's storage, leaving what refers to it.
fn lose(env: &Env, bytes: &[u8]) {
    let id = hash_object(Algorithm::Sha256, Kind::Blob, bytes).unwrap();
    env.block_on(async {
        let page = env.objects.list_all(None, 10_000).await.unwrap();
        let (space, _) = page
            .keys
            .iter()
            .find(|(_, k)| k.name() == id.to_hex())
            .expect("the content is stored");
        assert!(env.objects.store(space).delete(&id).await.unwrap());
    });
}

#[test]
fn content_the_server_lists_but_no_longer_stores_keeps_git() {
    let env = start_empty();
    let dir = fixture(&env, "w", "sha256");
    let out = during(&env, &dir, || lose(&env, FIRST));
    kept(&dir, &out);
}

#[test]
fn a_ref_that_changes_during_the_run_keeps_git() {
    let env = start_empty();
    let dir = fixture(&env, "w", "sha256");
    let out = during(&env, &dir, || {
        let repo = Repo::open(&dir.join(".git"), Some(&dir), None).unwrap();
        let tip = repo.refs().resolve("refs/heads/main").unwrap().unwrap();
        repo.refs().update("refs/heads/late", &tip).unwrap();
    });
    kept(&dir, &out);
    assert!(text(&out).contains("changed while"), "{}", text(&out));
}

#[test]
fn a_tag_the_server_refuses_keeps_git() {
    let env = start_empty();
    let dir = fixture(&env, "w", "sha256");
    env.front.fail("/tags", 0, 100);
    let out = remove(&env, &dir);
    kept(&dir, &out);
}

#[test]
fn converting_back_moves_the_old_git_aside_under_a_free_name() {
    let env = start_empty();
    let dir = fixture(&env, "w", "sha256");
    assert!(convert(&env, &dir, &[]).status.success());
    std::fs::create_dir(dir.join(".git.before-pyn")).unwrap();
    let old = snapshot(&dir.join(".git"));
    let out = env.run(&dir, "alice", &["convert", "--home", "git", "--yes"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains(".git.before-pyn-2"), "{}", text(&out));
    let aside = dir.join(".git.before-pyn-2");
    let moved: BTreeMap<PathBuf, Vec<u8>> = snapshot(&aside)
        .into_iter()
        .map(|(p, b)| (dir.join(".git").join(p.strip_prefix(&aside).unwrap()), b))
        .collect();
    assert_eq!(moved, old);
    assert_eq!(snapshot(&dir.join(".git.before-pyn")).len(), 0);
    assert_eq!(pyn(&env, &dir, &["status", "--short"]), "");
}

#[test]
fn a_failure_after_the_old_git_moved_puts_it_back() {
    let env = start_empty();
    let dir = fixture(&env, "w", "sha256");
    assert!(convert(&env, &dir, &[]).status.success());
    let old = snapshot(&dir.join(".git"));
    let out = env.run_with_vars(
        &dir,
        "alice",
        &["convert", "--home", "git", "--yes"],
        "UTC",
        &[("PYN_TEST_CONVERT", "fail-finish")],
    );
    assert!(!out.status.success(), "{}", text(&out));
    assert_eq!(snapshot(&dir.join(".git")), old);
    assert!(std::fs::symlink_metadata(dir.join(".git.before-pyn")).is_err());
    assert!(dir.join(".pyn/local_only/state/files.toml").is_file());
}

#[test]
fn a_git_with_submodule_repositories_is_not_moved_aside() {
    let env = start_empty();
    let dir = fixture(&env, "w", "sha256");
    assert!(convert(&env, &dir, &[]).status.success());
    std::fs::create_dir_all(dir.join(".git/modules/lib")).unwrap();
    std::fs::write(dir.join(".git/modules/lib/HEAD"), "x\n").unwrap();
    let out = env.run(&dir, "alice", &["convert", "--home", "git", "--yes"]);
    assert_eq!(out.status.code(), Some(128), "{}", text(&out));
    assert!(std::fs::symlink_metadata(dir.join(".git.before-pyn")).is_err());
}
