//! A pyn workspace's ignore files as git's, for `pyn convert --home git`. Symlinks are neither read nor written through.

use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};
use pyn_gitwork::parse_rules;

/// The bytes of a regular file reached from `base` through real folders only; `None` for anything else.
fn regular(base: &Path, parts: &[&str]) -> Result<Option<Vec<u8>>> {
    let mut path = base.to_path_buf();
    let mut meta = std::fs::symlink_metadata(&path);
    for part in parts {
        if !meta.as_ref().is_ok_and(std::fs::Metadata::is_dir) {
            return Ok(None);
        }
        path.push(part);
        meta = std::fs::symlink_metadata(&path);
    }
    if !meta.is_ok_and(|m| m.is_file()) {
        return Ok(None);
    }
    let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    Ok(Some(bytes))
}

/// The cleaned rules of an ignore file under `dir`, noting one that is there but not a regular file.
fn source(dir: &Path, parts: &[&str], notes: &mut Vec<String>) -> Result<Vec<u8>> {
    if let Some(text) = regular(dir, parts)? {
        return Ok(rules(&text));
    }
    let path = parts.iter().fold(dir.to_path_buf(), |p, part| p.join(part));
    if std::fs::symlink_metadata(&path).is_ok() {
        let shown = path.display();
        notes.push(format!(
            "{shown} was not read: it is not a regular file inside the workspace"
        ));
    }
    Ok(Vec::new())
}

/// The lines without those naming `.pyn` or `.git`; empty when no rule is left.
fn rules(text: &[u8]) -> Vec<u8> {
    let text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(text);
    let mut kept = Vec::with_capacity(text.len() + 1);
    for line in text.split_inclusive(|b| *b == b'\n') {
        let mut name = line.trim_ascii();
        name = name.strip_prefix(b"!").unwrap_or(name);
        name = name.strip_prefix(b"/").unwrap_or(name);
        let own = matches!(
            name,
            b".pyn" | b".git" | b".git/" | b".git.before-pyn*/" | b".git.pyn-convert/"
        ) || name.starts_with(b".pyn/");
        if !own {
            kept.extend_from_slice(line);
        }
    }
    if parse_rules(&kept).is_empty() {
        return Vec::new();
    }
    if !kept.ends_with(b"\n") {
        kept.push(b'\n');
    }
    kept
}

/// A negation such as `!*/` would show `.pyn/` again, so rules with one end by hiding it.
fn hiding_pyn(mut text: Vec<u8>) -> Vec<u8> {
    if text.split(|b| *b == b'\n').any(|l| l.starts_with(b"!")) {
        text.extend_from_slice(b"/.pyn/\n");
    }
    text
}

/// Whether every rule of `wanted` is a line of `held`.
fn covers(held: &[u8], wanted: &[u8]) -> bool {
    let lines = |text: &'_ [u8]| -> Vec<Vec<u8>> {
        text.split(|b| *b == b'\n')
            .map(|l| l.trim_ascii_end().to_vec())
            .filter(|l| !l.is_empty() && !l.starts_with(b"#"))
            .collect()
    };
    let held = lines(held);
    lines(wanted).iter().all(|l| held.contains(l))
}

#[derive(Debug, Default)]
pub(super) struct Restored {
    /// A `.gitignore` to create.
    gitignore: Option<Vec<u8>>,
    /// Rules for `.git/info/exclude`.
    exclude: Vec<u8>,
    notes: Vec<String>,
}

/// Reads the workspace's ignore files and decides where their rules go; an existing `.gitignore` is never changed.
pub(super) fn plan(root: &Path, dir: &Path) -> Result<Restored> {
    let mut out = Restored::default();
    let personal = source(dir, &["local_only", "ignore"], &mut out.notes)?;
    if !personal.is_empty() {
        out.exclude = personal;
        out.notes
            .push("the personal ignore rules are in .git/info/exclude".into());
    }
    let shared = source(dir, &["ignore"], &mut out.notes)?;
    if shared.is_empty() {
        return Ok(out);
    }
    if std::fs::symlink_metadata(root.join(".gitignore")).is_err() {
        out.gitignore = Some(hiding_pyn(shared));
        out.notes
            .push("the .pyn/ignore rules are in .gitignore; commit it to share them".into());
    } else if !covers(
        &regular(root, &[".gitignore"])?.unwrap_or_default(),
        &shared,
    ) {
        out.exclude.extend_from_slice(&shared);
        out.notes.push(
            ".gitignore was kept as it is; the .pyn/ignore rules are in .git/info/exclude, for this clone only"
                .into(),
        );
    }
    Ok(out)
}

impl Restored {
    /// Also hides the folder `name` at the top of the work tree.
    pub(super) fn hide(&mut self, name: &str) {
        if !self.exclude.is_empty() && !self.exclude.ends_with(b"\n") {
            self.exclude.push(b'\n');
        }
        self.exclude
            .extend_from_slice(format!("/{name}/\n").as_bytes());
    }

    /// Appends to the new repository's exclude file.
    pub(super) fn write_exclude(&self, git_dir: &Path) -> Result<()> {
        if self.exclude.is_empty() {
            return Ok(());
        }
        let info = git_dir.join("info");
        std::fs::create_dir_all(&info)?;
        let path = info.join("exclude");
        let existing = regular(git_dir, &["info", "exclude"])?;
        if existing.is_none() && std::fs::symlink_metadata(&path).is_ok() {
            eprintln!(
                "warning: {} was not written: it is not a regular file",
                path.display()
            );
            return Ok(());
        }
        let mut text = Vec::new();
        if existing.is_some_and(|e| !e.is_empty() && !e.ends_with(b"\n")) {
            text.push(b'\n');
        }
        text.extend(hiding_pyn(self.exclude.clone()));
        std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&path)
            .and_then(|mut f| f.write_all(&text))
            .with_context(|| format!("writing {}", path.display()))
    }

    /// Creates `.gitignore`, never over anything already there, and says where the rules went.
    pub(super) fn finish(&self, root: &Path) {
        if let Some(text) = &self.gitignore {
            let path = root.join(".gitignore");
            let written = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .and_then(|mut f| f.write_all(text));
            if let Err(e) = written {
                eprintln!("warning: {} was not written: {e}", path.display());
                return;
            }
        }
        for note in &self.notes {
            println!("{note}");
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn nothing_is_read_or_written_through_a_symlink() {
        let tmp = tempfile::tempdir().unwrap();
        let (root, outside) = (tmp.path().join("w"), tmp.path().join("outside"));
        let dir = root.join(".pyn");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("ignore"), "secret\n").unwrap();
        symlink(outside.join("ignore"), dir.join("ignore")).unwrap();
        symlink(&outside, dir.join("local_only")).unwrap();
        let found = plan(&root, &dir).unwrap();
        assert!(found.gitignore.is_none() && found.exclude.is_empty());

        std::fs::remove_file(dir.join("ignore")).unwrap();
        std::fs::write(dir.join("ignore"), "*.tmp\n").unwrap();
        symlink(outside.join("made"), root.join(".gitignore")).unwrap();
        let found = plan(&root, &dir).unwrap();
        assert!(found.gitignore.is_none());
        assert_eq!(found.exclude, b"*.tmp\n");
        found.finish(&root);
        assert!(!outside.join("made").exists());

        let git = root.join(".git");
        std::fs::create_dir_all(git.join("info")).unwrap();
        symlink(outside.join("ignore"), git.join("info/exclude")).unwrap();
        found.write_exclude(&git).unwrap();
        assert_eq!(std::fs::read(outside.join("ignore")).unwrap(), b"secret\n");
    }
}
