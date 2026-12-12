//! The reflogs of the local store, in git's own layout (`logs/`). The recorder observes the store's refs, so every move
//! is recorded whoever makes it; the methods here say what a move is for.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Context, Result, bail};
use pyn_git::{Expect, Ref, RefObserver, RefStore, RefUpdate, ReflogEntry, TxState};
use pyn_object::ObjectId;

use crate::git_home;
use crate::local_branches::DETACHED;
use crate::local_store::{ALGORITHM, LocalStore};
use crate::merging;
use crate::snapshot::short;
use crate::workspace::Workspace;

const HEADS: &str = "refs/heads/";
/// `pyn reflog` over the local store.
pub fn reflog(ws: &Workspace, args: git_home::ReflogArgs) -> Result<()> {
    let Some(store) = LocalStore::open(ws) else {
        bail!("the reflog is kept in the local store, which this workspace does not have");
    };
    let config = git_home::effective_config(Some(store.config_file()))?;
    let logs = git_home::Logs {
        repo: store.repo(),
        config: &config,
        short: Box::new(|id| Ok(short(&id.to_hex()).to_string())),
        set: Box::new(|name, expect, id| store.move_ref(name, expect, id, Reason::default())),
    };
    git_home::reflog_on_store(&logs, args)
}

/// The ref behind a detached HEAD; its moves are in the log of `HEAD` alone.
const DETACHED_REF: &str = "refs/heads/HEAD";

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
    /// The message of a local branch's first line when it starts as the server's.
    pub(crate) origin: String,
    reason: Mutex<Option<Reason>>,
    failure: Mutex<Option<anyhow::Error>>,
}

fn held<T>(slot: &Mutex<T>) -> MutexGuard<'_, T> {
    slot.lock().unwrap_or_else(|e| e.into_inner())
}

impl Recorder {
    pub(crate) fn new(dir: PathBuf, merge_state: PathBuf, origin: String) -> Arc<Self> {
        Arc::new(Self {
            config: dir.join("config"),
            refs: RefStore::new(dir.clone(), dir, ALGORITHM),
            merge_state,
            origin,
            reason: Mutex::new(None),
            failure: Mutex::new(None),
        })
    }

    /// Appends `moves` to the log of `name`, the first from `from`.
    pub(crate) fn append(
        &self,
        name: &str,
        from: Option<ObjectId>,
        moves: &[(ObjectId, String)],
        create: bool,
    ) -> Result<()> {
        if moves.is_empty() {
            return Ok(());
        }
        let config = git_home::effective_config(Some(self.config.clone()))?;
        let create = create || git_home::logs_ref(&config, name, false);
        let who = git_home::log_identity(&config);
        let mut old = from.unwrap_or_else(|| ObjectId::zero(ALGORITHM));
        for (new, why) in moves {
            let line = ReflogEntry {
                old,
                new: *new,
                who: who.clone(),
                message: why.clone(),
            };
            self.refs.append_reflog(name, &line, create)?;
            old = *new;
        }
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
                self.append("HEAD", end.or(update.old), &moves, false)?;
            } else if update.name != DETACHED_REF {
                let from = reason.as_ref().and_then(|r| r.own_from);
                if from.is_none()
                    && (!moved || (follows && merging::rebasing_at(&self.merge_state)))
                {
                    continue;
                }
                let moves = reason.as_ref().map_or_else(plain, |r| r.own.clone());
                self.append(&update.name, from.or(update.old), &moves, false)?;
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
        let moves = match reason {
            Some(r) => {
                from = if r.chained { self.log_end()? } else { None }.or(from);
                r.head
            }
            None if self.refs.head()? == Ref::Symbolic(target.to_string()) => return Ok(()),
            None => {
                let typed = target.strip_prefix(HEADS).unwrap_or(target);
                vec![(to, moving(&self.here()?, typed))]
            }
        };
        self.append("HEAD", from, &moves, false)
    }

    fn passes(&self, recorded: Result<()>) -> bool {
        let Err(e) = recorded else { return true };
        *held(&self.failure) = Some(e);
        false
    }
}

fn moving(from: &str, to: &str) -> String {
    format!("checkout: moving from {from} to {to}")
}

impl RefObserver for Recorder {
    /// As in git the line is written under the ref's lock and before the ref, so a move is never without one.
    fn transaction(&self, state: TxState, updates: &[RefUpdate]) -> bool {
        match state {
            TxState::Prepared => self.passes(self.record(updates)),
            TxState::Committed => {
                for gone in updates.iter().filter(|u| u.new.is_none()) {
                    let _ = self.refs.write_reflog(&gone.name, &[]);
                }
                true
            }
            TxState::Aborted => true,
        }
    }

    fn head_points_to(&self, target: &str) -> bool {
        self.passes(self.record_head(target))
    }
}

impl LocalStore {
    /// Runs a write of the store's refs that is recorded as `reason`.
    fn recorded<T>(
        &self,
        reason: Reason,
        write: impl FnOnce(&RefStore) -> pyn_git::Result<T>,
    ) -> Result<T> {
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
        self.recorded(reason, |refs| refs.update_checked(name, expect, to))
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
        let end = self.recorder.log_end()?;
        let from = match end {
            Some(end) => Some(end),
            None => self.repo().refs().resolve("HEAD")?,
        };
        self.recorder.append("HEAD", from, moves, false)
    }

    /// Records a rebase that was forgotten with `branch` at `at`, where it was at `orig` before.
    pub(crate) fn log_quit(&self, branch: &str, orig: ObjectId, at: ObjectId) -> Result<()> {
        let full = format!("{HEADS}{branch}");
        self.log_head(&[(at, format!("rebase (quit): returning to {full}"))])?;
        if at == orig {
            return Ok(());
        }
        let line = [(at, format!("rebase (quit): {full} stays at {at}"))];
        self.recorder.append(&full, Some(orig), &line, false)
    }

    /// The reflog message of a checkout of `typed` from where `HEAD` is now.
    pub(crate) fn moving_to(&self, typed: &str) -> Result<String> {
        Ok(moving(&self.recorder.here()?, typed))
    }

    /// Puts `HEAD` on `branch`.
    pub(crate) fn point_head(&self, branch: &str, why: &str) -> Result<()> {
        let full = format!("{HEADS}{branch}");
        let refs = self.repo().refs();
        let detached = branch == DETACHED && refs.head()? == Ref::Symbolic(full.clone());
        match refs.resolve(&full)? {
            // `set_detached` has already recorded the move.
            Some(_) if detached => Ok(()),
            Some(to) => self.recorded(Reason::new(&to, why), |refs| {
                refs.set_symbolic("HEAD", &full)
            }),
            None => self.recorded(Reason::default(), |refs| refs.set_symbolic("HEAD", &full)),
        }
    }

    /// Gives a branch the log of the one it is renamed from, with the line that says so.
    pub(crate) fn rename_ref(&self, old: &str, new: &str, at: &ObjectId) -> Result<()> {
        let [from, to] = [old, new].map(|n| format!("{HEADS}{n}"));
        let refs = self.repo().refs();
        let why = format!("Branch: renamed {from} to {to}");
        refs.write_reflog(&to, &refs.read_reflog(&from)?)
            .context("copying the reflog")?;
        let line = Reason::default().with_own(*at, vec![(*at, why.clone())]);
        let follows = refs.head()? == Ref::Symbolic(from);
        self.recorded(line, |refs| refs.update_checked(&to, Expect::Absent, at))?;
        if follows {
            // git records the old branch going and the new one coming.
            let gone = (ObjectId::zero(ALGORITHM), why.clone());
            self.recorder.append("HEAD", Some(*at), &[gone], false)?;
            let back = Reason::head_only(vec![(*at, why)]);
            self.recorded(back, |refs| refs.set_symbolic("HEAD", &to))?;
        }
        Ok(())
    }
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
