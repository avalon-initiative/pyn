//! Files that are here at a newer revision than the last commit has: `pyn lock` and `pyn update <path>` bring one in
//! and leave the branch where it is. Such a file is no edit; it is carried along like one until the branch has it too.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use pyn_gitwork::Entry;
use pyn_object::ObjectId;
use pyn_proto as api;

use crate::backend::Backend;
use crate::local_store::{Files, LocalStore, file_mode, parse_id};
use crate::local_switch;
use crate::localfile;
use crate::workspace::FileState;

type State = BTreeMap<String, FileState>;

pub(crate) fn is_exclusive(known: &FileState) -> bool {
    known.mode == "exclusive"
}

/// The entry of a tree that has the file as `known` records it.
pub(crate) fn entry_of(known: &FileState) -> Result<Entry> {
    Ok(Entry {
        mode: file_mode(known.file_mode),
        id: parse_id(&known.hash)?,
    })
}

/// Whether `known` records the file as `entry` has it.
pub(crate) fn is_at(known: &FileState, entry: Option<&Entry>) -> bool {
    entry.is_some_and(|e| {
        e.id.to_hex() == known.hash
            && crate::local_sync::api_mode(e.mode)
                .is_ok_and(|mode| !localfile::mode_differs(mode, known.file_mode))
    })
}

/// The records `wanted` picks that are of a newer revision than the commit `at`, whose files are `files`. With no answer
/// from the server a record that differs counts as newer, so nothing is put back on a guess.
pub(crate) fn newer(
    backend: &dyn Backend,
    store: &LocalStore,
    state: &State,
    (at, files): (ObjectId, &Files),
    wanted: impl Fn(&str, &FileState) -> bool,
) -> Result<State> {
    let mut out: State = state
        .iter()
        .filter(|(path, k)| !k.legacy && k.revision > 0 && !is_at(k, files.get(path.as_bytes())))
        .filter(|(path, k)| wanted(path, k))
        .map(|(path, k)| (path.clone(), k.clone()))
        .collect();
    if out.is_empty() || store.standalone() {
        return Ok(State::new());
    }
    let (entries, failed) = local_switch::entries_checked(backend, store, &at)?;
    if failed {
        return Ok(out);
    }
    let there: BTreeMap<&str, u64> = entries
        .iter()
        .map(|e| (e.path.as_str(), e.revision))
        .collect();
    let mut older = BTreeSet::new();
    for (path, known) in &out {
        let is_newer = match there.get(path.as_str()) {
            Some(revision) => known.revision > *revision,
            // The commit may have deleted it since.
            None => match Line::of(backend, store, path, known)? {
                Some(line) => !store.reaches(at, &line.commit)?,
                None => true,
            },
        };
        if !is_newer {
            older.insert(path.clone());
        }
    }
    out.retain(|path, _| !older.contains(path));
    Ok(out)
}

/// The revisions of a path and those that a taken one builds on.
struct Line {
    all: Vec<api::Revision>,
    /// The commit of the taken revision.
    commit: ObjectId,
    below: BTreeSet<u64>,
}

impl Line {
    /// `None` when no branch of the server the store knows has the revision, or the server does not answer.
    fn of(
        backend: &dyn Backend,
        store: &LocalStore,
        path: &str,
        taken: &FileState,
    ) -> Result<Option<Self>> {
        let api = backend.pyn_server("switch")?;
        let mut branches = vec![None];
        branches.extend(
            store
                .remote_heads()?
                .into_iter()
                .map(|(name, _)| Some(name)),
        );
        for branch in branches {
            let Ok(all) = crate::pyn_server::path_history_at(api, path, branch.as_deref()) else {
                continue;
            };
            let by_id: BTreeMap<u64, &api::Revision> = all.iter().map(|r| (r.id, r)).collect();
            let Some(own) = by_id
                .get(&taken.revision)
                .filter(|r| r.content == taken.hash)
            else {
                continue;
            };
            let commit = parse_id(&own.commit)?;
            let (mut below, mut at) = (BTreeSet::new(), own.base);
            while let Some(id) = at.filter(|id| below.insert(*id)) {
                at = by_id.get(&id).and_then(|r| r.base);
            }
            return Ok(Some(Self { all, commit, below }));
        }
        Ok(None)
    }
}

/// Whether the commit `at`, which has `there` at the path, has a version that comes before the `taken` one.
pub(crate) fn comes_before(
    backend: &dyn Backend,
    store: &LocalStore,
    (at, path, there): (ObjectId, &str, Option<&api::SnapshotEntry>),
    taken: &FileState,
) -> Result<bool> {
    let Some(line) = Line::of(backend, store, path, taken)? else {
        return Ok(false);
    };
    if let Some(there) = there {
        // Content of a commit the server lacks is an edit of the revision it is listed with.
        return Ok(line.below.contains(&there.revision)
            && (line.all.iter()).any(|r| r.id == there.revision && r.content == there.content));
    }
    let reached = store.reach(vec![at])?;
    let last = (line.all.iter())
        .filter(|r| parse_id(&r.commit).is_ok_and(|c| reached.contains(&c)))
        .max_by_key(|r| r.id);
    Ok(last.is_none_or(|r| r.deleted && line.below.contains(&r.id)))
}

/// What a command that goes from one commit to others does with the exclusive files that are newer than the first.
#[derive(Default)]
pub(crate) struct Taken {
    /// Each such file, with the content ids (none for no file) that do not replace it.
    files: BTreeMap<String, (FileState, BTreeSet<Option<String>>)>,
    /// Whether any other version replaces it, as in a pull, which brings the newest. Otherwise it is in the way.
    replaced: bool,
}

/// What becomes of a taken file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fate {
    Carried,
    Replaced,
    InTheWay,
}

impl Taken {
    /// The files that are newer than the commit `at`, whose files are `files`, for a command that brings `targets`.
    pub(crate) fn find(
        backend: &dyn Backend,
        store: &LocalStore,
        state: &State,
        (at, files): (ObjectId, &Files),
        targets: &[ObjectId],
        replaced: bool,
    ) -> Result<Self> {
        let newer = newer(backend, store, state, (at, files), |_, k| is_exclusive(k))?;
        let mut found = Self {
            files: BTreeMap::new(),
            replaced,
        };
        if newer.is_empty() {
            return Ok(found);
        }
        let mut lists = Vec::new();
        for target in targets.iter().filter(|t| **t != at) {
            lists.push((*target, local_switch::entries_at(backend, store, target)?));
        }
        for (path, known) in newer {
            let own = files.get(path.as_bytes()).map(|e| e.id.to_hex());
            let mut under = BTreeSet::from([own]);
            for (target, entries) in &lists {
                let there = entries.iter().find(|e| e.path == path);
                let content = there.map(|e| e.content.clone());
                if !under.contains(&content)
                    && content.as_ref() != Some(&known.hash)
                    && comes_before(backend, store, (*target, &path, there), &known)?
                {
                    under.insert(content);
                }
            }
            found.files.insert(path, (known, under));
        }
        Ok(found)
    }

    /// What becomes of the file at `path` when the command brings `content` there; `None` for a file that is not a
    /// taken one, or that is wanted just as it is.
    pub(crate) fn fate(&self, path: &str, content: Option<&str>) -> Option<Fate> {
        let (known, under) = self.files.get(path)?;
        if content == Some(known.hash.as_str()) {
            return None;
        }
        Some(if under.contains(&content.map(str::to_string)) {
            Fate::Carried
        } else if self.replaced {
            Fate::Replaced
        } else {
            Fate::InTheWay
        })
    }
}

/// The way out when `what` is in the way because it is newer than the branch.
pub(crate) fn catch_up(what: &str) -> String {
    format!(
        "{what} came from the server with `pyn lock` or `pyn update` and your branch does not have it yet: bring the \
         branch up to it first with `pyn pull`, or where it follows none with `pyn fetch` and `pyn merge origin/<branch>`"
    )
}
