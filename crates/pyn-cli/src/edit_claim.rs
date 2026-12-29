//! The content each local commit's exclusive files were edited from, which a push sends so the server can compare it with
//! what it holds. Content is kept, not revision numbers: a restored server gives numbers out again.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::workspace::Workspace;

const CLAIMS: &str = "state/edit_claims.toml";
/// The key and the content of no file.
pub(crate) const DELETED: &str = "deleted";

/// By path, then the blob id a commit gave it.
type Table = BTreeMap<String, BTreeMap<String, BTreeSet<String>>>;

#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct Claims {
    /// What the content was edited from.
    #[serde(default, skip_serializing_if = "Table::is_empty")]
    from: Table,
    /// The content of both sides of a conflict that was resolved as it.
    #[serde(default, skip_serializing_if = "Table::is_empty")]
    resolved: Table,
}

impl Claims {
    /// One file for the repository, as the commits are shared by every work tree.
    pub(crate) fn load(ws: &Workspace) -> Result<Self> {
        let file = ws.shared_local().join(CLAIMS);
        match std::fs::read_to_string(&file) {
            Ok(text) => toml::from_str(&text).with_context(|| {
                format!(
                    "{} is damaged; delete it, and the server is not told what commits made before then were edited from",
                    file.display()
                )
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    /// Loads, changes and saves while no other command does the same.
    pub(crate) fn edit(ws: &Workspace, run: impl FnOnce(&mut Self)) -> Result<()> {
        crate::workspace_lock::shared_state(ws, || {
            let mut claims = Self::load(ws)?;
            run(&mut claims);
            let file = ws.shared_local().join(CLAIMS);
            if claims.from.is_empty() && claims.resolved.is_empty() {
                return match std::fs::remove_file(&file) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
                    _ => Ok(()),
                };
            }
            std::fs::create_dir_all(file.parent().context("state folder")?)?;
            crate::platform::write_whole(&file, toml::to_string_pretty(&claims)?.as_bytes())
                .with_context(|| format!("writing {}", file.display()))
        })
    }

    fn get<'a>(table: &'a Table, path: &str, blob: &str) -> impl Iterator<Item = &'a String> {
        table
            .get(path)
            .and_then(|b| b.get(blob))
            .into_iter()
            .flatten()
    }

    /// Everything the content `blob` of `path` was made from or resolved against, the former first.
    pub(crate) fn of(&self, path: &str, blob: &str) -> Vec<&String> {
        let from = Self::get(&self.from, path, blob);
        from.chain(Self::get(&self.resolved, path, blob)).collect()
    }

    /// Whether `blob` was made from or resolved against `content`; also when nothing says what it was.
    pub(crate) fn may_be_on(&self, path: &str, blob: &str, content: &str) -> bool {
        let known = self.of(path, blob);
        known.is_empty() || known.iter().any(|c| *c == content)
    }

    /// Whether a conflict was resolved as `blob` with `content` as one of its sides.
    pub(crate) fn resolved_against(&self, path: &str, blob: &str, content: &str) -> bool {
        Self::get(&self.resolved, path, blob).any(|c| c == content)
    }

    pub(crate) fn made(&mut self, path: &str, blob: &str, from: impl IntoIterator<Item = String>) {
        add(&mut self.from, path, blob, from);
    }

    pub(crate) fn chose(
        &mut self,
        path: &str,
        blob: &str,
        sides: impl IntoIterator<Item = String>,
    ) {
        add(&mut self.resolved, path, blob, sides);
    }

    pub(crate) fn forget(&mut self, path: &str, blob: &str) {
        for table in [&mut self.from, &mut self.resolved] {
            if let Some(blobs) = table.get_mut(path) {
                blobs.remove(blob);
                if blobs.is_empty() {
                    table.remove(path);
                }
            }
        }
    }
}

fn add(table: &mut Table, path: &str, blob: &str, more: impl IntoIterator<Item = String>) {
    let mut more = more.into_iter().peekable();
    if more.peek().is_some() {
        let blobs = table.entry(path.to_string()).or_default();
        blobs.entry(blob.to_string()).or_default().extend(more);
    }
}
