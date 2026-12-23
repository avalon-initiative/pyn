//! Where a shared file's copy stands to a version of it: git's three-way check, per path.

use std::collections::hash_map::Entry as Slot;
use std::collections::{HashMap, HashSet, VecDeque};

use anyhow::Result;
use pyn_gitwork::{Entry, Pathspec};
use pyn_object::ObjectId;

use crate::local_store::{Files, LocalStore, parse_id};
use crate::taken::is_at;
use crate::workspace::FileState;

/// How the copy's base and another version differ from their merge base.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Relation {
    Same,
    /// Only the other version changed.
    Older,
    /// Only the copy's base changed.
    Newer,
    Diverged,
    Unknown,
}

impl Relation {
    /// Whether an edit of the copy would undo a change of the other version, or may do so.
    pub(crate) fn lacks(self) -> bool {
        matches!(self, Self::Older | Self::Diverged | Self::Unknown)
    }
}

/// The version compared with.
#[derive(Clone, Copy)]
pub(crate) enum Version<'e> {
    Commit(ObjectId),
    /// A file of a server listing whose commit the store lacks.
    Listed(Option<&'e Entry>),
}

/// Reads each commit's files and each pair's merge bases once.
pub(crate) struct Relations<'a> {
    store: &'a LocalStore,
    head: Option<ObjectId>,
    /// The newest server commit of the branch known here.
    published: Option<ObjectId>,
    files: HashMap<ObjectId, Files>,
    bases: HashMap<(ObjectId, ObjectId), Vec<ObjectId>>,
    history: HashMap<ObjectId, History>,
}

impl<'a> Relations<'a> {
    pub(crate) fn new(store: &'a LocalStore, branch: &str) -> Result<Self> {
        Ok(Self {
            store,
            head: store.tip(branch)?,
            published: store.published(branch)?,
            files: HashMap::new(),
            bases: HashMap::new(),
            history: HashMap::new(),
        })
    }

    pub(crate) fn head(&self) -> Option<ObjectId> {
        self.head
    }

    fn entry(&mut self, commit: ObjectId, path: &str) -> Result<Option<Entry>> {
        let files = match self.files.entry(commit) {
            Slot::Occupied(found) => found.into_mut(),
            Slot::Vacant(free) => free.insert(crate::local_merge::flat(self.store, Some(commit))?),
        };
        Ok(files.get(path.as_bytes()).copied())
    }

    fn holds(&mut self, commit: ObjectId, path: &str, known: &FileState) -> Result<bool> {
        Ok(is_at(known, self.entry(commit, path)?.as_ref()))
    }

    /// The commit the copy builds on: HEAD if it has the copy, else the recorded one, else the published tip.
    fn base(&mut self, path: &str, known: &FileState) -> Result<Option<ObjectId>> {
        let recorded = match known.base_commit().and_then(|c| parse_id(&c).ok()) {
            Some(commit) if self.store.has(&commit)? => Some(commit),
            _ => None,
        };
        for commit in [self.head, recorded, self.published].into_iter().flatten() {
            if self.holds(commit, path, known)? {
                return Ok(Some(commit));
            }
        }
        Ok(None)
    }

    pub(crate) fn of(
        &mut self,
        path: &str,
        known: &FileState,
        other: Version<'_>,
    ) -> Result<Relation> {
        let (there, at) = match other {
            Version::Commit(at) => (self.entry(at, path)?, Some(at)),
            Version::Listed(entry) => (entry.copied(), self.published),
        };
        if is_at(known, there.as_ref()) {
            return Ok(Relation::Same);
        }
        let Some(at) = at else {
            return Ok(Relation::Unknown);
        };
        let Some(base) = self.base(path, known)? else {
            let history = self.history.entry(at).or_insert_with(|| History::new(at));
            return Ok(match history.has(self.store, path, known)? {
                true => Relation::Older,
                false => Relation::Unknown,
            });
        };
        // A server commit beyond the published tip cannot be placed against a listing the store lacks.
        if matches!(other, Version::Listed(_))
            && Some(base) != self.head
            && !self.store.reaches(at, &base)?
        {
            return Ok(Relation::Unknown);
        }
        let merge_bases = match self.bases.get(&(base, at)) {
            Some(found) => found.clone(),
            None => {
                let found = self.store.merge_bases(base, at)?;
                self.bases.insert((base, at), found.clone());
                found
            }
        };
        let mine = self.entry(base, path)?;
        let (mut mine_same, mut there_same) = (!merge_bases.is_empty(), !merge_bases.is_empty());
        for id in merge_bases {
            let was = self.entry(id, path)?;
            mine_same &= was == mine;
            there_same &= was == there;
        }
        Ok(match (mine == there, mine_same, there_same) {
            (true, ..) => Relation::Same,
            (_, true, false) => Relation::Older,
            (_, false, true) => Relation::Newer,
            _ => Relation::Diverged,
        })
    }
}

impl Relations<'_> {
    /// The commits of `tip` that changed `path` and that the copy's base lacks, newest first; only the newest when the
    /// base is unknown. The flag says whether it is known.
    pub(crate) fn lost(
        &mut self,
        path: &str,
        known: &FileState,
        tip: ObjectId,
    ) -> Result<(Vec<(ObjectId, String)>, bool)> {
        let base = self.base(path, known)?;
        let (store, repo) = (self.store, self.store.repo());
        let mut seen = match base {
            Some(base) => store.reach(vec![base])?,
            None => HashSet::new(),
        };
        let (mut found, mut queue) = (Vec::new(), VecDeque::from([tip]));
        while let Some(id) = queue.pop_front() {
            if !seen.insert(id) {
                continue;
            }
            let commit = repo.commit(&id)?;
            // As `git log <path>`: a merge counts only when it differs from every parent.
            let mut changed = !commit.parents.is_empty();
            for parent in &commit.parents {
                let tree = repo.commit(parent)?.tree;
                let changes =
                    repo.diff_trees(Some(&tree), Some(&commit.tree), &Pathspec::default())?;
                changed &= changes.iter().any(|c| c.path == path.as_bytes());
            }
            if changed || commit.parents.is_empty() && self.entry(id, path)?.is_some() {
                let message = String::from_utf8_lossy(&commit.message);
                let subject = message.lines().next().unwrap_or_default();
                found.push((id, subject.to_string()));
                if base.is_none() {
                    break;
                }
            }
            queue.extend(commit.parents);
        }
        Ok((found, base.is_some()))
    }
}

/// The versions paths had before a change on the way to a commit, read only as far as needed.
struct History {
    queue: VecDeque<ObjectId>,
    seen: HashSet<ObjectId>,
    had: HashMap<Vec<u8>, Vec<Entry>>,
}

impl History {
    fn new(at: ObjectId) -> Self {
        Self {
            queue: VecDeque::from([at]),
            seen: HashSet::from([at]),
            had: HashMap::new(),
        }
    }

    /// Whether an ancestor, on any line, had the file as `known` records it.
    fn has(&mut self, store: &LocalStore, path: &str, known: &FileState) -> Result<bool> {
        let (mut looked, repo) = (0, store.repo());
        loop {
            let entries = self.had.get(path.as_bytes()).map_or(&[][..], Vec::as_slice);
            if entries.iter().skip(looked).any(|e| is_at(known, Some(e))) {
                return Ok(true);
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
                        self.had.entry(change.path).or_default().push(old);
                    }
                }
                if self.seen.insert(parent) {
                    self.queue.push_back(parent);
                }
            }
        }
    }
}
