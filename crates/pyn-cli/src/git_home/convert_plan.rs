//! The pushes `pyn convert --home pyn` makes, planned before any is sent, and the changes in them that the server would
//! refuse: to the policy file, and to paths the policy locks.

use std::collections::hash_map::Entry as Slot;
use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::{Result, bail};
use pyn_gitwork::Pathspec;
use pyn_object::{Commit, FileMode, ObjectId, Presence, fold_key};
use pyn_proto as api;

use super::GitHome;
use crate::policy::{POLICY_PATH, Policy};

const MAX_REPORTED: usize = 8;

pub(super) type Parents = HashMap<ObjectId, Vec<ObjectId>>;

/// One branch the move writes: `chain` is pushed to it, oldest first; an empty one only creates it at `tip`.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Step {
    pub branch: String,
    pub tip: ObjectId,
    pub chain: Vec<ObjectId>,
}

/// The commits of one push to `branch`, oldest first.
pub(super) struct Push {
    pub branch: String,
    pub commits: Vec<ObjectId>,
}

#[derive(Debug, Default)]
pub(super) struct Plan {
    pub steps: Vec<Step>,
    /// Branches made only to carry merged-in commits, deleted after the pushes.
    pub temps: Vec<String>,
}

struct Planner<'a> {
    parents: &'a Parents,
    known: HashSet<ObjectId>,
    default: &'a str,
    /// The commits the default branch holds so far.
    held: HashSet<ObjectId>,
    /// The commits on the default branch's first-parent line that change the policy file.
    policy: &'a HashSet<ObjectId>,
    plan: Plan,
}

impl Planner<'_> {
    fn parents(&self, id: &ObjectId) -> &[ObjectId] {
        self.parents.get(id).map_or(&[], Vec::as_slice)
    }

    /// The first-parent chain ending at `tip`, oldest first: back to the first commit in `held`, or to the root.
    fn chain(&self, tip: &ObjectId, held: &HashSet<ObjectId>) -> Vec<ObjectId> {
        let (mut out, mut at) = (Vec::new(), Some(*tip));
        while let Some(c) = at.filter(|c| !held.contains(c)) {
            out.push(c);
            at = self.parents(&c).first().copied();
        }
        out.reverse();
        out
    }

    fn temp(&mut self) -> String {
        let name = format!("pyn-convert-{}", self.plan.temps.len() + 1);
        self.plan.temps.push(name.clone());
        name
    }

    /// The server takes anything unlocked until the default branch has a policy file, so the commits that do not hold
    /// the one adding it are sent first. Returns the branches that this completes.
    fn push_unfiled<'b>(&mut self, branches: &'b [(String, ObjectId)]) -> HashSet<&'b str> {
        let mut done = HashSet::new();
        let Some((_, tip)) = branches.first() else {
            return done;
        };
        let line = self.chain(tip, &HashSet::new());
        let Some(at) = line.iter().position(|c| self.policy.contains(c)) else {
            return done;
        };
        let Some(&added) = line.get(at) else {
            return done;
        };
        let before = at.checked_sub(1).and_then(|i| line.get(i)).copied();
        let held = before.map_or_else(HashSet::new, |c| ancestors(self.parents, &c));
        let holding = descendants(self.parents, &added);
        let (mut stack, mut seen) = (Vec::new(), HashSet::new());
        let mut early = Vec::new();
        stack.extend(branches.iter().rev().map(|(_, tip)| *tip));
        while let Some(c) = stack.pop() {
            if !seen.insert(c) {
                continue;
            }
            if holding.contains(&c) {
                stack.extend(self.parents(&c).iter().rev().copied());
            } else if !held.contains(&c) {
                early.push(c);
            }
        }
        if early.is_empty() {
            return done;
        }
        if let Some(before) = before {
            self.push(self.default.to_string(), before);
        }
        for head in early {
            let own = branches
                .iter()
                .skip(1)
                .find(|(_, tip)| *tip == head)
                .map(|(name, _)| name.as_str());
            if self.known.contains(&head) {
                continue;
            }
            let name = match own {
                Some(name) => {
                    done.insert(name);
                    name.to_string()
                }
                None => self.temp(),
            };
            self.push(name, head);
        }
        done
    }

    /// Adds the step for `branch`, after temporary branches for the merged-in commits the server does not hold yet.
    fn push(&mut self, branch: String, tip: ObjectId) {
        let on_default = branch == self.default;
        let chain = loop {
            let held = if on_default { &self.held } else { &self.known };
            let chain = self.chain(&tip, held);
            // the server takes a policy change only from the default branch's own push of a commit it does not hold
            if !on_default && let Some(at) = chain.iter().rev().find(|c| self.policy.contains(c)) {
                self.push(self.default.to_string(), *at);
                continue;
            }
            let missing = chain
                .iter()
                .filter(|c| !self.known.contains(c))
                .filter_map(|c| self.parents(c).get(1).copied())
                .find(|p| !self.known.contains(p));
            let Some(second) = missing else {
                break chain;
            };
            let name = self.temp();
            self.push(name, second);
        };
        self.known.extend(chain.iter().copied());
        if on_default {
            self.held.extend(chain.iter().copied());
        }
        self.plan.steps.push(Step { branch, tip, chain });
    }
}

/// The steps that put `branches` (name and tip, the default first) on an empty repository. The default branch is
/// pushed in parts around the commits in `policy` where the other branches need that order.
pub(super) fn plan(
    parents: &Parents,
    branches: &[(String, ObjectId)],
    policy: &HashSet<ObjectId>,
) -> Plan {
    let mut planner = Planner {
        parents,
        known: HashSet::new(),
        default: branches.first().map_or("", |(name, _)| name),
        held: HashSet::new(),
        policy,
        plan: Plan::default(),
    };
    let done = planner.push_unfiled(branches);
    for (name, tip) in branches {
        if !done.contains(name.as_str()) {
            planner.push(name.clone(), *tip);
        }
    }
    planner.plan
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Adds,
    Changes,
    Removes,
}

impl Change {
    fn text(self) -> &'static str {
        match self {
            Self::Adds => "adds it",
            Self::Changes => "changes it",
            Self::Removes => "removes it",
        }
    }
}

type Entry = Option<(FileMode, ObjectId)>;

fn entry_at(git: &GitHome, commit: &ObjectId, path: &str) -> Result<Entry> {
    let mut at = (
        FileMode::Tree,
        super::to_pyn::read_commit(git, commit)?.1.tree,
    );
    for name in path.split('/') {
        if !at.0.is_tree() {
            return Ok(None);
        }
        let found = git.repo.tree(&at.1)?;
        let Some(e) = found.into_iter().find(|e| e.name == name.as_bytes()) else {
            return Ok(None);
        };
        at = (e.mode, e.id);
    }
    Ok((!at.0.is_tree()).then_some(at))
}

/// The policy file as `commit` has it.
fn policy_entry(git: &GitHome, commit: &ObjectId) -> Result<Entry> {
    entry_at(git, commit, POLICY_PATH)
}

/// The policy in `entry`; `None` without a file or when it does not parse.
fn read_policy(git: &GitHome, entry: Entry) -> Result<Option<Policy>> {
    let Some((_, id)) = entry else {
        return Ok(None);
    };
    let text = git.repo.blob(&id)?;
    Ok(std::str::from_utf8(&text).ok().and_then(Policy::parse))
}

/// The commits on `tip`'s first-parent line that change the policy file.
pub(super) fn policy_commits(
    git: &GitHome,
    parents: &Parents,
    tip: &ObjectId,
) -> Result<HashSet<ObjectId>> {
    let mut out = HashSet::new();
    let (mut at, mut own) = (*tip, policy_entry(git, tip)?);
    loop {
        let first = parents.get(&at).and_then(|p| p.first()).copied();
        let before = match &first {
            Some(p) => policy_entry(git, p)?,
            None => None,
        };
        if own != before {
            out.insert(at);
        }
        let Some(first) = first else {
            return Ok(out);
        };
        (at, own) = (first, before);
    }
}

/// Whether the policy in `entry` lists the policy file as shared, so changing it needs no lock.
fn frees_itself(git: &GitHome, entry: Entry) -> Result<bool> {
    Ok(read_policy(git, entry)?.is_some_and(|p| p.mode_for(POLICY_PATH) == api::Mode::Shared))
}

/// The commits of `plan` whose change to the policy file the server refuses; its first step to `default` is the
/// default branch. Assumes the server's initial policy leaves the file exclusive.
fn refusals(
    git: &GitHome,
    parents: &Parents,
    plan: &Plan,
    default: &str,
) -> Result<Vec<(ObjectId, Change)>> {
    let main_line: HashSet<ObjectId> = plan
        .steps
        .iter()
        .filter(|s| s.branch == default)
        .flat_map(|s| s.chain.iter().copied())
        .collect();
    let mut entries: HashMap<ObjectId, Entry> = HashMap::new();
    let mut entry = |id: Option<&ObjectId>| -> Result<Entry> {
        let Some(id) = id else {
            return Ok(None);
        };
        if let Some(found) = entries.get(id) {
            return Ok(*found);
        }
        let found = policy_entry(git, id)?;
        entries.insert(*id, found);
        Ok(found)
    };
    let first_parent = |id: &ObjectId| parents.get(id).and_then(|p| p.first());
    let (mut default_sent, mut out) = (false, Vec::new());
    for step in &plan.steps {
        let on_default = step.branch == default;
        for id in &step.chain {
            let (own, before) = (entry(Some(id))?, entry(first_parent(id))?);
            if own == before {
                continue;
            }
            let change = match (before, own) {
                (None, _) => Change::Adds,
                (_, None) => Change::Removes,
                _ => Change::Changes,
            };
            let second = parents.get(id).and_then(|p| p.get(1));
            if own.is_some() && second.is_some() && entry(second)? == own {
                continue;
            }
            if on_default && change == Change::Adds {
                continue;
            }
            let rules = if on_default {
                if own.is_some() { before } else { None }
            } else if default_sent {
                let mut at = Some(id);
                while let Some(c) = at.filter(|c| !main_line.contains(c)) {
                    at = first_parent(c);
                }
                entry(at)?
            } else {
                None
            };
            if !frees_itself(git, rules)? {
                out.push((*id, change));
            }
        }
        default_sent |= on_default;
    }
    Ok(out)
}

/// A line per commit of `found`, split into the default branch's history and what only other branches reach.
fn by_branch(
    parents: &Parents,
    found: &[(ObjectId, String)],
    heads: &BTreeMap<String, ObjectId>,
    local_default: &str,
    default: &str,
) -> (Vec<String>, Vec<String>) {
    let in_default = heads
        .get(local_default)
        .map(|tip| ancestors(parents, tip))
        .unwrap_or_default();
    let line = |branch: &str, id: &ObjectId, what: &str| {
        let hex = id.to_hex();
        let short = hex.get(..12).unwrap_or(&hex);
        format!("{branch}: commit {short} {what}")
    };
    let history = found
        .iter()
        .filter(|(id, _)| in_default.contains(id))
        .map(|(id, what)| line(&format!("default branch '{default}'"), id, what))
        .collect();
    let mut branches = Vec::new();
    for (name, tip) in heads.iter().filter(|(name, _)| *name != local_default) {
        let reached = ancestors(parents, tip);
        branches.extend(
            found
                .iter()
                .filter(|(id, _)| reached.contains(id) && !in_default.contains(id))
                .map(|(id, what)| line(&format!("branch '{name}'"), id, what)),
        );
    }
    (history, branches)
}

fn list(text: &mut String, history: &[String], branches: &[String]) {
    let all: Vec<&String> = history.iter().chain(branches).collect();
    for l in all.iter().take(MAX_REPORTED) {
        text.push_str(&format!("\n  {l}"));
    }
    if all.len() > MAX_REPORTED {
        text.push_str(&format!("\n  and {} more", all.len() - MAX_REPORTED));
    }
}

/// The `exclusive` paths merge `commit` needs a lock for: files either parent has that it writes in other content, or
/// that the merged side changed and it dropped.
fn merge_needs_lock(
    git: &GitHome,
    commit: &Commit,
    second: &ObjectId,
    exclusive: impl Fn(&[u8]) -> bool,
) -> Result<Vec<Vec<u8>>> {
    let Some(first) = commit.parents.first() else {
        return Ok(Vec::new());
    };
    let first_tree = super::to_pyn::read_commit(git, first)?.1.tree;
    let second_tree = super::to_pyn::read_commit(git, second)?.1.tree;
    let all = Pathspec::default();
    let mut merged = git
        .repo
        .diff_trees(Some(&first_tree), Some(&commit.tree), &all)?;
    let changed: HashSet<Vec<u8>> = merged.iter().map(|c| c.path.clone()).collect();
    merged.retain(|c| exclusive(&c.path));
    let theirs: HashMap<Vec<u8>, Entry> = git
        .repo
        .diff_trees(Some(&first_tree), Some(&second_tree), &all)?
        .into_iter()
        .filter(|c| exclusive(&c.path))
        .map(|c| (c.path, c.new.map(|e| (e.mode, e.id))))
        .collect();
    let mut base = None;
    let mut in_base = |path: &[u8]| -> Result<Entry> {
        if base.is_none() {
            base = Some(git.merge_bases(first, second)?.into_iter().next());
        }
        match base.flatten() {
            Some(b) => entry_at(git, &b, &String::from_utf8_lossy(path)),
            None => Ok(None),
        }
    };
    let mut out = Vec::new();
    for change in merged {
        // a file the first parent lacks is a change only when the merged side has it in other content
        if change.old.is_none() {
            let new = change.new.as_ref().map(|e| (e.mode, e.id));
            match theirs.get(&change.path) {
                None => continue,
                Some(t) if *t == new && in_base(&change.path)?.is_none() => continue,
                Some(_) => {}
            }
        }
        out.push(change.path);
    }
    for (path, entry) in &theirs {
        if !changed.contains(path) && *entry != in_base(path)? {
            out.push(path.clone());
        }
    }
    out.sort();
    Ok(out)
}

/// The files of `commit`, by folded path.
fn folded_files(git: &GitHome, commit: &ObjectId) -> Result<HashSet<String>> {
    let tree = super::to_pyn::read_commit(git, commit)?.1.tree;
    let files = git.repo.flatten(Some(&tree), &Pathspec::default())?;
    Ok(files
        .keys()
        .map(|p| fold_key(&String::from_utf8_lossy(p)))
        .collect())
}

/// What the server knows of a push to `branch` of `commits` before its first commit: the branch's files so far
/// (`tips`) and those of the commit the push builds on.
fn presence_at_start(
    git: &GitHome,
    parents: &Parents,
    tip: Option<&ObjectId>,
    commits: &[ObjectId],
) -> Result<Presence> {
    let start = commits
        .first()
        .and_then(|c| parents.get(c))
        .and_then(|p| p.first());
    let mut live = HashSet::new();
    for commit in tip.into_iter().chain(start) {
        live.extend(folded_files(git, commit)?);
    }
    Ok(Presence::new(live))
}

/// The paths `commit` writes that the push so far already holds, which the server counts as changes, as it does.
fn changes_in(git: &GitHome, presence: &mut Presence, commit: &Commit) -> Result<Vec<Vec<u8>>> {
    let before = match commit.parents.first() {
        Some(p) => Some(super::to_pyn::read_commit(git, p)?.1.tree),
        None => None,
    };
    let diff = git
        .repo
        .diff_trees(before.as_ref(), Some(&commit.tree), &Pathspec::default())?;
    let merged = match commit.parents.get(1) {
        Some(second) => folded_files(git, second)?,
        None => HashSet::new(),
    };
    let names: Vec<String> = diff
        .iter()
        .map(|c| String::from_utf8_lossy(&c.path).into_owned())
        .collect();
    let writes: Vec<(&str, bool)> = names
        .iter()
        .zip(&diff)
        .map(|(name, c)| (name.as_str(), c.new.is_none()))
        .collect();
    let verdicts = presence.commit(&writes, &merged, true);
    Ok(diff
        .into_iter()
        .zip(verdicts)
        .filter(|(_, changes)| *changes)
        .map(|(c, _)| c.path)
        .collect())
}

/// The commits that change a file the history's own policy makes exclusive, which the server takes only under a lock.
/// A default branch commit is judged by its first parent's policy, any other by the newest in its ancestry, and by
/// `target` where the history has none. With `pushes` a file counts as changed only where the server would say so: if
/// it was there before the push, not if an earlier commit of the same push added it.
fn locked_changes(
    git: &GitHome,
    order: &[ObjectId],
    parents: &Parents,
    tip: &ObjectId,
    target: Option<&Policy>,
    pushes: Option<&[Push]>,
) -> Result<Vec<(ObjectId, String)>> {
    let mut line = vec![*tip];
    let mut at = *tip;
    while let Some(first) = parents.get(&at).and_then(|p| p.first()) {
        line.push(*first);
        at = *first;
    }
    line.reverse();
    let on_line: HashMap<ObjectId, usize> = line.iter().copied().zip(0..).collect();
    let mut reach: HashMap<ObjectId, Option<usize>> = HashMap::new();
    let mut policies: HashMap<Entry, Option<Policy>> = HashMap::new();
    let mut out = Vec::new();
    let groups: Vec<(Option<&str>, &[ObjectId])> = match pushes {
        Some(pushes) => pushes
            .iter()
            .map(|p| (Some(p.branch.as_str()), p.commits.as_slice()))
            .collect(),
        None => vec![(None, order)],
    };
    let mut tips: HashMap<&str, ObjectId> = HashMap::new();
    for (branch, group) in groups {
        let mut presence = match branch {
            Some(b) => Some(presence_at_start(git, parents, tips.get(b), group)?),
            None => None,
        };
        for id in group {
            let judged_changes = match presence.as_mut() {
                Some(p) => Some(changes_in(git, p, &super::to_pyn::read_commit(git, id)?.1)?),
                None => None,
            };
            let above = parents
                .get(id)
                .into_iter()
                .flatten()
                .filter_map(|p| reach.get(p).copied().flatten())
                .max();
            let own = on_line.get(id).copied();
            reach.insert(*id, own.or(above));
            let judged_by = match own {
                Some(i) => i.checked_sub(1),
                None => above,
            };
            let Some(judge) = judged_by.and_then(|i| line.get(i)) else {
                continue;
            };
            let entry = policy_entry(git, judge)?;
            let policy = match policies.entry(entry) {
                Slot::Occupied(slot) => slot.into_mut(),
                Slot::Vacant(slot) => slot.insert(read_policy(git, entry)?),
            };
            let Some(policy) = policy.as_ref().or(target) else {
                continue;
            };
            let exclusive = |path: &[u8]| {
                let path = String::from_utf8_lossy(path);
                path != POLICY_PATH && policy.mode_for(&path) == api::Mode::Exclusive
            };
            let commit = super::to_pyn::read_commit(git, id)?.1;
            let (verb, locked) = if let Some(second) = commit.parents.get(1) {
                let locked = merge_needs_lock(git, &commit, second, exclusive)?;
                ("merges a change to", locked)
            } else {
                let paths = match judged_changes {
                    Some(paths) => paths,
                    None => {
                        let before = match commit.parents.first() {
                            Some(p) => Some(super::to_pyn::read_commit(git, p)?.1.tree),
                            None => None,
                        };
                        let changes = git.repo.diff_trees(
                            before.as_ref(),
                            Some(&commit.tree),
                            &Pathspec::default(),
                        )?;
                        changes
                            .into_iter()
                            .filter(|c| c.old.is_some())
                            .map(|c| c.path)
                            .collect()
                    }
                };
                (
                    "changes",
                    paths.into_iter().filter(|p| exclusive(p)).collect(),
                )
            };
            if let Some(path) = locked.first() {
                let more = match locked.len() - 1 {
                    0 => String::new(),
                    n => format!(" and {n} more"),
                };
                let path = String::from_utf8_lossy(path);
                out.push((*id, format!("{verb} {path}{more}")));
            }
        }
        if let (Some(b), Some(last)) = (branch, group.last()) {
            tips.insert(b, *last);
        }
    }
    Ok(out)
}

/// `locked_changes` judged commit by commit, then, where that finds any, as the server judges the `pushes`, which are
/// planned only then.
fn judged(
    git: &GitHome,
    (order, parents, tip): (&[ObjectId], &Parents, &ObjectId),
    target: Option<&Policy>,
    pushes: &dyn Fn() -> Result<Vec<Push>>,
) -> Result<Vec<(ObjectId, String)>> {
    let found = locked_changes(git, order, parents, tip, target, None)?;
    if found.is_empty() {
        return Ok(found);
    }
    locked_changes(git, order, parents, tip, target, Some(&pushes()?))
}

/// Fails, naming the branches and commits, when the history changes a file that its own policy, or `target`'s before
/// it has one, locks. `order` is every commit, parents first.
pub(super) fn check_locked_changes(
    git: &GitHome,
    (order, parents, heads): (&[ObjectId], &Parents, &BTreeMap<String, ObjectId>),
    (local_default, default): (&str, &str),
    target: Option<&Policy>,
    pushes: &dyn Fn() -> Result<Vec<Push>>,
) -> Result<()> {
    let Some(tip) = heads.get(local_default) else {
        return Ok(());
    };
    let found = judged(git, (order, parents, tip), None, pushes)?;
    if found.is_empty() {
        return match target {
            Some(target) => check_target_changes(
                git,
                (order, parents, heads),
                (local_default, default),
                target,
                pushes,
            ),
            None => Ok(()),
        };
    }
    let (history, branches) = by_branch(parents, &found, heads, local_default, default);
    let mut text = format!(
        "the server would refuse part of this history: {POLICY_PATH} in it makes paths exclusive that commits \
         change after the push that added them, and a history move takes no locks"
    );
    list(&mut text, &history, &branches);
    if !branches.is_empty() {
        text.push_str(
            "\nLeave each listed branch out of the move: keep its commits under a tag (`pyn tag --no-sign keep/<branch> \
             <branch>`; tags stay in .git), switch off it, delete it (`pyn branch -D <branch>`), and make its changes on \
             the server afterwards.",
        );
    }
    if !history.is_empty() {
        text.push_str(&format!(
            "\nLeaving a branch out does not help with the default branch's history: rewrite it so that no commit touches \
             {POLICY_PATH}, and keep the file in the folder untracked; it is sent after the history."
        ));
    }
    bail!("{text}\nnothing was changed");
}

/// A path of `tip` that the policy change in `commit` takes from shared to exclusive.
fn newly_exclusive(
    git: &GitHome,
    parents: &Parents,
    commit: &ObjectId,
    tip: &ObjectId,
) -> Result<Option<String>> {
    let Some(new) = read_policy(git, policy_entry(git, commit)?)? else {
        return Ok(None);
    };
    // before the history's first policy file the import policy has every other path shared
    let old = match parents.get(commit).and_then(|p| p.first()) {
        Some(p) => read_policy(git, policy_entry(git, p)?)?,
        None => None,
    };
    let tree = super::to_pyn::read_commit(git, tip)?.1.tree;
    let files = git.repo.flatten(Some(&tree), &Pathspec::default())?;
    Ok(files
        .keys()
        .map(|path| String::from_utf8_lossy(path))
        .find(|path| {
            path != POLICY_PATH
                && old
                    .as_ref()
                    .is_none_or(|p| p.mode_for(path) == api::Mode::Shared)
                && new.mode_for(path) == api::Mode::Exclusive
        })
        .map(|path| path.into_owned()))
}

/// Fails when the server would commit a mode change on top of a push to the default branch that another one follows,
/// which would no longer fast-forward. `pushes` are the default branch's, in order.
pub(super) fn check_conversion_commits(
    git: &GitHome,
    parents: &Parents,
    pushes: &[Vec<ObjectId>],
    policy: &HashSet<ObjectId>,
) -> Result<()> {
    let Some((_, followed)) = pushes.split_last() else {
        return Ok(());
    };
    for push in followed {
        let Some(tip) = push.last() else {
            continue;
        };
        for id in push.iter().filter(|c| policy.contains(c)) {
            let Some(path) = newly_exclusive(git, parents, id, tip)? else {
                continue;
            };
            let hex = id.to_hex();
            let short = hex.get(..12).unwrap_or(&hex);
            bail!(
                "the server would refuse part of this history: commit {short} makes {path} exclusive, so the server \
                 adds a commit of its own, and the default branch is sent in more than one push, so the next one would \
                 not build on it\nRewrite the default branch's history so that no commit touches {POLICY_PATH}, and keep \
                 the file in the folder untracked; it is sent after the history.\nnothing was changed"
            );
        }
    }
    Ok(())
}

/// `check_locked_changes` against the policy of the existing repository the history is moved into.
fn check_target_changes(
    git: &GitHome,
    (order, parents, heads): (&[ObjectId], &Parents, &BTreeMap<String, ObjectId>),
    (local_default, default): (&str, &str),
    target: &Policy,
    pushes: &dyn Fn() -> Result<Vec<Push>>,
) -> Result<()> {
    let Some(tip) = heads.get(local_default) else {
        return Ok(());
    };
    let found = judged(git, (order, parents, tip), Some(target), pushes)?;
    if found.is_empty() {
        return Ok(());
    }
    let (history, branches) = by_branch(parents, &found, heads, local_default, default);
    let mut text = "the server would refuse part of this history: the repository's policy makes paths exclusive that \
                    commits change after the push that added them, and a history move takes no locks"
        .to_string();
    list(&mut text, &history, &branches);
    text.push_str(
        "\nConvert into a repository that does not exist yet, which takes the whole history.",
    );
    bail!("{text}\nnothing was changed");
}

fn ancestors(parents: &Parents, tip: &ObjectId) -> HashSet<ObjectId> {
    let (mut seen, mut stack) = (HashSet::new(), vec![*tip]);
    while let Some(id) = stack.pop() {
        if seen.insert(id) {
            stack.extend(parents.get(&id).into_iter().flatten().copied());
        }
    }
    seen
}

/// `from` and every commit that has it as an ancestor.
fn descendants(parents: &Parents, from: &ObjectId) -> HashSet<ObjectId> {
    let mut children: HashMap<ObjectId, Vec<ObjectId>> = HashMap::new();
    for (id, of) in parents {
        for parent in of {
            children.entry(*parent).or_default().push(*id);
        }
    }
    ancestors(&children, from)
}

/// Fails, naming the branches and commits, when the server would refuse a change to the policy file partway through the
/// move. `heads` are by local name, and `default` is the default branch's name there and on the server.
pub(super) fn check_policy_changes(
    git: &GitHome,
    parents: &Parents,
    plan: &Plan,
    heads: &BTreeMap<String, ObjectId>,
    local_default: &str,
    default: &str,
) -> Result<()> {
    let found = refusals(git, parents, plan, default)?;
    if found.is_empty() {
        return Ok(());
    }
    let found: Vec<_> = found
        .into_iter()
        .map(|(id, change)| (id, change.text().to_string()))
        .collect();
    let (history, branches) = by_branch(parents, &found, heads, local_default, default);
    let mut text = format!(
        "the server would refuse what this history does to {POLICY_PATH}: it takes the file added once, by the default \
         branch's own commits, and a history move takes no locks"
    );
    list(&mut text, &history, &branches);
    if !branches.is_empty() {
        text.push_str(
            "\nLeave each listed branch out of the move: keep its commits under a tag (`pyn tag --no-sign keep/<branch> <branch>`; \
             tags stay in .git), switch off it, delete it (`pyn branch -D <branch>`), and make its policy change on the \
             server afterwards.",
        );
    }
    if !history.is_empty() {
        text.push_str(&format!(
            "\nLeaving a branch out does not help with the default branch's history: rewrite it so that no commit touches \
             {POLICY_PATH}, and keep the file in the folder untracked; it is sent after the history."
        ));
    }
    bail!("{text}\nnothing was changed");
}

#[cfg(test)]
mod tests {
    use pyn_object::Algorithm;

    use super::*;

    fn id(n: u8) -> ObjectId {
        ObjectId::from_hex(Algorithm::Sha256, &format!("{n:02x}").repeat(32)).unwrap()
    }

    #[test]
    fn merged_commits_are_carried_by_temporary_branches_before_the_merge() {
        let parents: Parents = [
            (id(1), vec![]),
            (id(2), vec![id(1)]),
            (id(3), vec![id(1)]),
            (id(4), vec![id(2), id(3)]),
        ]
        .into_iter()
        .collect();
        let branches = [("main".into(), id(4)), ("old".into(), id(2))];
        let plan = plan(&parents, &branches, &HashSet::new());
        let step = |branch: &str, tip: u8, chain: &[u8]| Step {
            branch: branch.into(),
            tip: id(tip),
            chain: chain.iter().map(|n| id(*n)).collect(),
        };
        assert_eq!(
            plan.steps,
            [
                step("pyn-convert-1", 3, &[1, 3]),
                step("main", 4, &[1, 2, 4]),
                step("old", 2, &[]),
            ]
        );
        assert_eq!(plan.temps, ["pyn-convert-1"]);
    }

    #[test]
    fn commits_without_the_added_policy_are_sent_before_it() {
        // main 1-2-3(adds)-6, 6 merging 5; 4 and 5 fork from 2; "old" ends at 4
        let parents: Parents = [
            (id(1), vec![]),
            (id(2), vec![id(1)]),
            (id(3), vec![id(2)]),
            (id(4), vec![id(2)]),
            (id(5), vec![id(2)]),
            (id(6), vec![id(3), id(5)]),
        ]
        .into_iter()
        .collect();
        let branches = [("main".into(), id(6)), ("old".into(), id(4))];
        let plan = plan(&parents, &branches, &HashSet::from([id(3)]));
        let chains: Vec<(&str, &[ObjectId])> = plan
            .steps
            .iter()
            .map(|s| (s.branch.as_str(), s.chain.as_slice()))
            .collect();
        assert_eq!(
            chains,
            [
                ("main", &[id(1), id(2)][..]),
                ("pyn-convert-1", &[id(5)][..]),
                ("old", &[id(4)][..]),
                ("main", &[id(3), id(6)][..]),
            ]
        );
    }

    #[test]
    fn the_default_branch_gets_a_policy_commit_before_a_branch_that_forked_after_it() {
        let parents: Parents = [
            (id(1), vec![]),
            (id(2), vec![id(1)]),
            (id(3), vec![id(2)]),
            (id(4), vec![id(2)]),
            (id(5), vec![id(4), id(3)]),
        ]
        .into_iter()
        .collect();
        let policy = HashSet::from([id(2)]);
        let plan = plan(&parents, &[("main".into(), id(5))], &policy);
        let chains: Vec<(&str, &[ObjectId])> = plan
            .steps
            .iter()
            .map(|s| (s.branch.as_str(), s.chain.as_slice()))
            .collect();
        assert_eq!(
            chains,
            [
                ("main", &[id(1), id(2)][..]),
                ("pyn-convert-1", &[id(3)][..]),
                ("main", &[id(4), id(5)][..]),
            ]
        );
    }
}
