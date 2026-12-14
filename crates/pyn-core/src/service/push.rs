//! Receiving client-built commits (decision #300): everything is verified here, then one store primitive applies the
//! push or refuses it whole.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use pyn_object::{
    FileMode, Kind, ObjectId, RESTORED_FROM, TreeEntry, hash_object, parse_restored, parse_tree,
};

use super::enforce::Admission;
use super::pending::Pending;
use super::push_merge::Chain;
use super::{RepoService, changeset_id};
use crate::access::{Permission, Principal};
use crate::audit::{AuditAction, AuditScope, NewAuditEvent, PushAudit, brief};
use crate::branch::{conflicts, validate_branch_name};
use crate::commit_record::TreeChange;
use crate::enforce::WritePath;
use crate::error::{PynError, Result};
use crate::rules::{Mode, POLICY_PATH, Rules};
use crate::stranded::StrandedVersion;
use crate::types::{
    Commit, Lock, MAX_COMMIT_CHANGES, MAX_IMPORT_CHANGES, MAX_IMPORT_COMMITS,
    MAX_IMPORT_MERGE_FILES, MAX_IMPORT_MERGES, MAX_MESSAGE_BYTES, MAX_PUSH_CHANGES,
    MAX_PUSH_COMMITS, MAX_PUSH_MERGES, MAX_TREE_ENTRIES, NewRevision, PushedCommit, RepoPath,
    Revision, RevisionId,
};

/// Raw git objects a push carries: commits oldest first, and the trees they need that the server may not have.
#[derive(Debug, Default, Clone)]
pub struct PushObjects {
    pub commits: Vec<(ObjectId, Vec<u8>)>,
    pub trees: Vec<(ObjectId, Vec<u8>)>,
}

fn unsupported(what: impl Into<String>) -> PynError {
    PynError::PushUnsupported(what.into())
}

fn removes_policy(commit: ObjectId) -> PynError {
    unsupported(format!(
        "commit {commit} removes {POLICY_PATH}; the policy file cannot be deleted"
    ))
}

/// What one push may hold: an import, the first push to a repository with no commits, may hold more.
#[derive(Clone, Copy)]
struct Bounds {
    import: bool,
    commits: usize,
    merges: usize,
    commit_changes: usize,
    changes: usize,
}

impl Bounds {
    fn of(import: bool) -> Self {
        if import {
            Self {
                import,
                commits: MAX_IMPORT_COMMITS,
                merges: MAX_IMPORT_MERGES,
                commit_changes: MAX_IMPORT_CHANGES,
                changes: MAX_IMPORT_CHANGES,
            }
        } else {
            Self {
                import,
                commits: MAX_PUSH_COMMITS,
                merges: MAX_PUSH_MERGES,
                commit_changes: MAX_COMMIT_CHANGES,
                changes: MAX_PUSH_CHANGES,
            }
        }
    }

    fn cap(self, total: usize) -> ChangeCap {
        let left = self.changes.saturating_sub(total);
        ChangeCap {
            limit: left.min(self.commit_changes),
            push_bound: left < self.commit_changes,
            bounds: self,
        }
    }

    fn name(self) -> &'static str {
        if self.import { "first push" } else { "push" }
    }

    fn too_large(self) -> PynError {
        PynError::PushTooLarge(format!(
            "a {} changes at most {} files across its commits; this one changes more",
            self.name(),
            self.changes
        ))
    }
}

/// How many changes one commit's diff may still produce, checked as each is found.
#[derive(Clone, Copy)]
struct ChangeCap {
    limit: usize,
    push_bound: bool,
    bounds: Bounds,
}

impl ChangeCap {
    fn admit(self, have: usize) -> Result<()> {
        if have < self.limit {
            return Ok(());
        }
        Err(if self.push_bound {
            self.bounds.too_large()
        } else {
            PynError::PushTooLarge(format!(
                "a commit changes at most {} files",
                self.bounds.commit_changes
            ))
        })
    }
}

/// The revisions an import has made so far, by path in the order the store numbers them from 1.
#[derive(Default)]
struct Numbered(HashMap<RepoPath, Vec<(ObjectId, bool)>>);

impl Numbered {
    fn source(&self, path: &RepoPath, revision: u64) -> Option<ObjectId> {
        let at = usize::try_from(revision).ok()?.checked_sub(1)?;
        self.0
            .get(path)?
            .get(at)
            .filter(|(_, deleted)| !deleted)
            .map(|(content, _)| *content)
    }

    fn note(&mut self, items: &[NewRevision]) {
        for item in items {
            self.0
                .entry(item.path.clone())
                .or_default()
                .push((item.content, item.deleted));
        }
    }
}

fn invalid(what: impl Into<String>) -> PynError {
    PynError::PushInvalid(what.into())
}

/// Where a pushed commit sits: on the default branch, after a policy file exists, and whether it is a merge.
#[derive(Clone, Copy)]
struct Stage {
    on_default: bool,
    has_policy: bool,
    merge: bool,
    /// An import records every revision under the tip's policy and parses no other.
    import: bool,
}

/// The revisions a push made and the shared versions its policy commits stranded.
#[derive(Debug, Clone)]
pub struct Pushed {
    /// The push created the branch.
    pub created: bool,
    /// Commits the branch moved over.
    pub commits: usize,
    pub revisions: Vec<Revision>,
    pub stranded: Vec<StrandedVersion>,
    /// Live locks the policy commits released because their paths became shared.
    pub released_locks: Vec<Lock>,
}

/// What one commit changes against its parent tree, and the trees of it that were pushed.
struct TreeDiff {
    changes: Vec<TreeChange>,
    trees: Vec<(ObjectId, Vec<u8>)>,
}

impl RepoService {
    /// Appends the pushed commits to `branch`, keeping their ids, or refuses the whole push. The author is not matched
    /// to the pusher; the revisions are the pusher's.
    pub async fn push_commits(
        &self,
        who: &Principal,
        branch: &str,
        objects: PushObjects,
    ) -> Result<Vec<Revision>> {
        Ok(self
            .push_commits_recorded(who, branch, objects)
            .await?
            .revisions)
    }

    /// Like `push_commits`, with the stranded versions of the policy commits the push carried. On the default branch a
    /// commit that changes the policy file is validated like a direct policy commit, and refused whole if it is invalid;
    /// its rules apply to the commits after it and to the repository once the push is recorded.
    pub async fn push_commits_recorded(
        &self,
        who: &Principal,
        branch: &str,
        objects: PushObjects,
    ) -> Result<Pushed> {
        who.require(Permission::Checkin)?;
        self.ensure_writable().await?;
        if objects.commits.is_empty() {
            return Err(PynError::InvalidRequest(
                "a push needs at least one commit".into(),
            ));
        }
        let default = self.default_branch().await?;
        let on_default = default.name == branch;
        let import = on_default
            && default.head.is_none()
            && self
                .meta
                .commits(&self.repo, None, None, 1)
                .await?
                .is_empty();
        let bounds = Bounds::of(import);
        if objects.commits.len() > bounds.commits {
            return Err(PynError::InvalidRequest(format!(
                "a {} holds at most {} commits; this one has {}",
                bounds.name(),
                bounds.commits,
                objects.commits.len()
            )));
        }
        let mut pushed_trees = HashMap::new();
        for (id, body) in objects.trees {
            let actual = hash_object(self.algorithm(), Kind::Tree, &body)
                .map_err(|e| invalid(format!("tree {id}: {e}")))?;
            if actual != id {
                return Err(invalid(format!("tree {id} does not hash to its id")));
            }
            pushed_trees.insert(id, body);
        }
        let mut records = Vec::with_capacity(objects.commits.len());
        for (id, raw) in objects.commits {
            records.push(self.read_pushed_commit(id, raw)?);
        }
        let tip_rules = match records.last() {
            Some(tip) if import => self.tip_policy(who, tip, &pushed_trees).await?,
            _ => None,
        };
        let mut listed = HashSet::new();
        if let Some(twice) = records.iter().find(|r| !listed.insert(r.id)) {
            return Err(invalid(format!("commit {} is listed twice", twice.id)));
        }
        let merges = records.iter().filter(|r| r.parents.len() > 1).count();
        if merges > bounds.merges {
            return Err(PynError::PushTooLarge(format!(
                "a {} holds at most {} merge commits; this one has {merges}",
                bounds.name(),
                bounds.merges
            )));
        }
        if import && merges > 0 {
            let files = match records.last() {
                Some(tip) => self.count_files(tip.tree, &pushed_trees).await?,
                None => 0,
            };
            if merges.saturating_mul(files) > MAX_IMPORT_MERGE_FILES {
                return Err(PynError::PushTooLarge(format!(
                    "merge commits times files in the last commit of a first push is at most {MAX_IMPORT_MERGE_FILES}; \
                     this one has {merges} merge commits and {files} files"
                )));
            }
        }
        let line = first_parent_line(&records);
        let records = self.without_stored_sides(records, &line).await?;
        let beside = records.iter().any(|r| {
            !line.contains(&r.id) || r.parents.get(1).is_some_and(|second| line.contains(second))
        });
        let mut pending = Pending::default();
        // The rules and policy of each side commit's own branch.
        let mut side_rules: HashMap<ObjectId, (Arc<Rules>, Option<RevisionId>)> = HashMap::new();
        // The side revisions the branch ends up pointing at.
        let mut taken: HashSet<(ObjectId, RepoPath)> = HashSet::new();
        let created = self.meta.get_branch(&self.repo, branch).await?.is_none() && !on_default;
        if created {
            self.require_new_branch_name(branch).await?;
        }
        let first_parent = records
            .iter()
            .find(|r| line.contains(&r.id))
            .and_then(|r| r.parents.first().copied());
        let tip = if created {
            first_parent
        } else {
            self.head_of(branch).await?
        };
        let (mut rules, stamp) = if on_default {
            let (rules, stamp) = self.default_judgement(default.head.as_ref()).await?;
            match &tip_rules {
                Some(tip) => (Arc::new(tip.clone()), stamp),
                None => (rules, stamp),
            }
        } else {
            let (rules, mut stamp) = self
                .judge_beside(default.head.as_ref(), tip.as_ref())
                .await?;
            // A branch the push creates has no head for the store to read.
            if created {
                stamp.branch = None;
            }
            (rules, stamp)
        };
        let policy_path = RepoPath::new(POLICY_PATH)?;
        let mut has_policy = on_default && self.pointer_on(branch, &policy_path).await?.is_some();
        let mut rules_id = match (on_default, tip) {
            (false, Some(head)) => self.policy_revision_at(&head).await?.map(|r| r.id),
            _ => None,
        };
        let mut chain = records
            .iter()
            .any(|r| line.contains(&r.id) && r.parents.len() > 1)
            .then(|| Chain::new(first_parent, tip, import));
        let mut policies = Vec::new();
        let mut merges = Vec::new();
        let mut arrivals = Vec::new();
        let mut commits = Vec::with_capacity(records.len());
        let mut present = Vec::new();
        let mut removed = Vec::new();
        let mut exclusive = Vec::new();
        let mut previous: Option<Commit> = None;
        let mut total_changes = 0usize;
        let mut in_known_prefix = true;
        let mut numbered = import.then(Numbered::default);
        for record in records {
            if !line.contains(&record.id) {
                let parent_rules = match record.parents.first() {
                    Some(parent) => match side_rules.get(parent) {
                        Some(found) => found.clone(),
                        None if pending.contains(parent) => (rules.clone(), rules_id),
                        None => (
                            self.rules_at(Some(parent)).await?,
                            self.policy_revision_at(parent).await?.map(|r| r.id),
                        ),
                    },
                    None if bounds.import => (rules.clone(), rules_id),
                    None => {
                        return Err(invalid(format!(
                            "commit {} has no parent in the repository",
                            record.id
                        )));
                    }
                };
                let side = self
                    .judge_side(
                        who,
                        &mut pending,
                        record,
                        parent_rules,
                        &pushed_trees,
                        (bounds, total_changes),
                        numbered.as_mut(),
                    )
                    .await?;
                side_rules.insert(side.commit.record.id, side.rules);
                total_changes += side.commit.items.len() + side.commit.adopted.len();
                if total_changes > bounds.changes {
                    return Err(bounds.too_large());
                }
                note_paths(
                    &side.commit,
                    &side.mode_of,
                    (&mut present, &mut removed, &mut exclusive),
                );
                commits.push(side.commit);
                continue;
            }
            let known = in_known_prefix
                && self
                    .meta
                    .get_commit(&self.repo, &record.id)
                    .await?
                    .is_some();
            in_known_prefix = known;
            let parent_tree = match (&previous, record.parents.first()) {
                (Some(prev), Some(parent)) if parent == &prev.id => Some(prev.tree),
                (Some(_), _) => {
                    return Err(invalid(format!(
                        "commit {} must be a child of the commit before it",
                        record.id
                    )));
                }
                (None, Some(parent)) => Some(
                    self.commit_in(&pending, parent)
                        .await?
                        .ok_or_else(|| PynError::CommitNotFound(parent.to_string()))?
                        .tree,
                ),
                (None, None) => None,
            };
            let diff = self
                .diff_pushed(
                    parent_tree,
                    record.tree,
                    &pushed_trees,
                    bounds.cap(total_changes),
                )
                .await?;
            let mut adopted = Vec::new();
            let mut arriving = None;
            let mut changes = diff.changes;
            if known && on_default && changes.iter().any(|c| c.path == policy_path) {
                return Err(invalid(format!(
                    "commit {} changes the policy and is already in the repository; commit the change again",
                    record.id
                )));
            }
            if let (Some(&second), Some(chain)) = (record.parents.get(1), chain.as_mut()) {
                if !on_default
                    && let Some(theirs) = self.policy_revision_beside(&pending, &second).await?
                    && Some(theirs.id) > rules_id
                {
                    rules_id = Some(theirs.id);
                    rules = self.rules_of(&theirs).await?;
                }
                let out = self
                    .account_merge(who, &pending, chain, &record, &changes, &rules)
                    .await?;
                changes = out.news;
                adopted = out.adopted;
                if on_default && let Some(tip) = &tip {
                    let before = self.snapshot_of(&pending, chain, tip).await?;
                    let moves: Vec<_> = adopted
                        .iter()
                        .filter(|rev| rules.mode_for(&rev.path) == Mode::Exclusive)
                        .map(|rev| (before.get(&rev.path).cloned(), Some(rev.clone())))
                        .collect();
                    self.require_replacement_locks(who, &pending, &moves)
                        .await?;
                }
                for rev in &adopted {
                    if rev.deleted {
                        removed.push(rev.path.clone());
                    } else {
                        present.push(rev.path.clone());
                    }
                    if rules.mode_for(&rev.path) == Mode::Exclusive {
                        exclusive.push(rev.path.clone());
                    }
                }
                if !known {
                    merges.push((record.id, second));
                }
                if on_default
                    && !import
                    && let Some(rev) = adopted.iter().find(|r| r.path == policy_path)
                {
                    if known {
                        return Err(invalid(format!(
                            "commit {} brings in a policy change and is already in the repository",
                            record.id
                        )));
                    }
                    if rev.deleted {
                        return Err(removes_policy(record.id));
                    }
                    if pending.made(rev) {
                        return Err(side_policy(record.id));
                    }
                    let parsed = self.check_policy_edit(who, &rev.content).await?;
                    arrivals.push((record.id, rev.clone(), parsed.clone()));
                    arriving = Some(parsed);
                }
            }
            let (mut items, policy) = self
                .revisions_of(
                    &record,
                    &changes,
                    &rules,
                    who,
                    Stage {
                        on_default,
                        has_policy,
                        merge: record.parents.len() > 1,
                        import,
                    },
                )
                .await?;
            // A stored commit keeps the revisions it was recorded with.
            if !known {
                self.mark_restores(who, &record, &mut items, numbered.as_ref())
                    .await?;
                if let Some(numbered) = numbered.as_mut() {
                    numbered.note(&items);
                }
            }
            if record.parents.len() < 2
                && let Some(chain) = chain.as_mut()
            {
                self.note_pushed(&pending, chain, &items).await?;
            }
            if let Some(rules_in) = arriving {
                has_policy = true;
                rules = Arc::new(rules_in);
            }
            let mut unlocked = Vec::new();
            if let Some(new) = policy {
                if !has_policy {
                    unlocked.push(policy_path.clone());
                }
                has_policy = true;
                if !known {
                    policies.push(new.clone());
                }
                rules = Arc::new(new);
            }
            for item in &items {
                if item.deleted {
                    removed.push(item.path.clone());
                } else {
                    present.push(item.path.clone());
                }
                if item.mode == Mode::Exclusive {
                    exclusive.push(item.path.clone());
                }
            }
            total_changes += items.len() + adopted.len();
            if total_changes > bounds.changes {
                return Err(bounds.too_large());
            }
            let mut record = record;
            if items.len() > 1 && !known {
                record.changeset = Some(changeset_id()?);
            }
            let items: Vec<NewRevision> = items
                .into_iter()
                .map(|mut i| {
                    i.changeset = record.changeset.clone();
                    i
                })
                .collect();
            previous = Some(record.clone());
            taken.extend(
                adopted
                    .iter()
                    .filter(|r| pending.made(r))
                    .map(|r| (r.commit, r.path.clone())),
            );
            if beside && !known {
                self.add_pending(&mut pending, &record, &items, &adopted)
                    .await?;
            }
            commits.push(PushedCommit {
                record,
                trees: if known { Vec::new() } else { diff.trees },
                items,
                unlocked,
                adopted: if known { Vec::new() } else { adopted },
                known,
                side: false,
            });
        }
        let commits_ids: Vec<ObjectId> = commits.iter().map(|c| c.record.id).collect();
        let now = self.clock.now();
        let cap = self.storage_cap().await?;
        self.ensure_writable().await?;
        let guard = self
            .admit(
                who,
                Admission {
                    path: WritePath::Push,
                    branch,
                    stamp: Some(stamp),
                    present,
                    removed,
                    exclusive,
                    pull: None,
                },
            )
            .await?;
        let guard = if import { guard.importing() } else { guard };
        let audit = self.push_audit(who, branch, created, &commits_ids, &merges);
        // A store that keeps the log with the repository writes the entries in the push's transaction.
        let in_store = std::ptr::addr_eq(Arc::as_ptr(&self.meta), Arc::as_ptr(&self.audit));
        let guard = if in_store {
            guard.auditing(audit.clone())
        } else {
            guard
        };
        let events = self.lock_events(Some(who.into()), None).await;
        let revs = self
            .limit_result(
                self.meta
                    .push_commits_on_with_events(
                        &self.repo,
                        branch,
                        commits,
                        &who.claimant(),
                        now,
                        cap,
                        events.as_deref(),
                        &guard,
                    )
                    .await,
            )
            .await?;
        if !in_store {
            self.audit
                .record_all(&audit.scope, audit.events(&revs))
                .await?;
        }
        let mut applied = policies.into_iter();
        let mut stranded = Vec::new();
        let mut released = Vec::new();
        if let Some(new) = tip_rules
            && let Some(rev) = self.pointer_on(branch, &policy_path).await?
            && let Some(old) = self.apply(rev.id, new.clone())
        {
            released.extend(self.conversions(&old, &new).await?.released_locks);
            self.policy_applied(who, &rev, &old, &new, true).await?;
        }
        for rev in &revs {
            if on_default
                && rev.path.as_str() == POLICY_PATH
                && let Some(new) = applied.next()
                && let Some(old) = self.apply(rev.id, new.clone())
            {
                released.extend(self.conversions(&old, &new).await?.released_locks);
                stranded.extend(self.policy_applied(who, rev, &old, &new, false).await?);
            }
        }
        for (_, rev, new) in arrivals {
            if let Some(old) = self.apply(rev.id, new.clone()) {
                released.extend(self.conversions(&old, &new).await?.released_locks);
                stranded.extend(self.policy_applied(who, &rev, &old, &new, false).await?);
            }
        }
        // A side revision the branch does not point at is no part of what the push did to it.
        let revs = revs
            .into_iter()
            .filter(|r| line.contains(&r.commit) || taken.contains(&(r.commit, r.path.clone())))
            .collect();
        Ok(Pushed {
            created,
            commits: commits_ids.len(),
            revisions: revs,
            stranded,
            released_locks: released,
        })
    }

    /// The entries a push audits: the branch it creates, each revision it makes and each merge it brings in.
    fn push_audit(
        &self,
        who: &Principal,
        branch: &str,
        created: bool,
        commits: &[ObjectId],
        merges: &[(ObjectId, ObjectId)],
    ) -> PushAudit {
        let (actor, acting_admin, at) =
            (who.user.clone(), who.acting_admin.clone(), self.clock.now());
        let (branch, merges) = (branch.to_string(), merges.to_vec());
        let head = created.then(|| commits.last().copied()).flatten();
        let event = move |action, path: Option<RepoPath>, detail: String| NewAuditEvent {
            at,
            actor: actor.clone(),
            acting_admin: acting_admin.clone(),
            action,
            path,
            detail,
            times: Default::default(),
        };
        PushAudit::new(AuditScope::Repo(self.repo.clone()), move |revs| {
            let mut events = Vec::with_capacity(revs.len() + merges.len() + 1);
            if let Some(head) = head {
                let detail = format!("{branch} at {head} (push)");
                events.push(event(AuditAction::BranchCreated, None, detail));
            }
            for rev in revs {
                let action = if rev.deleted {
                    AuditAction::Delete
                } else {
                    AuditAction::Checkin
                };
                let detail = format!("r{}: {} (push)", rev.id, brief(&rev.message));
                events.push(event(action, Some(rev.path.clone()), detail));
                if let Some(source) = rev.restored_from {
                    let detail = format!("r{} restored from r{source} (push)", rev.id);
                    events.push(event(AuditAction::Restore, Some(rev.path.clone()), detail));
                }
            }
            for (commit, other) in &merges {
                let detail = format!("{other} into {branch} at {commit} (push)");
                events.push(event(AuditAction::BranchMerged, None, detail));
            }
            events
        })
    }

    /// The files in the tree `root`, read from the push first.
    async fn count_files(
        &self,
        root: ObjectId,
        pushed: &HashMap<ObjectId, Vec<u8>>,
    ) -> Result<usize> {
        let (mut files, mut stack) = (0, vec![root]);
        while let Some(tree) = stack.pop() {
            for entry in self.load_tree(&tree, pushed).await?.0 {
                if entry.mode.is_tree() {
                    stack.push(entry.id);
                } else {
                    files += 1;
                }
            }
        }
        Ok(files)
    }

    /// A side commit the repository already holds is not sent again.
    async fn without_stored_sides(
        &self,
        records: Vec<Commit>,
        line: &HashSet<ObjectId>,
    ) -> Result<Vec<Commit>> {
        // Every other commit must come in through a merge of the line.
        let by_id: HashMap<ObjectId, &Commit> = records.iter().map(|r| (r.id, r)).collect();
        let mut queue: Vec<ObjectId> = records
            .iter()
            .filter(|r| line.contains(&r.id))
            .filter_map(|r| r.parents.get(1).copied())
            .collect();
        let mut reached = HashSet::new();
        while let Some(id) = queue.pop() {
            if !line.contains(&id)
                && let Some(record) = by_id.get(&id)
                && reached.insert(id)
            {
                queue.extend(record.parents.iter().copied());
            }
        }
        if let Some(stray) = records
            .iter()
            .find(|r| !line.contains(&r.id) && !reached.contains(&r.id))
        {
            return Err(invalid(format!(
                "commit {} must be a child of the commit before it, or one a merge of the push brings in",
                stray.id
            )));
        }
        let mut kept = Vec::with_capacity(records.len());
        for record in records {
            if line.contains(&record.id)
                || self
                    .meta
                    .get_commit(&self.repo, &record.id)
                    .await?
                    .is_none()
            {
                kept.push(record);
            }
        }
        Ok(kept)
    }

    /// Judges a side commit as a push to a branch of its own would, and records it for the merges that bring it in.
    async fn judge_side(
        &self,
        who: &Principal,
        pending: &mut Pending,
        record: Commit,
        (mut rules, mut rules_id): (Arc<Rules>, Option<RevisionId>),
        pushed_trees: &HashMap<ObjectId, Vec<u8>>,
        (bounds, total): (Bounds, usize),
        mut numbered: Option<&mut Numbered>,
    ) -> Result<Side> {
        let mut parent_trees = Vec::new();
        for parent in &record.parents {
            let found = self.commit_in(pending, parent).await?.ok_or_else(|| {
                invalid(format!(
                    "commit {} comes before its parent {parent}",
                    record.id
                ))
            })?;
            parent_trees.push(found.tree);
        }
        let diff = self
            .diff_pushed(
                parent_trees.first().copied(),
                record.tree,
                pushed_trees,
                bounds.cap(total),
            )
            .await?;
        let mut changes = diff.changes;
        let mut adopted = Vec::new();
        if let (Some(&first), Some(&second)) = (record.parents.first(), record.parents.get(1)) {
            if let Some(theirs) = self.policy_revision_beside(pending, &second).await?
                && Some(theirs.id) > rules_id
            {
                rules_id = Some(theirs.id);
                rules = self.rules_of(&theirs).await?;
            }
            let mut chain = Chain::new(Some(first), Some(first), bounds.import);
            let out = self
                .account_merge(who, pending, &mut chain, &record, &changes, &rules)
                .await?;
            changes = out.news;
            adopted = out.adopted;
        }
        let stage = Stage {
            on_default: false,
            has_policy: false,
            merge: record.parents.len() > 1,
            import: bounds.import,
        };
        let (mut items, _) = self
            .revisions_of(&record, &changes, &rules, who, stage)
            .await?;
        if !bounds.import && items.iter().any(|i| i.path.as_str() == POLICY_PATH) {
            return Err(side_policy(record.id));
        }
        self.mark_restores(who, &record, &mut items, numbered.as_deref())
            .await?;
        if let Some(numbered) = numbered.as_deref_mut() {
            numbered.note(&items);
        }
        self.add_pending(pending, &record, &items, &adopted).await?;
        let mut record = record;
        if items.len() > 1 {
            record.changeset = Some(changeset_id()?);
        }
        for item in &mut items {
            item.changeset.clone_from(&record.changeset);
        }
        let mode_of = adopted
            .iter()
            .map(|r| (r.path.clone(), rules.mode_for(&r.path)))
            .collect();
        Ok(Side {
            commit: PushedCommit {
                record,
                trees: diff.trees,
                items,
                unlocked: Vec::new(),
                adopted,
                known: false,
                side: true,
            },
            rules: (rules, rules_id),
            mode_of,
        })
    }

    /// The newest policy of the stored history a side commit builds on; side commits change none.
    async fn policy_revision_beside(
        &self,
        pending: &Pending,
        commit: &ObjectId,
    ) -> Result<Option<Revision>> {
        let mut newest: Option<Revision> = None;
        for stored in pending.stored_roots(commit) {
            if let Some(rev) = self.policy_revision_at(&stored).await?
                && newest.as_ref().is_none_or(|n| rev.id > n.id)
            {
                newest = Some(rev);
            }
        }
        Ok(newest)
    }

    /// The rules of the policy file in the tip commit's tree, which an import records every revision under.
    async fn tip_policy(
        &self,
        who: &Principal,
        tip: &Commit,
        pushed: &HashMap<ObjectId, Vec<u8>>,
    ) -> Result<Option<Rules>> {
        let mut tree = tip.tree;
        let mut names = POLICY_PATH.split('/').peekable();
        while let Some(name) = names.next() {
            let (entries, _) = self.load_tree(&tree, pushed).await?;
            let Some(entry) = entries.iter().find(|e| e.name == name.as_bytes()) else {
                return Ok(None);
            };
            if names.peek().is_some() {
                if !entry.mode.is_tree() {
                    return Ok(None);
                }
                tree = entry.id;
            } else if entry.mode.is_tree() {
                return Ok(None);
            } else {
                return self.check_policy_edit(who, &entry.id).await.map(Some);
            }
        }
        Ok(None)
    }

    /// A name a new branch may take: valid, and not clashing with an existing branch's path-like name.
    async fn require_new_branch_name(&self, name: &str) -> Result<()> {
        validate_branch_name(name)?;
        if self
            .branches()
            .await?
            .iter()
            .any(|b| conflicts(&b.name, name))
        {
            return Err(PynError::BranchExists(name.to_string()));
        }
        Ok(())
    }

    /// The record the raw bytes describe, or why the push cannot carry it.
    fn read_pushed_commit(&self, id: ObjectId, raw: Vec<u8>) -> Result<Commit> {
        let actual = hash_object(self.algorithm(), Kind::Commit, &raw)
            .map_err(|e| invalid(format!("commit {id}: {e}")))?;
        if actual != id {
            return Err(invalid(format!("commit {id} does not hash to its id")));
        }
        let parsed = pyn_object::Commit::parse(self.algorithm(), &raw)
            .map_err(|e| invalid(format!("commit {id} is not a git commit: {e}")))?;
        if parsed.parents.len() > 2 || matches!(parsed.parents.as_slice(), [a, b] if a == b) {
            return Err(unsupported(format!(
                "commit {id} has {} parents; a merge commit has two different ones",
                parsed.parents.len()
            )));
        }
        let record = Commit::from_raw(self.algorithm(), raw, None)
            .map_err(|e| invalid(format!("commit {id}: {e}")))?;
        if record.message.len() > MAX_MESSAGE_BYTES {
            return Err(invalid(format!(
                "commit {id} has a message over {MAX_MESSAGE_BYTES} bytes"
            )));
        }
        record.verify().map_err(|_| {
            unsupported(format!(
                "commit {id} cannot be recorded as sent; its message must end with a newline"
            ))
        })?;
        Ok(record)
    }

    /// A tree's entries, from the push first, then the server, and whether it came from the push.
    async fn load_tree(
        &self,
        id: &ObjectId,
        pushed: &HashMap<ObjectId, Vec<u8>>,
    ) -> Result<(Vec<TreeEntry>, bool)> {
        let (body, from_push) = match pushed.get(id) {
            Some(body) => (body.clone(), true),
            None => match self.meta.get_tree(&self.repo, id).await? {
                Some(body) => (body, false),
                None => {
                    return Err(invalid(format!(
                        "tree {id} is neither in the push nor on the server"
                    )));
                }
            },
        };
        let entries = parse_tree(self.algorithm(), &body)
            .map_err(|e| invalid(format!("tree {id} is not a git tree: {e}")))?;
        if from_push && entries.len() > MAX_TREE_ENTRIES {
            return Err(invalid(format!(
                "tree {id} holds more than {MAX_TREE_ENTRIES} entries"
            )));
        }
        Ok((entries, from_push))
    }

    /// The files `new` adds, changes or removes against `parent`; a submodule is refused.
    async fn diff_pushed(
        &self,
        parent: Option<ObjectId>,
        new: ObjectId,
        pushed: &HashMap<ObjectId, Vec<u8>>,
        cap: ChangeCap,
    ) -> Result<TreeDiff> {
        let mut changes = Vec::new();
        let mut trees = Vec::new();
        let mut seen = HashSet::new();
        let mut stack = vec![(String::new(), parent, new)];
        while let Some((dir, old_id, new_id)) = stack.pop() {
            let (entries, from_push) = self.load_tree(&new_id, pushed).await?;
            if from_push && seen.insert(new_id) {
                trees.push((new_id, pushed[&new_id].clone()));
            }
            let old = match &old_id {
                Some(id) => self.load_tree(id, pushed).await?.0,
                None => Vec::new(),
            };
            let old_by_name: HashMap<&[u8], &TreeEntry> =
                old.iter().map(|e| (e.name.as_slice(), e)).collect();
            for e in &entries {
                let path = join_path(&dir, &e.name)?;
                let prior = old_by_name.get(e.name.as_slice());
                if let Some(o) = prior {
                    if o.id == e.id && o.mode == e.mode {
                        continue;
                    }
                    if o.mode.is_tree() != e.mode.is_tree() {
                        self.removed_under(&path, o, pushed, &mut changes, cap)
                            .await?;
                    }
                }
                let same_kind = prior.filter(|o| o.mode.is_tree() == e.mode.is_tree());
                if e.mode.is_tree() {
                    stack.push((path, same_kind.map(|o| o.id), e.id));
                } else if e.mode == FileMode::Gitlink {
                    return Err(unsupported(format!("{path} is a submodule")));
                } else {
                    cap.admit(changes.len())?;
                    changes.push(TreeChange {
                        path: RepoPath::new(path)?,
                        mode: e.mode,
                        id: e.id,
                        removed: false,
                    });
                }
            }
            let kept: HashSet<&[u8]> = entries.iter().map(|e| e.name.as_slice()).collect();
            for gone in old.iter().filter(|o| !kept.contains(o.name.as_slice())) {
                let path = join_path(&dir, &gone.name)?;
                self.removed_under(&path, gone, pushed, &mut changes, cap)
                    .await?;
            }
        }
        changes.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(TreeDiff { changes, trees })
    }

    /// Every file under (or at) the removed entry `at`, as a removal change.
    async fn removed_under(
        &self,
        at: &str,
        entry: &TreeEntry,
        pushed: &HashMap<ObjectId, Vec<u8>>,
        changes: &mut Vec<TreeChange>,
        cap: ChangeCap,
    ) -> Result<()> {
        let mut stack = vec![(at.to_string(), entry.mode, entry.id)];
        while let Some((path, mode, id)) = stack.pop() {
            if mode.is_tree() {
                for child in self.load_tree(&id, pushed).await?.0 {
                    stack.push((join_path(&path, &child.name)?, child.mode, child.id));
                }
            } else if mode == FileMode::Gitlink {
                return Err(unsupported(format!("{path} is a submodule")));
            } else {
                cap.admit(changes.len())?;
                changes.push(TreeChange {
                    path: RepoPath::from_stored(path)?,
                    mode,
                    id,
                    removed: true,
                });
            }
        }
        Ok(())
    }

    /// Applies the commit's `pyn-restored-from` headers: each needs the restore permission and names a revision whose
    /// content the commit gives the path.
    async fn mark_restores(
        &self,
        who: &Principal,
        record: &Commit,
        items: &mut [NewRevision],
        numbered: Option<&Numbered>,
    ) -> Result<()> {
        let parsed = pyn_object::Commit::parse(self.algorithm(), &record.raw)
            .map_err(|e| invalid(format!("commit {}: {e}", record.id)))?;
        for (name, value) in &parsed.extra_headers {
            if name.as_slice() != RESTORED_FROM {
                continue;
            }
            let bad = |why: String| invalid(format!("commit {}: {why}", record.id));
            let (path, revision) = parse_restored(value).map_err(|e| bad(e.to_string()))?;
            who.require(Permission::Restore)?;
            let path = RepoPath::new(path)?;
            let Some(item) = items.iter_mut().find(|i| i.path == path && !i.deleted) else {
                return Err(bad(format!("restores {path}, which it does not write")));
            };
            // A restore applies to exclusive files; a shared one is an ordinary change.
            if item.mode != Mode::Exclusive {
                continue;
            }
            let content = match numbered {
                Some(numbered) => numbered.source(&path, revision),
                None => self
                    .meta
                    .get_revision(&self.repo, &path, RevisionId(revision))
                    .await?
                    .filter(|r| !r.deleted)
                    .map(|r| r.content),
            }
            .ok_or_else(|| bad(format!("{path} has no revision {revision} to restore")))?;
            if content != item.content {
                return Err(bad(format!(
                    "{path} does not hold the content of r{revision}"
                )));
            }
            item.restored_from = Some(RevisionId(revision));
        }
        Ok(())
    }

    /// One revision per changed path, after checking the blobs are stored and the mode is one a file can have. On the
    /// default branch a changed policy file is validated and its parsed rules returned; removing it is refused.
    async fn revisions_of(
        &self,
        record: &Commit,
        changes: &[TreeChange],
        rules: &Rules,
        who: &Principal,
        at: Stage,
    ) -> Result<(Vec<NewRevision>, Option<Rules>)> {
        let Stage {
            on_default,
            has_policy,
            merge,
            import,
        } = at;
        if changes.is_empty() && !merge {
            return Err(unsupported(format!(
                "commit {} changes no file; empty commits are not supported yet",
                record.id
            )));
        }
        let message = record
            .message
            .strip_suffix('\n')
            .unwrap_or(&record.message)
            .to_string();
        let ids: Vec<ObjectId> = changes.iter().map(|c| c.id).collect();
        if let Some(missing) = self.meta.unknown_objects(&self.repo, &ids).await?.first() {
            return Err(PynError::ObjectMissing(missing.to_string()));
        }
        let mut policy = None;
        let mut items = Vec::with_capacity(changes.len());
        for c in changes {
            let mut mode: Mode = rules.mode_for(&c.path);
            if on_default && !import && c.path.as_str() == POLICY_PATH {
                if c.removed {
                    return Err(removes_policy(record.id));
                }
                who.require(Permission::EditPolicy)?;
                let new = self.parse_policy(&c.id).await?;
                if !has_policy {
                    mode = new.mode_for(&c.path);
                }
                policy = Some(new);
            }
            if !c.removed {
                super::check_file_mode(&c.path, c.mode)?;
            }
            let size = self.stored_size(&c.id).await?;
            items.push(NewRevision {
                path: c.path.clone(),
                content: c.id,
                file_mode: c.mode,
                author: who.user.clone(),
                person: record.author.clone(),
                message: message.clone(),
                created_at: record.created_at,
                restored_from: None,
                mode,
                deleted: c.removed,
                size,
                changeset: None,
            });
        }
        Ok((items, policy))
    }
}

/// The commits of `records` on the first-parent line of the last one, which is what the branch moves along.
fn first_parent_line(records: &[Commit]) -> HashSet<ObjectId> {
    // Without a merge there is nothing to bring side commits in: every commit has to be on the line.
    if records.iter().all(|r| r.parents.len() < 2) {
        return records.iter().map(|r| r.id).collect();
    }
    let by_id: HashMap<ObjectId, &Commit> = records.iter().map(|r| (r.id, r)).collect();
    let mut line = HashSet::new();
    let mut at = records.last().map(|r| r.id);
    while let Some(record) = at.and_then(|id| by_id.get(&id)) {
        if !line.insert(record.id) {
            break;
        }
        at = record.parents.first().copied();
    }
    line
}

fn side_policy(commit: ObjectId) -> PynError {
    unsupported(format!(
        "commit {commit} changes the policy file on a merged branch; push that branch first"
    ))
}

/// A judged side commit: the rules of its branch and the modes of the paths it adopts.
struct Side {
    commit: PushedCommit,
    rules: (Arc<Rules>, Option<RevisionId>),
    mode_of: HashMap<RepoPath, Mode>,
}

/// Adds the paths a side commit writes or adopts to what admission checks.
fn note_paths(
    commit: &PushedCommit,
    mode_of: &HashMap<RepoPath, Mode>,
    (present, removed, exclusive): (&mut Vec<RepoPath>, &mut Vec<RepoPath>, &mut Vec<RepoPath>),
) {
    let written = commit
        .items
        .iter()
        .map(|i| (&i.path, i.deleted, Some(i.mode)));
    let adopted = commit
        .adopted
        .iter()
        .map(|r| (&r.path, r.deleted, mode_of.get(&r.path).copied()));
    for (path, deleted, mode) in written.chain(adopted) {
        match deleted {
            true => removed.push(path.clone()),
            false => present.push(path.clone()),
        }
        if mode == Some(Mode::Exclusive) {
            exclusive.push(path.clone());
        }
    }
}

fn join_path(dir: &str, name: &[u8]) -> Result<String> {
    let name = std::str::from_utf8(name).map_err(|_| unsupported("a path is not UTF-8"))?;
    Ok(if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_commit_may_change_exactly_the_cap_and_no_more() {
        let cap = Bounds::of(false).cap(0);
        assert!(cap.admit(MAX_COMMIT_CHANGES - 1).is_ok());
        assert!(cap.admit(MAX_COMMIT_CHANGES).is_err());
    }

    #[test]
    fn what_is_left_of_the_push_bounds_a_commit() {
        let cap = Bounds::of(false).cap(MAX_PUSH_CHANGES - 3);
        assert!(cap.admit(2).is_ok());
        let err = cap.admit(3).unwrap_err();
        assert!(err.to_string().contains("across its commits"), "{err}");
    }
}
