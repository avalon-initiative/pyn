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
    // what pyn's own upkeep leaves in `.git` is known
    pyn(&env, &dir, &["gc", "-q"]);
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

/// An object written into the repository of `dir`.
fn object(dir: &Path, kind: Kind, body: &str) -> ObjectId {
    let repo = Repo::open(&dir.join(".git"), Some(dir), None).unwrap();
    repo.objects().write(kind, body.as_bytes()).unwrap()
}

fn point(dir: &Path, name: &str, id: &ObjectId) {
    let repo = Repo::open(&dir.join(".git"), Some(dir), None).unwrap();
    repo.refs().update(name, id).unwrap();
}

#[test]
fn the_git_of_another_repository_is_never_deleted() {
    let env = start_empty();
    let dir = fixture(&env, "w", "sha256");
    let other = fixture(&env, "other", "sha256");
    let config = dir.join(".git/config");
    let mut text = std::fs::read_to_string(&config).unwrap();
    // a backslash is an escape in a config value
    let path = other.display().to_string().replace('\\', "/");
    text.push_str(&format!("[core]\n\tworktree = {path}\n"));
    std::fs::write(config, text).unwrap();
    let theirs = snapshot(&other.join(".git"));
    refused(&env, &dir, "core.worktree");
    assert_eq!(snapshot(&other.join(".git")), theirs);
}

#[test]
fn what_is_not_known_to_be_git_s_is_refused() {
    let env = start_empty();
    for (name, file) in [
        ("annex", "annex/objects/aa/key"),
        ("crypt", "git-crypt/keys/default"),
        ("objects", "objects/annex/key"),
        ("info", "info/mine"),
        ("logs", "logs/mine"),
        ("lfs", "lfs/mine"),
        ("lock", "index.lock"),
        ("branches", "branches/old"),
        ("remotes", "remotes/origin"),
        ("gclog", "gc.log/mine"),
        ("desktop", "desktop.ini/mine"),
        ("shared", "sharedindex.0a/mine"),
    ] {
        let dir = fixture(&env, name, "sha1");
        let path = dir.join(".git").join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "kept\n").unwrap();
        refused(&env, &dir, file.split('/').next().unwrap());
    }
}

#[test]
fn only_git_s_own_sample_hooks_go_unmentioned() {
    let env = start_empty();
    let dir = fixture(&env, "w", "sha256");
    let hooks = dir.join(".git/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    std::fs::write(hooks.join("pre-commit.sample"), "x\n").unwrap();
    std::fs::write(hooks.join("deploy.sample"), "x\n").unwrap();
    let out = remove(&env, &dir);
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("deploy.sample"), "{}", text(&out));
    assert!(!text(&out).contains("pre-commit.sample"), "{}", text(&out));
}

#[test]
fn a_pyn_dir_inside_git_is_refused() {
    let env = start_empty();
    let dir = fixture(&env, "w", "sha256");
    let inside = dir.join(".git/hooks/../pyn-state");
    let args = [&CONVERT[..], &["--remove-git"]].concat();
    let vars = [("PYN_DIR", inside.to_str().unwrap())];
    let out = env.run_with_vars(&dir, "alice", &args, "UTC", &vars);
    assert_eq!(out.status.code(), Some(128), "{}", text(&out));
    assert!(text(&out).contains("PYN_DIR"), "{}", text(&out));
    assert!(dir.join(".git/HEAD").is_file());
    assert_eq!(status(&env, &format!("/v1/repos/{NEW}/branches")), 404);
}

/// A tag `outer` on a signed tag on the tip of `main`.
fn nest(dir: &Path) {
    sign(dir, true);
    let inner = refs(dir)
        .into_iter()
        .find(|(n, _)| n == "refs/tags/signed")
        .unwrap()
        .1;
    let body = format!(
        "object {}\ntype tag\ntag outer\ntagger Ann <ann@example.com> 1700000000 +0000\n\nouter\n",
        inner.to_hex()
    );
    let id = object(dir, Kind::Tag, &body);
    point(dir, "refs/tags/outer", &id);
    std::fs::remove_file(dir.join(".git/refs/tags/signed")).unwrap();
}

#[test]
fn a_tag_of_a_tag_keeps_git_and_its_signatures_are_counted() {
    let env = start_empty();
    let dir = fixture(&env, "w", "sha256");
    nest(&dir);
    refused(&env, &dir, "tags of tags");
    let out = convert(&env, &dir, &[]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("the signatures (1)"), "{}", text(&out));
}

#[test]
fn yes_does_not_answer_for_commits_only_the_reflog_or_a_remote_holds() {
    let env = start_empty();

    let dir = fixture(&env, "amended", "sha1");
    let old = refs(&dir).into_iter().find(|(n, _)| n == "refs/heads/main");
    let old = old.unwrap().1.to_hex();
    pyn(&env, &dir, &["commit", "-q", "--amend", "-m", "again"]);
    refused(&env, &dir, &old[..7]);

    let dir = fixture(&env, "remote", "sha1");
    let repo = Repo::open(&dir.join(".git"), Some(&dir), None).unwrap();
    let tip = repo.refs().resolve("refs/heads/main").unwrap().unwrap();
    let tree = repo.commit(&tip).unwrap().tree;
    drop(repo);
    let who = "Ann <ann@example.com> 1700000000 +0000";
    let body = format!(
        "tree {}\nparent {}\nauthor {who}\ncommitter {who}\n\ntheirs\n",
        tree.to_hex(),
        tip.to_hex()
    );
    let theirs = object(&dir, Kind::Commit, &body);
    point(&dir, "refs/remotes/origin/gone", &theirs);
    refused(&env, &dir, &theirs.to_hex()[..7]);
}

#[test]
fn an_old_git_left_by_a_stopped_run_is_hidden() {
    let env = start_empty();
    let dir = fixture(&env, "w", "sha256");
    assert!(convert(&env, &dir, &[]).status.success());
    // as a run stopped between the two renames leaves it
    std::fs::rename(dir.join(".git"), dir.join(".git.before-pyn")).unwrap();
    let out = env.run(&dir, "alice", &["convert", "--home", "git", "--yes"]);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(pyn(&env, &dir, &["status", "--short"]), "");
}

#[test]
fn a_run_stopped_between_the_renames_shows_neither_folder() {
    let env = start_empty();
    let dir = fixture(&env, "w", "sha256");
    assert!(convert(&env, &dir, &[]).status.success());
    let out = env.run_with_vars(
        &dir,
        "alice",
        &["convert", "--home", "git", "--yes"],
        "UTC",
        &[("PYN_TEST_CONVERT", "stop-between")],
    );
    assert!(!out.status.success(), "{}", text(&out));
    assert!(std::fs::symlink_metadata(dir.join(".git")).is_err());
    assert!(dir.join(".git.before-pyn/HEAD").is_file());
    assert!(dir.join(".git.pyn-convert/HEAD").is_file());
    let clean = pyn(&env, &dir, &["status"]);
    assert!(!clean.contains(".git."), "{clean}");
    pyn(&env, &dir, &["add", "."]);
    let added = pyn(&env, &dir, &["status"]);
    assert!(!added.contains(".git."), "{added}");
}

#[cfg(unix)]
#[test]
fn a_git_that_cannot_be_deleted_is_a_failure() {
    use std::os::unix::fs::PermissionsExt;
    let env = start_empty();
    let dir = fixture(&env, "w", "sha256");
    let stuck = dir.join(".git/hooks/stuck");
    std::fs::create_dir_all(&stuck).unwrap();
    std::fs::write(stuck.join("file"), "x").unwrap();
    std::fs::set_permissions(&stuck, std::fs::Permissions::from_mode(0o555)).unwrap();
    let out = remove(&env, &dir);
    let left = dir.join(".git.pyn-remove/hooks/stuck");
    std::fs::set_permissions(&left, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!out.status.success(), "{}", text(&out));
    assert!(text(&out).contains("by hand"), "{}", text(&out));
    assert!(!text(&out).contains("deleted .git"), "{}", text(&out));
}
