//! Rebuilds the record of the files in the working tree (`state/files.toml`) when an interrupted write or a disk error
//! damaged it: the store has what the last commit holds, and the server the revisions.

use std::collections::BTreeMap;

use anyhow::Result;

use crate::backend::Backend;
use crate::local_store::LocalStore;
use crate::workspace::{FileState, Workspace};
use crate::{branch, local_merge, local_switch, merging, workspace_lock};

/// Rebuilds the record if it is damaged or missing and the store can say what it held.
pub fn run(backend: &dyn Backend, ws: &Workspace) -> Result<()> {
    let missing = !ws.state_path().exists();
    if !missing && !ws.state_damaged() {
        return Ok(());
    }
    let Some(store) = LocalStore::open(ws) else {
        return match missing {
            true => Ok(()),
            false => ws.load_state().map(drop),
        };
    };
    let Some(tip) = store.tip(&branch::name(Some(ws)))? else {
        return match missing {
            true => Ok(()),
            false => save(ws, &BTreeMap::new()),
        };
    };
    // During a merge the record holds the merged files, and of a conflicted one what the branch has.
    let stopped = merging::load(ws)?.and_then(|m| m.local);
    let recorded = match &stopped {
        Some(op) => local_merge::recorded_files(&store, op)?,
        None => None,
    };
    let mut files: BTreeMap<String, FileState> = local_switch::entries_at(backend, &store, &tip)?
        .iter()
        .map(|e| (e.path.clone(), branch::state_of(e)))
        .collect();
    if let Some(recorded) = recorded {
        files.retain(|path, _| recorded.contains_key(path));
        for (path, (hash, file_mode)) in recorded {
            let known = files.entry(path).or_insert_with(|| FileState {
                revision: 0,
                hash: String::new(),
                legacy: false,
                mode: "shared".into(),
                file_mode,
            });
            known.hash = hash;
            known.file_mode = file_mode;
        }
    }
    if files.is_empty() && missing {
        return Ok(());
    }
    save(ws, &files)
}

fn save(ws: &Workspace, files: &BTreeMap<String, FileState>) -> Result<()> {
    workspace_lock::take(ws)?;
    ws.save_state(files)?;
    eprintln!(
        "warning: {} was damaged or missing and has been rebuilt from the last commit; `pyn status` shows what differs",
        ws.state_path().display()
    );
    Ok(())
}
