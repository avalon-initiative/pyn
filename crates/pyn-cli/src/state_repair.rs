//! Rebuilds the record of the files in the working tree (`state/files.toml`) when an interrupted write or a disk error
//! damaged it: the store has what the commits hold, and the server the revisions.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Mutex;

use anyhow::{Result, bail};
use pyn_gitwork::{Entry, Pathspec};
use pyn_object::ObjectId;
use pyn_proto as api;

use crate::backend::Backend;
use crate::local_merge::flat;
use crate::local_store::{LocalStore, parse_id};
use crate::local_sync::api_mode;
use crate::stale_edit::{self, Pending};
use crate::workspace::{FileState, Workspace};
use crate::{branch, local_merge, local_switch, localfile, merging, workspace_lock};

type State = BTreeMap<String, FileState>;

/// The record a command goes by that could not write it.
static REBUILT: Mutex<Option<State>> = Mutex::new(None);

pub fn in_memory() -> Option<State> {
    REBUILT.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

struct Rebuilt {
    files: State,
    /// Edits of exclusive files whose revision can only be guessed, so one side has to be chosen.
    unsure: Vec<(String, Pending)>,
    /// A file whose revision only the server knows, which could not be asked.
    unknown: Option<String>,
    /// A request to the server failed, so revisions of files it has may be missing.
    unreachable: bool,
}

fn needed(ws: &Workspace) -> bool {
    !ws.state_path().exists() || ws.state_damaged()
}

/// Rebuilds the record if it is damaged or missing and the store can say what it held. A command that only reads
/// (`changes` is false) goes by a rebuilt record without writing it when another command has the workspace.
pub fn run(backend: &dyn Backend, ws: &Workspace, changes: bool) -> Result<()> {
    if !needed(ws) {
        return Ok(());
    }
    workspace_lock::briefly(ws, |alone| {
        // Another command may have written it, and moved the workspace, until now.
        if !needed(ws) {
            return Ok(());
        }
        let Some(rebuilt) = rebuild(backend, ws)? else {
            return Ok(());
        };
        let file = ws.state_path();
        let file = file.display();
        let warning = format!("warning: {file} was damaged or missing");
        if let Some(path) = rebuilt.unknown.as_ref().filter(|_| changes) {
            bail!(
                "{file} is damaged, and only the server knows which revision {path} is at; run the command again when \
                 it can be reached; nothing was changed"
            );
        }
        if !alone || rebuilt.unknown.is_some() {
            eprintln!("{warning}; this command goes by one rebuilt from the last commit");
            *REBUILT.lock().unwrap_or_else(|e| e.into_inner()) = Some(rebuilt.files);
            return Ok(());
        }
        ws.save_state(&rebuilt.files)?;
        for (path, pending) in &rebuilt.unsure {
            stale_edit::mark(ws, path, *pending)?;
        }
        eprintln!(
            "{warning} and has been rebuilt from the last commit; `pyn status` shows what differs"
        );
        for (path, _) in &rebuilt.unsure {
            eprintln!(
                "warning: it is not known which revision your changes to {path} build on; keep one side with {}",
                stale_edit::how_to_resolve(path)
            );
        }
        Ok(())
    })
}

fn rebuild(backend: &dyn Backend, ws: &Workspace) -> Result<Option<Rebuilt>> {
    let missing = !ws.state_path().exists();
    let Some(store) = LocalStore::open(ws) else {
        return match missing {
            true => Ok(None),
            false => ws.load_state().map(|_| None),
        };
    };
    let here = branch::name(Some(ws));
    let mut out = Rebuilt {
        files: State::new(),
        unsure: Vec::new(),
        unknown: None,
        unreachable: false,
    };
    let Some(tip) = store.tip(&here)? else {
        return Ok((!missing).then_some(out));
    };
    // During a merge the record holds the merged files, and of a conflicted one what the branch has.
    let stopped = merging::load(ws)?.and_then(|m| m.local);
    let recorded = match &stopped {
        Some(op) => local_merge::recorded_files(&store, op)?,
        None => None,
    };
    (out.files, out.unreachable) = states(backend, &store, &tip)?;
    let mut settled = BTreeSet::new();
    if let Some(recorded) = recorded {
        out.files.retain(|path, _| recorded.contains_key(path));
        for (path, (hash, file_mode)) in recorded {
            let known = out.files.entry(path.clone()).or_insert_with(|| FileState {
                revision: Some(0),
                hash: String::new(),
                legacy: false,
                mode: "shared".into(),
                file_mode,
                base: None,
            });
            if known.hash != hash || known.file_mode != file_mode {
                settled.insert(path);
            }
            known.hash = hash;
            known.file_mode = file_mode;
        }
    }
    // With no server no file is left at an older revision than the branch has.
    if !store.standalone() {
        find_older(backend, ws, &store, &tip, &settled, &mut out)?;
    }
    Ok((!missing || !out.files.is_empty()).then_some(out))
}

fn states(backend: &dyn Backend, store: &LocalStore, commit: &ObjectId) -> Result<(State, bool)> {
    let (entries, failed) = local_switch::entries_checked(backend, store, commit)?;
    let state = entries
        .iter()
        .map(|e| (e.path.clone(), branch::state_of(e)))
        .collect();
    Ok((state, failed))
}

/// A run of commits on the line from the tip, counted from it, in which a path has one content.
#[derive(Clone, Copy)]
struct Run {
    first: usize,
    last: usize,
}

/// What the history says of a file that differs from the tip.
#[derive(Default)]
struct Past {
    /// Where the file was as it is on disk.
    same: Option<Run>,
    /// Where it had the content before the tip's.
    before: Option<Run>,
}

/// Gives the files that are not as the tip has them the older revision they are at: the one with their content, or for
/// an edited exclusive file the one before the tip's, as nothing says that the edit is of the newest.
fn find_older(
    backend: &dyn Backend,
    ws: &Workspace,
    store: &LocalStore,
    tip: &ObjectId,
    settled: &BTreeSet<String>,
    out: &mut Rebuilt,
) -> Result<()> {
    let mut disk = BTreeMap::new();
    for (path, known) in &out.files {
        if ws.has(path) && !settled.contains(path) {
            let (mode, bytes) = localfile::read(&ws.abs(path))?;
            if known.changed(mode, &bytes) {
                disk.insert(path.clone(), (crate::workspace::hash_of(&bytes), mode));
            }
        }
    }
    if disk.is_empty() {
        return Ok(());
    }
    let (line, past) = look_back(store, tip, &disk)?;
    let wanted: Vec<(&String, Run, bool)> = past
        .iter()
        .filter_map(|(path, p)| {
            let exclusive = out.files.get(path).is_some_and(|k| k.mode == "exclusive");
            let before = p.before.filter(|_| exclusive).map(|run| (path, run, false));
            p.same.map(|run| (path, run, true)).or(before)
        })
        .collect();
    let published = match store.published(&branch::name(Some(ws)))? {
        Some(id) => flat(store, Some(id))?,
        None => Default::default(),
    };
    let mut at: BTreeMap<usize, State> = BTreeMap::new();
    for n in fewest(wanted.iter().map(|(_, run, _)| *run)) {
        if let Some(commit) = line.get(n) {
            at.insert(n, states(backend, store, commit)?.0);
        }
    }
    let mut older = BTreeSet::new();
    for (path, run, same) in wanted {
        let Some((n, then)) = at.range(run.first..=run.last).next() else {
            continue;
        };
        let (Some(then), Some(now)) = (then.get(path), out.files.get_mut(path)) else {
            continue;
        };
        if now.revision == Some(0) && out.unreachable && published.contains_key(path.as_bytes()) {
            out.unknown.get_or_insert_with(|| path.clone());
        }
        // The same revision means that only local commits lie between them, and the file is an edit of those.
        let numbered = then.revision.is_some() && then.revision == now.revision;
        if then.revision == Some(0) || numbered || then.hash == now.hash {
            continue;
        }
        let pending = Pending {
            base: then.revision.unwrap_or_default(),
            head: now.revision.unwrap_or_default(),
        };
        *now = FileState {
            mode: now.mode.clone(),
            ..then.clone()
        };
        match same {
            true => drop(older.insert(*n)),
            false => out.unsure.push((path.clone(), pending)),
        }
    }
    // Files at an older commit: one it lacks was not there yet rather than deleted, and one that went since still is.
    for then in older.iter().filter_map(|n| at.get(n)) {
        out.files
            .retain(|path, _| then.contains_key(path) || ws.has(path));
        for (path, known) in then {
            if !out.files.contains_key(path) && ws.has(path) {
                let (mode, bytes) = localfile::read(&ws.abs(path))?;
                if !known.changed(mode, &bytes) {
                    out.files.insert(path.clone(), known.clone());
                }
            }
        }
    }
    Ok(())
}

/// Says which copies are older than what the commit `at` has. The history is read once, and only as far as needed.
pub(crate) struct Older<'a> {
    store: &'a LocalStore,
    at: ObjectId,
    /// Ancestors of `at` still to read.
    queue: VecDeque<ObjectId>,
    seen: HashSet<ObjectId>,
    /// The entries that a path had before a change on the way to `at`.
    had: HashMap<String, Vec<Entry>>,
    /// Whether each recorded base comes after `at`.
    after: HashMap<ObjectId, bool>,
}

impl<'a> Older<'a> {
    pub(crate) fn new(store: &'a LocalStore, at: ObjectId) -> Self {
        Self {
            store,
            at,
            queue: VecDeque::from([at]),
            seen: HashSet::from([at]),
            had: HashMap::new(),
            after: HashMap::new(),
        }
    }

    /// Whether an ancestor of `at`, on any line, had the file as `known` records it. A copy whose recorded base builds
    /// on `at` is newer, even when its content was there before.
    pub(crate) fn has(&mut self, path: &str, known: &FileState) -> Result<bool> {
        if let Some(base) = known.base_commit().and_then(|c| parse_id(&c).ok()) {
            let after = match self.after.get(&base) {
                Some(after) => *after,
                None => {
                    let after = base != self.at
                        && self.store.has(&base)?
                        && self.store.reaches(base, &self.at)?;
                    self.after.insert(base, after);
                    after
                }
            };
            if after {
                return Ok(false);
            }
        }
        let (mut looked, repo) = (0, self.store.repo());
        loop {
            let entries = self.had.get(path).map_or(&[][..], Vec::as_slice);
            for entry in entries.iter().skip(looked) {
                if entry.id.to_hex() == known.hash
                    && !localfile::mode_differs(api_mode(entry.mode)?, known.file_mode)
                {
                    return Ok(true);
                }
            }
            looked = entries.len();
            let Some(id) = self.queue.pop_front() else {
                return Ok(false);
            };
            let child = repo.commit(&id)?;
            for parent in child.parents {
                let tree = repo.commit(&parent)?.tree;
                let changes =
                    repo.diff_trees(Some(&tree), Some(&child.tree), &Pathspec::default())?;
                for change in changes {
                    if let Some(old) = change.old {
                        let path = String::from_utf8_lossy(&change.path).into_owned();
                        self.had.entry(path).or_default().push(old);
                    }
                }
                if self.seen.insert(parent) {
                    self.queue.push_back(parent);
                }
            }
        }
    }

    /// The paths of `files` that [`Self::has`] says are older.
    pub(crate) fn of<'f>(
        &mut self,
        files: impl IntoIterator<Item = (&'f String, &'f FileState)>,
    ) -> Result<BTreeSet<String>> {
        let mut out = BTreeSet::new();
        for (path, known) in files {
            if self.has(path, known)? {
                out.insert(path.clone());
            }
        }
        Ok(out)
    }
}

/// The first parents from `tip` as far as needed, and what they say of the files in `disk`.
fn look_back(
    store: &LocalStore,
    tip: &ObjectId,
    disk: &BTreeMap<String, (String, api::FileMode)>,
) -> Result<(Vec<ObjectId>, BTreeMap<String, Past>)> {
    let is_disk = |path: &str, entry: &Option<Entry>| -> Result<bool> {
        let (Some(entry), Some((hash, mode))) = (entry, disk.get(path)) else {
            return Ok(false);
        };
        Ok(entry.id.to_hex() == *hash && !localfile::mode_differs(api_mode(entry.mode)?, *mode))
    };
    let mut past: BTreeMap<String, Past> = disk
        .keys()
        .map(|path| (path.clone(), Past::default()))
        .collect();
    // The runs that go on at the commit looked at.
    let (mut same, mut before) = (BTreeSet::new(), BTreeSet::new());
    let mut line = vec![*tip];
    let mut child = store.repo().commit(tip)?;
    while let Some(parent) = child.parents.first().copied() {
        if past.values().all(|p| p.same.is_some()) && same.is_empty() {
            break;
        }
        let n = line.len();
        let commit = store.repo().commit(&parent)?;
        let changes =
            store
                .repo()
                .diff_trees(Some(&commit.tree), Some(&child.tree), &Pathspec::default())?;
        for change in changes {
            let path = String::from_utf8_lossy(&change.path).into_owned();
            let Some(p) = past.get_mut(&path) else {
                continue;
            };
            same.remove(&path);
            before.remove(&path);
            let run = Some(Run { first: n, last: n });
            if p.same.is_none() && is_disk(&path, &change.old)? {
                p.same = run;
                same.insert(path.clone());
            }
            if p.before.is_none() && change.old.is_some() {
                p.before = run;
                before.insert(path);
            }
        }
        for (path, p) in &mut past {
            if same.contains(path) {
                p.same = p.same.map(|run| Run { last: n, ..run });
            }
            if before.contains(path) {
                p.before = p.before.map(|run| Run { last: n, ..run });
            }
        }
        line.push(parent);
        child = commit;
    }
    Ok((line, past))
}

/// The fewest positions with one in every run, so that the server is asked for few commits.
fn fewest(runs: impl Iterator<Item = Run>) -> Vec<usize> {
    let mut runs: Vec<Run> = runs.collect();
    runs.sort_by_key(|run| run.last);
    let mut out: Vec<usize> = Vec::new();
    for run in runs {
        if out.last().is_none_or(|at| *at < run.first) {
            out.push(run.last);
        }
    }
    out
}
