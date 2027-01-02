//! `pyn convert --home git`: moves a pyn server workspace to a git home with its history (decision #574).
//! The new `.git` is built beside the target and renamed into place only when complete.

use std::collections::{BTreeMap, HashSet};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Args, ValueEnum};
use pyn_git::Expect;
use pyn_git::{ConfigFile, Index, IndexEntry};
use pyn_gitwork::Repo;
use pyn_object::{Commit, FileMode, Kind, ObjectId, Tag, hash_object, parse_tree};
use pyn_proto as api;

use super::GitHome;
use super::convert_remove::{free_name, holds};
use super::convert_tags;
use super::restore_ignore;
use super::stage::{raw_mode, stat_fields};
use crate::backend::Backend;
use crate::branch;
use crate::local_store::{ALGORITHM, LocalStore, parse_id};
use crate::local_sync::verified;
use crate::merging;
use crate::paging::Pager;
use crate::workspace::Workspace;

const TEMP: &str = ".git.pyn-convert";
const OLD_GIT: &str = ".git.before-pyn";
/// What this conversion reads, writes or removes under `.pyn`, and whether it is a folder.
const OWN_PATHS: [(&str, bool); 6] = [
    ("", true),
    ("local_only", true),
    ("local_only/config.toml", false),
    ("local_only/repo.toml", false),
    ("local_only/state", true),
    ("local_only/store", true),
];
const MAX_PAGES: usize = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Home {
    Git,
    Pyn,
}

/// Options of `pyn convert`.
#[derive(Debug, Args, Default, PartialEq, Eq)]
pub struct ConvertArgs {
    /// Move the repository to this home, keeping its history: `git` from a pyn server workspace, `pyn` from a git
    /// repository to the server named by `--server` and `--repo`.
    #[arg(long, value_enum)]
    pub home: Option<Home>,
    /// Do not ask for confirmation before `--home git` or `--home pyn` converts.
    #[arg(short = 'y', long)]
    pub yes: bool,
    /// With `--home pyn`: make paths matching this glob exclusive in the starter policy (repeatable).
    #[arg(long, value_name = "GLOB", requires = "home")]
    pub exclusive: Vec<String>,
    /// With `--home pyn`: the repository's default branch, a local one or one fetched from the remote. Asked for on a
    /// terminal when omitted, and required without one.
    #[arg(long, value_name = "BRANCH", requires = "home")]
    pub default_branch: Option<String>,
    /// With `--default-branch`: rename this local branch to it, making a default branch that does not exist yet.
    #[arg(long, value_name = "BRANCH", requires = "default_branch")]
    pub default_from: Option<String>,
    /// With `--home pyn`: delete `.git` once everything it holds has been read back from the server; asks first.
    #[arg(long, requires = "home")]
    pub remove_git: bool,
}

/// Removes the temporary directory unless the conversion finished.
struct Cleanup(PathBuf, bool);

impl Drop for Cleanup {
    fn drop(&mut self) {
        if !self.1 {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

pub(super) fn fatal(message: &str) -> ! {
    eprintln!("fatal: {message}");
    crate::workspace_lock::exit(128);
}

/// The name the `.git` already there is renamed to; stops when it is not one that can be moved.
fn aside_for(ws: &Workspace) -> Result<Option<String>> {
    let git_dir = ws.root.join(".git");
    let Ok(found) = std::fs::symlink_metadata(&git_dir) else {
        return Ok(None);
    };
    if !found.is_dir() || holds(&git_dir.join("worktrees"))? || holds(&git_dir.join("modules"))? {
        fatal(&format!(
            "{} already exists; this folder is a git repository too, and one with linked work trees, submodules or a \
             `.git` that is not a folder is not moved aside. Nothing was changed",
            git_dir.display()
        ));
    }
    Ok(Some(free_name(&ws.root, OLD_GIT)))
}

fn has_old_git(root: &Path) -> Result<bool> {
    for entry in std::fs::read_dir(root).with_context(|| format!("reading {}", root.display()))? {
        let name = entry?.file_name();
        if name.to_string_lossy().starts_with(OLD_GIT) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The personal ignore file with the folders a stopped run leaves, put back as it was when dropped.
struct Hidden {
    path: PathBuf,
    /// Where the file or link that was there waits.
    kept: Option<PathBuf>,
}

impl Drop for Hidden {
    fn drop(&mut self) {
        let put_back = match &self.kept {
            Some(kept) => crate::platform::replace_file(kept, &self.path),
            None => std::fs::remove_file(&self.path),
        };
        if let Err(e) = put_back {
            eprintln!("warning: could not restore {}: {e}", self.path.display());
        }
    }
}

fn hide_leftovers(ws: &Workspace) -> Result<Option<Hidden>> {
    let path = ws.dir.join("local_only/ignore");
    if path.is_dir() {
        return Ok(None);
    }
    let mut text = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let had = text.len();
    for line in [format!("/{OLD_GIT}*/"), format!("/{TEMP}/")] {
        if !text.split(|b| *b == b'\n').any(|l| l == line.as_bytes()) {
            if !text.is_empty() && !text.ends_with(b"\n") {
                text.push(b'\n');
            }
            text.extend_from_slice(format!("{line}\n").as_bytes());
        }
    }
    if text.len() == had {
        return Ok(None);
    }
    let kept = if std::fs::symlink_metadata(&path).is_ok() {
        let kept = path.with_extension("before-convert");
        crate::platform::replace_file(&path, &kept)
            .with_context(|| format!("renaming {}", path.display()))?;
        Some(kept)
    } else {
        None
    };
    let hidden = Hidden { path, kept };
    crate::workspace::write_replacing_link(&hidden.path, &text)?;
    Ok(Some(hidden))
}

fn confirm(ws: &Workspace, aside: Option<&str>, yes: bool) {
    if let Some(name) = aside {
        eprintln!(
            "The `.git` that is there now is kept: it is renamed to `{name}` and hidden in .git/info/exclude."
        );
    }
    eprintln!(
        "This turns the pyn server workspace at {} into a git repository with the full history of every branch\n\
         (commits, authors, committers, times, parents, messages, signatures, trees and files). Object ids stay\n\
         SHA-256, as on the server, so signatures stay valid. The server is not changed.\n\
         What is lost: locks (a lock held on the server stays there and no longer applies here), revision numbers,\n\
         the shared and exclusive modes (`.pyn/pyn.toml` stays as local state a git repository ignores), changes\n\
         staged with `pyn add`, and the record of which revision each file is at. Files on disk are left as they\n\
         are; changes not yet committed show as git changes. The `.pyn/ignore` rules go to a new `.gitignore`\n\
         (to `.git/info/exclude` if there is one already), and the personal ones to `.git/info/exclude`.\n\
         The server's tags come along, and stay on the server too. One with a message becomes an annotated tag, made by\n\
         the account and at the time that the server has for it.",
        ws.root.display()
    );
    if yes {
        return;
    }
    if !std::io::stdin().is_terminal() {
        fatal(
            "`pyn convert --home git` needs confirmation but there is no terminal to ask on; pass --yes",
        );
    }
    eprint!("Continue? [y/N] ");
    let mut answer = String::new();
    let _ = std::io::stdin().read_line(&mut answer);
    if !matches!(answer.trim(), "y" | "Y" | "yes" | "Yes") {
        eprintln!("aborted; nothing was changed");
        crate::workspace_lock::exit(1);
    }
}

fn reach(repo: &Repo, from: &[ObjectId]) -> Result<HashSet<ObjectId>> {
    let mut known = HashSet::new();
    let mut queue = from.to_vec();
    while let Some(id) = queue.pop() {
        if known.insert(id) {
            queue.extend(repo.commit(&id)?.parents);
        }
    }
    Ok(known)
}

fn read_commit(body: &[u8], id: &ObjectId) -> Result<Commit> {
    Ok(Commit::parse_lenient(ALGORITHM, body)
        .with_context(|| format!("commit {id} cannot be read"))?
        .object)
}

/// Fetches every branch through the fetch route; returns the branch heads.
fn fetch_all(backend: &dyn Backend, target: &Repo) -> Result<BTreeMap<String, ObjectId>> {
    let objects = target.objects();
    let mut heads: BTreeMap<String, ObjectId> = BTreeMap::new();
    let mut pager = Pager::new("fetch");
    for _ in 0..MAX_PAGES {
        let page = backend.fetch_page(&api::FetchRequest {
            branches: Vec::new(),
            haves: Vec::new(),
            cursor: pager.cursor().map(str::to_string),
            limit: None,
        })?;
        for r in &page.refs {
            if let Some(head) = &r.head {
                heads.entry(r.branch.clone()).or_insert(parse_id(head)?);
            }
        }
        let mut checked = Vec::new();
        for c in &page.commits {
            let (id, body) = verified(Kind::Commit, &c.id, &c.data)?;
            let trees = c
                .trees
                .iter()
                .map(|t| verified(Kind::Tree, &t.id, &t.data))
                .collect::<Result<Vec<_>>>()?;
            checked.push((id, body, trees));
        }
        for (id, body, trees) in checked {
            for (_, bytes) in trees {
                objects.write(Kind::Tree, &bytes)?;
            }
            let record = read_commit(&body, &id)?;
            if !objects.contains(&record.tree)? {
                bail!("commit {id} came without its tree {}", record.tree);
            }
            if let Some(p) = record
                .parents
                .iter()
                .find(|p| !objects.contains(p).unwrap_or(false))
            {
                bail!("commit {id} came without its parent {p}");
            }
            objects.write(Kind::Commit, &body)?;
        }
        if !pager.advance(page.commits.len(), page.next)? {
            for (branch, head) in &heads {
                if !objects.contains(head)? {
                    bail!(
                        "the server's head {head} of '{branch}' was not among the commits it sent"
                    );
                }
            }
            return Ok(heads);
        }
    }
    bail!("the server sent more than {MAX_PAGES} pages in one fetch; refusing to continue")
}

/// Copies a tree and its subtrees from `from` into `to`; blobs are not copied.
fn copy_tree(from: &Repo, to: &Repo, id: &ObjectId) -> Result<()> {
    let mut stack = vec![*id];
    while let Some(id) = stack.pop() {
        if to.objects().contains(&id)? {
            continue;
        }
        let object = from.objects().read(&id)?;
        for e in parse_tree(ALGORITHM, &object.data)? {
            if e.mode.is_tree() {
                stack.push(e.id);
            }
        }
        to.objects().write(Kind::Tree, &object.data)?;
    }
    Ok(())
}

/// Copies a commit and its missing ancestors, with their trees, from the local store.
fn copy_commits(from: &Repo, to: &Repo, tip: &ObjectId) -> Result<usize> {
    let (mut stack, mut copied) = (vec![*tip], 0);
    while let Some(id) = stack.pop() {
        if to.objects().contains(&id)? {
            continue;
        }
        let object = from.objects().read(&id)?;
        let record = read_commit(&object.data, &id)?;
        copy_tree(from, to, &record.tree)?;
        stack.extend(record.parents.iter().copied());
        to.objects().write(Kind::Commit, &object.data)?;
        copied += 1;
    }
    Ok(copied)
}

struct Plan {
    heads: BTreeMap<String, ObjectId>,
    tags: Vec<(String, ObjectId)>,
    /// The commits the tags lead to, which may be on no branch.
    tagged: Vec<ObjectId>,
    unpublished: Vec<String>,
}

/// Decides each branch's tip from the server and the local store, copying local-only commits and tags in.
fn merge_store(
    store: &LocalStore,
    target: &Repo,
    mut heads: BTreeMap<String, ObjectId>,
    current: &str,
) -> Result<Plan> {
    let from = store.repo();
    let mut unpublished = Vec::new();
    for (name, local) in from.refs().list("refs/heads/")? {
        let branch = name.trim_start_matches("refs/heads/").to_string();
        let copied = copy_commits(from, target, &local)?;
        match heads.get(&branch).copied() {
            None => {
                unpublished.push(format!("{branch} (a local branch, {copied} commits)"));
                heads.insert(branch, local);
            }
            Some(server) if server == local => {}
            Some(server) => {
                if reach(target, &[server])?.contains(&local) {
                    if branch == current {
                        eprintln!(
                            "warning: the workspace's branch '{branch}' is behind the server; the files on disk show as changes against the newer head"
                        );
                    }
                } else if reach(target, &[local])?.contains(&server) {
                    unpublished.push(format!("{branch} ({copied} unpublished local commits)"));
                    heads.insert(branch, local);
                } else {
                    bail!(
                        "branch '{branch}' has local commits and the server has others; run `pyn pull` or `pyn rebase` first. Nothing was changed"
                    );
                }
            }
        }
    }
    let (mut tags, mut tagged) = (Vec::new(), Vec::new());
    for (name, id) in from.refs().list("refs/tags/")? {
        let mut at = id;
        loop {
            let object = from.objects().read(&at)?;
            match object.kind {
                Kind::Tag => {
                    let tag = Tag::parse_lenient(ALGORITHM, &object.data)
                        .with_context(|| format!("tag {name} cannot be read"))?
                        .object;
                    target.objects().write(Kind::Tag, &object.data)?;
                    at = tag.object;
                }
                Kind::Commit => {
                    copy_commits(from, target, &at)?;
                    tagged.push(at);
                    break;
                }
                other => bail!("tag {name} points at a {}, which is not kept", other.name()),
            }
        }
        tags.push((name, id));
    }
    Ok(Plan {
        heads,
        tags,
        tagged,
        unpublished,
    })
}

/// Writes every blob the commits reach that the target lacks, from the local store or the server, verified.
fn fill_blobs(
    backend: &dyn Backend,
    target: &Repo,
    store: Option<&LocalStore>,
    tips: &[ObjectId],
) -> Result<usize> {
    let commits = reach(target, tips)?;
    let (mut seen, mut blobs) = (HashSet::new(), HashSet::new());
    for c in &commits {
        let mut stack = vec![target.commit(c)?.tree];
        while let Some(tree) = stack.pop() {
            if !seen.insert(tree) {
                continue;
            }
            for e in target.tree(&tree)? {
                match e.mode {
                    FileMode::Tree => stack.push(e.id),
                    // The commit of another repository, which this one does not hold.
                    FileMode::Gitlink => {}
                    _ => {
                        blobs.insert(e.id);
                    }
                }
            }
        }
    }
    let mut fetched = 0;
    for id in &blobs {
        if target.objects().contains(id)? {
            continue;
        }
        let kept = store.and_then(|s| s.repo().objects().read_opt(id).ok().flatten());
        let body = match kept {
            Some(o) if o.kind == Kind::Blob => o.data,
            _ => {
                fetched += 1;
                backend.object(&id.to_hex())?
            }
        };
        if hash_object(ALGORITHM, Kind::Blob, &body)? != *id {
            bail!("file content {id} does not match its id; the server's answer is refused");
        }
        target.objects().write(Kind::Blob, &body)?;
    }
    Ok(fetched)
}

/// Writes the index from the HEAD tree; files whose content matches get their stat data, the rest stay modified.
/// A submodule gets its folder where nothing stands, or `commit -a` would drop its entry.
fn write_index(ws: &Workspace, git: &GitHome, head: &ObjectId) -> Result<usize> {
    let tree = git.repo.commit(head)?.tree;
    let files = git
        .repo
        .flatten(Some(&tree), &pyn_gitwork::Pathspec::default())?;
    let root = git.repo.root()?.to_path_buf();
    let mut index = Index::new(2);
    let mut writable = 0;
    for (path, entry) in &files {
        let mut e = IndexEntry::new(path.clone(), raw_mode(entry.mode), entry.id);
        let file = pyn_gitwork::fs_path(&root, path);
        if entry.mode == FileMode::Gitlink
            && std::fs::symlink_metadata(&file).is_err()
            && let Ok(name) = std::str::from_utf8(path)
        {
            // refused below a link or a file, which stays as a change
            let _ = ws.dest_with_parents(&format!("{name}/_"));
        }
        if let Ok(meta) = pyn_gitwork::worktree_meta(&root, path) {
            let same = git
                .repo
                .hash_worktree_entry(path, &file, Some(entry.id))
                .is_ok_and(|(_, id)| id == entry.id);
            if same {
                stat_fields(&mut e, &meta);
            }
            if !meta.file_type().is_symlink()
                && meta.permissions().readonly()
                && crate::workspace::set_read_only(&file, false).is_ok()
            {
                writable += 1;
            }
        }
        index.entries.push(e);
    }
    git.repo.git().write_index(&index)?;
    Ok(writable)
}

/// The branches, tags and stashes of the store, which the conversion takes along.
fn kept_refs(store: Option<&LocalStore>) -> Result<Vec<(String, ObjectId)>> {
    let Some(store) = store else {
        return Ok(Vec::new());
    };
    let refs = store.repo().refs();
    let mut found = refs.list("refs/heads/")?;
    found.extend(refs.list("refs/tags/")?);
    found.extend(
        refs.resolve("refs/stash")?
            .map(|id| ("refs/stash".into(), id)),
    );
    Ok(found)
}

pub fn to_git(backend: &dyn Backend, ws: &Workspace, args: &ConvertArgs) -> Result<()> {
    if args.default_branch.is_some() {
        crate::usage_error("`--default-branch` applies to `--home pyn`");
    }
    if args.remove_git {
        crate::usage_error("`--remove-git` applies to `--home pyn`");
    }
    let git_dir = ws.root.join(".git");
    let aside = aside_for(ws)?;
    if merging::in_progress(ws) {
        fatal(
            "a merge is in progress; conclude it with `pyn commit` or give it up with `pyn merge --abort` first",
        );
    }
    if crate::autostash::exists(ws) {
        fatal(crate::autostash::WAITING);
    }
    if ws.link().is_some() || crate::work_trees::has_linked(ws) {
        fatal(
            "this repository has linked work trees, which the conversion does not carry over; remove them with \
             `pyn worktree remove` first, and run the conversion in the main workspace",
        );
    }
    if let Some(store) = LocalStore::open(ws)
        && !super::stash_list::is_empty(store.repo())?
    {
        fatal(
            "there are stashes, which the conversion does not carry over; put them back with `pyn stash pop` or drop them with \
             `pyn stash clear` first",
        );
    }
    super::to_pyn::refuse_unexpected(&ws.dir, &OWN_PATHS)?;
    confirm(ws, aside.as_deref(), args.yes);
    let mut ignores = restore_ignore::plan(&ws.root, &ws.dir)?;
    // one an interrupted run left is hidden too
    if aside.is_some() || has_old_git(&ws.root)? {
        ignores.hide(&format!("{OLD_GIT}*"));
    }

    // after the plan, which must not carry these lines to the git repository
    let _hidden = hide_leftovers(ws)?;
    let temp = ws.root.join(TEMP);
    let _ = std::fs::remove_dir_all(&temp);
    let mut guard = Cleanup(temp.clone(), false);
    let current = branch::name(Some(ws));
    GitHome::check_branch_name(&current)?;
    pyn_git::init(&temp, false, ALGORITHM, &current)?;
    let target = Repo::open(&temp, None, None)?;

    let store = LocalStore::open(ws);
    let taken = kept_refs(store.as_ref())?;
    // An older pyn does not know the lock that keeps other commands out meanwhile.
    let unmoved = || -> Result<()> {
        if kept_refs(store.as_ref())? != taken {
            bail!("a branch, tag or stash changed while the conversion ran; run it again");
        }
        Ok(())
    };
    let heads = fetch_all(backend, &target)?;
    let plan = match &store {
        Some(s) => merge_store(s, &target, heads, &current)?,
        None => Plan {
            heads,
            tags: Vec::new(),
            tagged: Vec::new(),
            unpublished: Vec::new(),
        },
    };
    let tips: Vec<ObjectId> = plan.heads.values().chain(&plan.tagged).copied().collect();
    let commits = reach(&target, &tips)?;
    let api = backend.pyn_server("convert")?;
    let (shared, mut left) = convert_tags::from_server(api, &target, &commits, &plan.tags)?;
    let downloaded = fill_blobs(backend, &target, store.as_ref(), &tips)?;
    let refs = target.refs();
    for (branch, id) in &plan.heads {
        refs.update(&format!("refs/heads/{branch}"), id)?;
    }
    for (name, id) in &plan.tags {
        refs.update(name, id)?;
    }
    let mut made = plan.tags.len();
    for (name, id) in &shared {
        // a name this disk cannot hold, or already holds under another case, leaves only that tag out
        match refs.update_checked(name, Expect::Absent, id) {
            Ok(()) => made += 1,
            Err(e) => left.add(name.trim_start_matches("refs/tags/"), e.to_string()),
        }
    }
    refs.set_symbolic("HEAD", &format!("refs/heads/{current}"))?;
    drop(target);

    let aside = aside.map(|name| ws.root.join(name));
    if let Some(aside) = &aside {
        if std::fs::symlink_metadata(aside).is_ok() {
            bail!(
                "{} appeared meanwhile; run the conversion again",
                aside.display()
            );
        }
        crate::platform::replace_file(&git_dir, aside)
            .with_context(|| format!("renaming .git to {}", aside.display()))?;
    }
    let put_back = || {
        if let Some(aside) = &aside
            && let Err(e) = crate::platform::replace_file(aside, &git_dir)
        {
            eprintln!(
                "warning: the old .git is still at {}; rename it back by hand: {e}",
                aside.display()
            );
        }
    };
    if cfg!(debug_assertions)
        && std::env::var("PYN_TEST_CONVERT").is_ok_and(|v| v == "stop-between")
    {
        std::process::exit(1);
    }
    if let Err(e) = std::fs::rename(&temp, &git_dir) {
        put_back();
        return Err(e).with_context(|| format!("moving {} into place", temp.display()));
    }
    guard.1 = true;
    let finish = || -> Result<usize> {
        let config = git_dir.join("config");
        let mut file = ConfigFile::lock(&config)?;
        file.set("core", None, "bare", "false")?;
        file.save()?;
        let git = GitHome::open_at(&ws.root)?;
        let writable = match plan.heads.get(&current) {
            Some(head) => write_index(ws, &git, head)?,
            None => 0,
        };
        unmoved()?;
        if cfg!(debug_assertions)
            && std::env::var("PYN_TEST_CONVERT").is_ok_and(|v| v == "fail-finish")
        {
            bail!("asked to fail");
        }
        super::commands::hide_pyn(&git)?;
        ignores.write_exclude(&git_dir)?;
        Ok(writable)
    };
    let writable = match finish() {
        Ok(n) => n,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&git_dir);
            put_back();
            return Err(e.context("the conversion failed; the workspace is as it was"));
        }
    };

    // files.toml makes the folder a pyn workspace, so it goes first: an interrupted conversion then leaves a git repository.
    let local = ws.dir.join("local_only");
    let remove = |path: &Path| {
        if path.exists()
            && let Err(e) = std::fs::remove_dir_all(path)
        {
            eprintln!("warning: could not remove {}: {e}", path.display());
        }
    };
    if let Err(e) = std::fs::remove_file(ws.state_path())
        && e.kind() != std::io::ErrorKind::NotFound
    {
        eprintln!(
            "warning: could not remove {}: {e}",
            ws.state_path().display()
        );
    }
    remove(&local.join("store"));
    // Windows does not delete the files of a lock that is held.
    crate::workspace_lock::release();
    remove(&local.join("state"));
    println!(
        "converted {} to a git repository: {} branches, {} commits, {} tags, {downloaded} files downloaded, HEAD on '{current}'",
        ws.root.display(),
        plan.heads.len(),
        commits.len(),
        made
    );
    ignores.finish(&ws.root);
    if let Some(aside) = &aside {
        println!("the .git that was there is now {}", aside.display());
    }
    if let Some(left) = left.list("Tags that are on the server only:") {
        println!("{left}");
    }
    for u in &plan.unpublished {
        println!("kept unpublished local work: {u}");
    }
    if writable > 0 {
        println!("made {writable} read-only files writable (no locks apply in a git repository)");
    }
    Ok(())
}
