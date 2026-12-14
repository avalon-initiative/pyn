//! The `.pyn-new-<process>-<n>` files a command writes beside a file before it renames them. Each command lists them in
//! a journal of its tree that it keeps locked, so the next command that changes the tree finds what a killed one left
//! without walking the tree: a journal nobody holds any more belongs to a process that is gone, whatever its id is now.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use crate::workspace::Workspace;

/// How old a journal on a disk without locks must be before its owner counts as gone.
const ABANDONED: Duration = Duration::from_secs(24 * 3600);

struct Journal {
    root: PathBuf,
    dir: PathBuf,
    own: Option<(PathBuf, File)>,
}

static JOURNAL: Mutex<Option<Journal>> = Mutex::new(None);

fn journal() -> std::sync::MutexGuard<'static, Option<Journal>> {
    JOURNAL.lock().unwrap_or_else(|e| e.into_inner())
}

fn dir_of(ws: &Workspace) -> PathBuf {
    ws.state_dir().join("new-files")
}

/// Makes this process list its new files in `ws`'s journal and clears what processes that are gone left in it.
pub fn begin(ws: &Workspace) {
    clear(ws);
    let dir = dir_of(ws);
    let mut guard = journal();
    let own = guard.take().filter(|j| j.dir == dir).and_then(|j| j.own);
    *guard = Some(Journal {
        root: ws.root.clone(),
        dir,
        own,
    });
}

/// Notes `file` before it is made, so a kill right after still leaves a trace of it.
pub fn note(file: &Path) {
    let mut guard = journal();
    let Some(j) = guard.as_mut() else { return };
    let Ok(relative) = file.strip_prefix(&j.root) else {
        return;
    };
    let Some(line) = relative.to_str().filter(|s| !s.contains('\n')) else {
        return;
    };
    if j.own.is_none() {
        j.own = open_own(&j.dir);
    }
    if let Some((_, out)) = j.own.as_mut() {
        let _ = out.write_all(format!("{line}\n").as_bytes());
    }
}

fn open_own(dir: &Path) -> Option<(PathBuf, File)> {
    std::fs::create_dir_all(dir).ok()?;
    for n in 0.. {
        let path = dir.join(format!("{}-{n}", std::process::id()));
        let opened = OpenOptions::new().append(true).create_new(true).open(&path);
        match opened {
            Ok(file) => {
                // Without a lock the journal ages out instead.
                let _ = file.try_lock();
                return Some((path, file));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return None,
        }
    }
    None
}

/// Removes this process's journal; every file it names has been renamed or removed by now.
pub fn end() {
    let Ok(mut guard) = JOURNAL.try_lock() else {
        return;
    };
    if let Some((path, file)) = guard.as_mut().and_then(|j| j.own.take()) {
        drop(file);
        let _ = std::fs::remove_file(&path);
        if let Some(dir) = path.parent() {
            let _ = std::fs::remove_dir(dir);
        }
    }
}

fn clear(ws: &Workspace) {
    for entry in std::fs::read_dir(dir_of(ws))
        .into_iter()
        .flatten()
        .flatten()
    {
        let path = entry.path();
        let Ok(file) = File::open(&path) else {
            continue;
        };
        let gone = match file.try_lock_shared() {
            Ok(()) => true,
            Err(TryLockError::WouldBlock) => false,
            Err(TryLockError::Error(_)) => file
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|at| at.elapsed().is_ok_and(|age| age >= ABANDONED)),
        };
        if !gone {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        for line in text.lines() {
            remove_left(&ws.root, line);
        }
        drop(file);
        let _ = std::fs::remove_file(&path);
    }
    let _ = std::fs::remove_dir(dir_of(ws));
}

/// Removes `relative` under `root` only if it is a plain file named as a new file is.
fn remove_left(root: &Path, relative: &str) {
    let path = root.join(relative);
    let named = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(is_new_name);
    let plain = std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file());
    if named && plain && !relative.starts_with("..") && !Path::new(relative).is_absolute() {
        let _ = std::fs::remove_file(path);
    }
}

fn is_new_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix(".pyn-new-") else {
        return false;
    };
    let mut parts = rest.split('-');
    let number =
        |p: Option<&str>| p.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    number(parts.next()) && number(parts.next()) && parts.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_names_pyn_makes_are_new_files() {
        assert!(is_new_name(".pyn-new-12-0"));
        assert!(!is_new_name(".pyn-new-notes"));
        assert!(!is_new_name(".pyn-new-12-"));
        assert!(!is_new_name(".pyn-new-1-2-3"));
        assert!(!is_new_name("a.pyn-new-1-2"));
    }
}
