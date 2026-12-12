//! The reflogs of the local store, in git's own layout (`logs/`). The recorder observes the store's refs, so every move
//! is recorded whoever makes it; the methods here say what a move is for.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Context, Result, bail};
use pyn_git::{Appended, Expect, Ref, RefObserver, RefStore, RefUpdate, ReflogEntry, TxState};
use pyn_gitwork::DETACHED_REF;
use pyn_object::ObjectId;

use crate::git_home;
use crate::local_branches::{HEADS, RENAMING};
use crate::local_store::{ALGORITHM, LocalStore};
use crate::merging;
use crate::snapshot::short;
use crate::workspace::Workspace;

/// `pyn reflog` over the local store.
pub fn reflog(ws: &Workspace, args: git_home::ReflogArgs) -> Result<()> {
    let Some(store) = LocalStore::open(ws) else {
        bail!("the reflog is kept in the local store, which this workspace does not have");
    };
    let file = store.config_file();
    let config = match args.reads_limits() {
        true => git_home::effective_config(Some(file))?,
        false => git_home::effective_readable(&file),
    };
    let logs = git_home::Logs {
        repo: store.repo(),
        config: &config,
        short: Box::new(|id| Ok(short(&id.to_hex()).to_string())),
        set: Box::new(|name, expect, id| store.move_ref(name, expect, id, Reason::default())),
    };
    git_home::reflog_on_store(&logs, args)
}

/// Reflog lines in order: where each move ends and why it was made.
pub(crate) type Moves = Vec<(ObjectId, String)>;

/// What the next write of a ref is recorded as.
#[derive(Debug, Clone, Default)]
pub(crate) struct Reason {
    /// The lines of the ref itself; none when only `HEAD` moves, as during a rebase.
    own: Moves,
    /// Where the ref's first line starts when that is not its present value.
    own_from: Option<ObjectId>,
    /// The lines of `HEAD` while it is on the ref.
    head: Moves,
    /// Whether the first line of `HEAD` starts where its log ends, after moves only the log knows.
    chained: bool,
    /// Whether the log of a ref that is deleted stays, for a rename to take.
    keeps_log: bool,
}

impl Reason {
    pub(crate) fn new(to: &ObjectId, why: &str) -> Self {
        Self::steps(vec![(*to, why.to_string())])
    }

    /// A move in several steps, each with a line of its own.
    pub(crate) fn steps(moves: Moves) -> Self {
        Self {
            own: moves.clone(),
            head: moves,
            ..Self::default()
        }
    }

    /// Only lines of the ref itself.
    fn own_only(own: Moves) -> Self {
        Self {
            own,
            ..Self::default()
        }
    }

    /// Whether this is a move of `HEAD` from `here`; not so for a checkout that another command has put on record since.
    fn leaves(&self, here: &str) -> bool {
        self.head.first().is_none_or(|(_, why)| {
            why.strip_prefix(MOVING)
                .is_none_or(|rest| rest.starts_with(&format!("{here} to ")))
        })
    }

    pub(crate) fn on_head(&self) -> &[(ObjectId, String)] {
        &self.head
    }

    /// Moves that only `HEAD` makes, from where its log ends.
    pub(crate) fn head_only(head: Moves) -> Self {
        Self {
            head,
            chained: true,
            ..Self::default()
        }
    }

    /// The ref's own lines, from `from`, beside those of `HEAD`.
    pub(crate) fn with_own(mut self, from: ObjectId, own: Moves) -> Self {
        self.own_from = Some(from);
        self.own = own;
        self
    }
}

pub(crate) struct Recorder {
    refs: RefStore,
    config: PathBuf,
    merge_state: PathBuf,
    /// The file that says which branch the workspace is on.
    branch_file: PathBuf,
    /// The message of a local branch's first line when it starts as the server's.
    pub(crate) origin: String,
    reason: Mutex<Option<Reason>>,
    failure: Mutex<Option<anyhow::Error>>,
    /// The lines of the move being made, which go again when it fails.
    written: Mutex<Vec<Appended>>,
}

fn held<T>(slot: &Mutex<T>) -> MutexGuard<'_, T> {
    slot.lock().unwrap_or_else(|e| e.into_inner())
}

impl Recorder {
    pub(crate) fn new(dir: PathBuf, ws: &Workspace, origin: String) -> Arc<Self> {
        Arc::new(Self {
            config: dir.join("config"),
            refs: RefStore::new(dir.clone(), dir, ALGORITHM),
            merge_state: merging::state_path(ws),
            branch_file: crate::branch::state_path(ws),
            origin,
            reason: Mutex::new(None),
            failure: Mutex::new(None),
            written: Mutex::new(Vec::new()),
        })
    }

    /// Whether the store keeps a log of `name`; as after `git init` it does unless its own settings say otherwise.
    fn logs(&self, name: &str) -> bool {
        let own = pyn_git::Config::read(&self.config).unwrap_or_default();
        git_home::logs_ref(&own, name, false)
    }

    /// Appends `moves` to the log of `name`, the first from `from`; all of them or none.
    fn append(
        &self,
        name: &str,
        from: Option<ObjectId>,
        moves: &[(ObjectId, String)],
    ) -> Result<()> {
        if moves.is_empty() {
            return Ok(());
        }
        let who = git_home::log_identity(&git_home::effective_readable(&self.config));
        let mut old = from.unwrap_or_else(|| ObjectId::zero(ALGORITHM));
        let mut lines = Vec::new();
        for (new, why) in moves {
            lines.push(ReflogEntry {
                old,
                new: *new,
                who: who.clone(),
                message: why.clone(),
            });
            old = *new;
        }
        let added = self
            .refs
            .append_reflog_lines(name, &lines, self.logs(name))?;
        held(&self.written).extend(added);
        Ok(())
    }

    fn log_end(&self) -> Result<Option<ObjectId>> {
        let log = self.refs.read_reflog("HEAD")?;
        Ok(log.last().map(|e| e.new))
    }

    fn record(&self, updates: &[RefUpdate]) -> Result<()> {
        let reason = held(&self.reason).clone();
        let follows = updates.iter().any(|u| u.name == "HEAD");
        for update in updates {
            let Some(new) = update.new else { continue };
            let plain = || vec![(new, String::new())];
            let moved = update.old != update.new;
            if update.name == "HEAD" {
                let (moves, chained) = match &reason {
                    Some(r) => (r.head.clone(), r.chained),
                    None if moved => (plain(), false),
                    None => continue,
                };
                let end = if chained { self.log_end()? } else { None };
                self.append("HEAD", end.or(update.old), &moves)?;
            } else if update.name != DETACHED_REF {
                let from = reason.as_ref().and_then(|r| r.own_from);
                if from.is_none()
                    && (!moved || (follows && merging::rebasing_at(&self.merge_state)))
                {
                    continue;
                }
                let moves = reason.as_ref().map_or_else(plain, |r| r.own.clone());
                self.append(&update.name, from.or(update.old), &moves)?;
            }
        }
        Ok(())
    }

    /// The branch `HEAD` is on as a checkout names it, or its commit when it is detached.
    fn here(&self) -> Result<String> {
        let Ref::Symbolic(target) = self.refs.head()? else {
            bail!("the store's HEAD names no branch");
        };
        Ok(match self.refs.resolve(&target)? {
            Some(id) if target == DETACHED_REF => id.to_hex(),
            _ => target.strip_prefix(HEADS).unwrap_or(&target).to_string(),
        })
    }

    fn record_head(&self, target: &str) -> Result<()> {
        let Some(to) = self.refs.resolve(target)? else {
            return Ok(());
        };
        let reason = held(&self.reason).clone();
        let mut from = self.refs.resolve("HEAD")?;
        let there = self.refs.head()? == Ref::Symbolic(target.to_string());
        let moves = match reason {
            Some(r) if there && !r.leaves(&self.here()?) => return Ok(()),
            Some(r) => {
                from = if r.chained { self.log_end()? } else { None }.or(from);
                r.head
            }
            None if there => return Ok(()),
            None => {
                let typed = target.strip_prefix(HEADS).unwrap_or(target);
                vec![(to, moving(&self.here()?, typed))]
            }
        };
        self.append("HEAD", from, &moves)
    }

    /// Answers for a move about to be made, or takes its lines out again when it was not.
    fn told(&self, state: TxState, record: impl FnOnce() -> Result<()>) -> bool {
        match state {
            TxState::Prepared => match record() {
                Ok(()) => return true,
                Err(e) => *held(&self.failure) = Some(e),
            },
            TxState::Committed => held(&self.written).clear(),
            TxState::Aborted => {
                for added in held(&self.written).drain(..).rev() {
                    self.refs.take_back(&added);
                }
            }
        }
        false
    }
}

const MOVING: &str = "checkout: moving from ";

fn moving(from: &str, to: &str) -> String {
    format!("{MOVING}{from} to {to}")
}

impl RefObserver for Recorder {
    /// As in git the line is written under the ref's lock and before the ref, so a move is never without one.
    fn transaction(&self, state: TxState, updates: &[RefUpdate]) -> bool {
        let keeps = held(&self.reason).as_ref().is_some_and(|r| r.keeps_log);
        if state == TxState::Committed && !keeps {
            for gone in updates.iter().filter(|u| u.new.is_none()) {
                let _ = self.refs.write_reflog(&gone.name, &[]);
            }
        }
        self.told(state, || self.record(updates))
    }

    fn head_points_to(&self, state: TxState, target: &str) -> bool {
        self.told(state, || self.record_head(target))
    }
}

impl LocalStore {
    /// Runs a write of the store's refs that is recorded as `reason`.
    fn recorded<T>(
        &self,
        reason: Reason,
        write: impl FnOnce(&RefStore) -> pyn_git::Result<T>,
    ) -> Result<T> {
        *held(&self.recorder.failure) = None;
        *held(&self.recorder.reason) = Some(reason);
        let done = write(self.repo().refs());
        *held(&self.recorder.reason) = None;
        match (done, held(&self.recorder.failure).take()) {
            (Err(_), Some(why)) => Err(why.context("the move could not be recorded in the reflog")),
            (done, _) => Ok(done?),
        }
    }

    /// Moves the ref `name`, which must be as `expect` says, to `to`.
    pub(crate) fn move_ref(
        &self,
        name: &str,
        expect: Expect,
        to: &ObjectId,
        reason: Reason,
    ) -> Result<()> {
        if name.starts_with(HEADS) {
            self.follow_workspace()?;
        }
        self.recorded(reason, |refs| refs.update_checked(name, expect, to))
    }

    /// [`LocalStore::move_ref`] for a local branch, saying so when somebody else moved it while this was `doing` its part.
    pub(crate) fn move_branch(
        &self,
        (branch, doing): (&str, &str),
        expect: Expect,
        to: &ObjectId,
        reason: Reason,
    ) -> Result<()> {
        let done = self.move_ref(&format!("{HEADS}{branch}"), expect, to, reason);
        done.map_err(|e| match e.downcast_ref::<pyn_git::Error>() {
            Some(pyn_git::Error::RefChanged(_)) => e.context(format!(
                "the local branch moved while {doing}; run the command again"
            )),
            _ => e,
        })
    }

    /// Moves the ref `name` without a line in any log.
    pub(crate) fn put_quietly(&self, name: &str, expect: Expect, to: &ObjectId) -> Result<()> {
        self.recorded(Reason::default(), |refs| {
            refs.update_checked(name, expect, to)
        })
    }

    /// Puts `HEAD` on the branch the workspace is on, as commands go by that: a switch that was cut off leaves them
    /// apart, and then the log of `HEAD` would miss what is done next.
    pub(crate) fn follow_workspace(&self) -> Result<()> {
        let refs = self.repo().refs();
        // `HEAD` is read first, as a switch running meanwhile writes it last.
        let at = refs.head()?;
        let Ok(text) = std::fs::read_to_string(&self.recorder.branch_file) else {
            return Ok(());
        };
        let full = format!("{HEADS}{}", text.trim());
        if at == Ref::Symbolic(full.clone()) || pyn_git::check_ref_name(&full).is_err() {
            return Ok(());
        }
        let typed = match refs.resolve(&full)? {
            Some(id) if full == DETACHED_REF => id.to_hex(),
            _ => text.trim().to_string(),
        };
        let why = self.moving_to(&typed)?;
        self.point_head(text.trim(), &why)
    }

    /// How a fetch that moves a remote-tracking ref from `old` to `new` is recorded.
    pub(crate) fn fetched(&self, old: Option<ObjectId>, new: &ObjectId) -> Result<Reason> {
        let why = match old {
            None => "fetch: storing head",
            Some(old) if old == *new || self.ancestors(Some(*new))?.contains(&old) => {
                "fetch: fast-forward"
            }
            Some(_) => "fetch: forced-update",
        };
        Ok(Reason::new(new, why))
    }

    /// Records moves of `HEAD` that no ref makes: the steps of a replay that stopped, or a reset to where it is.
    pub(crate) fn log_head(&self, moves: &[(ObjectId, String)]) -> Result<()> {
        if moves.is_empty() {
            return Ok(());
        }
        self.follow_workspace()?;
        self.logged("HEAD", || {
            let end = match self.recorder.log_end()? {
                Some(end) => Some(end),
                None => self.repo().refs().resolve("HEAD")?,
            };
            self.recorder.append("HEAD", end, moves)
        })
    }

    /// Runs `write`, which only adds to the log of `name`, with the locks a move of it would hold.
    fn logged(&self, name: &str, write: impl FnOnce() -> Result<()>) -> Result<()> {
        self.repo()
            .refs()
            .with_log_locked(name, write)
            .context("the move could not be recorded in the reflog")?;
        held(&self.recorder.written).clear();
        Ok(())
    }

    /// Records a rebase that was forgotten with `branch` at `at`, where it was at `orig` before.
    pub(crate) fn log_quit(&self, branch: &str, orig: ObjectId, at: ObjectId) -> Result<()> {
        let full = format!("{HEADS}{branch}");
        self.log_head(&[(at, format!("rebase (quit): returning to {full}"))])?;
        if at == orig {
            return Ok(());
        }
        let line = [(at, format!("rebase (quit): {full} stays at {at}"))];
        self.logged(&full, || self.recorder.append(&full, Some(orig), &line))
    }

    /// The reflog message of a checkout of `typed` from where `HEAD` is now.
    pub(crate) fn moving_to(&self, typed: &str) -> Result<String> {
        Ok(moving(&self.recorder.here()?, typed))
    }

    /// Puts `HEAD` on `branch`.
    pub(crate) fn point_head(&self, branch: &str, why: &str) -> Result<()> {
        let full = format!("{HEADS}{branch}");
        let refs = self.repo().refs();
        let detached = full == DETACHED_REF && refs.head()? == Ref::Symbolic(full.clone());
        match refs.resolve(&full)? {
            // `set_detached` has already recorded the move.
            Some(_) if detached => Ok(()),
            Some(to) => self.recorded(Reason::new(&to, why), |refs| {
                refs.set_symbolic("HEAD", &full)
            }),
            None => self.recorded(Reason::default(), |refs| refs.set_symbolic("HEAD", &full)),
        }
    }

    /// Moves `HEAD` with a branch that is renamed; git records the old one going and the new one coming.
    pub(crate) fn rename_head(&self, old: &str, new: &str, at: &ObjectId) -> Result<()> {
        let to = format!("{HEADS}{new}");
        if old == new || self.repo().refs().head()? != Ref::Symbolic(format!("{HEADS}{old}")) {
            return Ok(());
        }
        let why = renaming(old, new);
        let lines = vec![(ObjectId::zero(ALGORITHM), why.clone()), (*at, why)];
        let reason = Reason {
            head: lines,
            ..Reason::default()
        };
        self.recorded(reason, |refs| refs.set_symbolic("HEAD", &to))
    }

    /// The line of a branch that takes the name `new` at `at`.
    pub(crate) fn renamed_to(&self, old: &str, new: &str, at: &ObjectId) -> Reason {
        Reason::own_only(vec![(*at, renaming(old, new))])
    }

    /// Deletes the ref of a branch that is renamed, if it is at `at`, leaving its log for [`LocalStore::place_log`].
    pub(crate) fn delete_renamed(&self, old: &str, at: &ObjectId) -> Result<()> {
        let reason = Reason {
            keeps_log: true,
            ..Reason::default()
        };
        self.recorded(reason, |refs| {
            refs.delete(&format!("{HEADS}{old}"), Expect::Id(*at))
        })
    }

    /// Writes the log that the branch `old`, at `at`, has once it is called `new`, beside the one it has now.
    pub(crate) fn stage_log(&self, old: &str, new: &str, at: &ObjectId) -> Result<()> {
        let refs = self.repo().refs();
        let full = format!("{HEADS}{old}");
        let mut log = refs.read_reflog(&full)?;
        if !self.recorder.logs(&full) && !refs.has_reflog(&full) {
            return Ok(());
        }
        log.push(ReflogEntry {
            old: *at,
            new: *at,
            who: git_home::log_identity(&git_home::effective_readable(&self.recorder.config)),
            message: renaming(old, new),
        });
        refs.write_reflog(&format!("{RENAMING}{old}"), &log)
            .context("the rename could not be recorded in the reflog")
    }

    /// Gives the branch `new` the log staged for it and drops the one of `old`, whose ref is gone.
    pub(crate) fn place_log(&self, old: &str, new: &str) -> Result<()> {
        let refs = self.repo().refs();
        let staged = format!("{RENAMING}{old}");
        refs.write_reflog(&format!("{HEADS}{old}"), &[])?;
        match refs.has_reflog(&staged) {
            true => refs.rename_reflog(&staged, &format!("{HEADS}{new}"))?,
            false => refs.write_reflog(&format!("{HEADS}{new}"), &[])?,
        }
        Ok(())
    }

    /// The branches that have a log staged.
    pub(crate) fn staged_logs(&self) -> Result<Vec<String>> {
        let logs = self.repo().refs().reflogs(RENAMING)?.into_iter();
        Ok(logs
            .filter_map(|n| n.strip_prefix(RENAMING).map(str::to_owned))
            .collect())
    }

    /// Ends what a rename that was cut off left staged for `old`: the new branch takes the log when the old one is gone.
    pub(crate) fn settle_log(&self, old: &str) -> Result<()> {
        let refs = self.repo().refs();
        let staged = format!("{RENAMING}{old}");
        let gone = refs.resolve(&format!("{HEADS}{old}"))?.is_none();
        let last = refs.read_reflog(&staged)?.pop().map(|l| l.message);
        for (new, _) in self.heads()?.into_iter().filter(|_| gone) {
            let log = refs.read_reflog(&format!("{HEADS}{new}"))?;
            if last.as_deref() == Some(&renaming(old, &new))
                && log.last().map(|l| &l.message) == last.as_ref()
            {
                return self.place_log(old, &new);
            }
        }
        Ok(refs.write_reflog(&staged, &[])?)
    }
}

fn renaming(old: &str, new: &str) -> String {
    format!("Branch: renamed {HEADS}{old} to {HEADS}{new}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_that_gives_no_reason_is_recorded_all_the_same() {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::create(dir.path()).unwrap();
        std::fs::write(ws.config_path(), "local_store = \"true\"\n").unwrap();
        let store = LocalStore::open_or_create(&ws, "main").unwrap();
        let refs = store.repo().refs();
        let [one, two] =
            ["11", "22"].map(|b| ObjectId::from_hex(ALGORITHM, &b.repeat(32)).unwrap());
        let ends = |name: &str| -> Vec<ObjectId> {
            let log = refs.read_reflog(name).unwrap();
            log.iter().map(|e| e.new).collect()
        };
        refs.update("refs/heads/main", &one).unwrap();
        refs.update("refs/heads/main", &one).unwrap();
        refs.update("refs/heads/side", &two).unwrap();
        refs.set_symbolic("HEAD", "refs/heads/side").unwrap();
        refs.set_symbolic("HEAD", "refs/heads/side").unwrap();
        assert_eq!(ends("refs/heads/main"), [one]);
        assert_eq!(ends("refs/heads/side"), [two]);
        assert_eq!(ends("HEAD"), [one, two]);
        refs.delete("refs/heads/main", Expect::Any).unwrap();
        assert!(!refs.has_reflog("refs/heads/main"));
    }

    #[test]
    fn a_ref_does_not_move_when_its_log_cannot_be_written() {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::create(dir.path()).unwrap();
        std::fs::write(ws.config_path(), "local_store = \"true\"\n").unwrap();
        let store = LocalStore::open_or_create(&ws, "main").unwrap();
        std::fs::write(ws.store_path().join("logs"), "in the way").unwrap();
        let id = ObjectId::from_hex(ALGORITHM, &"11".repeat(32)).unwrap();
        let reason = Reason::new(&id, "commit: one");
        let failed = store.move_ref("refs/heads/main", Expect::Absent, &id, reason);
        assert!(failed.unwrap_err().to_string().contains("reflog"));
        assert_eq!(store.tip("main").unwrap(), None);
    }
}
