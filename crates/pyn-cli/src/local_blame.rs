//! `pyn blame` and `pyn annotate` in a pyn workspace: git's blame over the local store, which holds the whole history
//! but the contents of only what was checked out; older contents come from the server in one batch.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use pyn_object::{Kind, ObjectId, hash_object};
use pyn_proto as api;

use crate::backend::Backend;
use crate::git_home::{self, BlameArgs, BlameMissing, BlameOver, GitHome};
use crate::local_store::{ALGORITHM, LocalStore};
use crate::packed::in_parallel;
use crate::route::route;
use crate::workspace::Workspace;

const NO_STORE: &str = "`pyn blame` reads the local store, which this workspace does not have; \
turn it on with `pyn config set local_store true` and run `pyn update`";

struct Numbers<'a> {
    backend: &'a dyn Backend,
    alone: bool,
}

impl BlameOver for Numbers<'_> {
    /// The server's revision of each commit of `path`, only for a path that is exclusive now and when it answers.
    fn revisions(&self, path: &[u8]) -> HashMap<ObjectId, u64> {
        let name = String::from_utf8_lossy(path).into_owned();
        let history = match self.alone {
            true => Vec::new(),
            false => self.backend.path_history(&name).unwrap_or_default(),
        };
        let exclusive = history
            .iter()
            .max_by_key(|r| r.id)
            .is_some_and(|r| r.mode == Some(api::Mode::Exclusive));
        if !exclusive {
            return HashMap::new();
        }
        history
            .iter()
            .filter(|r| r.path == name && !r.deleted)
            .filter_map(|r| Some((ObjectId::parse(&r.commit).ok()?, r.id)))
            .collect()
    }
}

pub fn blame(
    backend: &dyn Backend,
    ws: &Workspace,
    cwd: &Path,
    args: BlameArgs,
    annotate: bool,
) -> Result<()> {
    let store = LocalStore::open(ws).ok_or_else(|| anyhow!(NO_STORE))?;
    let config = git_home::effective_config(Some(store.config_file()))?;
    let (home, xdg) = git_home::user_dirs();
    let repo = pyn_gitwork::Repo::open_over(
        store.repo().git().git_dir(),
        &ws.root,
        config,
        home.as_deref(),
        xdg.as_deref(),
    )?;
    let git = GitHome::over_store(repo, ws.clone());
    let numbers = Numbers {
        backend,
        alone: store.standalone(),
    };
    let mut tried: HashSet<ObjectId> = HashSet::new();
    loop {
        let err = match git_home::blame_over(&git, cwd, args.clone(), annotate, &numbers) {
            Ok(()) => return Ok(()),
            Err(e) => e,
        };
        let ids = absent(&err).ok_or(err)?;
        if let Some(again) = ids.iter().find(|id| !tried.insert(**id)) {
            bail!("the content {again} is still missing after it was fetched");
        }
        bring(backend, &store, &ids)?;
    }
}

/// The contents `err` says are not stored: all that blame listed, or the one an object read missed.
fn absent(err: &anyhow::Error) -> Option<Vec<ObjectId>> {
    for cause in err.chain() {
        if let Some(missing) = cause.downcast_ref::<BlameMissing>() {
            return Some(missing.0.clone());
        }
        let git = match cause.downcast_ref::<pyn_gitwork::Error>() {
            Some(pyn_gitwork::Error::Git(g)) => Some(g),
            _ => cause.downcast_ref::<pyn_git::Error>(),
        };
        if let Some(pyn_git::Error::ObjectNotFound(id)) = git {
            return Some(vec![*id]);
        }
    }
    None
}

/// Stores the contents `ids` name, fetched from the server a few at a time and checked against their ids.
fn bring(backend: &dyn Backend, store: &LocalStore, ids: &[ObjectId]) -> Result<()> {
    if store.standalone() {
        bail!(
            "{} contents blame needs are not in this repository's store, and it has no server to fetch them from",
            ids.len()
        );
    }
    let api = backend.pyn_server("blame")?;
    let objects = store.repo().objects();
    in_parallel(ids, |id| {
        let hex = id.to_hex();
        let bytes = api
            .send(api.get(&api.repo_route(route("/objects/{}", &[&hex]))?))?
            .bytes()?;
        if hash_object(ALGORITHM, Kind::Blob, &bytes)? != *id {
            bail!("the content downloaded for {id} does not match it");
        }
        objects.write(Kind::Blob, &bytes)?;
        Ok(())
    })
    .with_context(|| {
        format!(
            "blame needs {} older contents that the local store does not hold, and the server did not give them",
            ids.len()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id() -> ObjectId {
        ObjectId::from_bytes(ALGORITHM, &[7; 32]).unwrap()
    }

    #[test]
    fn a_missed_object_read_names_the_content_to_fetch() {
        let err = anyhow::Error::new(pyn_git::Error::ObjectNotFound(id())).context("reading");
        assert_eq!(absent(&err), Some(vec![id()]));
        let err = anyhow::Error::new(pyn_gitwork::Error::Git(
            pyn_git::Error::ObjectNotFound(id()),
        ));
        assert_eq!(absent(&err), Some(vec![id()]));
        assert!(absent(&anyhow!("other")).is_none());
    }

    #[test]
    fn the_listed_missing_contents_are_all_fetched_together() {
        let err = anyhow::Error::new(BlameMissing(vec![id()]));
        assert_eq!(absent(&err), Some(vec![id()]));
    }
}
