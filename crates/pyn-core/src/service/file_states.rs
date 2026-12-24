//! A path as a commit holds it, for merges and policy changes: the tree says what, a revision names it where one does.

use std::collections::{BTreeMap, HashMap, HashSet};

use pyn_object::{FileMode, ObjectId};

use super::RepoService;
use super::fetch::FETCH_MAX_EXAMINED;
use crate::commit_record::TreeChange;
use crate::error::{PynError, Result};
use crate::merge::Version;
use crate::rules::Mode;
use crate::types::{HeadFile, RepoPath, Revision, RevisionId, UserId};

/// A commit that removed a file, by its place among those searched, with what it removed.
type Candidate = (usize, (ObjectId, FileMode));

/// Most commits searched for the one that removed a path no revision row names.
const REMOVAL_SEARCH_MAX: usize = 10_000;

#[derive(Debug, Clone)]
pub(super) struct FileAt {
    pub path: RepoPath,
    pub content: ObjectId,
    pub file_mode: FileMode,
    pub deleted: bool,
    /// `None` for a version no revision names, which only a shared write leaves.
    pub revision: Option<Revision>,
    /// The commit that made it; read on demand for an unnumbered file.
    pub made: Option<ObjectId>,
}

impl FileAt {
    pub(super) fn of(revision: Revision) -> Self {
        Self {
            path: revision.path.clone(),
            content: revision.content,
            file_mode: revision.file_mode,
            deleted: revision.deleted,
            made: Some(revision.commit),
            revision: Some(revision),
        }
    }

    /// A file a tree holds.
    fn live(file: HeadFile) -> Self {
        Self {
            made: file.revision.as_ref().map(|r| r.commit),
            path: file.path,
            content: file.content,
            file_mode: file.file_mode,
            deleted: false,
            revision: file.revision,
        }
    }

    /// A removal no revision records; `content` is what it removed.
    pub(super) fn removal(
        path: RepoPath,
        (content, file_mode): (ObjectId, FileMode),
        made: Option<ObjectId>,
    ) -> Self {
        Self {
            path,
            content,
            file_mode,
            deleted: true,
            revision: None,
            made,
        }
    }

    pub(super) fn number(&self) -> Option<RevisionId> {
        self.revision.as_ref().map(|r| r.id)
    }

    /// Whether it was written while the path was shared.
    pub(super) fn shared(&self) -> bool {
        self.revision
            .as_ref()
            .is_none_or(|r| r.mode == Some(Mode::Shared))
    }

    pub(super) fn version(&self) -> Version {
        Version {
            content: self.content,
            file_mode: self.file_mode,
        }
    }

    /// Both removed, or both holding one file.
    pub(super) fn same(&self, other: &Self) -> bool {
        self.deleted == other.deleted && (self.deleted || self.version() == other.version())
    }

    pub(super) fn change(&self) -> TreeChange {
        TreeChange {
            path: self.path.clone(),
            mode: self.file_mode,
            id: self.content,
            removed: self.deleted,
        }
    }
}

impl RepoService {
    /// The files of `commit`, each with the revision it points at where that is what the tree holds.
    pub(super) async fn files_of(&self, commit: &ObjectId) -> Result<BTreeMap<RepoPath, FileAt>> {
        let found = self.head_files(commit, None, None, usize::MAX).await?;
        Ok(found
            .into_iter()
            .map(|f| (f.path.clone(), FileAt::live(f)))
            .collect())
    }

    /// Each of `paths` in `commit`: the file, or the revision of its removal. A path with neither is left out.
    pub(super) async fn file_states(
        &self,
        commit: &ObjectId,
        paths: &[RepoPath],
    ) -> Result<HashMap<RepoPath, FileAt>> {
        let live = self.head_files_at(commit, paths).await?;
        let mut found: HashMap<RepoPath, FileAt> = live
            .into_iter()
            .map(|f| (f.path.clone(), FileAt::live(f)))
            .collect();
        let gone: Vec<RepoPath> = paths
            .iter()
            .filter(|p| !found.contains_key(*p))
            .cloned()
            .collect();
        if !gone.is_empty() {
            for rev in self.meta.revisions_at(&self.repo, commit, &gone).await? {
                rev.verify()?;
                if rev.deleted {
                    found.insert(rev.path.clone(), FileAt::of(rev));
                }
            }
        }
        Ok(found)
    }

    /// `file_states` of one path.
    pub(super) async fn file_state(
        &self,
        commit: &ObjectId,
        path: &RepoPath,
    ) -> Result<Option<FileAt>> {
        let mut found = self.file_states(commit, std::slice::from_ref(path)).await?;
        Ok(found.remove(path))
    }

    /// Fills in the commit that made `file`, a live file of the stored commit `at`.
    pub(super) async fn fill_made(&self, at: &ObjectId, file: &mut FileAt) -> Result<()> {
        if file.made.is_none() {
            let found = self.meta.file_at(&self.repo, at, &file.path).await?;
            file.made = Some(found.map_or(*at, |f| f.commit));
        }
        Ok(())
    }

    /// The user who pushed the commit that made `file` and when it was made.
    pub(super) async fn made_by(
        &self,
        file: &FileAt,
    ) -> Result<(UserId, chrono::DateTime<chrono::Utc>)> {
        if let Some(r) = &file.revision {
            return Ok((r.author.clone(), r.created_at));
        }
        let made = file
            .made
            .ok_or_else(|| PynError::Storage(format!("no commit for {}", file.path)))?;
        let found = self.meta.file_at(&self.repo, &made, &file.path).await?;
        let commit = self.meta.get_commit(&self.repo, &made).await?;
        let at = commit
            .ok_or_else(|| PynError::CommitNotFound(made.to_hex()))?
            .created_at;
        let by = found.and_then(|f| f.pushed_by);
        Ok((by.unwrap_or_else(|| UserId::new("unknown")), at))
    }

    /// Whether `a` was stored after `b`: by number when both have one, else by the order of their commits.
    pub(super) async fn newer(&self, a: &FileAt, b: &FileAt) -> Result<bool> {
        if let (Some(x), Some(y)) = (a.number(), b.number()) {
            return Ok(x > y);
        }
        let mut seqs = [u64::MAX; 2];
        for (seq, file) in seqs.iter_mut().zip([a, b]) {
            if let Some(made) = &file.made {
                *seq = self
                    .meta
                    .commit_seq(&self.repo, made)
                    .await?
                    .unwrap_or(u64::MAX);
            }
        }
        Ok(seqs[0] > seqs[1])
    }

    /// The removal of each of `paths`, which `tip` lacks and `bases` hold: its pointer, else the commit since the bases
    /// that removed it without recording it. A removal revision in every base's history is an older one.
    pub(super) async fn removals_since(
        &self,
        tip: &ObjectId,
        bases: &[ObjectId],
        paths: &[RepoPath],
    ) -> Result<HashMap<RepoPath, FileAt>> {
        let mut found = HashMap::new();
        let mut wanted = HashSet::new();
        for path in paths {
            let rev = self.meta.revision_at(&self.repo, tip, path).await?;
            rev.iter().try_for_each(Revision::verify)?;
            match rev.filter(|r| r.deleted) {
                Some(r) if !self.in_all(&r.commit, bases).await? => {
                    found.insert(path.clone(), FileAt::of(r));
                }
                _ => {
                    wanted.insert(path.clone());
                }
            }
        }
        if wanted.is_empty() {
            return Ok(found);
        }
        let commits = self
            .meta
            .missing_commits(
                &self.repo,
                &[*tip],
                bases,
                None,
                REMOVAL_SEARCH_MAX + 1,
                FETCH_MAX_EXAMINED,
            )
            .await?;
        if commits.len() > REMOVAL_SEARCH_MAX {
            return Err(PynError::InvalidRequest(format!(
                "more than {REMOVAL_SEARCH_MAX} commits since the histories split; merge in smaller steps"
            )));
        }
        // Newest first: each commit that dropped a wanted path from its first parent.
        let mut removals: HashMap<RepoPath, Vec<Candidate>> = HashMap::new();
        for (n, c) in commits.iter().enumerate().rev() {
            let Some(first) = c.parents.first() else {
                continue;
            };
            let (changes, _) = self.tree_diff(Some(first), &c.id, usize::MAX).await?;
            for d in changes {
                if let (Some(was), None) = (d.old, d.new)
                    && wanted.contains(&d.path)
                {
                    removals.entry(d.path).or_default().push((n, was));
                }
            }
        }
        for (path, made) in removals {
            let mut made = made.into_iter();
            let Some(mut at) = made.next() else { continue };
            // A merge that took the removal from another parent did not make it.
            'older: loop {
                let parents = commits.get(at.0).map_or(&[][..], |c| &c.parents);
                for parent in parents.iter().skip(1) {
                    if self.head_file(parent, &path).await?.is_some() {
                        continue;
                    }
                    for older in made.by_ref() {
                        let Some(c) = commits.get(older.0) else {
                            continue;
                        };
                        if self.meta.is_ancestor(&self.repo, &c.id, parent).await? {
                            at = older;
                            continue 'older;
                        }
                    }
                }
                break;
            }
            let maker = commits.get(at.0).map(|c| c.id);
            // A removal its commit recorded is read from the pointers alone, which `tip` has none of.
            if let Some(maker) = &maker {
                let recorded = self.meta.revision_at(&self.repo, maker, &path).await?;
                if recorded.is_some_and(|r| r.deleted) {
                    continue;
                }
            }
            let (content, mode) = at.1;
            found.insert(path.clone(), FileAt::removal(path, (content, mode), maker));
        }
        Ok(found)
    }

    async fn in_all(&self, commit: &ObjectId, bases: &[ObjectId]) -> Result<bool> {
        for base in bases {
            if !self.meta.is_ancestor(&self.repo, commit, base).await? {
                return Ok(false);
            }
        }
        Ok(!bases.is_empty())
    }
}
