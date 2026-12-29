//! What the bytes of an exclusive copy were edited from, once its base moved under them: a push claims that, not what
//! the copy is recorded at (decision #2868). One record per work tree, which no write of the state or index touches.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::edit_claim::Claims;
use crate::staging::Index;
use crate::workspace::{FileState, Workspace};

/// The content the bytes were edited from; empty when that is not known, which claims nothing.
pub(crate) type Origin = BTreeSet<String>;

#[derive(Debug, Default, Serialize, Deserialize)]
struct File {
    #[serde(default)]
    files: BTreeMap<String, Origin>,
}

fn file_path(ws: &Workspace) -> PathBuf {
    ws.state_dir().join("made_from.toml")
}

pub(crate) fn load(ws: &Workspace) -> Result<BTreeMap<String, Origin>> {
    let file = file_path(ws);
    match std::fs::read_to_string(&file) {
        Ok(text) => Ok(toml::from_str::<File>(&text)
            .with_context(|| {
                format!(
                    "{} is damaged; delete it, and the server is not told what the files edited before then were made \
                     from",
                    file.display()
                )
            })?
            .files),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(e.into()),
    }
}

fn change(ws: &Workspace, run: impl FnOnce(&mut BTreeMap<String, Origin>)) -> Result<()> {
    let mut files = load(ws)?;
    let had = files.clone();
    run(&mut files);
    if files == had {
        return Ok(());
    }
    let path = file_path(ws);
    if files.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        };
    }
    std::fs::create_dir_all(path.parent().context("state folder")?)?;
    crate::platform::write_whole(&path, toml::to_string_pretty(&File { files })?.as_bytes())
        .with_context(|| format!("writing {}", path.display()))
}

/// The origin of bytes based on `hash`: what is on record, else that content, or what it was made from if a local
/// commit made it. `local` says whether one did, where the caller knows.
pub(crate) fn origin(
    ws: &Workspace,
    path: &str,
    hash: &str,
    local: Option<bool>,
) -> Result<Origin> {
    if let Some(known) = load(ws)?.remove(path) {
        return Ok(known);
    }
    if local == Some(false) {
        return Ok(Origin::from([hash.to_string()]));
    }
    let claimed: Origin = Claims::load(ws)?
        .of(path, hash)
        .into_iter()
        .cloned()
        .collect();
    let made_here = local == Some(true)
        || !claimed.is_empty()
        || crate::edit_base::is_recorded(ws, path, &crate::local_store::parse_id(hash)?)?;
    Ok(match made_here {
        true => claimed,
        false => Origin::from([hash.to_string()]),
    })
}

/// Records what the bytes of `path` were edited from before its base `hash` is replaced. The first record stays.
pub(crate) fn base_moved(
    ws: &Workspace,
    path: &str,
    hash: &str,
    local: Option<bool>,
) -> Result<()> {
    let found = origin(ws, path, hash, local)?;
    put(ws, path, found)
}

pub(crate) fn put(ws: &Workspace, path: &str, origin: Origin) -> Result<()> {
    change(ws, |files| {
        files.insert(path.to_string(), origin);
    })
}

/// Records [`base_moved`] for every exclusive copy whose base the new state `files` changes without writing the file.
pub(crate) fn state_replaced(
    ws: &Workspace,
    old: &BTreeMap<String, FileState>,
    files: &BTreeMap<String, FileState>,
) -> Result<()> {
    let moved: Vec<(&String, &FileState)> = old
        .iter()
        .filter(|(_, k)| !k.legacy && k.taken_exclusive())
        .filter(|(path, k)| files.get(*path).is_none_or(|n| n.hash != k.hash))
        .collect();
    if moved.is_empty() {
        return Ok(());
    }
    let index = Index::load(ws).unwrap_or_default();
    let known = load(ws)?;
    for (path, k) in moved {
        if known.contains_key(path) || !ws.has(path) {
            continue;
        }
        let there = files.get(path);
        // A copy that is the new base, with nothing else staged, was written from it.
        if there.is_some_and(|n| is_base(ws, path, n, &index)) {
            continue;
        }
        base_moved(ws, path, &k.hash, None)?;
    }
    Ok(())
}

/// Whether the file and what is staged of it are the content `known` records.
fn is_base(ws: &Workspace, path: &str, known: &FileState, index: &Index) -> bool {
    !known.legacy
        && index
            .entries
            .get(path)
            .is_none_or(|e| !e.deleted && e.hash == known.hash)
        && ws.has(path)
        && std::fs::read(ws.abs(path)).is_ok_and(|bytes| known.matches(&bytes))
}

/// Whether `path` has a record that names content.
pub(crate) fn apart_at(ws: &Workspace, path: &str) -> Result<bool> {
    settle(ws)?;
    Ok(load(ws)?.get(path).is_some_and(|origin| !origin.is_empty()))
}

/// Whether the copy was neither made from `content` nor is it.
pub(crate) fn differs(ws: &Workspace, path: &str, content: &str) -> Result<bool> {
    let made = load(ws)?.get(path).is_some_and(|o| o.contains(content));
    let is = std::fs::read(ws.abs(path)).is_ok_and(|b| crate::workspace::hash_of(&b) == content);
    Ok(!made && !is)
}

/// Ends the record of each of `paths`: a side was chosen, or a commit has taken it into its claim.
pub(crate) fn end<'a>(ws: &Workspace, paths: impl IntoIterator<Item = &'a str>) -> Result<()> {
    change(ws, |files| {
        for path in paths {
            files.remove(path);
        }
    })
}

/// Ends the records of copies that are their base again, as every command does when it starts and ends.
pub(crate) fn settle(ws: &Workspace) -> Result<()> {
    if load(ws)?.is_empty() {
        return Ok(());
    }
    let (state, index) = (ws.load_state()?, Index::load(ws)?);
    change(ws, |files| {
        files.retain(|path, _| !(state.get(path)).is_some_and(|k| is_base(ws, path, k, &index)));
    })
}
