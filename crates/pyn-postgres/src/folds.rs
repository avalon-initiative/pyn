//! The derived keys of paths (decision #1827): `locks.fold_key` and `path_keys`, and the checks made on them.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use pyn_core::{ObjectId, PynError, RepoId, RepoPath, Result, collision};
use pyn_object::{fold_key, path_key};
use sqlx::{PgPool, Postgres, Transaction};

use crate::{db, object_id, pointers};

const BATCH: usize = 5_000;

/// Fills the keys of rows written before they existed.
pub(crate) async fn backfill(pool: &PgPool) -> Result<()> {
    let locks: Vec<(String, String)> =
        sqlx::query_as("SELECT repo, path FROM locks WHERE fold_key IS NULL")
            .fetch_all(pool)
            .await
            .map_err(db)?;
    for (repo, path) in locks {
        sqlx::query("UPDATE locks SET fold_key = $3 WHERE repo = $1 AND path = $2")
            .bind(&repo)
            .bind(&path)
            .bind(fold_key(&path))
            .execute(pool)
            .await
            .map_err(db)?;
    }
    let paths: Vec<(String, String)> = sqlx::query_as(
        "SELECT DISTINCT r.repo, r.path FROM revisions r
         WHERE NOT EXISTS (SELECT 1 FROM path_keys k WHERE k.repo = r.repo AND k.path = r.path)",
    )
    .fetch_all(pool)
    .await
    .map_err(db)?;
    let unfolded: Vec<(String, String)> =
        sqlx::query_as("SELECT repo, path FROM path_keys WHERE fold_key IS NULL")
            .fetch_all(pool)
            .await
            .map_err(db)?;
    for batch in unfolded.chunks(BATCH) {
        let (repos, named): (Vec<&str>, Vec<&str>) =
            batch.iter().map(|(r, p)| (r.as_str(), p.as_str())).unzip();
        let folded: Vec<String> = named.iter().map(|p| fold_key(p)).collect();
        sqlx::query(
            "UPDATE path_keys k SET fold_key = t.fold_key
             FROM UNNEST($1::text[], $2::text[], $3::text[]) AS t(repo, path, fold_key)
             WHERE k.repo = t.repo AND k.path = t.path",
        )
        .bind(repos)
        .bind(named)
        .bind(folded)
        .execute(pool)
        .await
        .map_err(db)?;
    }
    for batch in paths.chunks(BATCH) {
        let (repos, named): (Vec<&str>, Vec<&str>) =
            batch.iter().map(|(r, p)| (r.as_str(), p.as_str())).unzip();
        let keys: Vec<String> = named.iter().map(|p| path_key(p)).collect();
        let folded: Vec<String> = named.iter().map(|p| fold_key(p)).collect();
        sqlx::query(
            "INSERT INTO path_keys (repo, path, key, fold_key)
             SELECT * FROM UNNEST($1::text[], $2::text[], $3::text[], $4::text[]) ON CONFLICT DO NOTHING",
        )
        .bind(repos)
        .bind(named)
        .bind(keys)
        .bind(folded)
        .execute(pool)
        .await
        .map_err(db)?;
    }
    Ok(())
}

pub(crate) async fn record_path(
    tx: &mut Transaction<'_, Postgres>,
    repo: &RepoId,
    path: &RepoPath,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO path_keys (repo, path, key, fold_key) VALUES ($1, $2, $3, $4)
         ON CONFLICT DO NOTHING",
    )
    .bind(repo.as_str())
    .bind(path.as_str())
    .bind(path_key(path.as_str()))
    .bind(fold_key(path.as_str()))
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
}

/// The live content at `commit` of those of `paths` it has.
async fn contents(
    tx: &mut Transaction<'_, Postgres>,
    repo: &RepoId,
    commit: Option<&ObjectId>,
    paths: &[String],
) -> Result<collision::Contents> {
    let Some(commit) = commit else {
        return Ok(collision::Contents::new());
    };
    let (named, ids): (Vec<String>, Vec<i64>) = pointers(&mut **tx, repo, commit, Some(paths))
        .await?
        .into_iter()
        .unzip();
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT r.path, r.content FROM UNNEST($2::text[], $3::bigint[]) AS t(path, id)
         JOIN revisions r ON r.repo = $1 AND r.path = t.path AND r.id = t.id
         WHERE NOT r.deleted",
    )
    .bind(repo.as_str())
    .bind(named)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    rows.into_iter()
        .map(|(path, content)| {
            Ok::<_, PynError>((
                RepoPath::from_stored(path)?,
                object_id(&content, "revision content")?,
            ))
        })
        .collect()
}

/// `collision::check` for a commit over `parent`, merging `other`; `tx` must hold the repository's write lock.
pub(crate) async fn check_spellings(
    tx: &mut Transaction<'_, Postgres>,
    repo: &RepoId,
    parent: Option<&ObjectId>,
    other: Option<&ObjectId>,
    changes: BTreeMap<RepoPath, Option<ObjectId>>,
) -> Result<()> {
    if changes.values().all(Option::is_none) {
        return Ok(());
    }
    let mut named: BTreeSet<String> = changes.keys().map(|p| p.to_string()).collect();
    let listed: Vec<String> = named.iter().cloned().collect();
    let before = contents(tx, repo, parent, &listed).await?;
    let keys: Vec<String> = collision::added(&changes, &before)
        .map(|(p, _)| path_key(p.as_str()))
        .collect();
    if keys.is_empty() {
        return Ok(());
    }
    let spellings: Vec<String> =
        sqlx::query_scalar("SELECT path FROM path_keys WHERE repo = $1 AND key = ANY($2)")
            .bind(repo.as_str())
            .bind(keys)
            .fetch_all(&mut **tx)
            .await
            .map_err(db)?;
    named.extend(spellings);
    let listed: Vec<String> = named.into_iter().collect();
    let before = contents(tx, repo, parent, &listed).await?;
    let merged = match other {
        Some(other) => Some(contents(tx, repo, Some(other), &listed).await?),
        None => None,
    };
    collision::check(&changes, &before, merged.as_ref())
}

/// The fold keys of those of `paths` that `commit` has a live file at, in any spelling.
pub(crate) async fn taken_keys(
    tx: &mut Transaction<'_, Postgres>,
    repo: &RepoId,
    commit: Option<&ObjectId>,
    paths: impl IntoIterator<Item = &RepoPath>,
) -> Result<HashSet<String>> {
    let mut named: BTreeSet<String> = paths.into_iter().map(|p| p.to_string()).collect();
    if commit.is_none() || named.is_empty() {
        return Ok(HashSet::new());
    }
    let keys: HashSet<String> = named.iter().map(|p| fold_key(p)).collect();
    let wanted: Vec<&str> = keys.iter().map(String::as_str).collect();
    // A row an older server wrote has no key yet.
    let spellings: Vec<String> = sqlx::query_scalar(
        "SELECT path FROM path_keys WHERE repo = $1 AND (fold_key = ANY($2) OR fold_key IS NULL)",
    )
    .bind(repo.as_str())
    .bind(wanted)
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    named.extend(
        spellings
            .into_iter()
            .filter(|p| keys.contains(&fold_key(p))),
    );
    let listed: Vec<String> = named.into_iter().collect();
    Ok(contents(tx, repo, commit, &listed)
        .await?
        .keys()
        .map(|p| fold_key(p.as_str()))
        .collect())
}
