//! git's ignore rules as the two files a pyn workspace reads, for `pyn convert --home pyn`.

use std::collections::HashSet;
use std::path::Path;

use anyhow::{Context, Result};
use pyn_gitwork::{Ignore, Level, fs_path, parse_rules, rebase_rules};

use super::GitHome;
use super::stage::{Ignores, child, dir_entries};

#[derive(Default)]
pub(super) struct Carried {
    /// For `.pyn/ignore`: the work tree's `.gitignore` files.
    pub(super) shared: Vec<u8>,
    /// For `.pyn/local_only/ignore`: the exclude files, and `.gitignore` files git ignores itself.
    pub(super) personal: Vec<u8>,
}

/// Adds the rules of one file of folder `dir` (`""` for the root), leaving out any that would hide `.pyn` itself.
fn add(out: &mut Vec<u8>, source: &str, dir: &[u8], text: &[u8]) {
    let text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(text);
    let mut kept = Vec::with_capacity(text.len() + 1);
    for line in text.split_inclusive(|b| *b == b'\n') {
        if !matches!(line.trim_ascii(), b".pyn" | b".pyn/" | b"/.pyn" | b"/.pyn/") {
            kept.extend_from_slice(line);
        }
    }
    if parse_rules(&kept).is_empty() {
        return;
    }
    if !kept.ends_with(b"\n") {
        kept.push(b'\n');
    }
    out.extend_from_slice(format!("# from {source}\n").as_bytes());
    if dir.is_empty() {
        out.extend_from_slice(&kept);
    } else {
        let mut base = dir.to_vec();
        base.push(b'/');
        out.extend_from_slice(&rebase_rules(&kept, &base));
    }
}

fn read(path: &Path) -> Result<Vec<u8>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

struct Walk<'a> {
    git: &'a GitHome,
    root: &'a Path,
    ignore: Ignore,
    tracked: HashSet<Vec<u8>>,
    levels: Vec<Level>,
    out: Carried,
}

impl Walk<'_> {
    /// Parents before folders, so a deeper file's rules come later and win, as in git.
    fn folder(&mut self, dir: &[u8]) -> Result<()> {
        let level = Ignores::level(self.git, dir)?;
        let pushed = level.is_some();
        if let Some(level) = level {
            self.levels.push(level);
            let path = child(dir, b".gitignore");
            let text = read(&fs_path(self.root, &path))?;
            let local =
                !self.tracked.contains(&path) && self.ignore.is_ignored(&self.levels, &path, false);
            let out = if local {
                &mut self.out.personal
            } else {
                &mut self.out.shared
            };
            add(out, &String::from_utf8_lossy(&path), dir, &text);
        }
        for (name, kind) in dir_entries(&fs_path(self.root, dir))? {
            let skipped = name == b".git"
                || (dir.is_empty() && name == b".pyn")
                || name.iter().any(u8::is_ascii_control);
            if !kind.is_dir() || skipped {
                continue;
            }
            let path = child(dir, &name);
            // git reads no rules from an ignored folder or from a repository of its own
            if !self.ignore.is_ignored(&self.levels, &path, true)
                && !fs_path(self.root, &path).join(".git").exists()
            {
                self.folder(&path)?;
            }
        }
        if pushed {
            self.levels.pop();
        }
        Ok(())
    }
}

pub(super) fn carried(git: &GitHome) -> Result<Carried> {
    let mut out = Carried::default();
    if let Some(global) = git.repo.global_excludes_path() {
        add(
            &mut out.personal,
            "git's global excludes file",
            b"",
            &read(&global)?,
        );
    }
    let exclude = read(&git.repo.exclude_path())?;
    add(&mut out.personal, ".git/info/exclude", b"", &exclude);
    let tracked = git
        .repo
        .git()
        .read_index()?
        .map(|index| index.entries.into_iter().map(|e| e.path).collect())
        .unwrap_or_default();
    let mut walk = Walk {
        git,
        root: git.repo.root()?,
        ignore: git.repo.ignore()?,
        tracked,
        levels: Vec::new(),
        out,
    };
    walk.folder(b"")?;
    Ok(walk.out)
}
