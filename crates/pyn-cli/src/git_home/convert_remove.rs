//! `pyn convert --home pyn --remove-git`: `.git` is deleted only when it holds nothing the server did not get, after
//! everything sent has been read back and hashed.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use pyn_gitwork::Pathspec;
use pyn_object::{Kind, ObjectId, Tag, encode_tree, hash_object};
use pyn_pack::FrameKind;
use pyn_proto as api;

use super::GitHome;
use super::convert_known;
use super::convert_tags::Tags;
use super::meter::Meter;
use super::stage::raw_mode;
use super::to_git::fatal;
use crate::backend::Backend;
use crate::commit_format::IdFormat;
use crate::local_store::ALGORITHM;
use crate::paging::Pager;
use crate::pyn_server::PynServer;
use crate::{packed, transfer};

const MAX_PAGES: usize = 100_000;
/// The hooks `git init` writes, which are not run.
const SAMPLE_HOOKS: [&str; 14] = [
    "applypatch-msg.sample",
    "commit-msg.sample",
    "fsmonitor-watchman.sample",
    "post-update.sample",
    "pre-applypatch.sample",
    "pre-commit.sample",
    "pre-merge-commit.sample",
    "pre-push.sample",
    "pre-rebase.sample",
    "pre-receive.sample",
    "prepare-commit-msg.sample",
    "push-to-checkout.sample",
    "sendemail-validate.sample",
    "update.sample",
];

/// Whether `path` is there and holds anything but empty folders; a link counts and is not followed.
pub(super) fn holds(path: &Path) -> Result<bool> {
    let found = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    if !found.is_dir() {
        return Ok(true);
    }
    for entry in std::fs::read_dir(path).with_context(|| format!("reading {}", path.display()))? {
        if holds(&entry?.path())? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `base`, or `base-2` and up: the first name in `root` that nothing has.
pub(super) fn free_name(root: &Path, base: &str) -> String {
    let mut name = base.to_string();
    let mut n = 1;
    while std::fs::symlink_metadata(root.join(&name)).is_ok() {
        n += 1;
        name = format!("{base}-{n}");
    }
    name
}

/// `path` with its links and `..` followed, as far as it exists.
fn resolved(path: &Path) -> PathBuf {
    if let Ok(real) = std::fs::canonicalize(path) {
        return real;
    }
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => resolved(parent).join(name),
        _ => std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()),
    }
}

/// Whether both name one folder, also where the disk ignores case.
fn same_folder(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let id = |p: &Path| std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
        id(a).is_some_and(|a| Some(a) == id(b))
    }
    #[cfg(not(unix))]
    {
        std::fs::canonicalize(a).is_ok_and(|a| std::fs::canonicalize(b).is_ok_and(|b| a == b))
    }
}

/// Why `.git` must not be deleted, naming what to do about it. `own` is the `.pyn` folder of the workspace.
fn unfit(git: &GitHome, root: &Path, own: &Path) -> Result<Option<String>> {
    let dir = root.join(".git");
    let real = std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir());
    if !real || git.repo.git().git_dir() != git.repo.git().common_dir() {
        return Ok(Some(
            "`.git` is not a folder of its own (a linked work tree, a submodule or a link)".into(),
        ));
    }
    if !same_folder(git.repo.git().git_dir(), &dir) {
        return Ok(Some(format!(
            "the repository is {}, not the `.git` of {} (`core.worktree` or `GIT_DIR` points elsewhere)",
            git.repo.git().git_dir().display(),
            root.display()
        )));
    }
    if resolved(own).ancestors().any(|a| same_folder(a, &dir)) {
        return Ok(Some(
            "`PYN_DIR` is inside `.git`, so it would be deleted with it; put it elsewhere".into(),
        ));
    }
    if holds(&dir.join("worktrees"))? {
        return Ok(Some(
            "there are linked work trees; remove them with `pyn worktree remove` (or `pyn worktree prune`) first"
                .into(),
        ));
    }
    let refs = git.repo.refs();
    if refs.resolve(super::stash_list::STASH)?.is_some() || !super::stash_list::is_empty(&git.repo)?
    {
        return Ok(Some(
            "there are stashes; put them back with `pyn stash pop` or drop them with `pyn stash clear` first".into(),
        ));
    }
    if index_differs(git)? {
        return Ok(Some(
            "the index has staged changes; commit them, or unstage them with `pyn restore --staged .`, first".into(),
        ));
    }
    if holds(&dir.join("modules"))? {
        return Ok(Some(
            "`.git/modules` holds submodule repositories; move it away first".into(),
        ));
    }
    let configured = git
        .repo
        .filters()
        .lfs()
        .context()
        .options
        .dir()
        .to_path_buf();
    let mut lfs = vec![dir.join("lfs/objects")];
    if configured.starts_with(&dir) {
        lfs.push(configured.join("objects"));
    }
    for folder in lfs {
        if holds(&folder)? {
            return Ok(Some(format!(
                "{} holds LFS files; move it away first",
                folder.display()
            )));
        }
    }
    let mut names: Vec<String> = refs.list("refs/")?.into_iter().map(|(n, _)| n).collect();
    names.extend(refs.unlisted("refs/")?);
    let carried = ["refs/heads/", "refs/tags/", "refs/remotes/"];
    names.retain(|n| !carried.iter().any(|p| n.starts_with(p)));
    if !names.is_empty() {
        return Ok(Some(format!(
            "there are refs the server does not keep (notes or others): {}; delete them first",
            names.join(", ")
        )));
    }
    let strange = convert_known::unknown(&dir)?;
    if !strange.is_empty() {
        return Ok(Some(format!(
            "`.git` holds what is not known to be git's, and would be deleted with it: {}; move it away first",
            some(&strange)
        )));
    }
    Ok(None)
}

/// The first few of `items`, and how many more there are.
fn some(items: &[String]) -> String {
    const SHOWN: usize = 10;
    let text = items
        .iter()
        .take(SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    match items.len().saturating_sub(SHOWN) {
        0 => text,
        more => format!("{text} and {more} more"),
    }
}

/// What the reflogs, the remote-tracking refs and the `*_HEAD` files point at.
fn remembered(git: &GitHome) -> Result<HashSet<ObjectId>> {
    let refs = git.repo.refs();
    let mut found = HashSet::new();
    let mut logs = refs.reflogs("refs/")?;
    logs.push("HEAD".into());
    for name in logs {
        for line in refs.read_reflog(&name)? {
            found.extend([line.old, line.new]);
        }
    }
    found.extend(refs.list("refs/remotes/")?.into_iter().map(|(_, id)| id));
    for name in ["ORIG_HEAD", "REBASE_HEAD", "FETCH_HEAD"] {
        let Ok(text) = std::fs::read_to_string(git.repo.git().git_dir().join(name)) else {
            continue;
        };
        let first = text.lines().filter_map(|l| l.split_whitespace().next());
        found.extend(first.filter_map(|id| ObjectId::from_hex(git.repo.algorithm(), id).ok()));
    }
    Ok(found)
}

/// The commits only those still lead to, which deleting `.git` loses: their short ids.
fn only_here(git: &GitHome, moved: &HashMap<ObjectId, ObjectId>) -> Result<Vec<String>> {
    let (mut found, mut seen) = (Vec::new(), HashSet::new());
    let mut stack: Vec<ObjectId> = remembered(git)?.into_iter().collect();
    while let Some(id) = stack.pop() {
        if moved.contains_key(&id) || !seen.insert(id) {
            continue;
        }
        // a line older than a `gc` may name what is gone
        let Some(object) = git.repo.objects().read_opt(&id)? else {
            continue;
        };
        match object.kind {
            Kind::Commit => {
                stack.extend(git.repo.commit(&id)?.parents);
                found.push(id);
            }
            Kind::Tag => stack.push(
                Tag::parse_lenient(git.repo.algorithm(), &object.data)?
                    .object
                    .object,
            ),
            _ => {}
        }
    }
    let ids = IdFormat::Git(git.repo.abbreviations(None)?);
    let mut short: Vec<String> = found.iter().map(|id| ids.short(id)).collect();
    short.sort();
    Ok(short)
}

fn index_differs(git: &GitHome) -> Result<bool> {
    let head = match git.repo.head()? {
        pyn_gitwork::Head::Branch { id, .. } => id,
        pyn_gitwork::Head::Detached(id) => Some(id),
    };
    let tree = head
        .map(|id| git.repo.commit(&id))
        .transpose()?
        .map(|c| c.tree);
    let committed: BTreeMap<Vec<u8>, (u32, ObjectId)> = git
        .repo
        .flatten(tree.as_ref(), &Pathspec::default())?
        .into_iter()
        .map(|(path, e)| (path, (raw_mode(e.mode), e.id)))
        .collect();
    let index = git.repo.git().read_index()?;
    let entries = index.map(|i| i.entries).unwrap_or_default();
    if entries.iter().any(|e| e.stage != 0 || e.intent_to_add) {
        return Ok(true);
    }
    let staged: BTreeMap<Vec<u8>, (u32, ObjectId)> = entries
        .into_iter()
        .map(|e| (e.path, (e.mode, e.id)))
        .collect();
    Ok(staged != committed)
}

/// The refs, `HEAD`, the reflogs and the index, to tell whether anything changed while the move ran.
#[derive(PartialEq)]
struct State {
    refs: Vec<(String, ObjectId)>,
    unlisted: Vec<String>,
    head: String,
    remembered: HashSet<ObjectId>,
    index: Vec<(Vec<u8>, u32, ObjectId, u8)>,
}

impl State {
    fn read(git: &GitHome) -> Result<Self> {
        let refs = git.repo.refs();
        let index = git.repo.git().read_index()?;
        Ok(Self {
            refs: refs.list("refs/")?,
            unlisted: refs.unlisted("refs/")?,
            head: format!("{:?}", refs.head()?),
            remembered: remembered(git)?,
            index: index
                .map(|i| i.entries)
                .unwrap_or_default()
                .into_iter()
                .map(|e| (e.path, e.mode, e.id, e.stage))
                .collect(),
        })
    }
}

/// The repository as it was before anything was sent.
pub(super) struct Before(State);

/// Stops unless `.git` holds nothing that deleting it would lose and the server cannot take.
pub(super) fn check(git: &GitHome, root: &Path, own: &Path) -> Result<Before> {
    if let Some(why) = unfit(git, root, own)? {
        fatal(&format!("`--remove-git`: {why}. Nothing was changed"));
    }
    Ok(Before(State::read(git)?))
}

/// Stops when a tag would stay behind or lose its tags inside, or `--yes` would have to answer for what is lost.
/// Returns the commits only `.git` holds.
pub(super) fn check_losses(
    git: &GitHome,
    tags: &Tags,
    (commits, moved): (usize, &HashMap<ObjectId, ObjectId>),
    yes: bool,
) -> Result<Vec<String>> {
    if let Some(left) = tags.left.list("these tags would be left behind:") {
        fatal(&format!(
            "`--remove-git`: {left}\nDelete or rename them first. Nothing was changed"
        ));
    }
    if !tags.nested().is_empty() {
        fatal(&format!(
            "`--remove-git`: the server keeps one message for a tag, so what these tags of tags hold inside would be \
             lost: {}. Delete them, or put them on the commit, first. Nothing was changed",
            some(tags.nested())
        ));
    }
    let only = only_here(git, moved)?;
    if yes && (commits > 0 || tags.signed() > 0) {
        fatal(&format!(
            "`--yes` does not answer for signatures that would be lost ({commits} signed commits, {} tag signatures); \
             run without it and answer, or leave out `--remove-git`. Nothing was changed",
            tags.signed()
        ));
    }
    if yes && !only.is_empty() {
        fatal(&format!(
            "`--yes` does not answer for commits that would be lost. {}. Run without it and answer, or leave out \
             `--remove-git`. Nothing was changed",
            lost_commits(&only)
        ));
    }
    Ok(only)
}

/// Names the commits only `.git` holds.
pub(super) fn lost_commits(only: &[String]) -> String {
    format!(
        "Commits that only the reflog or a remote-tracking ref holds ({}): {}",
        only.len(),
        some(only)
    )
}

/// What was sent, by the ids the server has for it.
pub(super) struct Sent<'a> {
    pub commits: Vec<ObjectId>,
    pub trees: Vec<ObjectId>,
    pub blobs: Vec<ObjectId>,
    /// The branch heads.
    pub heads: Vec<ObjectId>,
    pub tags: &'a Tags,
    /// The new id of each commit, by its id in `.git`.
    pub ids: &'a HashMap<ObjectId, ObjectId>,
    /// Signed commits whose signature does not survive.
    pub unverifiable: usize,
    /// The commits only `.git` holds.
    pub only_here: Vec<String>,
}

fn decoded(id: &str, data: &str, kind: Kind) -> Result<ObjectId> {
    let body = STANDARD.decode(data)?;
    let found = hash_object(ALGORITHM, kind, &body)?;
    if found.to_hex() != id {
        bail!("the server's {} {id} does not match its id", kind.name());
    }
    Ok(found)
}

fn lacks(kind: &str, wanted: &[ObjectId], seen: &HashSet<ObjectId>) -> Result<()> {
    match wanted.iter().find(|id| !seen.contains(id)) {
        Some(id) => bail!("the server did not give back {kind} {id}"),
        None => Ok(()),
    }
}

/// Reads every commit, tree and blob back and hashes it, then compares the tags.
fn read_back(
    backend: &PynServer,
    sent: &Sent<'_>,
    meter: &mut Meter<std::io::Stderr>,
) -> Result<()> {
    let api = backend.pyn_server("convert")?;
    let (mut commits, mut trees) = (HashSet::new(), HashSet::new());
    // The server sends no tree for a folder with nothing in it.
    trees.insert(hash_object(
        ALGORITHM,
        Kind::Tree,
        &encode_tree(ALGORITHM, &[])?,
    )?);
    let mut pager = Pager::new("fetch");
    let mut done = false;
    for _ in 0..MAX_PAGES {
        let page = backend.fetch_page(&api::FetchRequest {
            cursor: pager.cursor().map(str::to_string),
            ..Default::default()
        })?;
        for c in &page.commits {
            commits.insert(decoded(&c.id, &c.data, Kind::Commit)?);
            for t in &c.trees {
                trees.insert(decoded(&t.id, &t.data, Kind::Tree)?);
            }
        }
        if !pager.advance(page.commits.len(), page.next)? {
            done = true;
            break;
        }
    }
    if !done {
        bail!("the server sent more than {MAX_PAGES} pages in one fetch");
    }
    lacks("commit", &sent.commits, &commits)?;
    lacks("tree", &sent.trees, &trees)?;

    let wanted: HashSet<ObjectId> = sent.blobs.iter().copied().collect();
    let mut blobs = HashSet::new();
    if packed::offered(api) {
        // the small files of each head in one answer, not one request each
        for head in &sent.heads {
            let request = api::PackedFetchRequest {
                haves: sent.heads.iter().map(ObjectId::to_hex).collect(),
                blobs_at: Some(head.to_hex()),
                ..Default::default()
            };
            let (_, pack) = packed::fetch(api, &request)?;
            for frame in pack {
                let frame = frame?;
                if frame.kind != FrameKind::Blob {
                    continue;
                }
                let id = hash_object(ALGORITHM, Kind::Blob, &frame.body)?;
                if wanted.contains(&id) && blobs.insert(id) {
                    meter.add(1);
                }
            }
        }
    }
    let rest: Vec<ObjectId> = wanted.difference(&blobs).copied().collect();
    let shown = Mutex::new(meter);
    packed::in_parallel(&rest, |id| {
        let body = transfer::retrying(|| backend.object(&id.to_hex()))
            .with_context(|| format!("reading file content {id} back"))?;
        if hash_object(ALGORITHM, Kind::Blob, &body)? != *id {
            bail!("the server's file content {id} does not match its id");
        }
        shown.lock().unwrap_or_else(|e| e.into_inner()).add(1);
        Ok(())
    })?;
    sent.tags.verify(api, sent.ids)
}

/// What deleting `.git` loses even when everything sent is safe.
fn losses(git: &GitHome, sent: &Sent<'_>) -> String {
    let mut text = String::from("Deleting `.git` loses what the server does not keep:");
    if sent.unverifiable > 0 || sent.tags.signed() > 0 {
        text.push_str(&format!(
            "\n  signatures that only `.git` can still verify ({} commits, {} tags)",
            sent.unverifiable,
            sent.tags.signed()
        ));
    }
    text.push_str("\n  who made each annotated tag, and when");
    if !sent.only_here.is_empty() {
        text.push_str(&format!("\n  {}", lost_commits(&sent.only_here)));
    }
    let dir = git.repo.git().git_dir();
    for (folder, what) in [
        ("hooks", "hooks"),
        ("rr-cache", "recorded conflict resolutions"),
    ] {
        let mut names: Vec<String> = std::fs::read_dir(dir.join(folder))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| !SAMPLE_HOOKS.contains(&n.as_str()))
            .collect();
        names.sort();
        if !names.is_empty() {
            text.push_str(&format!("\n  {what} ({})", some(&names)));
        }
    }
    if dir.join("info/attributes").exists() {
        text.push_str("\n  the attributes in info/attributes");
    }
    text.push_str("\n  the git configuration, remotes included");
    text
}

fn agreed(yes: bool) -> bool {
    if yes {
        return true;
    }
    if !std::io::stdin().is_terminal() {
        return false;
    }
    eprint!("Delete .git? [y/N] ");
    let mut answer = String::new();
    let _ = std::io::stdin().read_line(&mut answer);
    matches!(answer.trim(), "y" | "Y" | "yes" | "Yes")
}

fn unchanged(git: &GitHome, root: &Path, own: &Path, before: &Before) -> Result<()> {
    if let Some(why) = unfit(git, root, own)? {
        bail!("{why}");
    }
    if State::read(git)? != before.0 {
        bail!(
            "the refs, HEAD, the reflogs or the index of `.git` changed while the conversion ran"
        );
    }
    Ok(())
}

/// Renames `.git` aside and then deletes it, so a stop never leaves half of one. Links in it are not followed.
fn delete(root: &Path, dir: &Path) -> Result<()> {
    const ASIDE: &str = ".git.pyn-remove";
    let ignore = dir.join("local_only/ignore");
    std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(&ignore)
        .and_then(|mut f| f.write_all(format!("{ASIDE}*/\n").as_bytes()))
        .with_context(|| format!("writing {}", ignore.display()))?;
    let aside: PathBuf = root.join(free_name(root, ASIDE));
    crate::platform::replace_file(&root.join(".git"), &aside).context("renaming .git")?;
    std::fs::remove_dir_all(&aside).map_err(|e| {
        anyhow!(
            "the repository is converted, but not all of `.git` was deleted ({e}); what is left is in {}, delete it by hand",
            aside.display()
        )
    })
}

/// After the move: reads everything back, asks, and deletes `.git`. Any failure keeps it.
pub(super) fn remove(
    git: GitHome,
    root: &Path,
    dir: &Path,
    backend: &PynServer,
    (before, sent): (&Before, Sent<'_>),
    (yes, meter): (bool, Meter<std::io::Stderr>),
) -> Result<()> {
    let mut meter = meter;
    let checked = (|| {
        read_back(backend, &sent, &mut meter)?;
        unchanged(&git, root, dir, before)
    })();
    drop(meter);
    let kept = "the repository is converted, but `.git` was kept";
    checked.context(kept)?;
    eprintln!("{}", losses(&git, &sent));
    if !agreed(yes) {
        println!("the old .git is kept and ignored; remove or move it when you no longer need it");
        return Ok(());
    }
    unchanged(&git, root, dir, before).context(kept)?;
    // Windows does not rename a folder with open files.
    drop(git);
    delete(root, dir)?;
    println!("deleted .git");
    Ok(())
}
