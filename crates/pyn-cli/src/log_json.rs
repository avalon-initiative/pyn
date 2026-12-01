//! `pyn log --json` on a pyn server: the branch's commits, or one path's revisions, newest first (docs/cli-json.md).

use anyhow::{Result, bail};
use pyn_proto as api;
use serde_json::{Value, json};

use crate::backend::Backend;
use crate::branch;
use crate::commit_format::subject_and_body;
use crate::local_store::LocalStore;
use crate::local_view::{self, LogScope};
use crate::log_filter::CommitFilter;
use crate::paging::Pager;
use crate::pyn_server;
use crate::workspace::Workspace;

fn author(written: &str, current: Option<&str>) -> String {
    current.unwrap_or(written).to_string()
}

fn commit_entry(c: &api::Commit, published: bool) -> Value {
    json!({
        "commit": c.id,
        "author": author(&c.author.name, c.author_current.as_deref()),
        "at": c.created_at,
        "summary": subject_and_body(&c.message).0,
        "published": published,
    })
}

/// Prints the log document; `path` is repository-relative and `at` a branch, tag or commit to read instead.
pub fn print(
    backend: &dyn Backend,
    ws: Option<&Workspace>,
    path: Option<&str>,
    limit: Option<usize>,
    at: Option<&str>,
) -> Result<()> {
    let store = ws.and_then(LocalStore::open).filter(|_| at.is_none());
    let here = branch::name(ws);
    let entries = match path {
        Some(path) => path_entries(backend, store.as_ref(), &here, path, limit, at)?,
        None => commit_entries(backend, store.as_ref(), &here, limit.unwrap_or(50), at)?,
    };
    crate::json_out::print(json!({ "entries": entries }));
    Ok(())
}

fn commit_entries(
    backend: &dyn Backend,
    store: Option<&LocalStore>,
    here: &str,
    limit: usize,
    at: Option<&str>,
) -> Result<Vec<Value>> {
    let mut out: Vec<Value> = match store {
        Some(store) => local_view::log_commits(store, here)?
            .iter()
            .map(|(c, published)| commit_entry(c, *published))
            .collect(),
        None => Vec::new(),
    };
    out.truncate(limit);
    if here == crate::local_branches::DETACHED && store.is_some() {
        return Ok(out);
    }
    let mut narrow = CommitFilter::default();
    if let Some(at) = at {
        let target = pyn_server::resolve_ref(backend.pyn_server("log --ref")?, at)?;
        let Some(commit) = target.commit else {
            bail!("{at} has no commits yet");
        };
        narrow.from = Some(commit);
    }
    let mut pager = Pager::new("commit");
    while out.len() < limit {
        let page =
            backend.commit_page_filtered(pager.cursor(), (limit - out.len()).min(200), &narrow)?;
        out.extend(page.commits.iter().map(|c| commit_entry(c, true)));
        if !pager.advance(page.commits.len(), page.next_before)? {
            break;
        }
    }
    Ok(out)
}

fn path_entries(
    backend: &dyn Backend,
    store: Option<&LocalStore>,
    here: &str,
    path: &str,
    limit: Option<usize>,
    at: Option<&str>,
) -> Result<Vec<Value>> {
    let max = limit.unwrap_or(usize::MAX);
    let mut out: Vec<Value> = match store {
        Some(store) => local_view::revisions(store, here, &LogScope::Path(path))?
            .iter()
            .map(|r| {
                json!({
                    "revision": null,
                    "commit": r.commit.id,
                    "author": r.commit.author.name,
                    "at": r.commit.created_at,
                    "summary": subject_and_body(&r.commit.message).0,
                    "published": r.published,
                    "deleted": r.deleted,
                    "restored_from": null,
                    "mode": null,
                })
            })
            .collect(),
        None => Vec::new(),
    };
    out.truncate(max);
    let detached = here == crate::local_branches::DETACHED && store.is_some();
    if out.len() < max && !detached {
        let revs = match at {
            Some(at) => {
                pyn_server::path_history_at(backend.pyn_server("log --ref")?, path, Some(at))?
            }
            None => backend.path_history(path)?,
        };
        let rest = max - out.len();
        out.extend(revs.iter().rev().take(rest).map(|r| {
            json!({
                "revision": r.id,
                "commit": r.commit,
                "author": author(&r.author, r.author_current.as_deref()),
                "at": r.created_at,
                "summary": subject_and_body(&r.message).0,
                "published": true,
                "deleted": r.deleted,
                "restored_from": r.restored_from,
                "mode": r.mode,
            })
        }));
    }
    Ok(out)
}
