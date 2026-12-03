//! Holds content while it is hashed: memory up to a threshold, then a temporary file that is removed on drop.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use bytes::Bytes;
use pyn_core::{PynError, Result};
use tokio::io::AsyncWriteExt;

pub(crate) const SPOOL_PREFIX: &str = ".s3spool-";

fn storage(e: impl std::fmt::Display) -> PynError {
    PynError::Storage(format!("spool: {e}"))
}

/// A spool file, locked while in use so that no sweep (in this or another process) removes it.
pub(crate) struct TempFile {
    path: PathBuf,
    lock: Option<std::fs::File>,
}

impl TempFile {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

enum State {
    Memory(Vec<u8>),
    File {
        file: tokio::fs::File,
        temp: TempFile,
    },
}

pub(crate) struct Spool {
    dir: PathBuf,
    threshold: usize,
    state: State,
    len: u64,
}

/// Finished content, ready to send.
pub(crate) enum Content {
    Memory(Bytes),
    File(TempFile),
}

impl Spool {
    pub fn new(dir: &Path, threshold: usize) -> Self {
        Self {
            dir: dir.to_owned(),
            threshold,
            state: State::Memory(Vec::new()),
            len: 0,
        }
    }

    pub async fn write(&mut self, data: &[u8]) -> Result<()> {
        if let State::Memory(mem) = &mut self.state
            && mem.len() + data.len() > self.threshold
        {
            let mut id = [0u8; 16];
            getrandom::fill(&mut id).map_err(|e| storage(format!("no randomness: {e}")))?;
            let path = self.dir.join(format!("{SPOOL_PREFIX}{}", hex::encode(id)));
            let mut file = tokio::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .await
                .map_err(storage)?;
            let mut temp = TempFile { path, lock: None };
            // The duplicate shares the open file, so the lock outlives the writer.
            let lock = file.try_clone().await.map_err(storage)?.into_std().await;
            // Best effort: not every filesystem has locks.
            let _ = lock.try_lock();
            temp.lock = Some(lock);
            file.write_all(mem).await.map_err(storage)?;
            self.state = State::File { file, temp };
        }
        match &mut self.state {
            State::Memory(mem) => mem.extend_from_slice(data),
            State::File { file, .. } => file.write_all(data).await.map_err(storage)?,
        }
        self.len += data.len() as u64;
        Ok(())
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    pub async fn finish(self) -> Result<Content> {
        match self.state {
            State::Memory(mem) => Ok(Content::Memory(Bytes::from(mem))),
            State::File { mut file, temp } => {
                file.flush().await.map_err(storage)?;
                Ok(Content::File(temp))
            }
        }
    }
}

/// Removes unlocked spool files in `dir` last modified more than `age` ago; returns how many.
pub(crate) async fn sweep(dir: &Path, age: Duration) -> Result<usize> {
    let mut entries = tokio::fs::read_dir(dir).await.map_err(storage)?;
    let mut removed = 0;
    while let Some(entry) = entries.next_entry().await.map_err(storage)? {
        if !entry
            .file_name()
            .to_string_lossy()
            .starts_with(SPOOL_PREFIX)
        {
            continue;
        }
        let Ok(meta) = entry.metadata().await else {
            continue;
        };
        let old = meta
            .modified()
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_some_and(|d| d > age);
        if meta.is_file()
            && old
            && !in_use(&entry.path())
            && tokio::fs::remove_file(entry.path()).await.is_ok()
        {
            removed += 1;
        }
    }
    Ok(removed)
}

fn in_use(path: &Path) -> bool {
    std::fs::File::open(path)
        .is_ok_and(|f| matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_sweep_spares_a_spool_file_in_use() {
        let dir = tempfile::tempdir().unwrap();
        let mut spool = Spool::new(dir.path(), 0);
        spool.write(b"content").await.unwrap();
        assert_eq!(sweep(dir.path(), Duration::ZERO).await.unwrap(), 0);
        let content = spool.finish().await.unwrap();
        assert_eq!(sweep(dir.path(), Duration::ZERO).await.unwrap(), 0);
        let Content::File(temp) = content else {
            panic!("expected a spool file");
        };
        assert_eq!(std::fs::read(temp.path()).unwrap(), b"content");
    }
}
