//! Files that are here at a newer revision than the last commit has: `pyn lock` and `pyn update <path>` bring one in
//! and leave the branch where it is. Such a file is no edit; it is carried along like one until the branch has it too.

use std::cmp::Ordering;
use std::collections::BTreeMap;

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

/// The records `wanted` picks that the commit `at`, whose files are `files`, does not build on. With no answer from the
/// server a record that differs counts as newer, so nothing is put back on a guess.
pub(crate) fn newer(
    lines: &mut Lines<'_>,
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
    let (entries, failed) = local_switch::entries_checked(lines.backend, store, &at)?;
    if failed {
        return Ok(out);
    }
    let there: BTreeMap<&str, u64> = entries
        .iter()
        .map(|e| (e.path.as_str(), e.revision))
        .collect();
    // The store knows most files that are older, which saves asking the server about each.
    let lower = out
        .iter()
        .filter(|(path, k)| there.get(path.as_str()).is_some_and(|r| *r > k.revision))
        .map(|(path, k)| (path.clone(), (k.hash.clone(), k.file_mode)))
        .collect();
    let mut older = crate::state_repair::had_before(store, &at, &lower)?;
    for (path, known) in &out {
        let is_newer = match there.get(path.as_str()) {
            _ if older.contains(path) => continue,
            Some(revision) => !lines.includes(path, *revision, known.revision)?,
            // The commit may have deleted it since.
            None => match lines.of(path, known.revision)? {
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

/// A revision of a path with those that it builds on.
pub(crate) struct Line {
    commit: ObjectId,
    content: String,
    /// The revisions in the history of its commit, by number, with their content.
    upto: BTreeMap<u64, String>,
}

/// What the server says of the revisions of paths, each asked for once. Revisions are numbered across all branches, so
/// only the history of a revision says which others it builds on.
pub(crate) struct Lines<'a> {
    backend: &'a dyn Backend,
    store: Option<&'a LocalStore>,
    known: BTreeMap<(String, u64), Option<Line>>,
}

impl<'a> Lines<'a> {
    pub(crate) fn new(backend: &'a dyn Backend, store: Option<&'a LocalStore>) -> Self {
        Self {
            backend,
            store,
            known: BTreeMap::new(),
        }
    }

    /// Whether `revision` is `other` or builds on it; not when the server does not say so.
    pub(crate) fn includes(&mut self, path: &str, revision: u64, other: u64) -> Result<bool> {
        // A revision never builds on one with a higher number.
        if other >= revision || other == 0 {
            return Ok(other == revision || other == 0);
        }
        if self.store.is_some_and(LocalStore::standalone) {
            return Ok(true);
        }
        let line = self.of(path, revision)?;
        Ok(line.is_some_and(|l| l.upto.contains_key(&other)))
    }

    /// Whether the server's branch has the revision while its commit `at` does not yet; not when the server does not say
    /// so.
    pub(crate) fn came_after(&self, path: &str, revision: u64, at: &ObjectId) -> Result<bool> {
        let has = |all: Vec<api::Revision>| all.iter().any(|r| r.id == revision);
        let then = self.history(path, Some(&at.to_hex()))?;
        Ok(then.is_some_and(|all| !has(all)) && self.history(path, None)?.is_some_and(has))
    }

    /// `None` when no branch of the server that is known here has the revision, or the server does not answer.
    fn of(&mut self, path: &str, revision: u64) -> Result<Option<&Line>> {
        let key = (path.to_string(), revision);
        if !self.known.contains_key(&key) {
            let found = self.find(path, revision)?;
            self.known.insert(key.clone(), found);
        }
        Ok(self.known.get(&key).and_then(Option::as_ref))
    }

    fn find(&self, path: &str, revision: u64) -> Result<Option<Line>> {
        let mut branches = vec![None];
        if let Some(store) = self.store {
            let heads = store.remote_heads()?.into_iter();
            branches.extend(heads.map(|(name, _)| Some(name)));
        }
        for branch in branches {
            let all = self.history(path, branch.as_deref())?.unwrap_or_default();
            let Some(own) = all.into_iter().find(|r| r.id == revision) else {
                continue;
            };
            let Some(upto) = self.history(path, Some(&own.commit))? else {
                return Ok(None);
            };
            return Ok(Some(Line {
                commit: parse_id(&own.commit)?,
                content: own.content,
                upto: upto.into_iter().map(|r| (r.id, r.content)).collect(),
            }));
        }
        Ok(None)
    }

    /// The revisions of `path` in the history of a branch or commit, oldest first; `None` when they cannot be had.
    fn history(&self, path: &str, at: Option<&str>) -> Result<Option<Vec<api::Revision>>> {
        let api = self.backend.pyn_server("history")?;
        Ok(crate::pyn_server::path_history_at(api, path, at).ok())
    }

    /// The newest revision of `path` in the server's commits that `at` builds on; the outer `None` when the server does
    /// not say.
    fn last_at(
        &self,
        store: &LocalStore,
        path: &str,
        at: ObjectId,
    ) -> Result<Option<Option<api::Revision>>> {
        let mut last: Option<api::Revision> = None;
        for base in local_switch::newest_known(store, &at, &store.on_server()?)? {
            let Some(all) = self.history(path, Some(&base.to_hex()))? else {
                return Ok(None);
            };
            last = last.into_iter().chain(all).max_by_key(|r| r.id);
        }
        Ok(Some(last))
    }

    /// How the version `there` of the commit `at` stands to the `taken` one: before it, after it, or neither.
    pub(crate) fn order(
        &mut self,
        store: &LocalStore,
        (at, path, there): (ObjectId, &str, Option<&api::SnapshotEntry>),
        taken: &FileState,
    ) -> Result<Option<Ordering>> {
        let last = match there {
            Some(_) => None,
            None => match self.last_at(store, path, at)? {
                Some(last) => last,
                None => return Ok(None),
            },
        };
        let Some(line) = self.of(path, taken.revision)? else {
            return Ok(None);
        };
        let (before, revision) = match (there, &last) {
            _ if line.content != taken.hash => return Ok(None),
            // Content of a commit the server lacks is an edit of the revision it is listed with.
            (Some(there), _) => (
                there.revision != taken.revision
                    && line.upto.get(&there.revision) == Some(&there.content),
                there.revision,
            ),
            (None, Some(last)) => (
                last.deleted && last.id != taken.revision && line.upto.contains_key(&last.id),
                last.id,
            ),
            (None, None) => (true, 0),
        };
        if before {
            return Ok(Some(Ordering::Less));
        }
        let after = revision > 0 && self.includes(path, revision, taken.revision)?;
        Ok(after.then_some(Ordering::Greater))
    }
}

/// What a command that goes from one commit to others does with the exclusive files that are newer than the first.
#[derive(Default)]
pub(crate) struct Taken {
    /// Each such file, with what becomes of it for the content ids (none for no file) that are known to come before or
    /// after it.
    files: BTreeMap<String, (FileState, BTreeMap<Option<String>, Fate>)>,
    /// Whether any other version replaces it, as in a pull, which brings the newest. Otherwise it is in the way.
    replaced: bool,
    /// The commit they are newer than.
    pub(crate) at: Option<ObjectId>,
}

/// What becomes of a taken file. A later version replaces it as an update does, and only an edit of it is in the way.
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
        let mut lines = Lines::new(backend, Some(store));
        let newer = newer(&mut lines, store, state, (at, files), |_, k| {
            is_exclusive(k)
        })?;
        let mut found = Self {
            files: BTreeMap::new(),
            replaced,
            at: Some(at),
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
            let mut fates = BTreeMap::from([(own, Fate::Carried)]);
            for (target, entries) in &lists {
                let there = entries.iter().find(|e| e.path == path);
                let content = there.map(|e| e.content.clone());
                if fates.contains_key(&content) || content.as_ref() == Some(&known.hash) {
                    continue;
                }
                match lines.order(store, (*target, &path, there), &known)? {
                    Some(Ordering::Less) => fates.insert(content, Fate::Carried),
                    Some(_) => fates.insert(content, Fate::Replaced),
                    None => None,
                };
            }
            found.files.insert(path, (known, fates));
        }
        Ok(found)
    }

    /// What becomes of the file at `path` when the command brings `content` there; `None` for a file that is not a
    /// taken one, or that is wanted just as it is.
    pub(crate) fn fate(&self, path: &str, content: Option<&str>) -> Option<Fate> {
        let (known, fates) = self.files.get(path)?;
        if content == Some(known.hash.as_str()) {
            return None;
        }
        let other = match self.replaced {
            true => Fate::Replaced,
            false => Fate::InTheWay,
        };
        let found = fates.get(&content.map(str::to_string));
        Some(found.copied().unwrap_or(other))
    }
}

/// The way out when the taken files `paths` are in the way on the branch whose last commit is `at`: the command that puts
/// each back to the branch's version.
pub(crate) fn put_back(store: &LocalStore, at: ObjectId, paths: &[String]) -> Result<String> {
    let flat = |id| crate::local_merge::flat(store, Some(id));
    let own = flat(at)?;
    let mut bases = Vec::new();
    for base in local_switch::newest_known(store, &at, &store.on_server()?)? {
        bases.push((base, flat(base)?));
    }
    let mut out = String::from(
        "hint: these came from the server with `pyn lock` or `pyn update`, and the version that would replace them does \
         not build on them; the server keeps them, so put your branch's version back and run the command again:",
    );
    for path in paths {
        let key = path.as_bytes();
        let same = bases
            .iter()
            .find(|(_, files)| files.get(key) == own.get(key));
        if let Some((base, _)) = same.or(bases.first()) {
            let base = base.to_hex();
            let base = crate::snapshot::short(&base);
            out.push_str(&format!("\n\tpyn update --revision {base} {path}"));
        }
    }
    Ok(out)
}
