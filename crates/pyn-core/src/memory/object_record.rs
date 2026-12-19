//! The object record of the memory store: one row per stored piece of content, kept as `repo_objects` is.

use std::collections::HashMap;

use pyn_object::ObjectId;

use super::State;
use crate::error::{PynError, Result};
use crate::types::{NewRevision, RepoId, RepoStorage};

/// One stored piece: its length, the path that first made the repository keep it and the pieces of a large file.
#[derive(Clone, Debug)]
pub(super) struct ObjectRow {
    pub size: u64,
    pub first_path: Option<String>,
    pub chunks: Option<Vec<ObjectId>>,
}

impl ObjectRow {
    fn new(size: u64, chunks: Option<Vec<ObjectId>>) -> Self {
        Self {
            size,
            first_path: None,
            chunks,
        }
    }
}

/// What a commit's revision tells the naming step.
pub(super) struct Naming {
    pub path: String,
    pub content: ObjectId,
    pub size: u64,
    pub from_client: bool,
    pub pieces: Vec<(ObjectId, u64)>,
}

impl Naming {
    pub(super) fn of<'a>(items: impl Iterator<Item = &'a NewRevision>) -> Vec<Self> {
        items
            .filter(|r| !r.deleted)
            .map(|r| Self {
                path: r.path.as_str().to_string(),
                content: r.content,
                size: r.size,
                from_client: r.from_client,
                pieces: r.pieces.clone(),
            })
            .collect()
    }
}

impl State {
    /// Inserts the row of `id` and of each piece that has none; a row without a list takes `pieces` as its list.
    pub(super) fn note_object(
        &mut self,
        repo: &RepoId,
        id: &ObjectId,
        size: u64,
        pieces: &[(ObjectId, u64)],
    ) {
        let list = (!pieces.is_empty()).then(|| pieces.iter().map(|(p, _)| *p).collect());
        let row = self
            .objects
            .entry((repo.clone(), *id))
            .or_insert_with(|| ObjectRow::new(size, None));
        if row.chunks.is_none() {
            row.chunks = list;
        }
        for (piece, len) in pieces {
            self.objects
                .entry((repo.clone(), *piece))
                .or_insert_with(|| ObjectRow::new(*len, None));
        }
    }

    /// Gives `chunks` of an assembled object to its row, whose pieces are rows already.
    pub(super) fn note_assembled(&mut self, repo: &RepoId, id: &ObjectId, chunks: &[ObjectId]) {
        if let Some(row) = self.objects.get_mut(&(repo.clone(), *id))
            && row.chunks.is_none()
            && !chunks.is_empty()
        {
            row.chunks = Some(chunks.to_vec());
        }
    }

    /// Refuses a commit that names a client's id the repository has no row for; changes nothing.
    pub(super) fn check_names(&self, repo: &RepoId, names: &[Naming]) -> Result<()> {
        for n in names {
            if n.from_client && !self.objects.contains_key(&(repo.clone(), n.content)) {
                return Err(PynError::ObjectMissing(n.content.to_string()));
            }
        }
        Ok(())
    }

    /// Names the content of a commit: rows the server made itself are inserted, `first_path` is set where empty, on
    /// the pieces of a list too.
    pub(super) fn name_objects(&mut self, repo: &RepoId, names: &[Naming]) -> Result<()> {
        self.check_names(repo, names)?;
        for n in names {
            if !n.from_client {
                self.note_object(repo, &n.content, n.size, &n.pieces);
            }
            let key = (repo.clone(), n.content);
            let mut pieces = Vec::new();
            if let Some(row) = self.objects.get_mut(&key) {
                row.first_path.get_or_insert_with(|| n.path.clone());
                pieces = row.chunks.clone().unwrap_or_default();
            }
            for piece in pieces {
                if let Some(row) = self.objects.get_mut(&(repo.clone(), piece)) {
                    row.first_path.get_or_insert_with(|| n.path.clone());
                }
            }
        }
        Ok(())
    }

    /// The totals of `repo` as a full sum over its rows.
    pub(super) fn storage_of(&self, repo: &RepoId) -> RepoStorage {
        let mut out = RepoStorage::default();
        for ((r, _), row) in &self.objects {
            if r != repo || row.chunks.is_some() {
                continue;
            }
            match row.first_path {
                Some(_) => out.named += row.size,
                None => out.unnamed += row.size,
            }
        }
        let mut pieces: HashMap<ObjectId, u64> = HashMap::new();
        for ((r, _), list) in &self.lfs_lists {
            if r == repo {
                pieces.extend(list.iter().copied());
            }
        }
        out.lfs = self
            .lfs
            .iter()
            .filter(|((r, oid), _)| {
                r == repo && !self.lfs_lists.contains_key(&(r.clone(), oid.clone()))
            })
            .map(|(_, o)| o.size)
            .sum::<u64>()
            + pieces.values().sum::<u64>();
        out.leftover = self
            .failed
            .iter()
            .filter(|(r, _, _)| r == repo)
            .map(|(_, bytes, _)| bytes)
            .sum();
        out
    }
}
