//! The revision an exclusive copy's changes build on, against the revision the commit below them has. Recording an
//! edit of an older revision on top of a newer one would replace the newer one unseen, and the server cannot tell: it
//! only sees a commit on its head. So commit and push refuse it until one side is kept.
//!
//! Each local commit's exclusive content is recorded with the revision it was edited from, in the workspace state keyed
//! by path and blob id, so a rewritten commit keeps it and no commit id changes. Push compares it with the server's.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use anyhow::{Context, Result, bail};
use pyn_gitwork::Pathspec;
use pyn_object::ObjectId;
use pyn_proto as api;
use serde::{Deserialize, Serialize};

use crate::backend::Backend;
use crate::local_store::LocalStore;
use crate::local_sync::Written;
use crate::localfile;
use crate::staging::Index;
use crate::workspace::Workspace;

/// An exclusive path whose copy builds on revision `base` (none when it is not known) while the commit below has `head`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Behind {
    pub path: String,
    pub base: Option<u64>,
    pub head: u64,
}

/// One line per path, saying what it builds on and what `below` has.
pub fn lines(behind: &[Behind], below: &str) -> String {
    behind
        .iter()
        .map(|b| match b.base {
            Some(base) => format!(
                "\n  {}: your changes are on revision {base}, {below} has revision {}",
                b.path, b.head
            ),
            None => format!(
                "\n  {}: your copy is not recorded as made on any revision, {below} has revision {}",
                b.path, b.head
            ),
        })
        .collect()
}

const DELETED: &str = "deleted";

/// The revision each local commit's content of an exclusive path was edited from: path, then blob id (or `deleted`).
#[derive(Debug, Default, Serialize, Deserialize)]
struct Bases {
    #[serde(default)]
    files: BTreeMap<String, BTreeMap<String, u64>>,
}

impl Bases {
    fn file(ws: &Workspace) -> std::path::PathBuf {
        ws.dir.join("local_only/state/edit_bases.toml")
    }

    fn load(ws: &Workspace) -> Result<Self> {
        match std::fs::read_to_string(Self::file(ws)) {
            Ok(text) => toml::from_str(&text).with_context(|| {
                format!(
                    "{} is damaged; delete it, and commits made before then are taken as edits of an unknown revision",
                    Self::file(ws).display()
                )
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    fn save(&self, ws: &Workspace) -> Result<()> {
        let file = Self::file(ws);
        if self.files.is_empty() {
            return match std::fs::remove_file(&file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
                _ => Ok(()),
            };
        }
        std::fs::create_dir_all(file.parent().context("state folder")?)?;
        crate::platform::write_whole(&file, toml::to_string_pretty(self)?.as_bytes())
            .with_context(|| format!("writing {}", file.display()))
    }

    fn get(&self, path: &str, blob: &str) -> Option<u64> {
        self.files.get(path)?.get(blob).copied()
    }

    fn put(&mut self, path: &str, blob: &str, base: u64) {
        self.files
            .entry(path.to_string())
            .or_default()
            .insert(blob.to_string(), base);
    }
}

fn key(blob: Option<&ObjectId>) -> String {
    blob.map_or_else(|| DELETED.to_string(), ObjectId::to_hex)
}

/// Records, for the staged paths a new local commit changed, the revision each was edited from (0 for a new file).
pub fn record_commit(
    ws: &Workspace,
    store: &LocalStore,
    made: &ObjectId,
    index: &Index,
) -> Result<()> {
    let state = ws.load_state()?;
    let commit = store.repo().commit(made)?;
    let before = store.tree_of(commit.parents.first().copied())?;
    let mut bases = Bases::load(ws)?;
    for change in
        store
            .repo()
            .diff_trees(before.as_ref(), Some(&commit.tree), &Pathspec::default())?
    {
        let path = String::from_utf8_lossy(&change.path).into_owned();
        let Some(staged) = index.entries.get(&path) else {
            continue;
        };
        let base = staged
            .base_revision
            .or(state.get(&path).map(|k| k.revision))
            .unwrap_or(0);
        bases.put(&path, &key(change.new.as_ref().map(|e| &e.id)), base);
    }
    bases.save(ws)
}

/// Records, for the exclusive paths a replayed or merged commit changed to content no record covers, the revision the
/// server commit it lands on has: the work was merged with it. Best effort; an unrecorded path is refused at push.
pub fn adopt_replayed(
    backend: &dyn Backend,
    ws: &Workspace,
    store: &LocalStore,
    branch: &str,
    id: &ObjectId,
) -> Result<()> {
    let state = ws.load_state()?;
    let commit = store.repo().commit(id)?;
    let before = store.tree_of(commit.parents.first().copied())?;
    let mut bases = Bases::load(ws)?;
    let missing: Vec<(String, String)> = store
        .repo()
        .diff_trees(before.as_ref(), Some(&commit.tree), &Pathspec::default())?
        .into_iter()
        .map(|c| {
            (
                String::from_utf8_lossy(&c.path).into_owned(),
                key(c.new.as_ref().map(|e| &e.id)),
            )
        })
        .filter(|(path, blob)| {
            state.get(path).is_some_and(|k| k.mode == "exclusive")
                && bases.get(path, blob).is_none()
        })
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    let Some(at) = server_commit_under(store, branch, &[*id])? else {
        return Ok(());
    };
    let Ok((_, snap)) = backend.snapshot(Some(&at.to_hex())) else {
        return Ok(());
    };
    let there: HashMap<&str, &api::SnapshotEntry> = snap
        .iter()
        .filter(|e| e.mode == api::Mode::Exclusive)
        .map(|e| (e.path.as_str(), e))
        .collect();
    for (path, blob) in &missing {
        if let Some(entry) = there.get(path.as_str()).filter(|e| e.content != *blob) {
            bases.put(path, blob, entry.revision);
        }
    }
    bases.save(ws)
}

/// Records the merge's resolved paths as edits of the revision the server commit `at` has: the person saw both sides.
pub fn record_resolved(
    backend: &dyn Backend,
    ws: &Workspace,
    at: &str,
    staged: &BTreeMap<String, Option<String>>,
) -> Result<()> {
    if staged.is_empty() {
        return Ok(());
    }
    let (_, snap) = backend.snapshot(Some(at))?;
    let mut bases = Bases::load(ws)?;
    for entry in snap.iter().filter(|e| e.mode == api::Mode::Exclusive) {
        if let Some(blob) = staged.get(&entry.path) {
            bases.put(
                &entry.path,
                blob.as_deref().unwrap_or(DELETED),
                entry.revision,
            );
        }
    }
    bases.save(ws)
}

/// Forgets the records of what a push sent.
pub fn forget_pushed(ws: &Workspace, writes: &[Written]) -> Result<()> {
    let mut bases = Bases::load(ws)?;
    for w in writes {
        for (path, gone) in &w.paths {
            let blob = if *gone {
                DELETED.to_string()
            } else {
                key(w.blobs.get(path))
            };
            if let Some(blobs) = bases.files.get_mut(path) {
                blobs.remove(&blob);
            }
        }
    }
    bases.files.retain(|_, blobs| !blobs.is_empty());
    bases.save(ws)
}

/// The exclusive entries of server commits, each loaded once.
#[derive(Default)]
struct Snapshots(HashMap<ObjectId, HashMap<String, api::SnapshotEntry>>);

impl Snapshots {
    fn load(&mut self, backend: &dyn Backend, commit: &ObjectId) -> Result<()> {
        if !self.0.contains_key(commit) {
            let (_, snap) = backend.snapshot(Some(&commit.to_hex()))?;
            let map = snap
                .into_iter()
                .filter(|e| e.mode == api::Mode::Exclusive)
                .map(|e| (e.path.clone(), e))
                .collect();
            self.0.insert(*commit, map);
        }
        Ok(())
    }

    fn get(&self, commit: &ObjectId, path: &str) -> Option<&api::SnapshotEntry> {
        self.0.get(commit)?.get(path)
    }
}

/// The exclusive paths among the outgoing writes of commits the server lacks whose content was edited on an older
/// revision than the first server commit below them has, or that have no record (an older pyn made them), unless the
/// content is what the server commit `at` has. A path an earlier commit of the push wrote is judged at that commit.
pub fn stale_in_commits(
    backend: &dyn Backend,
    ws: &Workspace,
    store: &LocalStore,
    writes: &[Written],
    at: &ObjectId,
) -> Result<Vec<Behind>> {
    if writes.iter().all(|w| w.paths.is_empty()) {
        return Ok(Vec::new());
    }
    let held = store.on_server()?;
    let bases = Bases::load(ws)?;
    let mut snaps = Snapshots::default();
    snaps.load(backend, at)?;
    let (mut stale, mut written) = (BTreeMap::new(), BTreeSet::new());
    let mut below: HashMap<ObjectId, Option<ObjectId>> = HashMap::new();
    for w in writes.iter().filter(|w| !held.contains(&w.commit)) {
        let mut chain = Vec::new();
        let mut cursor = store.repo().commit(&w.commit)?.parents.first().copied();
        let server = loop {
            let Some(id) = cursor else { break None };
            if held.contains(&id) {
                break Some(id);
            }
            if let Some(known) = below.get(&id) {
                break *known;
            }
            chain.push(id);
            cursor = store.repo().commit(&id)?.parents.first().copied();
        };
        for id in chain {
            below.insert(id, server);
        }
        for (path, gone) in &w.paths {
            let first = written.insert(path.clone());
            let Some(server) = server.filter(|_| first) else {
                continue;
            };
            snaps.load(backend, &server)?;
            let (Some(under), Some(now)) = (snaps.get(&server, path), snaps.get(at, path)) else {
                continue;
            };
            let blob = match gone {
                true => DELETED.to_string(),
                false => key(w.blobs.get(path)),
            };
            if blob == now.content {
                continue;
            }
            let base = bases.get(path, &blob);
            if base.is_some_and(|b| b >= under.revision) {
                continue;
            }
            stale.entry(path.clone()).or_insert(Behind {
                path: path.clone(),
                base,
                head: now.revision,
            });
        }
    }
    Ok(stale.into_values().collect())
}

/// Refuses staged new files over a server file of an exclusive path with other content: they are edits of an unknown
/// version of it, and a lock alone would not make them current.
pub fn refuse_untracked(backend: &dyn Backend, ws: &Workspace, index: &Index) -> Result<()> {
    let state = ws.load_state()?;
    let fresh: BTreeMap<&String, &str> = index
        .entries
        .iter()
        .filter(|(p, e)| !e.deleted && e.base_revision.is_none() && !state.contains_key(*p))
        .map(|(p, e)| (p, e.hash.as_str()))
        .collect();
    let Some(store) = LocalStore::open(ws).filter(|_| !fresh.is_empty()) else {
        return Ok(());
    };
    let Some(at) = store.published(&crate::branch::name(Some(ws)))? else {
        return Ok(());
    };
    let (_, snap) = backend.snapshot(Some(&at.to_hex()))?;
    let behind: Vec<Behind> = snap
        .into_iter()
        .filter(|e| e.mode == api::Mode::Exclusive)
        .filter(|e| fresh.get(&e.path).is_some_and(|hash| *hash != e.content))
        .map(|e| Behind {
            path: e.path,
            base: None,
            head: e.revision,
        })
        .collect();
    refuse(&behind, "the server")
}

/// What a lock on `path` should warn about: a local commit of it that was edited on an older revision than the server's.
pub fn committed_behind(
    backend: &dyn Backend,
    ws: &Workspace,
    path: &str,
) -> Result<Option<Behind>> {
    let Some(store) = LocalStore::open(ws) else {
        return Ok(None);
    };
    let branch = crate::branch::name(Some(ws));
    let Some(at) = store.published(&branch)? else {
        return Ok(None);
    };
    let Some(outgoing) = store.outgoing_with(store.tip(&branch)?, Some(at), || true)? else {
        return Ok(None);
    };
    let mut writes = store.outgoing_writes(&outgoing)?;
    for w in &mut writes {
        w.paths.retain(|(p, _)| p == path);
    }
    Ok(stale_in_commits(backend, ws, &store, &writes, &at)?.pop())
}

/// The paths of `bases` that are exclusive in the server commit `at` and have a newer revision there than their base.
fn behind_at(
    backend: &dyn Backend,
    at: &str,
    bases: &BTreeMap<String, u64>,
) -> Result<Vec<Behind>> {
    if bases.is_empty() {
        return Ok(Vec::new());
    }
    let (_, snap) = backend.snapshot(Some(at))?;
    Ok(snap
        .into_iter()
        .filter(|e| e.mode == api::Mode::Exclusive)
        .filter_map(|e| {
            let base = *bases.get(&e.path)?;
            (base < e.revision).then_some(Behind {
                path: e.path,
                base: Some(base),
                head: e.revision,
            })
        })
        .collect())
}

/// The server commit that work on `heads` lands on: the server's tip of `branch` once they have it, else the newest
/// server commit on the first-parent line of the first head. `None` when that cannot be told.
pub fn server_commit_under(
    store: &LocalStore,
    branch: &str,
    heads: &[ObjectId],
) -> Result<Option<ObjectId>> {
    let Some(published) = store.published(branch)? else {
        return Ok(None);
    };
    if store.reach(heads.to_vec())?.contains(&published) {
        return Ok(Some(published));
    }
    Ok(
        match store.outgoing_to(heads.first().copied(), Some(published)) {
            Ok(Some(out)) => out.base,
            Ok(None) => heads.first().copied(),
            Err(_) => None,
        },
    )
}

fn refuse(behind: &[Behind], below: &str) -> Result<()> {
    if behind.is_empty() {
        return Ok(());
    }
    bail!(
        "an exclusive file has changes made on an older revision than {below} has, so nothing was committed{}\n\
         hint: take the lock and keep one side first: `pyn lock --keep-mine <path>` keeps your changes as the next \
         revision, `pyn lock --take-theirs <path>` takes the newer one and sets yours aside as `<path>.mine`",
        lines(behind, below)
    )
}

/// What a commit takes in: the staged changes (with `all`, the changed tracked files too), or the named paths.
pub enum Taking<'a> {
    Staged { all: bool },
    Paths(&'a BTreeSet<String>),
}

/// Refuses, before anything is staged or written, a local-store commit that takes in an exclusive copy edited on an
/// older revision than the local branch has.
pub fn refuse_commit(backend: &dyn Backend, ws: &Workspace, taking: Taking<'_>) -> Result<()> {
    let Some(store) = LocalStore::open(ws) else {
        return Ok(());
    };
    let branch = crate::branch::name(Some(ws));
    let Some(tip) = store.tip(&branch)? else {
        return Ok(());
    };
    let state = ws.load_state()?;
    let index = Index::load(ws)?;
    let tree = store.tree_of(Some(tip))?;
    let files = store
        .repo()
        .flatten_work(tree.as_ref(), &Pathspec::default())?;
    let on_tip = |path: &str, known: &crate::workspace::FileState| {
        !known.legacy
            && files
                .get(path.as_bytes())
                .is_some_and(|e| e.id.to_hex() == known.hash)
    };
    let mut suspects = BTreeMap::new();
    let (tracked, named) = match taking {
        Taking::Staged { all } => (all, None),
        Taking::Paths(paths) => (true, Some(paths)),
    };
    let taken = |path: &String| named.is_none_or(|n| n.contains(path));
    for (path, staged) in index.entries.iter().filter(|(p, _)| taken(p)) {
        let known = state.get(path);
        if known.is_some_and(|k| k.mode != "exclusive") {
            continue;
        }
        let Some(base) = staged.base_revision.or(known.map(|k| k.revision)) else {
            continue;
        };
        if known.is_some_and(|k| k.revision == base && on_tip(path, k)) {
            continue;
        }
        suspects.insert(path.clone(), base);
    }
    if tracked {
        for (path, known) in state.iter().filter(|(p, _)| taken(p)) {
            if known.mode == "exclusive"
                && !index.entries.contains_key(path)
                && !on_tip(path, known)
            {
                suspects.insert(path.clone(), known.revision);
            }
        }
    }
    if suspects.is_empty() {
        return Ok(());
    }
    let Some(at) = server_commit_under(&store, &branch, &[tip])? else {
        return Ok(());
    };
    let mut behind = behind_at(backend, &at.to_hex(), &suspects)?;
    let mut kept = Vec::new();
    for b in behind.drain(..) {
        let staged = index.entries.contains_key(&b.path);
        if staged || changed(ws, &b.path, state.get(&b.path))? {
            kept.push(b);
        }
    }
    refuse(&kept, "the local branch")
}

/// Whether the copy at `path` is missing or differs from the revision it was recorded at.
fn changed(
    ws: &Workspace,
    path: &str,
    known: Option<&crate::workspace::FileState>,
) -> Result<bool> {
    let Some(known) = known else {
        return Ok(false);
    };
    let abs = ws.abs(path);
    if !ws.has(path) {
        return Ok(true);
    }
    let (mode, bytes) = localfile::read(&abs)?;
    Ok(known.changed(mode, &bytes))
}

/// Refuses to conclude a merge whose staged paths, other than the conflicts the person resolved, take in an exclusive
/// copy edited on an older revision than the server commit `at` the merge lands on.
pub fn refuse_merge(
    backend: &dyn Backend,
    ws: &Workspace,
    at: &str,
    resolved: impl Fn(&str) -> bool,
) -> Result<()> {
    let state = ws.load_state()?;
    let bases: BTreeMap<String, u64> = Index::load(ws)?
        .entries
        .into_iter()
        .filter(|(p, _)| !resolved(p))
        .filter(|(p, _)| state.get(p).is_none_or(|k| k.mode == "exclusive"))
        .filter_map(|(p, s)| {
            let base = s.base_revision.or(state.get(&p).map(|k| k.revision))?;
            Some((p, base))
        })
        .collect();
    refuse(&behind_at(backend, at, &bases)?, "the branch")
}
