//! A board's sprints in PostgreSQL. Writes hold the organization's boards, as status writes do.

use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, Utc};
use pyn_core::board::Board;
use pyn_core::board_item::{BoardItemEventKind, SprintRef};
use pyn_core::issue::{IssueRepos, IssueViewer};
use pyn_core::sprint::{
    BOARD_SPRINTS_MAX, CarryTo, NewSprint, Sprint, SprintCounts, SprintEdit, SprintEvent,
    SprintEventKind, SprintStore, validate_sprint_dates,
};
use pyn_core::{AccountId, Actor, PynError, RepoId, Result, UserId};
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, PgConnection, Postgres, Row, Transaction};

use super::{PgMetadataStore, db};
use crate::board_items::record_sprint;
use crate::boards::one;
use crate::issues::{name, scope};
use crate::num::{key, row_limit, stored};

/// The board's sprints, or the one numbered `number`.
async fn load(conn: &mut PgConnection, board: u64, number: Option<u64>) -> Result<Vec<Sprint>> {
    let rows = sqlx::query(
        "SELECT id, number, title, starts_on, ends_on, started_at, completed_at, created_at, updated_at
         FROM sprints WHERE board_id = $1 AND ($2::bigint IS NULL OR number = $2) ORDER BY number",
    )
    .bind(key(board))
    .bind(number.map(key))
    .fetch_all(conn)
    .await
    .map_err(db)?;
    rows.iter().map(from_row).collect()
}

fn from_row(row: &PgRow) -> Result<Sprint> {
    Ok(Sprint {
        id: stored(row.get::<i64, _>("id"), "id")?,
        number: stored(row.get::<i64, _>("number"), "number")?,
        title: row.get("title"),
        starts_on: row.get("starts_on"),
        ends_on: row.get("ends_on"),
        started_at: row.get("started_at"),
        completed_at: row.get("completed_at"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    })
}

async fn find(conn: &mut PgConnection, board: u64, number: u64) -> Result<Sprint> {
    load(conn, board, Some(number))
        .await?
        .pop()
        .ok_or(PynError::SprintNotFound(number))
}

/// `SprintOverlap` if a sprint of the board other than `except` is planned for any of these days.
async fn free(
    conn: &mut PgConnection,
    board: u64,
    starts_on: NaiveDate,
    ends_on: NaiveDate,
    except: u64,
) -> Result<()> {
    let other: Option<i64> = sqlx::query_scalar(
        "SELECT number FROM sprints
         WHERE board_id = $1 AND number <> $2 AND starts_on <= $4 AND ends_on >= $3 ORDER BY number LIMIT 1",
    )
    .bind(key(board))
    .bind(key(except))
    .bind(starts_on)
    .bind(ends_on)
    .fetch_optional(conn)
    .await
    .map_err(db)?;
    match other {
        Some(n) => Err(PynError::SprintOverlap(stored(n, "number")?)),
        None => Ok(()),
    }
}

fn named(sprint: &Sprint) -> SprintRef {
    SprintRef {
        id: sprint.id,
        number: sprint.number,
        title: sprint.title.clone(),
    }
}

/// The sprint `move_to` names for the open issues of sprint `number`; none for the backlog.
async fn target(
    conn: &mut PgConnection,
    board: u64,
    number: u64,
    move_to: Option<CarryTo>,
) -> Result<Option<Sprint>> {
    match move_to {
        Some(CarryTo::Sprint(to)) if to == number => Err(PynError::InvalidRequest(
            "move the issues to another sprint or to the backlog".into(),
        )),
        Some(CarryTo::Sprint(to)) => {
            let found = find(conn, board, to).await?;
            match found.completed_at {
                Some(_) => Err(PynError::SprintCompleted(to)),
                None => Ok(Some(found)),
            }
        }
        _ => Ok(None),
    }
}

/// A sprint being completed or deleted.
struct Ending<'a> {
    sprint: &'a Sprint,
    target: Option<&'a Sprint>,
    completing: bool,
}

/// Takes the issues out of the sprint and records where each went, in one statement so their state cannot differ.
async fn empty_sprint(
    tx: &mut Transaction<'_, Postgres>,
    org: &AccountId,
    board: &Board,
    ending: Ending<'_>,
    actor: Actor<'_>,
    at: DateTime<Utc>,
) -> Result<()> {
    use BoardItemEventKind::{SprintCarried, SprintFinished, SprintMoved, SprintRemoved};
    let (closed_kind, open_kind) = match (ending.completing, ending.target) {
        (true, _) => (SprintFinished, SprintCarried),
        (false, Some(_)) => (SprintRemoved, SprintMoved),
        (false, None) => (SprintRemoved, SprintRemoved),
    };
    let target = ending.target;
    sqlx::query(
        "WITH held AS (
            SELECT i.repo, i.kind, i.number, s.state = 'closed' AS closed, s.state_reason, s.closed_at,
                b.id AS status_id, b.name AS status_name
            FROM board_items i JOIN issues s ON s.repo = i.repo AND s.number = i.number
            LEFT JOIN board_statuses b ON b.id = i.status_id AND $16
            WHERE i.board_id = $2 AND i.sprint_id = $13 AND i.kind = 'issue'),
         moved AS (
            UPDATE board_items i SET sprint_id = CASE WHEN NOT h.closed THEN $10::bigint END
            FROM held h WHERE i.board_id = $2 AND i.repo = h.repo AND i.kind = h.kind AND i.number = h.number)
         INSERT INTO board_item_events (owner_account_id, board_id, number, title, repo, item_kind, item_number,
                kind, actor, actor_account_id, acting_admin, acting_admin_account_id, at, sprint_id, sprint_number,
                sprint_title, from_sprint_id, from_sprint_number, from_sprint_title, status_id, status_name,
                state_reason, closed_at)
            SELECT $1, $2, $3, $4, h.repo, h.kind, h.number, CASE WHEN h.closed THEN $5 ELSE $6 END,
                $7, (SELECT account_id FROM users WHERE id = $7), $8, (SELECT account_id FROM users WHERE id = $8),
                $9, CASE WHEN NOT h.closed THEN $10::bigint END, CASE WHEN NOT h.closed THEN $11::bigint END,
                CASE WHEN NOT h.closed THEN $12::text END, $13, $14, $15, h.status_id, h.status_name,
                CASE WHEN $16 AND h.closed THEN h.state_reason END, CASE WHEN $16 AND h.closed THEN h.closed_at END
         FROM held h ORDER BY h.repo COLLATE \"C\", h.number",
    )
    .bind(org.as_str())
    .bind(key(board.id))
    .bind(key(board.number))
    .bind(&board.title)
    .bind(closed_kind.as_str())
    .bind(open_kind.as_str())
    .bind(actor.user.as_str())
    .bind(actor.acting_admin.map(UserId::as_str))
    .bind(at)
    .bind(target.map(|s| key(s.id)))
    .bind(target.map(|s| key(s.number)))
    .bind(target.map(|s| s.title.as_str()))
    .bind(key(ending.sprint.id))
    .bind(key(ending.sprint.number))
    .bind(&ending.sprint.title)
    .bind(ending.completing)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
}

/// The ids and number of the board an event is of.
struct Of<'a> {
    org: &'a AccountId,
    board_id: u64,
    board_number: u64,
}

async fn record(
    tx: &mut Transaction<'_, Postgres>,
    of: &Of<'_>,
    sprint: &Sprint,
    kind: SprintEventKind,
    actor: Actor<'_>,
    at: DateTime<Utc>,
    (from, to): (Option<&str>, Option<&str>),
) -> Result<()> {
    sqlx::query(
        "INSERT INTO sprint_events (owner_account_id, board_id, board_number, sprint_id, number, kind, actor,
             actor_account_id, acting_admin, acting_admin_account_id, at, title, old_value, new_value)
         VALUES ($1, $2, $3, $4, $5, $6, $7, (SELECT account_id FROM users WHERE id = $7),
             $8, (SELECT account_id FROM users WHERE id = $8), $9, $10, $11, $12)",
    )
    .bind(of.org.as_str())
    .bind(key(of.board_id))
    .bind(key(of.board_number))
    .bind(key(sprint.id))
    .bind(key(sprint.number))
    .bind(kind.as_str())
    .bind(actor.user.as_str())
    .bind(actor.acting_admin.map(UserId::as_str))
    .bind(at)
    .bind(&sprint.title)
    .bind(from)
    .bind(to)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
}

async fn insert_sprint(
    tx: &mut Transaction<'_, Postgres>,
    of: &Of<'_>,
    new: NewSprint,
    actor: Actor<'_>,
) -> Result<Sprint> {
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM sprints WHERE board_id = $1")
        .bind(key(of.board_id))
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
    if stored::<i64, usize>(count, "sprints")? >= BOARD_SPRINTS_MAX {
        return Err(PynError::InvalidRequest(format!(
            "a board keeps at most {BOARD_SPRINTS_MAX} sprints"
        )));
    }
    free(tx, of.board_id, new.starts_on, new.ends_on, 0).await?;
    let number: i64 = sqlx::query_scalar(
        "INSERT INTO sprint_numbers (board_id, last) VALUES ($1, 1)
         ON CONFLICT (board_id) DO UPDATE SET last = sprint_numbers.last + 1 RETURNING last",
    )
    .bind(key(of.board_id))
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    sqlx::query(
        "INSERT INTO sprints (board_id, number, title, starts_on, ends_on, created_at, updated_at)
         VALUES ($1, $2, $3, $4, $5, $6, $6)",
    )
    .bind(key(of.board_id))
    .bind(number)
    .bind(&new.title)
    .bind(new.starts_on)
    .bind(new.ends_on)
    .bind(new.now)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    let sprint = find(tx, of.board_id, stored(number, "number")?).await?;
    let planned = sprint.planned();
    record(
        tx,
        of,
        &sprint,
        SprintEventKind::Created,
        actor,
        new.now,
        (None, Some(&planned)),
    )
    .await?;
    Ok(sprint)
}

/// Marks a sprint completed once its issues have left it for `target`.
async fn finish_sprint(
    tx: &mut Transaction<'_, Postgres>,
    of: &Of<'_>,
    board: &Board,
    sprint: &Sprint,
    target: Option<&Sprint>,
    actor: Actor<'_>,
    now: DateTime<Utc>,
) -> Result<Sprint> {
    let ending = Ending {
        sprint,
        target,
        completing: true,
    };
    empty_sprint(tx, of.org, board, ending, actor, now).await?;
    sqlx::query("UPDATE sprints SET completed_at = $2, updated_at = $2 WHERE id = $1")
        .bind(key(sprint.id))
        .bind(now)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    let after = find(tx, of.board_id, sprint.number).await?;
    let kind = SprintEventKind::Completed;
    record(tx, of, &after, kind, actor, now, (None, None)).await?;
    Ok(after)
}

impl PgMetadataStore {
    /// A transaction holding the organization's boards, and which board `number` is.
    async fn write_sprints<'a>(
        &self,
        org: &'a AccountId,
        number: u64,
    ) -> Result<(Transaction<'_, Postgres>, Of<'a>)> {
        let (tx, board) = self.write_board(org, number).await?;
        let of = Of {
            org,
            board_id: board.id,
            board_number: number,
        };
        Ok((tx, of))
    }
}

#[async_trait]
impl SprintStore for PgMetadataStore {
    async fn create_sprint(
        &self,
        org: &AccountId,
        board: u64,
        new: NewSprint,
        actor: Actor<'_>,
    ) -> Result<Sprint> {
        validate_sprint_dates(new.starts_on, new.ends_on)?;
        let (mut tx, of) = self.write_sprints(org, board).await?;
        let sprint = insert_sprint(&mut tx, &of, new, actor).await?;
        tx.commit().await.map_err(db)?;
        Ok(sprint)
    }

    async fn sprint(&self, org: &AccountId, board: u64, number: u64) -> Result<Sprint> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let board = one(&mut conn, org, board).await?;
        find(&mut conn, board.id, number).await
    }

    async fn sprints(&self, org: &AccountId, board: u64) -> Result<Vec<Sprint>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let board = one(&mut conn, org, board).await?;
        load(&mut conn, board.id, None).await
    }

    async fn edit_sprint(
        &self,
        org: &AccountId,
        board: u64,
        number: u64,
        edit: SprintEdit,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<(Sprint, Sprint)> {
        let (mut tx, of) = self.write_sprints(org, board).await?;
        let before = find(&mut tx, of.board_id, number).await?;
        let mut after = before.clone();
        if let Some(title) = edit.title {
            after.title = title;
        }
        after.starts_on = edit.starts_on.unwrap_or(after.starts_on);
        after.ends_on = edit.ends_on.unwrap_or(after.ends_on);
        if after == before {
            return Ok((before, after));
        }
        validate_sprint_dates(after.starts_on, after.ends_on)?;
        free(&mut tx, of.board_id, after.starts_on, after.ends_on, number).await?;
        after.updated_at = now;
        sqlx::query(
            "UPDATE sprints SET title = $2, starts_on = $3, ends_on = $4, updated_at = $5 WHERE id = $1",
        )
        .bind(key(before.id))
        .bind(&after.title)
        .bind(after.starts_on)
        .bind(after.ends_on)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let changes = [
            (
                SprintEventKind::Retitled,
                before.title.clone(),
                after.title.clone(),
            ),
            (
                SprintEventKind::Rescheduled,
                before.planned(),
                after.planned(),
            ),
        ];
        for (kind, from, to) in changes {
            if from != to {
                let values = (Some(from.as_str()), Some(to.as_str()));
                record(&mut tx, &of, &after, kind, actor, now, values).await?;
            }
        }
        let after = find(&mut tx, of.board_id, number).await?;
        tx.commit().await.map_err(db)?;
        Ok((before, after))
    }

    async fn delete_sprint(
        &self,
        org: &AccountId,
        board: u64,
        number: u64,
        move_to: Option<CarryTo>,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<Sprint> {
        let (mut tx, held_by) = self.write_board_items(org, board).await?;
        let of = Of {
            org,
            board_id: held_by.id,
            board_number: board,
        };
        let gone = find(&mut tx, of.board_id, number).await?;
        gone.check_carry(move_to)?;
        let target = target(&mut tx, of.board_id, number, move_to).await?;
        let ending = Ending {
            sprint: &gone,
            target: target.as_ref(),
            completing: false,
        };
        empty_sprint(&mut tx, org, &held_by, ending, actor, now).await?;
        sqlx::query("DELETE FROM sprints WHERE id = $1")
            .bind(key(gone.id))
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        let planned = gone.planned();
        record(
            &mut tx,
            &of,
            &gone,
            SprintEventKind::Deleted,
            actor,
            now,
            (Some(&planned), None),
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(gone)
    }

    async fn start_sprint(
        &self,
        org: &AccountId,
        board: u64,
        number: u64,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<Sprint> {
        let (mut tx, of) = self.write_sprints(org, board).await?;
        find(&mut tx, of.board_id, number).await?.check_start()?;
        let running = load(&mut tx, of.board_id, None)
            .await?
            .into_iter()
            .find(Sprint::is_running);
        if let Some(other) = running {
            return Err(PynError::SprintRunning(other.number));
        }
        sqlx::query(
            "UPDATE sprints SET started_at = $3, updated_at = $3 WHERE board_id = $1 AND number = $2",
        )
        .bind(key(of.board_id))
        .bind(key(number))
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let after = find(&mut tx, of.board_id, number).await?;
        let kind = SprintEventKind::Started;
        record(&mut tx, &of, &after, kind, actor, now, (None, None)).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn complete_sprint(
        &self,
        org: &AccountId,
        board: u64,
        number: u64,
        move_to: Option<CarryTo>,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<Sprint> {
        let (mut tx, held_by) = self.write_board_items(org, board).await?;
        let of = Of {
            org,
            board_id: held_by.id,
            board_number: board,
        };
        let sprint = find(&mut tx, of.board_id, number).await?;
        sprint.check_complete()?;
        sprint.check_carry(move_to)?;
        let target = target(&mut tx, of.board_id, number, move_to).await?;
        let target = target.as_ref();
        let after = finish_sprint(&mut tx, &of, &held_by, &sprint, target, actor, now).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn complete_sprint_into_new(
        &self,
        org: &AccountId,
        board: u64,
        number: u64,
        new: NewSprint,
        actor: Actor<'_>,
    ) -> Result<(Sprint, Sprint)> {
        validate_sprint_dates(new.starts_on, new.ends_on)?;
        let (mut tx, held_by) = self.write_board_items(org, board).await?;
        let of = Of {
            org,
            board_id: held_by.id,
            board_number: board,
        };
        let sprint = find(&mut tx, of.board_id, number).await?;
        sprint.check_complete()?;
        let now = new.now;
        let made = insert_sprint(&mut tx, &of, new, actor).await?;
        let target = Some(&made);
        let after = finish_sprint(&mut tx, &of, &held_by, &sprint, target, actor, now).await?;
        tx.commit().await.map_err(db)?;
        Ok((after, made))
    }

    async fn add_sprint_item(
        &self,
        org: &AccountId,
        board: u64,
        number: u64,
        repo: &RepoId,
        issue: u64,
        viewer: IssueViewer,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<()> {
        let (mut tx, _, held_by) = self.write_item(org, board, repo, issue, viewer).await?;
        let sprint = find(&mut tx, held_by.id, number).await?;
        if sprint.completed_at.is_some() {
            return Err(PynError::SprintCompleted(number));
        }
        let elsewhere = sqlx::query(
            "SELECT b.number AS board, s.number AS sprint FROM board_items i
             JOIN boards b ON b.id = i.board_id JOIN sprints s ON s.id = i.sprint_id
             WHERE i.repo = $1 AND i.kind = 'issue' AND i.number = $2 AND i.board_id <> $3",
        )
        .bind(repo.as_str())
        .bind(key(issue))
        .bind(key(held_by.id))
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        if let Some(row) = elsewhere {
            return Err(PynError::IssueInSprint {
                board: stored(row.get::<i64, _>("board"), "number")?,
                sprint: stored(row.get::<i64, _>("sprint"), "number")?,
            });
        }
        let held: Option<Option<i64>> = sqlx::query_scalar(
            "SELECT sprint_id FROM board_items
             WHERE board_id = $1 AND repo = $2 AND kind = 'issue' AND number = $3",
        )
        .bind(key(held_by.id))
        .bind(repo.as_str())
        .bind(key(issue))
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        if held == Some(Some(key(sprint.id))) {
            return Ok(());
        }
        let item = (repo, issue);
        if held.is_none() {
            let kind = BoardItemEventKind::Added;
            record_sprint(&mut tx, org, &held_by, item, kind, actor, now, None, None).await?;
        }
        let from = match held.flatten() {
            Some(id) => load(&mut tx, held_by.id, None)
                .await?
                .iter()
                .find(|s| key(s.id) == id)
                .map(named),
            None => None,
        };
        sqlx::query(
            "INSERT INTO board_items (board_id, repo, kind, number, sprint_id) VALUES ($1, $2, 'issue', $3, $4)
             ON CONFLICT (board_id, repo, kind, number) DO UPDATE SET sprint_id = excluded.sprint_id",
        )
        .bind(key(held_by.id))
        .bind(repo.as_str())
        .bind(key(issue))
        .bind(key(sprint.id))
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let kind = match from {
            Some(_) => BoardItemEventKind::SprintMoved,
            None => BoardItemEventKind::SprintAdded,
        };
        let to = named(&sprint);
        record_sprint(
            &mut tx,
            org,
            &held_by,
            item,
            kind,
            actor,
            now,
            Some(&to),
            from.as_ref(),
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(())
    }

    async fn remove_sprint_item(
        &self,
        org: &AccountId,
        board: u64,
        number: u64,
        repo: &RepoId,
        issue: u64,
        viewer: IssueViewer,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        let (mut tx, _, held_by) = self.write_item(org, board, repo, issue, viewer).await?;
        let sprint = find(&mut tx, held_by.id, number).await?;
        if sprint.completed_at.is_some() {
            return Err(PynError::SprintCompleted(number));
        }
        let done = sqlx::query(
            "UPDATE board_items SET sprint_id = NULL
             WHERE board_id = $1 AND repo = $2 AND kind = 'issue' AND number = $3 AND sprint_id = $4",
        )
        .bind(key(held_by.id))
        .bind(repo.as_str())
        .bind(key(issue))
        .bind(key(sprint.id))
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        if done.rows_affected() == 0 {
            return Ok(false);
        }
        let kind = BoardItemEventKind::SprintRemoved;
        let (item, left) = ((repo, issue), named(&sprint));
        record_sprint(
            &mut tx,
            org,
            &held_by,
            item,
            kind,
            actor,
            now,
            None,
            Some(&left),
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(true)
    }

    async fn sprint_counts(
        &self,
        org: &AccountId,
        board: u64,
        repos: &IssueRepos,
    ) -> Result<Vec<SprintCounts>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let board = one(&mut conn, org, board).await?;
        let (team, all) = scope(repos);
        let rows = sqlx::query(
            "WITH held AS (
                SELECT sprint_id AS sprint, repo, number, NULL::boolean AS closed FROM board_items
                WHERE board_id = $1 AND kind = 'issue' AND sprint_id IS NOT NULL
                UNION ALL
                SELECT from_sprint_id, repo, item_number, kind = 'sprint_finished' FROM board_item_events
                WHERE board_id = $1 AND item_kind = 'issue' AND from_sprint_id IS NOT NULL
                  AND kind IN ('sprint_finished', 'sprint_carried'))
             SELECT h.sprint, count(*) AS every,
                 count(*) FILTER (WHERE i.repo = ANY($3) AND (i.repo = ANY($2) OR i.visibility = 'public')
                     AND NOT COALESCE(h.closed, i.state = 'closed')) AS open,
                 count(*) FILTER (WHERE i.repo = ANY($3) AND (i.repo = ANY($2) OR i.visibility = 'public')
                     AND COALESCE(h.closed, i.state = 'closed')) AS closed
             FROM held h JOIN issues i ON i.repo = h.repo AND i.number = h.number
             WHERE NOT EXISTS (SELECT 1 FROM deleted_repositories d WHERE d.id = h.repo)
             GROUP BY h.sprint ORDER BY h.sprint",
        )
        .bind(key(board.id))
        .bind(&team)
        .bind(&all)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
        let count = |row: &PgRow, name: &str| stored(row.get::<i64, _>(name), "count");
        rows.iter()
            .map(|row| {
                Ok(SprintCounts {
                    sprint_id: stored(row.get::<i64, _>("sprint"), "sprint_id")?,
                    open: count(row, "open")?,
                    closed: count(row, "closed")?,
                    all: count(row, "every")?,
                })
            })
            .collect()
    }

    async fn sprint_events(
        &self,
        org: &AccountId,
        after: Option<u64>,
        limit: usize,
    ) -> Result<Vec<SprintEvent>> {
        let known: Vec<&str> = SprintEventKind::ALL.iter().map(|k| k.as_str()).collect();
        let sql = format!(
            "{}{}{}{}{}",
            "SELECT e.id, e.board_id, e.board_number, e.sprint_id, e.number, e.kind, e.at, e.title, e.old_value,
                 e.new_value, ",
            name!("e", "actor"),
            " AS actor, ",
            name!("e", "acting_admin"),
            " AS acting_admin FROM sprint_events e
             WHERE e.owner_account_id = $1 AND e.id > $2 AND e.kind = ANY($3) ORDER BY e.id LIMIT $4",
        );
        let rows = sqlx::query(AssertSqlSafe(sql))
            .bind(org.as_str())
            .bind(after.map_or(0, key))
            .bind(&known)
            .bind(row_limit(limit))
            .fetch_all(&self.pool)
            .await
            .map_err(db)?;
        let mut events = Vec::with_capacity(rows.len());
        for row in &rows {
            let Some(kind) = SprintEventKind::stored(row.get("kind")) else {
                continue;
            };
            events.push(SprintEvent {
                id: stored(row.get::<i64, _>("id"), "id")?,
                board_id: stored(row.get::<i64, _>("board_id"), "board_id")?,
                board_number: stored(row.get::<i64, _>("board_number"), "board_number")?,
                sprint_id: stored(row.get::<i64, _>("sprint_id"), "sprint_id")?,
                number: stored(row.get::<i64, _>("number"), "number")?,
                kind,
                actor: UserId::new(row.get::<String, _>("actor")),
                acting_admin: row
                    .get::<Option<String>, _>("acting_admin")
                    .map(UserId::new),
                at: row.get("at"),
                title: row.get("title"),
                from: row.get("old_value"),
                to: row.get("new_value"),
            });
        }
        Ok(events)
    }
}
