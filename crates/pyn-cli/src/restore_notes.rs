//! What `pyn restore` brought back and is not committed yet, and the commit headers that carry it to the server, which
//! checks the restore permission and records it (`pyn_object::RESTORED_FROM`).

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::Result;
use pyn_gitwork::Pathspec;
use pyn_object::{Kind, ObjectId, RESTORED_FROM, hash_object, parse_restored, restored_header};
use serde::{Deserialize, Serialize};

use crate::local_commit::Staged;
use crate::local_store::{ALGORITHM, LocalStore};
use crate::workspace::Workspace;

pub(crate) type Header = (Vec<u8>, Vec<u8>);

#[derive(Serialize, Deserialize)]
struct Note {
    revision: u64,
    /// The blob id of the content the revision holds.
    content: String,
}

type Notes = BTreeMap<String, Note>;

fn file(ws: &Workspace) -> PathBuf {
    ws.dir
        .join("local_only")
        .join("state")
        .join("restores.toml")
}

fn load(ws: &Workspace) -> Notes {
    std::fs::read_to_string(file(ws))
        .ok()
        .and_then(|t| toml::from_str(&t).ok())
        .unwrap_or_default()
}

fn save(ws: &Workspace, notes: &Notes) -> Result<()> {
    if let Some(dir) = file(ws).parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(file(ws), toml::to_string(notes)?)?;
    Ok(())
}

/// Notes that `path` has been given the content of `revision`.
pub(crate) fn note(ws: &Workspace, path: &str, revision: u64, content: &str) -> Result<()> {
    let mut notes = load(ws);
    notes.insert(
        path.to_string(),
        Note {
            revision,
            content: content.to_string(),
        },
    );
    save(ws, &notes)
}

/// The headers for the staged paths that still hold what was restored.
pub(crate) fn headers(ws: &Workspace, staged: &[Staged]) -> Result<Vec<Header>> {
    let notes = load(ws);
    let mut out = Vec::new();
    for s in staged {
        let (Some(note), Some((_, bytes))) = (notes.get(&s.path), &s.content) else {
            continue;
        };
        if hash_object(ALGORITHM, Kind::Blob, bytes)?.to_hex() == note.content {
            out.push(restored_header(&s.path, note.revision));
        }
    }
    Ok(out)
}

/// Drops the notes of the paths a commit has recorded.
pub(crate) fn forget(ws: &Workspace, staged: &[Staged]) -> Result<()> {
    let mut notes = load(ws);
    let before = notes.len();
    for s in staged {
        notes.remove(&s.path);
    }
    match notes.len() == before {
        true => Ok(()),
        false => save(ws, &notes),
    }
}

/// The restore headers that still describe a commit of `tree` on `parent`: the path changes, and holds what it held
/// in `was`, the commit the header came from.
pub(crate) fn carried(
    store: &LocalStore,
    headers: &[Header],
    (tree, parent): (ObjectId, Option<ObjectId>),
    was: Option<ObjectId>,
) -> Result<Vec<Header>> {
    let restores: Vec<_> = headers
        .iter()
        .filter(|(name, _)| name.as_slice() == RESTORED_FROM)
        .collect();
    if restores.is_empty() {
        return Ok(Vec::new());
    }
    let files = |t: Option<ObjectId>| store.repo().flatten(t.as_ref(), &Pathspec::default());
    let (new, old) = (files(Some(tree))?, files(parent)?);
    let source = was.map(|t| files(Some(t))).transpose()?;
    let mut out = Vec::new();
    for header in restores {
        let (path, _) = parse_restored(&header.1)?;
        let key = path.into_bytes();
        let held = new.get(&key);
        if held.is_some()
            && held != old.get(&key)
            && source.as_ref().is_none_or(|s| s.get(&key) == held)
        {
            out.push(header.clone());
        }
    }
    Ok(out)
}
