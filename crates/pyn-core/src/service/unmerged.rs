//! Changes to a path that sit on other branches, for a warning when the path is locked.

use pyn_object::ObjectId;
use std::collections::HashSet;

use chrono::{DateTime, Utc};

use super::RepoService;
use super::file_states::FileAt;
use super::pending::Pending;
use crate::error::Result;
use crate::types::{RepoPath, RevisionId, UserId};

/// A version of a path on another branch that the locking branch does not contain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnmergedChange {
    pub branch: String,
    /// `None` for a version no revision names.
    pub revision: Option<RevisionId>,
    pub commit: ObjectId,
    pub author: UserId,
    pub at: DateTime<Utc>,
}

impl RepoService {
    /// Other branches whose current version of `path` is not in `branch`'s history of it, ordered by branch name.
    pub async fn unmerged_changes(
        &self,
        branch: &str,
        path: &RepoPath,
    ) -> Result<Vec<UnmergedChange>> {
        let contained: HashSet<RevisionId> = self
            .history_on(branch, path)
            .await?
            .into_iter()
            .map(|r| r.id)
            .collect();
        let mine = self.head_of(branch).await?;
        let held = match &mine {
            Some(head) => self.head_file(head, path).await?,
            None => None,
        };
        let mut branches = self.meta.list_branches(&self.repo).await?;
        branches.sort_by(|a, b| a.name.cmp(&b.name));
        let mut found = Vec::new();
        for other in branches.iter().filter(|b| b.name != branch) {
            let Some(head) = &other.head else { continue };
            let mut file = self.file_state(head, path).await?;
            // A removal no revision records is one the two branches split over.
            if file.is_none()
                && held.is_some()
                && let Some(mine) = &mine
            {
                let bases = self.meta.merge_bases(&self.repo, mine, head).await?;
                let mut had = false;
                for base in &bases {
                    had |= self.head_file(base, path).await?.is_some();
                }
                if had {
                    let lost = [path.clone()];
                    file = self.removals_since(head, &bases, &lost).await?.remove(path);
                }
            }
            let Some(mut file) = file else { continue };
            if !self
                .lacks(&mine, &held, &contained, head, &mut file)
                .await?
            {
                continue;
            }
            let Some(commit) = file.made else { continue };
            let (author, at) = self.made_by(&file).await?;
            found.push(UnmergedChange {
                branch: other.name.clone(),
                revision: file.number(),
                commit,
                author,
                at,
            });
        }
        Ok(found)
    }

    /// Whether the branch at `mine`, holding `held`, is without `file`, the version at the head `theirs`.
    async fn lacks(
        &self,
        mine: &Option<ObjectId>,
        held: &Option<crate::types::HeadFile>,
        contained: &HashSet<RevisionId>,
        theirs: &ObjectId,
        file: &mut FileAt,
    ) -> Result<bool> {
        if let Some(id) = file.number() {
            return Ok(!contained.contains(&id));
        }
        if !file.deleted {
            let same = held
                .as_ref()
                .is_some_and(|h| h.content == file.content && h.file_mode == file.file_mode);
            if same {
                return Ok(false);
            }
            self.fill_made(theirs, file).await?;
        }
        Ok(match (mine, file.made) {
            (Some(mine), Some(made)) => {
                !self
                    .is_ancestor_in(&Pending::default(), &made, mine)
                    .await?
            }
            _ => true,
        })
    }
}
