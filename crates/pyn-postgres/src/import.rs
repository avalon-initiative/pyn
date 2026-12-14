//! The write of an import, the first push to a repository with no commits (decision #2274). Nothing is stored yet, so
//! each commit's state is carried forward in memory and the rows are written in batches.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{DateTime, Utc};
use pyn_core::rules::POLICY_PATH;
use pyn_core::{
    Claimant, Lock, Mode, ObjectId, PushedCommit, PynError, RepoId, RepoPath, Result, Revision,
    RevisionHash, RevisionId,
};
use pyn_object::path_key;
use sqlx::{Postgres, Transaction};

use crate::num::{column, column_i32};
use crate::{db, delete_lock, folds, mode_str};

const CHUNK: usize = 2_000;

/// A path's revision as a commit leaves it.
#[derive(Clone, Copy)]
struct Cell {
    rev: i64,
    deleted: bool,
    exclusive: bool,
}

/// What a commit's first-parent line holds, with the counts and policy pointer the commit row keeps.
#[derive(Clone, Default)]
struct State {
    cells: HashMap<RepoPath, Cell>,
    counts: Counts,
}

#[derive(Clone, Copy, Default)]
struct Counts {
    files: i64,
    exclusive: i64,
    newest: Option<DateTime<Utc>>,
    policy: i64,
}

/// Rows waiting to be written, in the order their foreign keys need.
#[derive(Default)]
struct Rows {
    paths: Vec<RepoPath>,
    revisions: Vec<(Revision, u64, u64)>,
    trees: Vec<(ObjectId, Vec<u8>)>,
    commits: Vec<(u64, pyn_core::Commit, Counts)>,
    pointers: Vec<(ObjectId, RepoPath, i64)>,
}

impl Rows {
    async fn flush(&mut self, tx: &mut Transaction<'_, Postgres>, repo: &RepoId) -> Result<()> {
        for chunk in std::mem::take(&mut self.paths).chunks(CHUNK) {
            let (paths, keys, folds): (Vec<_>, Vec<_>, Vec<_>) = chunk
                .iter()
                .map(|p| {
                    (
                        p.as_str().to_string(),
                        path_key(p.as_str()),
                        pyn_object::fold_key(p.as_str()),
                    )
                })
                .collect();
            sqlx::query(
                "INSERT INTO path_keys (repo, path, key, fold_key)
                 SELECT $1, * FROM UNNEST($2::text[], $3::text[], $4::text[]) ON CONFLICT DO NOTHING",
            )
            .bind(repo.as_str())
            .bind(paths)
            .bind(keys)
            .bind(folds)
            .execute(&mut **tx)
            .await
            .map_err(db)?;
        }
        for chunk in std::mem::take(&mut self.revisions).chunks(CHUNK) {
            insert_revisions(tx, repo, chunk).await?;
        }
        for chunk in std::mem::take(&mut self.trees).chunks(CHUNK) {
            sqlx::query(
                "INSERT INTO trees (repo, id, body) SELECT $1, * FROM UNNEST($2::text[], $3::bytea[])
                 ON CONFLICT DO NOTHING",
            )
            .bind(repo.as_str())
            .bind(chunk.iter().map(|(id, _)| id.to_hex()).collect::<Vec<_>>())
            .bind(chunk.iter().map(|(_, b)| b.as_slice()).collect::<Vec<_>>())
            .execute(&mut **tx)
            .await
            .map_err(db)?;
        }
        for chunk in std::mem::take(&mut self.commits).chunks(CHUNK) {
            insert_commits(tx, repo, chunk).await?;
        }
        for chunk in std::mem::take(&mut self.pointers).chunks(CHUNK) {
            sqlx::query(
                "INSERT INTO commit_pointers (repo, commit_id, path, revision)
                 SELECT $1, * FROM UNNEST($2::text[], $3::text[], $4::bigint[])",
            )
            .bind(repo.as_str())
            .bind(chunk.iter().map(|(c, _, _)| c.to_hex()).collect::<Vec<_>>())
            .bind(chunk.iter().map(|(_, p, _)| p.as_str()).collect::<Vec<_>>())
            .bind(chunk.iter().map(|(_, _, r)| *r).collect::<Vec<_>>())
            .execute(&mut **tx)
            .await
            .map_err(db)?;
        }
        Ok(())
    }
}

async fn insert_revisions(
    tx: &mut Transaction<'_, Postgres>,
    repo: &RepoId,
    rows: &[(Revision, u64, u64)],
) -> Result<()> {
    let people = |r: &Revision| {
        r.person
            .clone()
            .ok_or_else(|| PynError::Storage("a new revision has no author identity".into()))
    };
    let mut persons = Vec::with_capacity(rows.len());
    for (r, _, _) in rows {
        persons.push(people(r)?);
    }
    let mut offsets = Vec::with_capacity(rows.len());
    let mut versions = Vec::with_capacity(rows.len());
    let mut sizes = Vec::with_capacity(rows.len());
    let mut commit_nos = Vec::with_capacity(rows.len());
    let mut ids = Vec::with_capacity(rows.len());
    let mut restored = Vec::with_capacity(rows.len());
    let mut bases = Vec::with_capacity(rows.len());
    for (r, size, seq) in rows {
        offsets.push(persons[offsets.len()].offset_minutes);
        versions.push(column_i32(r.hash_version, "hash version")?);
        sizes.push(column(*size, "size")?);
        commit_nos.push(column(*seq, "commit number")?);
        ids.push(column(r.id.0, "revision id")?);
        restored.push(
            r.restored_from
                .map(|x| column(x.0, "revision id"))
                .transpose()?,
        );
        bases.push(r.base.map(|x| column(x.0, "revision id")).transpose()?);
    }
    sqlx::query(
        "INSERT INTO revisions (repo, path, id, content, author, message, created_at, restored_from, mode, size, changeset,
                                commit_no, hash, previous_hash, commit_id, file_mode, author_name, author_email, author_offset,
                                hash_version, base_id, deleted)
         SELECT $1, * FROM UNNEST($2::text[], $3::bigint[], $4::text[], $5::text[], $6::text[], $7::timestamptz[],
                                  $8::bigint[], $9::text[], $10::bigint[], $11::text[], $12::bigint[], $13::text[],
                                  $14::text[], $15::text[], $16::text[], $17::text[], $18::text[], $19::int[],
                                  $20::int[], $21::bigint[], $22::bool[])",
    )
    .bind(repo.as_str())
    .bind(rows.iter().map(|(r, _, _)| r.path.as_str()).collect::<Vec<_>>())
    .bind(ids)
    .bind(rows.iter().map(|(r, _, _)| r.content.to_hex()).collect::<Vec<_>>())
    .bind(rows.iter().map(|(r, _, _)| r.author.as_str()).collect::<Vec<_>>())
    .bind(rows.iter().map(|(r, _, _)| r.message.as_str()).collect::<Vec<_>>())
    .bind(rows.iter().map(|(r, _, _)| r.created_at).collect::<Vec<_>>())
    .bind(restored)
    .bind(
        rows.iter()
            .map(|(r, _, _)| r.mode.map(mode_str))
            .collect::<Vec<_>>(),
    )
    .bind(sizes)
    .bind(rows.iter().map(|(r, _, _)| r.changeset.as_deref()).collect::<Vec<_>>())
    .bind(commit_nos)
    .bind(rows.iter().map(|(r, _, _)| r.hash.as_str()).collect::<Vec<_>>())
    .bind(
        rows.iter()
            .map(|(r, _, _)| r.previous.as_ref().map(RevisionHash::as_str))
            .collect::<Vec<_>>(),
    )
    .bind(rows.iter().map(|(r, _, _)| r.commit.to_hex()).collect::<Vec<_>>())
    .bind(rows.iter().map(|(r, _, _)| r.file_mode.as_str()).collect::<Vec<_>>())
    .bind(persons.iter().map(|p| p.name.as_str()).collect::<Vec<_>>())
    .bind(persons.iter().map(|p| p.email.as_str()).collect::<Vec<_>>())
    .bind(offsets)
    .bind(versions)
    .bind(bases)
    .bind(rows.iter().map(|(r, _, _)| r.deleted).collect::<Vec<_>>())
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
}

async fn insert_commits(
    tx: &mut Transaction<'_, Postgres>,
    repo: &RepoId,
    rows: &[(u64, pyn_core::Commit, Counts)],
) -> Result<()> {
    let mut seqs = Vec::with_capacity(rows.len());
    for (seq, _, _) in rows {
        seqs.push(column(*seq, "sequence")?);
    }
    // Arrays of arrays are no column type: the parents travel as one comma-joined text each.
    let parents: Vec<String> = rows
        .iter()
        .map(|(_, c, _)| {
            c.parents
                .iter()
                .map(ObjectId::to_hex)
                .collect::<Vec<_>>()
                .join(",")
        })
        .collect();
    sqlx::query(
        "INSERT INTO commits (repo, seq, id, parent, tree, author_name, author_email, author_offset, committer_name,
                              committer_email, committer_offset, created_at, message, signature, changeset, parents, raw,
                              authored_at, file_count, exclusive_count, newest_at, policy_revision)
         SELECT $1, t.seq, t.id, NULLIF(split_part(t.parents, ',', 1), ''), t.tree, t.an, t.ae, t.ao, t.cn, t.ce, t.co,
                t.created_at, t.message, t.signature, t.changeset,
                CASE WHEN t.parents = '' THEN ARRAY[]::text[] ELSE string_to_array(t.parents, ',') END,
                t.raw, t.authored_at, t.files, t.exclusive, t.newest, t.policy
         FROM UNNEST($2::bigint[], $3::text[], $4::text[], $5::text[], $6::text[], $7::int[], $8::text[], $9::text[],
                     $10::int[], $11::timestamptz[], $12::text[], $13::text[], $14::text[], $15::text[], $16::bytea[],
                     $17::timestamptz[], $18::bigint[], $19::bigint[], $20::timestamptz[], $21::bigint[])
              AS t(seq, id, tree, an, ae, ao, cn, ce, co, created_at, message, signature, changeset, parents, raw,
                   authored_at, files, exclusive, newest, policy)",
    )
    .bind(repo.as_str())
    .bind(seqs)
    .bind(rows.iter().map(|(_, c, _)| c.id.to_hex()).collect::<Vec<_>>())
    .bind(rows.iter().map(|(_, c, _)| c.tree.to_hex()).collect::<Vec<_>>())
    .bind(rows.iter().map(|(_, c, _)| c.author.name.as_str()).collect::<Vec<_>>())
    .bind(rows.iter().map(|(_, c, _)| c.author.email.as_str()).collect::<Vec<_>>())
    .bind(rows.iter().map(|(_, c, _)| c.author.offset_minutes).collect::<Vec<_>>())
    .bind(rows.iter().map(|(_, c, _)| c.committer.name.as_str()).collect::<Vec<_>>())
    .bind(rows.iter().map(|(_, c, _)| c.committer.email.as_str()).collect::<Vec<_>>())
    .bind(rows.iter().map(|(_, c, _)| c.committer.offset_minutes).collect::<Vec<_>>())
    .bind(rows.iter().map(|(_, c, _)| c.created_at).collect::<Vec<_>>())
    .bind(rows.iter().map(|(_, c, _)| c.message.as_str()).collect::<Vec<_>>())
    .bind(rows.iter().map(|(_, c, _)| c.signature.as_deref()).collect::<Vec<_>>())
    .bind(rows.iter().map(|(_, c, _)| c.changeset.as_deref()).collect::<Vec<_>>())
    .bind(parents)
    .bind(rows.iter().map(|(_, c, _)| c.raw.as_slice()).collect::<Vec<_>>())
    .bind(rows.iter().map(|(_, c, _)| c.authored_at).collect::<Vec<_>>())
    .bind(rows.iter().map(|(_, _, s)| s.files).collect::<Vec<_>>())
    .bind(rows.iter().map(|(_, _, s)| s.exclusive).collect::<Vec<_>>())
    .bind(rows.iter().map(|(_, _, s)| s.newest).collect::<Vec<_>>())
    .bind(rows.iter().map(|(_, _, s)| s.policy).collect::<Vec<_>>())
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
}

/// Checks the pushed commits link up as an import's must: the line starts at a root and each commit follows the one
/// before it, and every other parent comes earlier in the push. Returns the tip.
pub(crate) fn link(
    commits: &[PushedCommit],
    branch: &str,
    created: bool,
) -> Result<Option<ObjectId>> {
    let mut pushed = HashSet::new();
    let mut tip: Option<ObjectId> = None;
    for c in commits {
        let known_before = |p: &ObjectId| pushed.contains(p);
        if c.side {
            if !c.record.parents.iter().all(known_before) || pushed.contains(&c.record.id) {
                return Err(PynError::PushInvalid(format!(
                    "side commit {} does not build on the repository",
                    c.record.id
                )));
            }
            pushed.insert(c.record.id);
            continue;
        }
        if c.record.parents.first().copied() != tip {
            return Err(if created {
                PynError::PushInvalid(
                    "the first commit of a new branch must be a child of a commit the repository has, \
                     or the repository must be empty"
                        .into(),
                )
            } else {
                PynError::NotFastForward(branch.to_string())
            });
        }
        if let Some(other) = c
            .record
            .parents
            .iter()
            .skip(1)
            .find(|o| !pushed.contains(o))
        {
            return Err(PynError::PushInvalid(format!(
                "commit {} merges {other}, which is not in the repository",
                c.record.id
            )));
        }
        if !pushed.insert(c.record.id) {
            return Err(PynError::PushInvalid(format!(
                "commit {} is already in the repository",
                c.record.id
            )));
        }
        tip = Some(c.record.id);
    }
    Ok(tip)
}

/// What an import writes: the revisions in the order made, and the locks it used up.
pub(crate) struct Written {
    pub revisions: Vec<Revision>,
    pub released: Vec<Lock>,
}

/// Writes the commits, numbered from `first_seq`, and moves `branch` to `tip`. `held` are the pusher's locks on paths
/// the push writes; `last_use` is the index of the last commit that writes an exclusive path.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn write(
    tx: &mut Transaction<'_, Postgres>,
    repo: &RepoId,
    branch: &str,
    commits: Vec<PushedCommit>,
    first_seq: u64,
    (held, last_use): (&HashSet<String>, &BTreeMap<String, usize>),
    tip: Option<ObjectId>,
    _pusher: &Claimant,
) -> Result<Written> {
    if commits.len() > 1 {
        sqlx::query("UPDATE repo_commits SET last = last + $2 WHERE repo = $1")
            .bind(repo.as_str())
            .bind(column(commits.len() as u64 - 1, "commit number")?)
            .execute(&mut **tx)
            .await
            .map_err(db)?;
    }
    let mut children: HashMap<ObjectId, usize> = HashMap::new();
    for c in &commits {
        if let Some(p) = c.record.parents.first() {
            *children.entry(*p).or_default() += 1;
        }
    }
    let mut states: HashMap<ObjectId, State> = HashMap::new();
    let mut lines: HashMap<RepoPath, (i64, Option<RevisionHash>)> = HashMap::new();
    let mut keys: HashMap<String, Vec<RepoPath>> = HashMap::new();
    let mut made: HashMap<(ObjectId, RepoPath), usize> = HashMap::new();
    let mut out: Vec<Revision> = Vec::new();
    let mut rows = Rows::default();
    let mut released_paths = Vec::new();
    for (i, c) in commits.into_iter().enumerate() {
        let seq = first_seq + i as u64;
        let mut at = match c.record.parents.first() {
            Some(parent) => {
                let left = children.get_mut(parent).map(|n| {
                    *n -= 1;
                    *n
                });
                match left {
                    Some(0) => states.remove(parent),
                    _ => states.get(parent).cloned(),
                }
                .unwrap_or_default()
            }
            None => State::default(),
        };
        let adopted: Vec<Revision> = c
            .adopted
            .into_iter()
            .map(|r| match made.get(&(r.commit, r.path.clone())) {
                Some(&n) => out[n].clone(),
                None => r,
            })
            .collect();
        let changes: BTreeMap<RepoPath, Option<ObjectId>> = c
            .items
            .iter()
            .map(|r| (r.path.clone(), (!r.deleted).then_some(r.content)))
            .chain(
                adopted
                    .iter()
                    .map(|r| (r.path.clone(), (!r.deleted).then_some(r.content))),
            )
            .collect();
        if could_collide(&changes, &at, &keys) {
            rows.flush(tx, repo).await?;
            let parents = &c.record.parents;
            folds::check_spellings(tx, repo, parents.first(), parents.get(1), changes.clone())
                .await?;
        }
        let commit_id = c.record.id;
        let mut pointed: Vec<Revision> = adopted;
        for item in c.items {
            let expected = at.cells.get(&item.path).map(|x| RevisionId(x.rev as u64));
            let (line, previous) = lines.get(&item.path).cloned().unwrap_or((0, None));
            let next = line + 1;
            let path = item.path.clone();
            let size = item.size;
            let rev = item.create(RevisionId(next as u64), previous, expected, commit_id);
            if lines
                .insert(path.clone(), (next, Some(rev.hash.clone())))
                .is_none()
            {
                rows.paths.push(path.clone());
                keys.entry(path_key(path.as_str()))
                    .or_default()
                    .push(path.clone());
            }
            if held.contains(path.as_str()) && last_use.get(path.as_str()) == Some(&i) {
                released_paths.push(path.clone());
            }
            made.insert((commit_id, path), out.len());
            rows.revisions.push((rev.clone(), size, seq));
            out.push(rev.clone());
            pointed.push(rev);
        }
        for r in &pointed {
            let new = Cell {
                rev: column(r.id.0, "revision id")?,
                deleted: r.deleted,
                exclusive: r.mode == Some(Mode::Exclusive),
            };
            let live = |c: &Cell| i64::from(!c.deleted);
            let live_exclusive = |c: &Cell| i64::from(!c.deleted && c.exclusive);
            let prior = at.cells.insert(r.path.clone(), new);
            at.counts.files += live(&new) - prior.as_ref().map_or(0, live);
            at.counts.exclusive += live_exclusive(&new) - prior.as_ref().map_or(0, live_exclusive);
            at.counts.newest = at.counts.newest.max(Some(r.created_at));
            if r.path.as_str() == POLICY_PATH {
                at.counts.policy = new.rev;
            }
            rows.pointers.push((commit_id, r.path.clone(), new.rev));
        }
        rows.trees.extend(c.trees);
        rows.commits.push((seq, c.record, at.counts));
        if children.get(&commit_id).is_some_and(|n| *n > 0) {
            states.insert(commit_id, at);
        }
        if rows.revisions.len() >= CHUNK || rows.commits.len() >= CHUNK {
            rows.flush(tx, repo).await?;
        }
    }
    rows.flush(tx, repo).await?;
    if let Some(tip) = tip {
        sqlx::query("UPDATE branches SET head = $3 WHERE repo = $1 AND name = $2")
            .bind(repo.as_str())
            .bind(branch)
            .bind(tip.to_hex())
            .execute(&mut **tx)
            .await
            .map_err(db)?;
    }
    let mut released = Vec::new();
    for path in released_paths {
        released.extend(delete_lock(tx, repo, path.as_str()).await?);
    }
    Ok(Written {
        revisions: out,
        released,
    })
}

/// Whether a path the commit adds shares its key with another spelling, which the database then judges.
fn could_collide(
    changes: &BTreeMap<RepoPath, Option<ObjectId>>,
    at: &State,
    keys: &HashMap<String, Vec<RepoPath>>,
) -> bool {
    let live = |p: &RepoPath| at.cells.get(p).is_some_and(|c| !c.deleted);
    let added: Vec<&RepoPath> = changes
        .iter()
        .filter(|(p, id)| id.is_some() && !live(p))
        .map(|(p, _)| p)
        .collect();
    if added.is_empty() {
        return false;
    }
    let mut here: HashMap<String, usize> = HashMap::new();
    for p in changes.keys() {
        *here.entry(path_key(p.as_str())).or_default() += 1;
    }
    added.iter().any(|p| {
        let key = path_key(p.as_str());
        here.get(&key).is_some_and(|n| *n > 1)
            || keys
                .get(&key)
                .is_some_and(|seen| seen.iter().any(|s| s != *p))
    })
}
