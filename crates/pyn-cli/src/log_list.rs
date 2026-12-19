//! What `pyn log` lists. With a local store, HEAD's history decides the commits and their order, as in git; the server
//! adds what only it knows: commits of the upstream HEAD lacks, revision numbers, current names and signature checks.

use std::collections::{HashMap, HashSet, VecDeque};

use anyhow::Result;
use chrono::DateTime;
use pyn_gitwork::{Log, Pathspec};
use pyn_object::{Commit, ObjectId};
use pyn_proto as api;

use crate::backend::Backend;
use crate::commit_format::{shown_name, signed_mark, subject_and_body};
use crate::local_branches::DETACHED;
use crate::local_store::{Files, LocalStore, parse_id};
use crate::local_view::{api_commit, changed_paths};
use crate::log_filter::{CommitFilter, reads_store};
use crate::paging::Pager;
use crate::policy::POLICY_PATH;
use crate::pyn_server;
use crate::snapshot::short;
use crate::time;

/// Most commits asked of the server at once.
const PAGE: usize = 200;

/// Which changed paths the revisions view lists.
pub enum LogScope<'a> {
    Path(&'a str),
    Repo(Option<&'a str>),
}

/// A listed commit. `stored` marks one read from the store alone, without what the server knows of it.
pub struct Listed {
    pub commit: api::Commit,
    pub published: bool,
    pub stored: bool,
}

/// One changed path of a commit read from the store.
pub struct LocalRevision {
    pub commit: api::Commit,
    pub path: String,
    pub deleted: bool,
    pub published: bool,
}

/// A row of the revisions view. A server revision carries its commit's whole message and time.
pub enum Row {
    Local(Box<LocalRevision>),
    Server(Box<api::Revision>),
}

fn is_under(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder.trim_end_matches('/'))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Whether the commit passes the filters on its author, dates and message.
fn keeps(narrow: &CommitFilter, commit: &Commit) -> Result<bool> {
    let has = |text: &[u8], part: &Option<String>| {
        part.as_ref().is_none_or(|p| {
            let text = String::from_utf8_lossy(text).to_lowercase();
            text.contains(&p.to_lowercase())
        })
    };
    let date = |text: &Option<String>| -> Result<Option<i64>> {
        let at = text.as_deref().map(DateTime::parse_from_rfc3339);
        Ok(at.transpose()?.map(|t| t.timestamp()))
    };
    let who = &commit.author;
    Ok(
        (has(&who.name, &narrow.author) || has(&who.email, &narrow.author))
            && has(&commit.message, &narrow.grep)
            && date(&narrow.since)?.is_none_or(|t| who.time >= t)
            && date(&narrow.until)?.is_none_or(|t| who.time <= t),
    )
}

/// The paths of `commit` that differ from its `parent`th parent, or all of them for a root.
fn changes(
    store: &LocalStore,
    commit: &Commit,
    parent: usize,
    spec: &Pathspec,
) -> Result<Vec<pyn_gitwork::Change>> {
    let old = store.tree_of(commit.parents.get(parent).copied())?;
    Ok(store
        .repo()
        .diff_trees(old.as_ref(), Some(&commit.tree), spec)?)
}

/// Whether a published commit may hold a revision of a path whose content it does not change: the server records one
/// for a path that became exclusive, in the policy's commit or in one of its own with an unchanged tree.
fn may_convert(store: &LocalStore, commit: &Commit) -> Result<bool> {
    let before = store.tree_of(commit.parents.first().copied())?;
    Ok(before == Some(commit.tree)
        || !changes(store, commit, 0, &Pathspec::new([POLICY_PATH]))?.is_empty())
}

/// Whether a commit only the store describes changed something under `path`: a merge, against every parent.
fn touches(store: &LocalStore, commit: &Commit, path: &str) -> Result<bool> {
    let spec = Pathspec::new([path]);
    for parent in 0..commit.parents.len().max(1) {
        if changes(store, commit, parent, &spec)?.is_empty() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// HEAD's history read from the store, with the server asked about the commits it holds.
struct Walk<'a> {
    backend: &'a dyn Backend,
    store: &'a LocalStore,
    narrow: &'a CommitFilter,
    log: Log<'a>,
    /// No server is asked: the repository has none, or HEAD is detached.
    alone: bool,
    on_server: HashSet<ObjectId>,
    /// Commits of the upstream HEAD lacks, listed above the first commit the server holds.
    ahead: VecDeque<api::Commit>,
    described: HashMap<String, api::Commit>,
    /// Commits the server was asked about and left out by the filter.
    left_out: HashSet<ObjectId>,
}

impl<'a> Walk<'a> {
    /// `most` bounds how many commits of the upstream are read.
    fn new(
        backend: &'a dyn Backend,
        store: &'a LocalStore,
        branch: &str,
        narrow: &'a CommitFilter,
        most: usize,
    ) -> Result<Self> {
        let resolve = |text: &Option<String>| -> Result<Option<ObjectId>> {
            Ok(match text {
                Some(text) => Some(store.repo().resolve(text)?),
                None => None,
            })
        };
        let start = match resolve(&narrow.from)? {
            None => store.tip(branch)?,
            from => from,
        };
        let hidden = store.ancestors(resolve(&narrow.to)?)?;
        let alone = store.standalone() || branch == DETACHED;
        let spec = match &narrow.path {
            Some(path) if alone => Pathspec::new([path.as_str()]),
            _ => Pathspec::default(),
        };
        let mut walk = Self {
            backend,
            store,
            narrow,
            log: store.repo().log_hiding(start.as_slice(), hidden, spec)?,
            alone,
            on_server: match store.standalone() {
                true => HashSet::new(),
                false => store.on_server()?,
            },
            ahead: VecDeque::new(),
            described: HashMap::new(),
            left_out: HashSet::new(),
        };
        if !alone && store.upstream(branch)?.is_some() {
            walk.read_ahead(start, most)?;
        }
        Ok(walk)
    }

    fn page(&mut self, limit: usize, filter: &CommitFilter) -> Result<api::CommitPage> {
        self.backend
            .commit_page_filtered(None, limit.clamp(1, PAGE), filter)
    }

    /// Reads the commits of the upstream HEAD lacks, at most `most`.
    fn read_ahead(&mut self, head: Option<ObjectId>, most: usize) -> Result<()> {
        let ours = self.store.ancestors(head)?;
        let is_ours = |c: &api::Commit| -> Result<bool> { Ok(ours.contains(&parse_id(&c.id)?)) };
        let mut filter = self.narrow.clone();
        if filter == CommitFilter::default() {
            let page = self.page(most, &filter)?;
            let current = match page.commits.first() {
                Some(tip) => is_ours(tip)?,
                None => true,
            };
            let listed = page.commits.into_iter();
            self.described.extend(listed.map(|c| (c.id.clone(), c)));
            if current {
                return Ok(());
            }
        }
        let mut log = self
            .store
            .repo()
            .log(head.as_slice(), Pathspec::default())?;
        while let Some(entry) = log.next_entry()? {
            if self.on_server.contains(&entry.id) {
                filter.to = Some(entry.id.to_hex());
                break;
            }
        }
        let mut pager = Pager::new("commit");
        while self.ahead.len() < most {
            let page =
                self.backend
                    .commit_page_filtered(pager.cursor(), most.min(PAGE), &filter)?;
            let more = pager.advance(page.commits.len(), page.next_before)?;
            for c in page.commits {
                if !is_ours(&c)? {
                    self.ahead.push_back(c);
                }
            }
            if !more {
                break;
            }
        }
        Ok(())
    }

    /// The next commits, newest first: at most `most` of HEAD's that `wanted` picks, and none only at the end.
    fn next(
        &mut self,
        most: usize,
        wanted: &dyn Fn(&Commit, bool) -> Result<bool>,
    ) -> Result<Vec<Listed>> {
        let mut out = Vec::new();
        while out.is_empty() {
            let mut picked = Vec::new();
            let mut ended = false;
            // Where the upstream's own commits go, the same place whatever the filter leaves out.
            let mut ahead_at = None;
            while picked.len() < most {
                let Some(entry) = self.log.next_entry()? else {
                    ended = true;
                    break;
                };
                let published = self.on_server.contains(&entry.id);
                if published && !self.ahead.is_empty() {
                    ahead_at.get_or_insert(picked.len());
                }
                if keeps(self.narrow, &entry.commit)? && wanted(&entry.commit, published)? {
                    picked.push((entry.id, published));
                }
            }
            if !self.alone {
                let asked: Vec<ObjectId> = picked.iter().filter(|(_, p)| *p).map(|p| p.0).collect();
                self.describe(&asked)?;
            }
            for (n, (id, published)) in picked.into_iter().enumerate() {
                if ahead_at == Some(n) {
                    self.take_ahead(&mut out);
                }
                let stored = self.alone || !published;
                let commit = match stored {
                    true => Some(api_commit(self.store, &id)?),
                    false => self.described.remove(&id.to_hex()),
                };
                out.extend(commit.map(|commit| Listed {
                    commit,
                    published,
                    stored,
                }));
            }
            if ended || ahead_at.is_some() {
                self.take_ahead(&mut out);
            }
            if ended {
                break;
            }
        }
        Ok(out)
    }

    fn take_ahead(&mut self, out: &mut Vec<Listed>) {
        out.extend(self.ahead.drain(..).map(|commit| Listed {
            commit,
            published: true,
            stored: false,
        }));
    }

    /// Asks the server about the commits `ids`. With a path filter, one it does not list made no revision there.
    fn describe(&mut self, ids: &[ObjectId]) -> Result<()> {
        for (n, id) in ids.iter().enumerate() {
            let hex = id.to_hex();
            if self.described.contains_key(&hex) || self.left_out.contains(id) {
                continue;
            }
            let filter = CommitFilter {
                from: Some(hex.clone()),
                ..self.narrow.clone()
            };
            let page = self.page(ids.len() - n, &filter)?;
            let whole = page.next_before.is_none();
            let listed = page.commits.into_iter();
            self.described.extend(listed.map(|c| (c.id.clone(), c)));
            match &self.narrow.path {
                Some(_) if whole => {
                    for seen in self.store.ancestors(Some(*id))? {
                        if !self.described.contains_key(&seen.to_hex()) {
                            self.left_out.insert(seen);
                        }
                    }
                }
                Some(_) => {}
                None if self.described.contains_key(&hex) => {}
                None => {
                    self.described
                        .insert(hex.clone(), self.backend.commit(&hex)?);
                }
            }
        }
        Ok(())
    }
}

/// The store `log` reads `branch` from; `None` leaves the listing to the server.
fn source<'a>(
    store: Option<&'a LocalStore>,
    branch: &str,
    narrow: &CommitFilter,
) -> Option<&'a LocalStore> {
    store.filter(|s| reads_store(s, branch, narrow))
}

/// Up to `limit` commits that `narrow` keeps, newest first.
pub fn commits(
    backend: &dyn Backend,
    store: Option<&LocalStore>,
    branch: &str,
    narrow: &CommitFilter,
    limit: usize,
) -> Result<Vec<Listed>> {
    let mut out: Vec<Listed> = Vec::new();
    let Some(store) = source(store, branch, narrow) else {
        let mut pager = Pager::new("commit");
        while out.len() < limit {
            let most = (limit - out.len()).min(PAGE);
            let page = backend.commit_page_filtered(pager.cursor(), most, narrow)?;
            let more = pager.advance(page.commits.len(), page.next_before)?;
            out.extend(page.commits.into_iter().map(|commit| Listed {
                commit,
                published: true,
                stored: false,
            }));
            if !more {
                break;
            }
        }
        return Ok(out);
    };
    let mut walk = Walk::new(backend, store, branch, narrow, limit)?;
    let alone = walk.alone;
    let wanted = |commit: &Commit, published: bool| match &narrow.path {
        Some(path) if !alone && published => {
            Ok(
                !changes(store, commit, 0, &Pathspec::new([path.as_str()]))?.is_empty()
                    || may_convert(store, commit)?,
            )
        }
        Some(path) if !alone => touches(store, commit, path),
        _ => Ok(true),
    };
    while out.len() < limit {
        let batch = walk.next(limit - out.len(), &wanted)?;
        if batch.is_empty() {
            break;
        }
        out.extend(batch);
    }
    out.truncate(limit);
    Ok(out)
}

/// The rows of `log --commits`, newest first.
pub fn table_rows(store: Option<&LocalStore>, commits: &[Listed]) -> Result<Vec<Vec<String>>> {
    let row = |l: &Listed| {
        let c = &l.commit;
        let (mark, files) = match store.filter(|_| l.stored) {
            Some(store) => (
                match l.published || store.standalone() {
                    true => "",
                    false => " (local)",
                },
                changed_paths(store, c)?.len(),
            ),
            None => (signed_mark(c.verification.as_ref()), c.revisions.len()),
        };
        Ok(vec![
            format!("{}{mark}", short(&c.id)),
            shown_name(&c.author.name, c.author_current.as_deref()),
            time::local(c.created_at),
            files.to_string(),
            subject_and_body(&c.message).0,
        ])
    };
    commits.iter().map(row).collect()
}

/// The glob `log --filter` takes: without a slash it matches at any depth, a trailing slash a folder.
fn filter_matcher(pattern: &str) -> Result<globset::GlobMatcher> {
    let anchored = if pattern.ends_with('/') {
        format!("{pattern}**")
    } else if pattern.contains('/') {
        pattern.to_string()
    } else {
        format!("**/{pattern}")
    };
    Ok(globset::GlobBuilder::new(&anchored)
        .literal_separator(true)
        .build()?
        .compile_matcher())
}

fn files_at(store: &LocalStore, commit: &ObjectId) -> Result<Files> {
    let tree = store.tree_of(Some(*commit))?;
    Ok(store.repo().flatten(tree.as_ref(), &Pathspec::default())?)
}

/// The paths a commit read from the store changed that `wanted` picks; a merge lists only what differs from each of
/// its parents.
fn local_revisions(
    store: &LocalStore,
    listed: &Listed,
    wanted: &dyn Fn(&str) -> bool,
) -> Result<Vec<Row>> {
    let commit = store.repo().commit(&parse_id(&listed.commit.id)?)?;
    let others = commit
        .parents
        .iter()
        .skip(1)
        .map(|p| files_at(store, p))
        .collect::<Result<Vec<_>>>()?;
    let mut out = Vec::new();
    for d in changes(store, &commit, 0, &Pathspec::default())? {
        let path = String::from_utf8_lossy(&d.path).into_owned();
        if wanted(&path) && !others.iter().any(|f| f.get(&d.path).copied() == d.new) {
            out.push(Row::Local(Box::new(LocalRevision {
                commit: listed.commit.clone(),
                path,
                deleted: d.new.is_none(),
                published: listed.published,
            })));
        }
    }
    Ok(out)
}

fn server_revisions(mut commit: api::Commit, wanted: &dyn Fn(&str) -> bool) -> Vec<Row> {
    std::mem::take(&mut commit.revisions)
        .into_iter()
        .filter(|r| wanted(&r.path))
        .map(|mut r| {
            r.message.get_or_insert_with(|| commit.message.clone());
            r.created_at.get_or_insert(commit.created_at);
            Row::Server(Box::new(r))
        })
        .collect()
}

/// Up to `limit` changed paths that `scope` selects, newest commit first. `at` is a branch, tag or commit to read
/// instead of HEAD: a commit of the store with no server, otherwise left to the server.
pub fn revisions(
    backend: &dyn Backend,
    store: Option<&LocalStore>,
    branch: &str,
    scope: &LogScope,
    (at, limit): (Option<&str>, usize),
) -> Result<Vec<Row>> {
    let Some(store) = store.filter(|s| at.is_none() || s.standalone()) else {
        return from_server(backend, scope, at, limit);
    };
    let matcher = match scope {
        LogScope::Repo(Some(f)) => Some(filter_matcher(f)?),
        _ => None,
    };
    let wanted = |path: &str| match scope {
        LogScope::Path(p) => path == *p || (store.standalone() && is_under(path, p)),
        LogScope::Repo(_) => matcher.as_ref().is_none_or(|m| m.is_match(path)),
    };
    let alone = store.standalone() || branch == DETACHED;
    let narrow = CommitFilter {
        from: at.map(str::to_string),
        path: match scope {
            LogScope::Path(p) if !alone => Some(p.to_string()),
            _ => None,
        },
        ..CommitFilter::default()
    };
    let spec = match scope {
        LogScope::Path(p) => Pathspec::new([*p]),
        LogScope::Repo(_) => Pathspec::default(),
    };
    let picks = |commit: &Commit, published: bool| -> Result<bool> {
        if matches!(scope, LogScope::Repo(None)) {
            return Ok(true);
        }
        let changed = changes(store, commit, 0, &spec)?;
        Ok(changed
            .iter()
            .any(|d| wanted(&String::from_utf8_lossy(&d.path)))
            || (published && !alone && may_convert(store, commit)?))
    };
    // A glob says nothing to the commit listing, so every commit HEAD lacks is looked at.
    let ahead = match scope {
        LogScope::Repo(Some(_)) => usize::MAX,
        _ => limit,
    };
    let mut walk = Walk::new(backend, store, branch, &narrow, ahead)?;
    let mut out = Vec::new();
    while out.len() < limit {
        let batch = walk.next(limit - out.len(), &picks)?;
        if batch.is_empty() {
            break;
        }
        for listed in batch {
            out.extend(match listed.stored {
                true => local_revisions(store, &listed, &wanted)?,
                false => server_revisions(listed.commit, &wanted),
            });
        }
    }
    out.truncate(limit);
    Ok(out)
}

/// The revisions the server lists for the workspace's branch, or for `at`.
fn from_server(
    backend: &dyn Backend,
    scope: &LogScope,
    at: Option<&str>,
    limit: usize,
) -> Result<Vec<Row>> {
    let mut revs = match (scope, at) {
        (LogScope::Path(path), None) => backend.path_history(path)?,
        (LogScope::Path(path), at) => {
            pyn_server::path_history_at(backend.pyn_server("log --ref")?, path, at)?
        }
        (LogScope::Repo(filter), None) => backend.repo_history(*filter, limit)?,
        (LogScope::Repo(filter), at) => {
            pyn_server::repo_history_at(backend.pyn_server("log --ref")?, *filter, limit, at)?
        }
    };
    if matches!(scope, LogScope::Path(_)) {
        revs.reverse();
    }
    revs.truncate(limit);
    if !revs.is_empty() {
        pyn_server::whole_messages(backend.pyn_server("log")?, &mut revs)?;
    }
    Ok(revs.into_iter().map(|r| Row::Server(Box::new(r))).collect())
}
