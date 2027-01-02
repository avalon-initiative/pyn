//! A conflicted submodule entry (pyn#2959): it has no content to merge, so the person picks a side. Either side may
//! be the entry, a file that replaced it, or nothing.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result};
use pyn_gitwork::Entry;
use pyn_object::{FileMode, ObjectId};
use pyn_proto as api;
use serde::{Deserialize, Serialize};

use crate::backend::Backend;
use crate::local_store::{ALGORITHM, LocalStore, file_mode};
use crate::local_sync::{Conflict, api_mode};
use crate::localfile;
use crate::merging;
use crate::staging::Index;
use crate::workspace::{FileState, Workspace, hash_of, set_read_only};

/// What one side has: a file of `mode`, or with none the submodule entry that names `id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct LinkSide {
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mode: Option<api::FileMode>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct LinkSides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ours: Option<LinkSide>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    theirs: Option<LinkSide>,
}

impl LinkSides {
    pub(crate) fn get(&self, theirs: bool) -> Option<&LinkSide> {
        if theirs { &self.theirs } else { &self.ours }.as_ref()
    }
}

fn link_side(entry: Option<Entry>) -> Result<Option<LinkSide>> {
    entry
        .map(|e| {
            Ok(LinkSide {
                id: e.id.to_hex(),
                mode: match e.mode {
                    FileMode::Gitlink => None,
                    mode => Some(api_mode(mode)?),
                },
            })
        })
        .transpose()
}

/// The sides of the conflicts that hold a submodule entry.
pub(crate) fn of(conflicts: &BTreeMap<Vec<u8>, Conflict>) -> Result<BTreeMap<String, LinkSides>> {
    conflicts
        .iter()
        .filter(|(_, c)| c.is_link())
        .map(|(p, c)| {
            let sides = LinkSides {
                ours: link_side(c.ours)?,
                theirs: link_side(c.theirs)?,
            };
            Ok((String::from_utf8_lossy(p).into_owned(), sides))
        })
        .collect()
}

/// The submodule conflicts no side has been picked for.
pub(crate) fn unresolved(ws: &Workspace) -> Result<BTreeSet<String>> {
    let Some(state) = merging::load(ws)? else {
        return Ok(BTreeSet::new());
    };
    let Some(op) = &state.local else {
        return Ok(BTreeSet::new());
    };
    Ok(op
        .links()
        .keys()
        .filter(|p| state.paths.get(*p).is_some_and(|t| t.conflict.is_some()))
        .cloned()
        .collect())
}

/// Puts `side` at `path` in the work tree and returns the entry the merged tree holds for it. With no side, `keep`
/// leaves what is on disk.
pub(crate) fn take(
    backend: &dyn Backend,
    ws: &Workspace,
    store: &LocalStore,
    path: &str,
    side: Option<&LinkSide>,
    keep: bool,
) -> Result<Option<Entry>> {
    let mut state = ws.load_state()?;
    let abs = ws.dest(path)?;
    let there = std::fs::symlink_metadata(&abs).ok();
    let folder = there.as_ref().is_some_and(|m| m.is_dir());
    let entry = match side {
        Some(LinkSide {
            id,
            mode: Some(mode),
        }) => {
            let bytes = store.blob(backend, id)?;
            if !folder {
                set_read_only(&abs, false)?;
            }
            ws.write_file(path, &bytes)?;
            localfile::apply(&abs, path, *mode)?;
            state.insert(
                path.to_string(),
                FileState {
                    revision: Some(0),
                    hash: hash_of(&bytes),
                    legacy: false,
                    mode: "shared".into(),
                    file_mode: *mode,
                    base: None,
                    exclusive_hash: None,
                },
            );
            Some(file_mode(*mode))
        }
        other => {
            if there.is_some() && !folder && !keep {
                std::fs::remove_file(&abs).with_context(|| format!("removing {path}"))?;
            }
            state.remove(path);
            if other.is_some() {
                ws.dest_with_parents(&format!("{path}/_"))?;
                Some(FileMode::Gitlink)
            } else {
                // One that holds something stays, as git leaves it.
                if folder && !keep {
                    let _ = std::fs::remove_dir(&abs);
                }
                None
            }
        }
    };
    ws.save_state(&state)?;
    let mut index = Index::load(ws)?;
    if index.entries.remove(path).is_some() {
        index.save(ws)?;
    }
    entry
        .zip(side)
        .map(|(mode, s)| {
            Ok(Entry {
                mode,
                id: ObjectId::from_hex(ALGORITHM, &s.id)?,
            })
        })
        .transpose()
}
