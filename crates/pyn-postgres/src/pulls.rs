//! Pull requests in PostgreSQL.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use pyn_core::issue::ISSUE_ASSIGNEES_MAX;
use pyn_core::paging::ItemCursor;
use pyn_core::pull::{
    NewPull, PullActivity, PullActivityAction, PullChange, PullEdit, PullEvent, PullEventBuilder,
    PullEventKind, PullFilter, PullRelation, PullRequest, PullState, PullStore, PullTransition,
};
use pyn_core::review::ReviewState;
use pyn_core::{Actor, ObjectId, PynError, RepoId, Result, UserId};
use sqlx::postgres::PgRow;
use sqlx::{Postgres, Row, Transaction};

use super::{PgMetadataStore, UNIQUE_VIOLATION, db, hold_repo, object_id};
use crate::num::{column, key, row_limit, stored};

/// The tail of a query over `pull_requests p` for the person `$1`.
macro_rules! authored {
    () => {
        "WHERE p.author = $1"
    };
}

macro_rules! review_requested {
    () => {
        "JOIN pull_review_requests r ON r.repo = p.repo AND r.number = p.number WHERE r.reviewer = $1"
    };
}

/// A name kept from a deleted account never matches the account that has since taken it.
macro_rules! not_retaken {
    () => {
        "(a.account_id IS NOT NULL OR NOT EXISTS (SELECT 1 FROM users t WHERE lower(t.id) = lower(a.name)))"
    };
}

/// The assignee rows `a` of pull request `p`, with `u` the account while it exists.
macro_rules! assignees_of {
    () => {
        concat!(
            "FROM item_assignees a LEFT JOIN users u ON u.account_id = a.account_id
              WHERE a.repo = p.repo AND a.kind = 'pull' AND a.number = p.number AND ",
            not_retaken!()
        )
    };
}

/// Assigned to `$1` in the repositories `$assigned_in`, or their review is requested.
macro_rules! assigned_or_review_requested {
    ($assigned_in:literal) => {
        concat!(
            "WHERE ((p.repo = ANY(",
            $assigned_in,
            ") AND EXISTS (SELECT 1 FROM item_assignees a
                    WHERE a.repo = p.repo AND a.kind = 'pull' AND a.number = p.number
                      AND a.account_id = (SELECT account_id FROM users WHERE id = $1)))
                OR EXISTS (SELECT 1 FROM pull_review_requests r
                    WHERE r.repo = p.repo AND r.number = p.number AND r.reviewer = $1))"
        )
    };
}

macro_rules! pull_columns {
    () => {
        concat!("SELECT p.number, p.title, p.body, p.state, p.draft, p.base, p.head, p.author, p.created_at, p.updated_at,
                    p.closed_at, p.merged_at, p.merged_by, p.merge_commit, p.frozen_base, p.frozen_head,
                    (SELECT count(*) FROM pull_events e
                      WHERE e.repo = p.repo AND e.number = p.number AND e.kind = 'comment') AS comments,
                    ARRAY(SELECT COALESCE(u.id, a.name) ", assignees_of!(), " ORDER BY a.id) AS assignees")
    };
}

macro_rules! pull_select {
    ($($tail:expr),+) => {
        concat!(pull_columns!(), " FROM pull_requests p ", $($tail),+)
    };
}

fn optional_id(row: &PgRow, column: &str) -> Result<Option<ObjectId>> {
    row.get::<Option<String>, _>(column)
        .map(|h| object_id(&h, column))
        .transpose()
}

fn pull_from(row: &PgRow) -> Result<PullRequest> {
    let frozen = match (
        optional_id(row, "frozen_base")?,
        optional_id(row, "frozen_head")?,
    ) {
        (Some(b), Some(h)) => Some((b, h)),
        _ => None,
    };
    Ok(PullRequest {
        number: stored(row.get::<i64, _>("number"), "number")?,
        title: row.get("title"),
        body: row.get("body"),
        state: PullState::parse(&row.get::<String, _>("state"))?,
        draft: row.get("draft"),
        base: row.get("base"),
        head: row.get("head"),
        author: UserId::new(row.get::<String, _>("author")),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
        closed_at: row.get("closed_at"),
        merged_at: row.get("merged_at"),
        merged_by: row
            .get::<Option<String>, _>("merged_by")
            .map(|u| UserId::new(&u)),
        merge_commit: optional_id(row, "merge_commit")?,
        frozen,
        comments: stored(row.get::<i64, _>("comments"), "comments")?,
        assignees: row
            .get::<Vec<String>, _>("assignees")
            .into_iter()
            .map(UserId::new)
            .collect(),
    })
}

fn event_from(row: &PgRow) -> Result<PullEvent> {
    Ok(PullEvent {
        id: stored(row.get::<i64, _>("id"), "id")?,
        number: stored(row.get::<i64, _>("number"), "number")?,
        kind: PullEventKind::parse(&row.get::<String, _>("kind"))?,
        actor: UserId::new(row.get::<String, _>("actor")),
        at: row.get("at"),
        body: row.get("body"),
        commit: optional_id(row, "commit_id")?,
        review: row
            .get::<Option<i64>, _>("review")
            .map(|r| stored(r, "review"))
            .transpose()?,
        review_state: row
            .get::<Option<String>, _>("review_state")
            .map(|s| ReviewState::parse(&s))
            .transpose()?,
        subject: row.get::<Option<String>, _>("subject").map(UserId::new),
    })
}

/// Per repository, each half takes at most a page off the end of its (repo, feed_id) index.
const PULL_ACTIVITY: &str = "SELECT f.*, p.title FROM (
         SELECT e.* FROM unnest($1::text[]) AS r (repo)
         CROSS JOIN LATERAL (
             (SELECT feed_id, repo, number, 'opened' AS kind, author AS actor, acting_admin,
                     created_at AS at, NULL::text AS review_state
                FROM pull_requests
               WHERE repo = r.repo AND feed_id IS NOT NULL AND feed_id < $2
               ORDER BY feed_id DESC LIMIT $3)
             UNION ALL
             (SELECT feed_id, repo, number, kind, actor, acting_admin, at, review_state
                FROM pull_events
               WHERE repo = r.repo AND feed_id IS NOT NULL AND feed_id < $2
                 AND kind IN ('reviewed', 'merged', 'closed', 'reopened')
               ORDER BY feed_id DESC LIMIT $3)
         ) e
         ORDER BY e.feed_id DESC LIMIT $3
     ) f
     JOIN pull_requests p ON p.repo = f.repo AND p.number = f.number
     ORDER BY f.feed_id DESC";

fn activity_from(row: &PgRow) -> Result<PullActivity> {
    let kind: String = row.get("kind");
    let action = if kind == "opened" {
        PullActivityAction::Opened
    } else {
        let review = row
            .get::<Option<String>, _>("review_state")
            .map(|s| ReviewState::parse(&s))
            .transpose()?;
        PullActivityAction::of(PullEventKind::parse(&kind)?, review)
            .ok_or_else(|| PynError::Storage(format!("pull event {kind:?} is not activity")))?
    };
    Ok(PullActivity {
        id: row.get("feed_id"),
        repo: RepoId::new(row.get::<String, _>("repo")),
        at: row.get("at"),
        actor: UserId::new(row.get::<String, _>("actor")),
        acting_admin: row
            .get::<Option<String>, _>("acting_admin")
            .map(UserId::new),
        action,
        number: stored(row.get::<i64, _>("number"), "number")?,
        title: row.get("title"),
    })
}

fn is_unique(e: &sqlx::Error) -> bool {
    e.as_database_error()
        .and_then(|d| d.code())
        .is_some_and(|c| c == UNIQUE_VIOLATION)
}

impl PgMetadataStore {
    async fn open_twin(&self, repo: &RepoId, base: &str, head: &str, except: i64) -> Result<u64> {
        let n: Option<i64> = sqlx::query_scalar(
            "SELECT number FROM pull_requests
             WHERE repo = $1 AND base = $2 AND head = $3 AND state = 'open' AND number <> $4",
        )
        .bind(repo.as_str())
        .bind(base)
        .bind(head)
        .bind(except)
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?;
        stored(n.unwrap_or(0), "pull number")
    }

    pub(super) async fn locked_pull(
        tx: &mut Transaction<'_, Postgres>,
        repo: &RepoId,
        number: u64,
    ) -> Result<PullRequest> {
        let row = sqlx::query(pull_select!(
            "WHERE p.repo = $1 AND p.number = $2 FOR UPDATE OF p"
        ))
        .bind(repo.as_str())
        .bind(key(number))
        .fetch_optional(&mut **tx)
        .await
        .map_err(db)?;
        match row {
            Some(r) => pull_from(&r),
            None => Err(PynError::PullRequestNotFound(number)),
        }
    }

    pub(super) async fn queue_pull(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        events: Option<PullEventBuilder<'_>>,
        change: PullChange<'_>,
    ) -> Result<()> {
        match events {
            Some(build) => self.queue_events(tx, &[build(change)?]).await,
            None => Ok(()),
        }
    }

    async fn reload(
        tx: &mut Transaction<'_, Postgres>,
        repo: &RepoId,
        number: u64,
    ) -> Result<PullRequest> {
        let row = sqlx::query(pull_select!("WHERE p.repo = $1 AND p.number = $2"))
            .bind(repo.as_str())
            .bind(key(number))
            .fetch_one(&mut **tx)
            .await
            .map_err(db)?;
        pull_from(&row)
    }
}

#[async_trait]
impl PullStore for PgMetadataStore {
    async fn related_pull_repos(
        &self,
        user: &UserId,
        relation: PullRelation,
    ) -> Result<Vec<RepoId>> {
        let sql = match relation {
            PullRelation::Authored => "SELECT DISTINCT repo FROM pull_requests WHERE author = $1",
            PullRelation::ReviewRequested => {
                "SELECT DISTINCT repo FROM pull_review_requests WHERE reviewer = $1"
            }
            PullRelation::AssignedOrReviewRequested => {
                "SELECT repo FROM pull_review_requests WHERE reviewer = $1
                 UNION SELECT repo FROM item_assignees
                  WHERE kind = 'pull' AND account_id = (SELECT account_id FROM users WHERE id = $1)"
            }
        };
        let found: Vec<String> = sqlx::query_scalar(sql)
            .bind(user.as_str())
            .fetch_all(&self.pool)
            .await
            .map_err(db)?;
        Ok(found.into_iter().map(RepoId::new).collect())
    }

    async fn list_related_pulls(
        &self,
        user: &UserId,
        relation: PullRelation,
        repos: &[RepoId],
        assigned_in: &[RepoId],
        state: Option<PullState>,
        after: Option<&ItemCursor>,
        limit: usize,
    ) -> Result<Vec<(RepoId, PullRequest)>> {
        macro_rules! sql {
            ($relation:expr) => {
                concat!(
                    pull_columns!(),
                    ", p.repo FROM pull_requests p ",
                    $relation,
                    " AND p.repo = ANY($2) AND ($3::text IS NULL OR p.state = $3)
                      AND ($4::timestamptz IS NULL OR p.created_at < $4
                           OR (p.created_at = $4 AND (p.repo > $5 OR (p.repo = $5 AND p.number < $6))))
                      ORDER BY p.created_at DESC, p.repo, p.number DESC LIMIT $7"
                )
            };
        }
        let sql = match relation {
            PullRelation::Authored => sql!(authored!()),
            PullRelation::ReviewRequested => sql!(review_requested!()),
            PullRelation::AssignedOrReviewRequested => sql!(assigned_or_review_requested!("$8")),
        };
        let repos: Vec<&str> = repos.iter().map(RepoId::as_str).collect();
        let mut query = sqlx::query(sql)
            .bind(user.as_str())
            .bind(&repos)
            .bind(state.map(PullState::as_str))
            .bind(after.map(|c| c.at))
            .bind(after.map(|c| c.repo.as_str()))
            .bind(after.map(|c| key(c.number)))
            .bind(row_limit(limit));
        if relation == PullRelation::AssignedOrReviewRequested {
            query = query.bind(assigned_in.iter().map(RepoId::as_str).collect::<Vec<_>>());
        }
        let rows = query.fetch_all(&self.pool).await.map_err(db)?;
        rows.iter()
            .map(|row| Ok((RepoId::new(row.get::<String, _>("repo")), pull_from(row)?)))
            .collect()
    }

    async fn count_related_pulls(
        &self,
        user: &UserId,
        relation: PullRelation,
        repos: &[RepoId],
        assigned_in: &[RepoId],
        state: Option<PullState>,
    ) -> Result<u64> {
        macro_rules! sql {
            ($relation:expr) => {
                concat!(
                    "SELECT count(*) FROM pull_requests p ",
                    $relation,
                    " AND p.repo = ANY($2) AND ($3::text IS NULL OR p.state = $3)"
                )
            };
        }
        let sql = match relation {
            PullRelation::Authored => sql!(authored!()),
            PullRelation::ReviewRequested => sql!(review_requested!()),
            PullRelation::AssignedOrReviewRequested => sql!(assigned_or_review_requested!("$4")),
        };
        let repos: Vec<&str> = repos.iter().map(RepoId::as_str).collect();
        let mut query = sqlx::query_scalar(sql)
            .bind(user.as_str())
            .bind(&repos)
            .bind(state.map(PullState::as_str));
        if relation == PullRelation::AssignedOrReviewRequested {
            query = query.bind(assigned_in.iter().map(RepoId::as_str).collect::<Vec<_>>());
        }
        let n: i64 = query.fetch_one(&self.pool).await.map_err(db)?;
        stored(n, "pulls")
    }

    async fn create_pull(
        &self,
        repo: &RepoId,
        new: NewPull,
        events: Option<PullEventBuilder<'_>>,
    ) -> Result<PullRequest> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        hold_repo(&mut tx, repo).await?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 696))")
            .bind(repo.as_str())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        let number: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(number), 0) + 1 FROM pull_requests WHERE repo = $1",
        )
        .bind(repo.as_str())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let inserted = sqlx::query(
            "INSERT INTO pull_requests
                 (repo, number, title, body, state, draft, base, head, author, created_at, updated_at, acting_admin)
             VALUES ($1, $2, $3, $4, 'open', $5, $6, $7, $8, $9, $9, $10)",
        )
        .bind(repo.as_str())
        .bind(number)
        .bind(&new.title)
        .bind(&new.body)
        .bind(new.draft)
        .bind(&new.base)
        .bind(&new.head)
        .bind(new.author.as_str())
        .bind(new.now)
        .bind(new.acting_admin.as_ref().map(UserId::as_str))
        .execute(&mut *tx)
        .await;
        if let Err(e) = inserted {
            drop(tx);
            return Err(if is_unique(&e) {
                PynError::PullRequestExists(self.open_twin(repo, &new.base, &new.head, 0).await?)
            } else {
                db(e)
            });
        }
        let pull = Self::reload(&mut tx, repo, stored(number, "pull number")?).await?;
        self.queue_pull(&mut tx, events, PullChange::Opened(&pull))
            .await?;
        tx.commit().await.map_err(db)?;
        Ok(pull)
    }

    async fn get_pull(&self, repo: &RepoId, number: u64) -> Result<Option<PullRequest>> {
        let row = sqlx::query(pull_select!("WHERE p.repo = $1 AND p.number = $2"))
            .bind(repo.as_str())
            .bind(key(number))
            .fetch_optional(&self.pool)
            .await
            .map_err(db)?;
        row.as_ref().map(pull_from).transpose()
    }

    async fn list_pulls(
        &self,
        repo: &RepoId,
        filter: &PullFilter,
        before: Option<u64>,
        limit: usize,
    ) -> Result<Vec<PullRequest>> {
        let rows = sqlx::query(pull_select!(
            "WHERE p.repo = $1
               AND ($2::bigint IS NULL OR p.number < $2)
               AND ($3::text IS NULL OR p.state = $3)
               AND ($4::text IS NULL OR p.base = $4)
               AND ($5::text IS NULL OR p.head = $5)
               AND ($6::text IS NULL OR p.author = $6)
               AND ($8::text IS NULL OR EXISTS (SELECT 1 ",
            assignees_of!(),
            " AND COALESCE(u.id, a.name) = $8))
             ORDER BY p.number DESC LIMIT $7"
        ))
        .bind(repo.as_str())
        .bind(before.map(key))
        .bind(filter.state.map(PullState::as_str))
        .bind(filter.base.as_deref())
        .bind(filter.head.as_deref())
        .bind(filter.author.as_ref().map(UserId::as_str))
        .bind(row_limit(limit))
        .bind(filter.assignee.as_ref().map(UserId::as_str))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter().map(pull_from).collect()
    }

    async fn count_pulls(&self, repo: &RepoId, filter: &PullFilter) -> Result<u64> {
        let n: i64 = sqlx::query_scalar(concat!(
            "SELECT count(*) FROM pull_requests p
             WHERE p.repo = $1
               AND ($2::text IS NULL OR p.state = $2)
               AND ($3::text IS NULL OR p.base = $3)
               AND ($4::text IS NULL OR p.head = $4)
               AND ($5::text IS NULL OR p.author = $5)
               AND ($6::text IS NULL OR EXISTS (SELECT 1 ",
            assignees_of!(),
            " AND COALESCE(u.id, a.name) = $6))"
        ))
        .bind(repo.as_str())
        .bind(filter.state.map(PullState::as_str))
        .bind(filter.base.as_deref())
        .bind(filter.head.as_deref())
        .bind(filter.author.as_ref().map(UserId::as_str))
        .bind(filter.assignee.as_ref().map(UserId::as_str))
        .fetch_one(&self.pool)
        .await
        .map_err(db)?;
        stored(n, "pulls")
    }

    async fn edit_pull(
        &self,
        repo: &RepoId,
        number: u64,
        edit: PullEdit,
        now: DateTime<Utc>,
    ) -> Result<PullRequest> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        hold_repo(&mut tx, repo).await?;
        let p = Self::locked_pull(&mut tx, repo, number).await?;
        if p.state != PullState::Open {
            return Err(PynError::PullRequestNotOpen {
                number,
                state: p.state.as_str().into(),
            });
        }
        sqlx::query(
            "UPDATE pull_requests
             SET title = COALESCE($3, title), body = COALESCE($4, body), draft = COALESCE($5, draft), updated_at = $6
             WHERE repo = $1 AND number = $2",
        )
        .bind(repo.as_str())
        .bind(key(number))
        .bind(edit.title)
        .bind(edit.body)
        .bind(edit.draft)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let pull = Self::reload(&mut tx, repo, number).await?;
        tx.commit().await.map_err(db)?;
        Ok(pull)
    }

    async fn transition_pull(
        &self,
        repo: &RepoId,
        number: u64,
        transition: PullTransition,
        actor: Actor<'_>,
        now: DateTime<Utc>,
        events: Option<PullEventBuilder<'_>>,
    ) -> Result<PullRequest> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        hold_repo(&mut tx, repo).await?;
        let p = Self::locked_pull(&mut tx, repo, number).await?;
        let refuse = || PynError::PullRequestNotOpen {
            number,
            state: p.state.as_str().into(),
        };
        let (kind, commit) = match &transition {
            PullTransition::Close { .. } if p.state == PullState::Open => {
                (PullEventKind::Closed, None)
            }
            PullTransition::Reopen if p.state == PullState::Closed => {
                (PullEventKind::Reopened, None)
            }
            PullTransition::Merge { commit, .. } if p.state != PullState::Merged => {
                (PullEventKind::Merged, *commit)
            }
            _ => return Err(refuse()),
        };
        let updated = match &transition {
            PullTransition::Close { base, head } => {
                sqlx::query(
                    "UPDATE pull_requests SET state = 'closed', closed_at = $3, updated_at = $3,
                         frozen_base = $4, frozen_head = $5 WHERE repo = $1 AND number = $2",
                )
                .bind(repo.as_str())
                .bind(key(number))
                .bind(now)
                .bind(base.to_hex())
                .bind(head.to_hex())
                .execute(&mut *tx)
                .await
            }
            PullTransition::Reopen => {
                sqlx::query(
                    "UPDATE pull_requests SET state = 'open', closed_at = NULL, updated_at = $3,
                         frozen_base = NULL, frozen_head = NULL WHERE repo = $1 AND number = $2",
                )
                .bind(repo.as_str())
                .bind(key(number))
                .bind(now)
                .execute(&mut *tx)
                .await
            }
            PullTransition::Merge { base, head, commit } => {
                sqlx::query(
                    "UPDATE pull_requests SET state = 'merged', closed_at = $3, merged_at = $3, updated_at = $3,
                         merged_by = $4, merge_commit = $5, frozen_base = $6, frozen_head = $7
                     WHERE repo = $1 AND number = $2",
                )
                .bind(repo.as_str())
                .bind(key(number))
                .bind(now)
                .bind(actor.user.as_str())
                .bind(commit.map(|c| c.to_hex()))
                .bind(base.to_hex())
                .bind(head.to_hex())
                .execute(&mut *tx)
                .await
            }
        };
        if let Err(e) = updated {
            drop(tx);
            return Err(if is_unique(&e) {
                PynError::PullRequestExists(
                    self.open_twin(repo, &p.base, &p.head, key(number)).await?,
                )
            } else {
                db(e)
            });
        }
        sqlx::query(
            "INSERT INTO pull_events (repo, number, kind, actor, at, commit_id, acting_admin)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(repo.as_str())
        .bind(column(number, "pull number")?)
        .bind(kind.as_str())
        .bind(actor.user.as_str())
        .bind(now)
        .bind(commit.map(|c| c.to_hex()))
        .bind(actor.acting_admin.map(UserId::as_str))
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let pull = Self::reload(&mut tx, repo, number).await?;
        let change = match kind {
            PullEventKind::Closed => PullChange::Closed(&pull),
            PullEventKind::Reopened => PullChange::Reopened(&pull),
            _ => PullChange::Merged(&pull),
        };
        self.queue_pull(&mut tx, events, change).await?;
        tx.commit().await.map_err(db)?;
        Ok(pull)
    }

    async fn set_pull_assignee(
        &self,
        repo: &RepoId,
        number: u64,
        assignee: &UserId,
        on: bool,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<PullRequest> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        hold_repo(&mut tx, repo).await?;
        Self::locked_pull(&mut tx, repo, number).await?;
        if on {
            // A deleted account's assignment gives way to the account that has since taken its name.
            sqlx::query(
                "DELETE FROM item_assignees WHERE repo = $1 AND kind = 'pull' AND number = $2 AND name = $3
                   AND account_id IS NULL AND EXISTS (SELECT 1 FROM users WHERE id = $3)",
            )
            .bind(repo.as_str())
            .bind(key(number))
            .bind(assignee.as_str())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        }
        // Read again under the row lock, so another writer's assignment is seen.
        let pull = Self::reload(&mut tx, repo, number).await?;
        if pull.assignees.contains(assignee) == on {
            tx.commit().await.map_err(db)?;
            return Ok(pull);
        }
        if on && pull.assignees.len() >= ISSUE_ASSIGNEES_MAX {
            return Err(PynError::InvalidRequest(format!(
                "a pull request has at most {ISSUE_ASSIGNEES_MAX} assignees"
            )));
        }
        let sql = match on {
            true => {
                "INSERT INTO item_assignees (repo, kind, number, name, account_id)
                 VALUES ($1, 'pull', $2, $3, (SELECT account_id FROM users WHERE id = $3))
                 RETURNING account_id"
            }
            false => {
                "DELETE FROM item_assignees a WHERE a.repo = $1 AND a.kind = 'pull' AND a.number = $2
                   AND COALESCE((SELECT u.id FROM users u WHERE u.account_id = a.account_id), a.name) = $3
                 RETURNING a.account_id"
            }
        };
        let account: Option<String> = sqlx::query_scalar(sql)
            .bind(repo.as_str())
            .bind(key(number))
            .bind(assignee.as_str())
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
        let kind = if on {
            PullEventKind::Assigned
        } else {
            PullEventKind::Unassigned
        };
        sqlx::query(
            "INSERT INTO pull_assignee_events
                 (repo, number, kind, actor, actor_account_id, acting_admin, acting_admin_account_id, at, subject,
                  subject_account_id)
             VALUES ($1, $2, $3, $4, (SELECT account_id FROM users WHERE id = $4), $5,
                     (SELECT account_id FROM users WHERE id = $5), $6, $7, $8)",
        )
        .bind(repo.as_str())
        .bind(column(number, "pull number")?)
        .bind(kind.as_str())
        .bind(actor.user.as_str())
        .bind(actor.acting_admin.map(UserId::as_str))
        .bind(now)
        .bind(assignee.as_str())
        .bind(account)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        sqlx::query("UPDATE pull_requests SET updated_at = $3 WHERE repo = $1 AND number = $2")
            .bind(repo.as_str())
            .bind(key(number))
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        let pull = Self::reload(&mut tx, repo, number).await?;
        tx.commit().await.map_err(db)?;
        Ok(pull)
    }

    async fn comment_pull(
        &self,
        repo: &RepoId,
        number: u64,
        actor: &UserId,
        body: &str,
        now: DateTime<Utc>,
    ) -> Result<PullEvent> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        hold_repo(&mut tx, repo).await?;
        Self::locked_pull(&mut tx, repo, number).await?;
        sqlx::query("UPDATE pull_requests SET updated_at = $3 WHERE repo = $1 AND number = $2")
            .bind(repo.as_str())
            .bind(key(number))
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        let row = sqlx::query(
            "INSERT INTO pull_events (repo, number, kind, actor, at, body) VALUES ($1, $2, 'comment', $3, $4, $5)
             RETURNING id, number, kind, actor, at, body, commit_id, review, review_state, subject",
        )
        .bind(repo.as_str())
        .bind(column(number, "pull number")?)
        .bind(actor.as_str())
        .bind(now)
        .bind(body)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        tx.commit().await.map_err(db)?;
        event_from(&row)
    }

    async fn pull_events(
        &self,
        repo: &RepoId,
        number: u64,
        after: Option<u64>,
        limit: usize,
        assignments: bool,
    ) -> Result<Vec<PullEvent>> {
        let rows = sqlx::query(
            "SELECT id, number, kind, actor, at, body, commit_id, review, review_state, subject FROM pull_events
              WHERE repo = $1 AND number = $2 AND ($3::bigint IS NULL OR id > $3)
             UNION ALL
             SELECT id, number, kind,
                    COALESCE((SELECT u.id FROM users u WHERE u.account_id = e.actor_account_id), e.actor),
                    at, NULL, NULL, NULL, NULL,
                    COALESCE((SELECT u.id FROM users u WHERE u.account_id = e.subject_account_id), e.subject)
               FROM pull_assignee_events e
              WHERE repo = $1 AND number = $2 AND ($3::bigint IS NULL OR id > $3) AND $5
             ORDER BY id LIMIT $4",
        )
        .bind(repo.as_str())
        .bind(key(number))
        .bind(after.map(key))
        .bind(row_limit(limit))
        .bind(assignments)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter().map(event_from).collect()
    }

    async fn pull_activity(
        &self,
        repos: &[RepoId],
        before: Option<i64>,
        limit: usize,
    ) -> Result<Vec<PullActivity>> {
        if repos.is_empty() {
            return Ok(Vec::new());
        }
        let rows = sqlx::query(PULL_ACTIVITY)
            .bind(repos.iter().map(RepoId::as_str).collect::<Vec<_>>())
            .bind(before.unwrap_or(i64::MAX))
            .bind(row_limit(limit))
            .fetch_all(&self.pool)
            .await
            .map_err(db)?;
        rows.iter().map(activity_from).collect()
    }

    async fn rename_pull_branch(&self, repo: &RepoId, from: &str, to: &str) -> Result<()> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        hold_repo(&mut tx, repo).await?;
        for column in [
            "UPDATE pull_requests SET base = $3 WHERE repo = $1 AND base = $2",
            "UPDATE pull_requests SET head = $3 WHERE repo = $1 AND head = $2",
        ] {
            sqlx::query(column)
                .bind(repo.as_str())
                .bind(from)
                .bind(to)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
        }
        tx.commit().await.map_err(db)
    }
}
