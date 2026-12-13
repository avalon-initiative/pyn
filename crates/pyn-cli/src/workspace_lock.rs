//! The lock a command holds while it changes a workspace, so that two at once do not undo each other's work. The system
//! lets go of it when the process ends, however it ends, so a killed command leaves nothing to clear.

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail};

use crate::workspace::Workspace;

/// How long a command waits for the one before it.
const WAIT: Duration = Duration::from_secs(1);
/// How long one waits that has already changed something on the server.
const LONG_WAIT: Duration = Duration::from_secs(30);
/// The age at which the lock file of a ref is one that a killed command left.
const LEFT: Duration = Duration::from_secs(2);

struct Held {
    /// None on a disk that has no locks.
    _file: Option<File>,
    /// Names the holder for whoever is refused; a lock file cannot be read on Windows while it is held.
    holder: PathBuf,
}

impl Drop for Held {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.holder);
    }
}

static HELD: Mutex<Option<Held>> = Mutex::new(None);

fn held() -> MutexGuard<'static, Option<Held>> {
    HELD.lock().unwrap_or_else(|e| e.into_inner())
}

/// Takes the workspace's lock until the process ends, or refuses and names the command that has it.
pub fn take(ws: &Workspace) -> Result<()> {
    take_within(ws, WAIT).context("nothing was changed")
}

/// [`take`] for a step that follows what is already `done`, such as a change on the server, and so waits longer.
pub fn take_after(ws: &Workspace, done: &'static str) -> Result<()> {
    take_within(ws, LONG_WAIT).context(done)
}

/// [`take_after`] for a change to the copy of a file that was just locked.
pub fn take_for_locked(ws: &Workspace) -> Result<()> {
    take_after(
        ws,
        "the lock on the file is taken, but the copy here was not brought up to date; run the command again",
    )
}

fn take_within(ws: &Workspace, wait: Duration) -> Result<()> {
    let mut held = held();
    if held.is_none() {
        *held = Some(acquire(ws, wait)?);
    }
    Ok(())
}

pub fn release() {
    held().take();
}

/// Runs `run`, which may start other pyn commands here, without the lock and takes it again.
pub fn released<T>(ws: &Workspace, run: impl FnOnce() -> T) -> Result<T> {
    let had = held().take().is_some();
    let done = run();
    if had {
        take_after(ws, "`pyn rebase --continue` goes on with the rebase")?;
    }
    Ok(done)
}

fn acquire(ws: &Workspace, wait: Duration) -> Result<Held> {
    let dir = ws.state_dir();
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let path = dir.join("workspace.lock");
    let holder = dir.join("workspace.lock.holder");
    let locking = || format!("locking the workspace with {}", path.display());
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .with_context(locking)?;
    let begun = Instant::now();
    let file = loop {
        match file.try_lock() {
            Ok(()) => break Some(file),
            Err(TryLockError::Error(e)) if e.kind() == ErrorKind::Unsupported => break None,
            Err(TryLockError::Error(e)) => return Err(e).with_context(locking),
            Err(TryLockError::WouldBlock) if begun.elapsed() < wait => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(TryLockError::WouldBlock) => bail!("{}", refusal(&holder)),
        }
    };
    let left = std::fs::remove_file(&holder).is_ok();
    let command = crate::first_subcommand().unwrap_or_default();
    if let Ok(mut out) = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&holder)
    {
        let _ = writeln!(out, "{}\n{command}", std::process::id());
    }
    if left && file.is_some() {
        clear_ref_locks(&ws.store_path());
    }
    Ok(Held {
        _file: file,
        holder,
    })
}

fn refusal(holder: &Path) -> String {
    let text = std::fs::read_to_string(holder).unwrap_or_default();
    let mut lines = text.lines();
    let who = match (lines.next(), lines.next()) {
        (Some(id), Some(command)) if !command.is_empty() => {
            format!("`pyn {command}` (process {id})")
        }
        _ => "another pyn command".to_string(),
    };
    format!("{who} is changing this workspace; run the command again when it has ended")
}

/// Removes the lock files of refs that a command killed with the workspace's lock left in the store.
fn clear_ref_locks(store: &Path) {
    for name in ["HEAD.lock", "packed-refs.lock", "config.lock"] {
        clear_if_left(&store.join(name));
    }
    let mut folders = vec![store.join("refs"), store.join("logs")];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                folders.push(path);
            } else if path.extension().is_some_and(|e| e == "lock") {
                clear_if_left(&path);
            }
        }
    }
}

fn clear_if_left(lock: &Path) {
    let old = |at: SystemTime| at.elapsed().is_ok_and(|age| age >= LEFT);
    let meta = std::fs::symlink_metadata(lock);
    if meta.is_ok_and(|m| m.is_file() && m.modified().is_ok_and(old)) {
        let _ = std::fs::remove_file(lock);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ws() -> (tempfile::TempDir, Workspace) {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::create(dir.path()).unwrap();
        (dir, ws)
    }

    #[test]
    fn a_second_holder_is_refused_until_the_first_lets_go() {
        let (_dir, ws) = ws();
        let first = acquire(&ws, Duration::ZERO).unwrap();
        let refused = acquire(&ws, Duration::ZERO).err().unwrap().to_string();
        assert!(refused.contains("changing this workspace"), "{refused}");
        drop(first);
        acquire(&ws, Duration::ZERO).unwrap();
    }

    #[test]
    fn the_refusal_names_the_command_and_its_process() {
        let (_dir, ws) = ws();
        let holder = ws.state_dir().join("h");
        assert!(refusal(&holder).starts_with("another pyn command "));
        std::fs::write(&holder, "41\npull\n").unwrap();
        assert!(refusal(&holder).starts_with("`pyn pull` (process 41) "));
    }

    #[test]
    fn only_old_ref_locks_are_cleared_and_only_after_a_killed_command() {
        let (_dir, ws) = ws();
        let heads = ws.store_path().join("refs/heads/topic");
        std::fs::create_dir_all(&heads).unwrap();
        let (old, new) = (heads.join("a.lock"), heads.join("b.lock"));
        let before = SystemTime::now() - Duration::from_secs(60);
        File::create(&old).unwrap().set_modified(before).unwrap();
        File::create(&new).unwrap();
        drop(acquire(&ws, Duration::ZERO).unwrap());
        assert!(old.exists());
        std::fs::write(ws.state_dir().join("workspace.lock.holder"), "1\npull\n").unwrap();
        drop(acquire(&ws, Duration::ZERO).unwrap());
        assert!(!old.exists() && new.exists());
    }
}
