//! Organization boards in PostgreSQL. A person is stored as an account id and a name, as for issues.

use std::collections::HashMap;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use pyn_core::board::{
    BOARD_STATUSES_MAX, Board, BoardEdit, BoardEvent, BoardEventKind, BoardScope, BoardSettings,
    BoardSettingsEdit, BoardStatus, BoardStatusEdit, BoardStore, NewBoard, ORG_BOARDS_MAX,
    reordered,
};
use pyn_core::issue::{CloseReason, Issue, IssueViewer};
use pyn_core::{AccountId, Actor, PynError, RepoId, Result, TeamId, UserId};
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, PgConnection, Postgres, Row, Transaction};

use super::{PgMetadataStore, UNIQUE_VIOLATION, db, hold_repo};
use crate::board_items::{move_items, repos_on_board};
use crate::issues::{hold_org, locked, name};
use crate::num::{key, row_limit, stored};

/// `BoardStatusExists` when the name is what an insert or update ran into.
fn status_error(e: sqlx::Error, name: &str) -> PynError {
    let taken = e
        .as_database_error()
        .and_then(|d| d.code())
        .is_some_and(|c| c == UNIQUE_VIOLATION);
    match taken {
        true => PynError::BoardStatusExists(name.to_string()),
        false => db(e),
    }
}

fn is_missing_key(e: &sqlx::Error) -> bool {
    e.as_database_error()
        .is_some_and(|d| d.is_foreign_key_violation())
}

/// The organization's boards, or the one numbered `number`, each with its creating team and statuses.
async fn load(conn: &mut PgConnection, org: &AccountId, number: Option<u64>) -> Result<Vec<Board>> {
    let rows = sqlx::query(
        "SELECT id, number, title, description, scope, created_at, updated_at FROM boards
         WHERE owner_account_id = $1 AND ($2::bigint IS NULL OR number = $2) ORDER BY number",
    )
    .bind(org.as_str())
    .bind(number.map(key))
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let ids: Vec<i64> = rows.iter().map(|r| r.get("id")).collect();
    let mut teams: HashMap<i64, Vec<TeamId>> = HashMap::new();
    for row in sqlx::query(
        "SELECT board_id, team_id FROM board_teams WHERE board_id = ANY($1) AND role = 'creator'",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    {
        let team = TeamId::new(row.get::<String, _>("team_id"));
        teams.entry(row.get("board_id")).or_default().push(team);
    }
    let mut statuses: HashMap<i64, Vec<BoardStatus>> = HashMap::new();
    for row in sqlx::query(
        "SELECT id, board_id, name, closes_as FROM board_statuses WHERE board_id = ANY($1) ORDER BY position, id",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    {
        let status = BoardStatus {
            id: stored(row.get::<i64, _>("id"), "id")?,
            name: row.get("name"),
            closes_as: close_reason(row.get("closes_as")),
        };
        statuses.entry(row.get("board_id")).or_default().push(status);
    }
    rows.iter()
        .map(|row| board_from(row, &mut teams, &mut statuses))
        .collect()
}

fn close_reason(stored: Option<String>) -> Option<CloseReason> {
    stored.as_deref().and_then(CloseReason::stored)
}

fn board_from(
    row: &PgRow,
    teams: &mut HashMap<i64, Vec<TeamId>>,
    statuses: &mut HashMap<i64, Vec<BoardStatus>>,
) -> Result<Board> {
    let id: i64 = row.get("id");
    Ok(Board {
        id: stored(id, "id")?,
        number: stored(row.get::<i64, _>("number"), "number")?,
        title: row.get("title"),
        description: row.get("description"),
        scope: BoardScope::stored(row.get("scope")),
        teams: teams.remove(&id).unwrap_or_default(),
        statuses: statuses.remove(&id).unwrap_or_default(),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    })
}

pub(crate) async fn one(conn: &mut PgConnection, org: &AccountId, number: u64) -> Result<Board> {
    load(conn, org, Some(number))
        .await?
        .pop()
        .ok_or(PynError::BoardNotFound(number))
}

async fn settings(conn: &mut PgConnection, org: &AccountId) -> Result<BoardSettings> {
    let row = sqlx::query(
        "SELECT move_changes_state, reopen_restores_status FROM board_numbers WHERE owner_account_id = $1",
    )
    .bind(org.as_str())
    .fetch_optional(conn)
    .await
    .map_err(db)?;
    Ok(
        row.map_or_else(BoardSettings::default, |row| BoardSettings {
            move_changes_state: row.get("move_changes_state"),
            reopen_restores_status: row.get("reopen_restores_status"),
        }),
    )
}

/// What an event says besides its board and actor.
#[derive(Default)]
struct Note<'a> {
    status: Option<&'a BoardStatus>,
    from: Option<&'a str>,
    to: Option<&'a str>,
    moved_to: Option<&'a BoardStatus>,
    order: &'a [BoardStatus],
}

async fn record(
    tx: &mut Transaction<'_, Postgres>,
    org: &AccountId,
    board: &Board,
    kind: BoardEventKind,
    actor: Actor<'_>,
    at: DateTime<Utc>,
    note: Note<'_>,
) -> Result<()> {
    let order = (!note.order.is_empty()).then(|| {
        let lines: Vec<String> = note
            .order
            .iter()
            .map(|s| format!("{}\t{}", s.id, s.name))
            .collect();
        lines.join("\n")
    });
    sqlx::query(
        "INSERT INTO board_events (owner_account_id, board_id, number, kind, actor, actor_account_id,
             acting_admin, acting_admin_account_id, at, title, status_id, status_name, old_value, new_value,
             moved_to_id, moved_to_name, status_order)
         VALUES ($1, $2, $3, $4, $5, (SELECT account_id FROM users WHERE id = $5),
             $6, (SELECT account_id FROM users WHERE id = $6), $7, $8, $9, $10, $11, $12, $13, $14, $15)",
    )
    .bind(org.as_str())
    .bind(key(board.id))
    .bind(key(board.number))
    .bind(kind.as_str())
    .bind(actor.user.as_str())
    .bind(actor.acting_admin.map(UserId::as_str))
    .bind(at)
    .bind(&board.title)
    .bind(note.status.map(|s| key(s.id)))
    .bind(note.status.map(|s| s.name.as_str()))
    .bind(note.from)
    .bind(note.to)
    .bind(note.moved_to.map(|s| key(s.id)))
    .bind(note.moved_to.map(|s| s.name.as_str()))
    .bind(order)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
}

/// Serializes the board writes of an organization, after `hold_org`.
pub(crate) async fn hold_boards(tx: &mut Transaction<'_, Postgres>, org: &AccountId) -> Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1 || current_schema()::text, 0))")
        .bind(format!("boards:@{org}:"))
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    Ok(())
}

/// Marks the board changed and reads it as it is now.
async fn touched(
    tx: &mut Transaction<'_, Postgres>,
    org: &AccountId,
    board: &Board,
    now: DateTime<Utc>,
) -> Result<Board> {
    sqlx::query("UPDATE boards SET updated_at = $2 WHERE id = $1")
        .bind(key(board.id))
        .bind(now)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    one(tx, org, board.number).await
}

pub(crate) fn status_of(board: &Board, id: u64) -> Result<&BoardStatus> {
    board
        .statuses
        .iter()
        .find(|s| s.id == id)
        .ok_or(PynError::BoardStatusNotFound(id))
}

impl PgMetadataStore {
    /// A transaction holding the organization's boards, and board `number` as it is.
    pub(crate) async fn write_board(
        &self,
        org: &AccountId,
        number: u64,
    ) -> Result<(Transaction<'_, Postgres>, Board)> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        hold_org(&mut tx, org, PynError::BoardNotFound(number)).await?;
        hold_boards(&mut tx, org).await?;
        let board = one(&mut tx, org, number).await?;
        Ok((tx, board))
    }

    /// `write_board` for a write to the board's items, holding their repositories first, as a deletion of one locks
    /// the same rows. It starts over if one joined in between.
    pub(crate) async fn write_board_items(
        &self,
        org: &AccountId,
        number: u64,
    ) -> Result<(Transaction<'_, Postgres>, Board)> {
        let (tx, _, board) = self.hold_board_items(org, number, None).await?;
        Ok((tx, board))
    }

    /// `write_board_items` for a move, which also locks the issue `viewer` sees, after the repositories.
    pub(crate) async fn write_move(
        &self,
        org: &AccountId,
        number: u64,
        repo: &RepoId,
        issue: u64,
        viewer: IssueViewer,
    ) -> Result<(Transaction<'_, Postgres>, Issue, Board)> {
        let moved = Some((repo, issue, viewer));
        let (tx, found, board) = self.hold_board_items(org, number, moved).await?;
        let found = found.ok_or(PynError::IssueNotFound(issue))?;
        Ok((tx, found, board))
    }

    async fn hold_board_items(
        &self,
        org: &AccountId,
        number: u64,
        moved: Option<(&RepoId, u64, IssueViewer)>,
    ) -> Result<(Transaction<'_, Postgres>, Option<Issue>, Board)> {
        let own = moved.map(|(repo, _, _)| repo);
        loop {
            let mut tx = self.pool.begin().await.map_err(db)?;
            let mut repos = repos_on_board(&mut tx, org, number).await?;
            repos.extend(own.cloned());
            repos.sort();
            repos.dedup();
            for repo in &repos {
                match hold_repo(&mut tx, repo).await {
                    Ok(()) => {}
                    // Its items went with it.
                    Err(PynError::RepoNotFound(_)) if own != Some(repo) => {}
                    Err(e) => return Err(e),
                }
            }
            let issue = match moved {
                Some((repo, issue, viewer)) => Some(locked(&mut tx, repo, issue, viewer).await?),
                None => None,
            };
            hold_org(&mut tx, org, PynError::BoardNotFound(number)).await?;
            hold_boards(&mut tx, org).await?;
            let now = repos_on_board(&mut tx, org, number).await?;
            if now.iter().all(|r| repos.contains(r)) {
                let board = one(&mut tx, org, number).await?;
                return Ok((tx, issue, board));
            }
        }
    }
}

#[async_trait]
impl BoardStore for PgMetadataStore {
    async fn create_board(
        &self,
        org: &AccountId,
        new: NewBoard,
        actor: Actor<'_>,
    ) -> Result<Option<Board>> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        let gone = PynError::BoardNotFound(0);
        match hold_org(&mut tx, org, gone).await {
            Err(PynError::BoardNotFound(_)) => return Ok(None),
            held => held?,
        }
        // The team row next, as its deletion takes it before the rows naming it.
        if let Some(team) = &new.team {
            sqlx::query("SELECT 1 FROM teams WHERE team_id = $1 FOR KEY SHARE")
                .bind(team.as_str())
                .execute(&mut *tx)
                .await
                .map_err(db)?;
        }
        hold_boards(&mut tx, org).await?;
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM boards WHERE owner_account_id = $1")
                .bind(org.as_str())
                .fetch_one(&mut *tx)
                .await
                .map_err(db)?;
        if stored::<i64, usize>(count, "boards")? >= ORG_BOARDS_MAX {
            return Err(PynError::InvalidRequest(format!(
                "an organization keeps at most {ORG_BOARDS_MAX} boards"
            )));
        }
        let number: i64 = sqlx::query_scalar(
            "INSERT INTO board_numbers (owner_account_id, last) VALUES ($1, 1)
             ON CONFLICT (owner_account_id) DO UPDATE SET last = board_numbers.last + 1 RETURNING last",
        )
        .bind(org.as_str())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let scope = match new.team {
            Some(_) => BoardScope::Teams,
            None => BoardScope::Organization,
        };
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO boards (owner_account_id, number, title, description, scope, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $6) RETURNING id",
        )
        .bind(org.as_str())
        .bind(number)
        .bind(&new.title)
        .bind(&new.description)
        .bind(scope.as_str())
        .bind(new.now)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        if let Some(team) = &new.team {
            let joined = sqlx::query(
                "INSERT INTO board_teams (board_id, team_id, role) VALUES ($1, $2, 'creator')",
            )
            .bind(id)
            .bind(team.as_str())
            .execute(&mut *tx)
            .await;
            match joined {
                Err(e) if is_missing_key(&e) => return Ok(None),
                joined => joined.map_err(db)?,
            };
        }
        let board = one(&mut tx, org, stored(number, "number")?).await?;
        let note = Note {
            to: Some(&board.description),
            ..Note::default()
        };
        record(
            &mut tx,
            org,
            &board,
            BoardEventKind::Created,
            actor,
            new.now,
            note,
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(Some(board))
    }

    async fn board(&self, org: &AccountId, number: u64) -> Result<Board> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        one(&mut conn, org, number).await
    }

    async fn boards(&self, org: &AccountId) -> Result<Vec<Board>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load(&mut conn, org, None).await
    }

    async fn edit_board(
        &self,
        org: &AccountId,
        number: u64,
        edit: BoardEdit,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<(Board, Board)> {
        let (mut tx, before) = self.write_board(org, number).await?;
        let title = edit.title.unwrap_or_else(|| before.title.clone());
        let description = edit
            .description
            .unwrap_or_else(|| before.description.clone());
        if title == before.title && description == before.description {
            return Ok((before.clone(), before));
        }
        sqlx::query("UPDATE boards SET title = $2, description = $3 WHERE id = $1")
            .bind(key(before.id))
            .bind(&title)
            .bind(&description)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        let after = touched(&mut tx, org, &before, now).await?;
        let changes = [
            (BoardEventKind::Retitled, &before.title, &after.title),
            (
                BoardEventKind::Described,
                &before.description,
                &after.description,
            ),
        ];
        for (kind, from, to) in changes {
            if from != to {
                let note = Note {
                    from: Some(from),
                    to: Some(to),
                    ..Note::default()
                };
                record(&mut tx, org, &after, kind, actor, now, note).await?;
            }
        }
        tx.commit().await.map_err(db)?;
        Ok((before, after))
    }

    async fn delete_board(
        &self,
        org: &AccountId,
        number: u64,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<Board> {
        let (mut tx, gone) = self.write_board_items(org, number).await?;
        sqlx::query("DELETE FROM boards WHERE id = $1")
            .bind(key(gone.id))
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        let note = Note {
            from: Some(&gone.description),
            ..Note::default()
        };
        record(
            &mut tx,
            org,
            &gone,
            BoardEventKind::Deleted,
            actor,
            now,
            note,
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(gone)
    }

    async fn add_board_status(
        &self,
        org: &AccountId,
        number: u64,
        name: &str,
        closes_as: Option<CloseReason>,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<Board> {
        let (mut tx, board) = self.write_board(org, number).await?;
        let lower = name.to_lowercase();
        if board
            .statuses
            .iter()
            .any(|s| s.name.to_lowercase() == lower)
        {
            return Err(PynError::BoardStatusExists(name.to_string()));
        }
        if board.statuses.len() >= BOARD_STATUSES_MAX {
            return Err(PynError::InvalidRequest(format!(
                "a board has at most {BOARD_STATUSES_MAX} statuses"
            )));
        }
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO board_statuses (board_id, name, closes_as, position)
             VALUES ($1, $2, $3, (SELECT COALESCE(max(position), 0) + 1 FROM board_statuses WHERE board_id = $1))
             RETURNING id",
        )
        .bind(key(board.id))
        .bind(name)
        .bind(closes_as.map(CloseReason::as_str))
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| status_error(e, name))?;
        let after = touched(&mut tx, org, &board, now).await?;
        let status = status_of(&after, stored(id, "id")?)?;
        let note = Note {
            status: Some(status),
            to: Some(name),
            ..Note::default()
        };
        record(
            &mut tx,
            org,
            &after,
            BoardEventKind::StatusAdded,
            actor,
            now,
            note,
        )
        .await?;
        if let Some(reason) = closes_as {
            let note = Note {
                status: Some(status),
                to: Some(reason.as_str()),
                ..Note::default()
            };
            let kind = BoardEventKind::StatusClosesAs;
            record(&mut tx, org, &after, kind, actor, now, note).await?;
        }
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn edit_board_status(
        &self,
        org: &AccountId,
        number: u64,
        status: u64,
        edit: BoardStatusEdit,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<(BoardStatus, Board)> {
        let (mut tx, board) = self.write_board(org, number).await?;
        let before = status_of(&board, status)?.clone();
        let name = edit.name.unwrap_or_else(|| before.name.clone());
        let closes_as = edit.closes_as.unwrap_or(before.closes_as);
        if name == before.name && closes_as == before.closes_as {
            return Ok((before, board));
        }
        let lower = name.to_lowercase();
        if board
            .statuses
            .iter()
            .any(|s| s.id != status && s.name.to_lowercase() == lower)
        {
            return Err(PynError::BoardStatusExists(name));
        }
        sqlx::query(
            "UPDATE board_statuses SET name = $2, closes_as = CASE WHEN $3 THEN $4 ELSE closes_as END
             WHERE id = $1",
        )
        .bind(key(status))
        .bind(&name)
        .bind(edit.closes_as.is_some())
        .bind(closes_as.map(CloseReason::as_str))
        .execute(&mut *tx)
        .await
        .map_err(|e| status_error(e, &name))?;
        let after = touched(&mut tx, org, &board, now).await?;
        let next = status_of(&after, status)?;
        let changes = [
            (
                BoardEventKind::StatusRenamed,
                Some(before.name.as_str()),
                Some(next.name.as_str()),
            ),
            (
                BoardEventKind::StatusClosesAs,
                before.closes_as.map(CloseReason::as_str),
                next.closes_as.map(CloseReason::as_str),
            ),
        ];
        for (kind, from, to) in changes {
            if from != to {
                let note = Note {
                    status: Some(next),
                    from,
                    to,
                    ..Note::default()
                };
                record(&mut tx, org, &after, kind, actor, now, note).await?;
            }
        }
        tx.commit().await.map_err(db)?;
        Ok((before, after))
    }

    async fn board_settings(&self, org: &AccountId) -> Result<BoardSettings> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        settings(&mut conn, org).await
    }

    async fn set_board_settings(
        &self,
        org: &AccountId,
        edit: BoardSettingsEdit,
    ) -> Result<(BoardSettings, BoardSettings)> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        hold_org(&mut tx, org, PynError::OrgNotFound(org.to_string())).await?;
        hold_boards(&mut tx, org).await?;
        let before = settings(&mut tx, org).await?;
        let after = edit.applied(before);
        sqlx::query(
            "INSERT INTO board_numbers (owner_account_id, last, move_changes_state, reopen_restores_status)
             VALUES ($1, 0, $2, $3) ON CONFLICT (owner_account_id)
             DO UPDATE SET move_changes_state = $2, reopen_restores_status = $3",
        )
        .bind(org.as_str())
        .bind(after.move_changes_state)
        .bind(after.reopen_restores_status)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        tx.commit().await.map_err(db)?;
        Ok((before, after))
    }

    async fn remove_board_status(
        &self,
        org: &AccountId,
        number: u64,
        status: u64,
        move_to: Option<u64>,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<(BoardStatus, Board)> {
        let (mut tx, board) = self.write_board_items(org, number).await?;
        let gone = status_of(&board, status)?.clone();
        let moved_to = match move_to {
            Some(to) if to == status => {
                return Err(PynError::InvalidRequest(
                    "move the items to another status or to none".into(),
                ));
            }
            Some(to) => Some(status_of(&board, to)?),
            None => None,
        };
        move_items(&mut tx, &board, &gone, moved_to, actor, now).await?;
        sqlx::query("DELETE FROM board_statuses WHERE id = $1")
            .bind(key(status))
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        let after = touched(&mut tx, org, &board, now).await?;
        let note = Note {
            status: Some(&gone),
            from: Some(&gone.name),
            moved_to,
            ..Note::default()
        };
        record(
            &mut tx,
            org,
            &after,
            BoardEventKind::StatusRemoved,
            actor,
            now,
            note,
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok((gone, after))
    }

    async fn reorder_board_statuses(
        &self,
        org: &AccountId,
        number: u64,
        order: &[u64],
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<(bool, Board)> {
        let (mut tx, board) = self.write_board(org, number).await?;
        let next = reordered(&board.statuses, order)?;
        if next == board.statuses {
            return Ok((false, board));
        }
        let ids: Vec<i64> = next.iter().map(|s| key(s.id)).collect();
        sqlx::query(
            "UPDATE board_statuses s SET position = o.at
             FROM unnest($1::bigint[]) WITH ORDINALITY AS o (id, at) WHERE s.id = o.id",
        )
        .bind(&ids)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let after = touched(&mut tx, org, &board, now).await?;
        let note = Note {
            order: &after.statuses,
            ..Note::default()
        };
        record(
            &mut tx,
            org,
            &after,
            BoardEventKind::StatusesReordered,
            actor,
            now,
            note,
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok((true, after))
    }

    async fn board_events(
        &self,
        org: &AccountId,
        after: Option<u64>,
        limit: usize,
    ) -> Result<Vec<BoardEvent>> {
        let known: Vec<&str> = BoardEventKind::ALL.iter().map(|k| k.as_str()).collect();
        let sql = format!(
            "{}{}{}{}{}",
            "SELECT e.id, e.board_id, e.number, e.kind, e.at, e.title, e.status_id, e.status_name, e.old_value,
                 e.new_value, e.moved_to_id, e.moved_to_name, e.status_order, ",
            name!("e", "actor"),
            " AS actor, ",
            name!("e", "acting_admin"),
            " AS acting_admin FROM board_events e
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
            let Some(kind) = BoardEventKind::stored(row.get("kind")) else {
                continue;
            };
            let order: Option<String> = row.get("status_order");
            let order = order.iter().flat_map(|o| o.lines()).filter_map(|line| {
                let (id, name) = line.split_once('\t')?;
                Some(BoardStatus {
                    id: id.parse().ok()?,
                    name: name.to_string(),
                    closes_as: None,
                })
            });
            events.push(BoardEvent {
                id: stored(row.get::<i64, _>("id"), "id")?,
                board_id: stored(row.get::<i64, _>("board_id"), "board_id")?,
                number: stored(row.get::<i64, _>("number"), "number")?,
                kind,
                actor: UserId::new(row.get::<String, _>("actor")),
                acting_admin: row
                    .get::<Option<String>, _>("acting_admin")
                    .map(UserId::new),
                at: row.get("at"),
                title: row.get("title"),
                status: status_column(row, "status_id", "status_name")?,
                from: row.get("old_value"),
                to: row.get("new_value"),
                moved_to: status_column(row, "moved_to_id", "moved_to_name")?,
                order: order.collect(),
            });
        }
        Ok(events)
    }
}

pub(crate) fn status_column(row: &PgRow, id: &str, name: &str) -> Result<Option<BoardStatus>> {
    let Some(found) = row.get::<Option<i64>, _>(id) else {
        return Ok(None);
    };
    Ok(Some(BoardStatus {
        id: stored(found, "status id")?,
        name: row.get::<Option<String>, _>(name).unwrap_or_default(),
        closes_as: None,
    }))
}
