//! The stored versions a blame of one path reads, so a workspace's local store can bring the absent ones in one batch.

use std::collections::HashSet;

use anyhow::Result;
use pyn_gitwork::Pathspec;
use pyn_object::{FileMode, ObjectId};

use super::GitHome;

/// Contents the local store does not hold and blame needs.
#[derive(Debug)]
pub(crate) struct Missing(pub Vec<ObjectId>);

impl std::fmt::Display for Missing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} contents are not in the local store", self.0.len())
    }
}

impl std::error::Error for Missing {}

fn is_file(mode: FileMode) -> bool {
    matches!(
        mode,
        FileMode::Regular | FileMode::Executable | FileMode::Symlink
    )
}

/// Fails with [`Missing`] when a version of `path`, or a file it may have been renamed from, is not stored.
pub(super) fn ensure_held(
    git: &GitHome,
    starts: &[ObjectId],
    hidden: &HashSet<ObjectId>,
    path: &[u8],
) -> Result<()> {
    let mut blobs = HashSet::new();
    let mut seen = HashSet::new();
    let mut stack = starts.to_vec();
    while let Some(id) = stack.pop() {
        if hidden.contains(&id) || !seen.insert(id) {
            continue;
        }
        let commit = git.repo.commit(&id)?;
        let here = git
            .repo
            .entry_at(&commit.tree, path)?
            .filter(|e| is_file(e.mode));
        if let Some(e) = &here {
            blobs.insert(e.id);
        }
        for parent in &commit.parents {
            stack.push(*parent);
            if here.is_none() || hidden.contains(parent) {
                continue;
            }
            let before = git.repo.commit(parent)?.tree;
            if git
                .repo
                .entry_at(&before, path)?
                .is_some_and(|e| !e.mode.is_tree())
            {
                continue;
            }
            for change in
                git.repo
                    .diff_trees(Some(&before), Some(&commit.tree), &Pathspec::default())?
            {
                if let (Some(old), None) = (change.old, change.new)
                    && is_file(old.mode)
                {
                    blobs.insert(old.id);
                }
            }
        }
    }
    let mut absent = Vec::new();
    for id in blobs {
        if !git.repo.objects().contains(&id)? {
            absent.push(id);
        }
    }
    if absent.is_empty() {
        Ok(())
    } else {
        Err(Missing(absent).into())
    }
}
