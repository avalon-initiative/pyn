//! What in a `.git` is git's own. `--remove-git` deletes the folder only when every entry is one of these.

use std::path::Path;

use anyhow::{Context, Result};

const FILES: [&str; 31] = [
    "HEAD",
    "ORIG_HEAD",
    "FETCH_HEAD",
    "MERGE_HEAD",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "REBASE_HEAD",
    "AUTO_MERGE",
    "COMMIT_EDITMSG",
    "TAG_EDITMSG",
    "NOTES_EDITMSG",
    "MERGE_MSG",
    "MERGE_MODE",
    "MERGE_RR",
    "SQUASH_MSG",
    "ADD_EDIT.patch",
    "addp-hunk-edit.diff",
    "config",
    "config.worktree",
    "description",
    "index",
    "packed-refs",
    "shallow",
    "gc.log",
    "gc.pid",
    "gitk.cache",
    "fsmonitor--daemon.ipc",
    "pyn-forwarded.toml",
    // left by file managers
    ".DS_Store",
    "Thumbs.db",
    "desktop.ini",
];

/// Folders whose whole content is git's, is listed to the user, or is checked on its own.
const FOLDERS: [&str; 5] = [
    "hooks",
    "rr-cache",
    "modules",
    "worktrees",
    "fsmonitor--daemon",
];

fn hex(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_hexdigit())
}

fn packed(name: &str) -> bool {
    const KINDS: [&str; 7] = ["pack", "idx", "rev", "bitmap", "keep", "promisor", "mtimes"];
    let pack = name.strip_prefix("pack-").and_then(|n| n.split_once('.'));
    pack.is_some_and(|(id, kind)| hex(id) && KINDS.contains(&kind))
        || ["multi-pack-index", "tmp_", ".tmp-"]
            .iter()
            .any(|p| name.starts_with(p))
}

/// Whether the entry at `at` (names from `.git` down) is git's, and whether to look inside it.
fn judge(at: &[String], folder: bool) -> (bool, bool) {
    let names: Vec<&str> = at.iter().map(String::as_str).collect();
    let within = (true, folder);
    let whole = (true, false);
    let no = (false, false);
    match names.as_slice() {
        [name] if FOLDERS.contains(name) => whole,
        ["objects" | "info" | "logs" | "refs" | "lfs"] => within,
        // git's old remote files; nothing carries them over
        ["branches" | "remotes"] if folder => within,
        [name] if !folder && FILES.contains(name) => whole,
        [name] if !folder && name.strip_prefix("sharedindex.").is_some_and(hex) => whole,
        [
            "info",
            "exclude" | "attributes" | "refs" | "sparse-checkout",
        ] => whole,
        ["logs", "HEAD"] => whole,
        ["logs", "refs"] => whole,
        // `lfs/objects` is refused before this when it holds anything
        ["lfs", "objects" | "tmp" | "cache" | "incomplete" | "logs"] => whole,
        ["refs", .., name] if !name.starts_with('.') && !name.ends_with(".lock") => within,
        ["objects", "pack" | "info"] => within,
        ["objects", two] if two.len() == 2 && hex(two) => within,
        ["objects", two, name] if two.len() == 2 => {
            let loose = matches!(name.len(), 38 | 62) && hex(name);
            if loose || name.starts_with("tmp_obj_") {
                whole
            } else {
                no
            }
        }
        ["objects", "pack", "multi-pack-index.d"] => whole,
        ["objects", "pack", name] if packed(name) => whole,
        [
            "objects",
            "info",
            "packs" | "alternates" | "http-alternates" | "commit-graph" | "commit-graphs",
        ] => whole,
        _ => no,
    }
}

/// The entries under `git_dir` that are not git's, by their path in it; links are not followed.
pub(super) fn unknown(git_dir: &Path) -> Result<Vec<String>> {
    let mut found = Vec::new();
    let mut folders = vec![(git_dir.to_path_buf(), Vec::<String>::new())];
    while let Some((folder, at)) = folders.pop() {
        let reading = || format!("reading {}", folder.display());
        for entry in std::fs::read_dir(&folder).with_context(reading)? {
            let entry = entry.with_context(reading)?;
            let name = entry.file_name();
            let mut below = at.clone();
            below.push(name.to_string_lossy().into_owned());
            let (known, enter) = judge(&below, entry.file_type()?.is_dir());
            if !known || name.to_str().is_none() {
                found.push(below.join("/"));
            } else if enter {
                folders.push((entry.path(), below));
            }
        }
    }
    found.sort();
    Ok(found)
}
