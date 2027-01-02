//! A board's sprints in PostgreSQL. Writes hold the organization's boards, as status writes do.

use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, Utc};
use pyn_core::sprint::{
    BOARD_SPRINTS_MAX, NewSprint, Sprint, SprintEdit, SprintEvent, SprintEventKind, SprintStore,
    validate_sprint_dates,
};
use pyn_core::{AccountId, Actor, PynError, Result, UserId};
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, PgConnection, Postgres, Row, Transaction};

use super::{PgMetadataStore, db};
use crate::boards::one;
use crate::issues::name;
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
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM sprints WHERE board_id = $1")
            .bind(key(of.board_id))
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
        if stored::<i64, usize>(count, "sprints")? >= BOARD_SPRINTS_MAX {
            return Err(PynError::InvalidRequest(format!(
                "a board keeps at most {BOARD_SPRINTS_MAX} sprints"
            )));
        }
        free(&mut tx, of.board_id, new.starts_on, new.ends_on, 0).await?;
        let number: i64 = sqlx::query_scalar(
            "INSERT INTO sprint_numbers (board_id, last) VALUES ($1, 1)
             ON CONFLICT (board_id) DO UPDATE SET last = sprint_numbers.last + 1 RETURNING last",
        )
        .bind(key(of.board_id))
        .fetch_one(&mut *tx)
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
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let sprint = find(&mut tx, of.board_id, stored(number, "number")?).await?;
        let planned = sprint.planned();
        record(
            &mut tx,
            &of,
            &sprint,
            SprintEventKind::Created,
            actor,
            new.now,
            (None, Some(&planned)),
        )
        .await?;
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
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<Sprint> {
        let (mut tx, of) = self.write_sprints(org, board).await?;
        let gone = find(&mut tx, of.board_id, number).await?;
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
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<Sprint> {
        let (mut tx, of) = self.write_sprints(org, board).await?;
        find(&mut tx, of.board_id, number).await?.check_complete()?;
        sqlx::query(
            "UPDATE sprints SET completed_at = $3, updated_at = $3 WHERE board_id = $1 AND number = $2",
        )
        .bind(key(of.board_id))
        .bind(key(number))
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let after = find(&mut tx, of.board_id, number).await?;
        let kind = SprintEventKind::Completed;
        record(&mut tx, &of, &after, kind, actor, now, (None, None)).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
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
