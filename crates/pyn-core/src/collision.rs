//! The same-path rule every commit passes (decision #1827): no new spelling of a path the branch has.

use std::collections::{BTreeMap, BTreeSet};

use pyn_object::{ObjectId, path_key};

use crate::error::{PynError, Result};
use crate::types::RepoPath;

/// Live content by path; a path it does not name is absent.
pub type Contents = BTreeMap<RepoPath, ObjectId>;

/// The paths a commit adds: given content by `changes` and absent in `parent`.
pub fn added<'a>(
    changes: &'a BTreeMap<RepoPath, Option<ObjectId>>,
    parent: &'a Contents,
) -> impl Iterator<Item = (&'a RepoPath, ObjectId)> {
    changes
        .iter()
        .filter_map(|(p, id)| id.filter(|_| !parent.contains_key(p)).map(|id| (p, id)))
}

/// `PathCollision` when an added path is another spelling of one the result holds, or replaces one with other bytes.
/// `parent` and `other` (a merge's second parent) hold at least the changed paths and every other spelling of them.
pub fn check(
    changes: &BTreeMap<RepoPath, Option<ObjectId>>,
    parent: &Contents,
    other: Option<&Contents>,
) -> Result<()> {
    let new: Vec<_> = added(changes, parent).collect();
    if new.is_empty() {
        return Ok(());
    }
    let mut spellings: BTreeMap<String, BTreeSet<&RepoPath>> = BTreeMap::new();
    for p in parent.keys().chain(changes.keys()) {
        spellings.entry(path_key(p.as_str())).or_default().insert(p);
    }
    let theirs = |p: &RepoPath| other.is_some_and(|o| o.contains_key(p));
    for (path, content) in new {
        for &twin in spellings
            .get(&path_key(path.as_str()))
            .into_iter()
            .flatten()
        {
            if twin == path {
                continue;
            }
            let before = parent.get(twin);
            let after = changes.get(twin).map_or(before, Option::as_ref);
            let refused = match after {
                // A pair the merged side already holds is existing data.
                Some(_) => !(theirs(path) && theirs(twin)),
                // A rename keeps the bytes, unless the merged side already made it.
                None => before.is_some_and(|b| *b != content) && !(theirs(path) && !theirs(twin)),
            };
            if refused {
                return Err(PynError::PathCollision {
                    path: path.clone(),
                    existing: twin.clone(),
                    identical: after.or(before) == Some(&content),
                });
            }
        }
    }
    Ok(())
}
