//! Board items in PostgreSQL. Writes take the repository, then the organization, then its boards.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use pyn_core::board::{Board, BoardStatus};
use pyn_core::board_item::{
    BoardItem, BoardItemEvent, BoardItemEventKind, BoardItemFilter, BoardItemStore, IssueBoard,
};
use pyn_core::issue::{Issue, IssueRepos, IssueStateChange, IssueViewer};
use pyn_core::paging::ItemCursor;
use pyn_core::{AccountId, Actor, PynError, RepoId, Result, UserId};
use sqlx::{AssertSqlSafe, PgConnection, Postgres, Row, Transaction};

use super::{PgMetadataStore, db, hold_repo};
use crate::boards::{hold_boards, one, status_column, status_of};
use crate::issues::{across_select, change_state, hold_org, issues_across, locked, name, scope};
use crate::num::{key, row_limit, stored};

impl PgMetadataStore {
    /// A transaction holding the item's repository, the issue `viewer` sees and then the organization's boards, with
    /// board `number`.
    async fn write_item(
        &self,
        org: &AccountId,
        number: u64,
        repo: &RepoId,
        issue: u64,
        viewer: IssueViewer,
    ) -> Result<(Transaction<'_, Postgres>, Issue, Board)> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        hold_repo(&mut tx, repo).await?;
        let issue = locked(&mut tx, repo, issue, viewer).await?;
        hold_org(&mut tx, org, PynError::BoardNotFound(number)).await?;
        hold_boards(&mut tx, org).await?;
        let board = one(&mut tx, org, number).await?;
        Ok((tx, issue, board))
    }
}

/// Returns the issue's items in closing statuses to their earlier status, where the organization wants that. The
/// caller holds the repository and the issue.
pub(crate) async fn restore_cards(
    tx: &mut Transaction<'_, Postgres>,
    repo: &RepoId,
    issue: u64,
    actor: Actor<'_>,
    at: DateTime<Utc>,
) -> Result<()> {
    let orgs: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT b.owner_account_id COLLATE \"C\" AS org FROM board_items i JOIN boards b ON b.id = i.board_id
         WHERE i.repo = $1 AND i.kind = 'issue' AND i.number = $2 ORDER BY org",
    )
    .bind(repo.as_str())
    .bind(key(issue))
    .fetch_all(&mut **tx)
    .await
    .map_err(db)?;
    for org in orgs.into_iter().map(AccountId::new) {
        match hold_org(tx, &org, PynError::BoardNotFound(0)).await {
            // Its boards went with it.
            Err(PynError::BoardNotFound(_)) => continue,
            held => held?,
        }
        hold_boards(tx, &org).await?;
        let rows = sqlx::query(
            "SELECT b.number, i.status_id, i.earlier_status_id
             FROM board_items i JOIN boards b ON b.id = i.board_id
             JOIN board_numbers n ON n.owner_account_id = b.owner_account_id
             WHERE b.owner_account_id = $1 AND i.repo = $2 AND i.kind = 'issue' AND i.number = $3
               AND i.status_id IS NOT NULL AND n.reopen_restores_status ORDER BY b.id",
        )
        .bind(org.as_str())
        .bind(repo.as_str())
        .bind(key(issue))
        .fetch_all(&mut **tx)
        .await
        .map_err(db)?;
        for row in rows {
            let number = stored(row.get::<i64, _>("number"), "number")?;
            let board = one(tx, &org, number).await?;
            let find = |id: Option<u64>| board.statuses.iter().find(|s| Some(s.id) == id);
            let current = find(status_id(row.get("status_id"))?);
            let Some(closing) = current.filter(|s| s.closes_as.is_some()) else {
                continue;
            };
            let earlier = find(status_id(row.get("earlier_status_id"))?);
            let back = earlier.filter(|s| s.closes_as.is_none());
            sqlx::query(
                "UPDATE board_items SET status_id = $4, earlier_status_id = NULL
                 WHERE board_id = $1 AND repo = $2 AND kind = 'issue' AND number = $3",
            )
            .bind(key(board.id))
            .bind(repo.as_str())
            .bind(key(issue))
            .bind(back.map(|s| key(s.id)))
            .execute(&mut **tx)
            .await
            .map_err(db)?;
            let kind = BoardItemEventKind::Changed;
            let item = (repo, issue);
            record(tx, &org, &board, item, kind, actor, at, back, Some(closing)).await?;
        }
    }
    Ok(())
}

/// The repositories with an item on board `number`, in locking order.
pub(crate) async fn repos_on_board(
    conn: &mut PgConnection,
    org: &AccountId,
    number: u64,
) -> Result<Vec<RepoId>> {
    let found: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT i.repo COLLATE \"C\" AS repo FROM board_items i JOIN boards b ON b.id = i.board_id
         WHERE b.owner_account_id = $1 AND b.number = $2 ORDER BY repo",
    )
    .bind(org.as_str())
    .bind(key(number))
    .fetch_all(conn)
    .await
    .map_err(db)?;
    Ok(found.into_iter().map(RepoId::new).collect())
}

#[allow(clippy::too_many_arguments)]
async fn record(
    tx: &mut Transaction<'_, Postgres>,
    org: &AccountId,
    board: &Board,
    (repo, issue): (&RepoId, u64),
    kind: BoardItemEventKind,
    actor: Actor<'_>,
    at: DateTime<Utc>,
    status: Option<&BoardStatus>,
    from: Option<&BoardStatus>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO board_item_events (owner_account_id, board_id, number, title, repo, item_kind, item_number,
             kind, actor, actor_account_id, acting_admin, acting_admin_account_id, at, status_id, status_name,
             from_id, from_name)
         VALUES ($1, $2, $3, $4, $5, 'issue', $6, $7, $8, (SELECT account_id FROM users WHERE id = $8),
             $9, (SELECT account_id FROM users WHERE id = $9), $10, $11, $12, $13, $14)",
    )
    .bind(org.as_str())
    .bind(key(board.id))
    .bind(key(board.number))
    .bind(&board.title)
    .bind(repo.as_str())
    .bind(key(issue))
    .bind(kind.as_str())
    .bind(actor.user.as_str())
    .bind(actor.acting_admin.map(UserId::as_str))
    .bind(at)
    .bind(status.map(|s| key(s.id)))
    .bind(status.map(|s| s.name.as_str()))
    .bind(from.map(|s| key(s.id)))
    .bind(from.map(|s| s.name.as_str()))
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
}

/// Moves the items of the status `gone` to `to`, recording each.
pub(crate) async fn move_items(
    tx: &mut Transaction<'_, Postgres>,
    board: &Board,
    gone: &BoardStatus,
    to: Option<&BoardStatus>,
    actor: Actor<'_>,
    at: DateTime<Utc>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO board_item_events (owner_account_id, board_id, number, title, repo, item_kind, item_number,
             kind, actor, actor_account_id, acting_admin, acting_admin_account_id, at, status_id, status_name,
             from_id, from_name)
         SELECT b.owner_account_id, b.id, b.number, b.title, i.repo, i.kind, i.number, $3, $4,
             (SELECT account_id FROM users WHERE id = $4), $5, (SELECT account_id FROM users WHERE id = $5),
             $6, $7, $8, $2, $9
         FROM board_items i JOIN boards b ON b.id = i.board_id
         WHERE i.board_id = $1 AND i.status_id = $2 ORDER BY i.repo COLLATE \"C\", i.number",
    )
    .bind(key(board.id))
    .bind(key(gone.id))
    .bind(BoardItemEventKind::Changed.as_str())
    .bind(actor.user.as_str())
    .bind(actor.acting_admin.map(UserId::as_str))
    .bind(at)
    .bind(to.map(|s| key(s.id)))
    .bind(to.map(|s| s.name.as_str()))
    .bind(&gone.name)
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    let keeps = gone.closes_as.is_some() && to.is_some_and(|s| s.closes_as.is_some());
    sqlx::query(
        "UPDATE board_items SET status_id = $3, earlier_status_id = CASE WHEN $4 THEN earlier_status_id END
         WHERE board_id = $1 AND status_id = $2",
    )
        .bind(key(board.id))
        .bind(key(gone.id))
        .bind(to.map(|s| key(s.id)))
        .bind(keeps)
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    Ok(())
}

fn status_id(found: Option<i64>) -> Result<Option<u64>> {
    found.map(|id| stored(id, "status_id")).transpose()
}

#[async_trait]
impl BoardItemStore for PgMetadataStore {
    async fn set_board_item(
        &self,
        org: &AccountId,
        number: u64,
        repo: &RepoId,
        issue: u64,
        status: Option<u64>,
        viewer: IssueViewer,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        let (mut tx, found, board) = self.write_item(org, number, repo, issue, viewer).await?;
        let to = status.map(|id| status_of(&board, id)).transpose()?;
        let held = sqlx::query(
            "SELECT status_id, earlier_status_id FROM board_items
             WHERE board_id = $1 AND repo = $2 AND kind = 'issue' AND number = $3",
        )
        .bind(key(board.id))
        .bind(repo.as_str())
        .bind(key(issue))
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        let (old_id, before) = match &held {
            Some(row) => (
                status_id(row.get("status_id"))?,
                status_id(row.get("earlier_status_id"))?,
            ),
            None => (None, None),
        };
        if held.is_some() && old_id == status {
            return Ok(false);
        }
        let old = old_id.map(|id| status_of(&board, id)).transpose()?;
        let reason = to.and_then(|s| s.closes_as);
        let was_closing = old.is_some_and(|s| s.closes_as.is_some());
        let earlier = match (reason, was_closing) {
            (None, _) => None,
            (Some(_), true) => before,
            (Some(_), false) => old_id,
        };
        sqlx::query(
            "INSERT INTO board_items (board_id, repo, kind, number, status_id, earlier_status_id)
             VALUES ($1, $2, 'issue', $3, $4, $5)
             ON CONFLICT (board_id, repo, kind, number)
             DO UPDATE SET status_id = excluded.status_id, earlier_status_id = excluded.earlier_status_id",
        )
        .bind(key(board.id))
        .bind(repo.as_str())
        .bind(key(issue))
        .bind(status.map(key))
        .bind(earlier.map(key))
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let kind = match held {
            None => BoardItemEventKind::Added,
            Some(_) => BoardItemEventKind::Changed,
        };
        let item = (repo, issue);
        record(&mut tx, org, &board, item, kind, actor, now, to, old).await?;
        let moves: bool = sqlx::query_scalar(
            "SELECT move_changes_state FROM board_numbers WHERE owner_account_id = $1",
        )
        .bind(org.as_str())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let change = match (moves, reason) {
            (true, Some(reason)) => Some(IssueStateChange::Close(reason)),
            (true, None) if was_closing => Some(IssueStateChange::Reopen),
            _ => None,
        };
        let mut reopened = false;
        if let Some(change) = change {
            let changed = change_state(&mut tx, repo, &found, change, actor, now).await?;
            reopened = changed && change == IssueStateChange::Reopen;
        }
        tx.commit().await.map_err(db)?;
        Ok(reopened)
    }

    async fn remove_board_item(
        &self,
        org: &AccountId,
        number: u64,
        repo: &RepoId,
        issue: u64,
        viewer: IssueViewer,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        let (mut tx, _, board) = self.write_item(org, number, repo, issue, viewer).await?;
        let held: Option<Option<i64>> = sqlx::query_scalar(
            "DELETE FROM board_items WHERE board_id = $1 AND repo = $2 AND kind = 'issue' AND number = $3
             RETURNING status_id",
        )
        .bind(key(board.id))
        .bind(repo.as_str())
        .bind(key(issue))
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        let Some(old) = held else { return Ok(false) };
        let had = status_id(old)?
            .map(|id| status_of(&board, id))
            .transpose()?;
        let kind = BoardItemEventKind::Removed;
        record(
            &mut tx,
            org,
            &board,
            (repo, issue),
            kind,
            actor,
            now,
            had,
            None,
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(true)
    }

    async fn board_item_repos(&self, org: &AccountId, number: u64) -> Result<Vec<RepoId>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        repos_on_board(&mut conn, org, number).await
    }

    async fn list_board_items(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        filter: BoardItemFilter,
        after: Option<&ItemCursor>,
        limit: usize,
    ) -> Result<Vec<BoardItem>> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        let board = one(&mut tx, org, number).await?;
        let (team, all) = scope(repos);
        let status = match filter {
            BoardItemFilter::Status(id) => Some(key(id)),
            _ => None,
        };
        let rows = sqlx::query(concat!(
            across_select!(),
            ", b.status_id FROM board_items b JOIN issues i ON i.repo = b.repo AND i.number = b.number
             WHERE b.board_id = $1 AND b.kind = 'issue' AND i.repo = ANY($3)
               AND (i.repo = ANY($2) OR i.visibility = 'public')
               AND ($4 OR b.status_id IS NOT DISTINCT FROM $5)
               AND ($6::timestamptz IS NULL OR i.created_at < $6
                    OR (i.created_at = $6 AND (i.repo > $7 OR (i.repo = $7 AND i.number < $8))))
             ORDER BY i.created_at DESC, i.repo, i.number DESC LIMIT $9"
        ))
        .bind(key(board.id))
        .bind(&team)
        .bind(&all)
        .bind(filter == BoardItemFilter::All)
        .bind(status)
        .bind(after.map(|c| c.at))
        .bind(after.map(|c| c.repo.as_str()))
        .bind(after.map(|c| key(c.number)))
        .bind(row_limit(limit))
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?;
        let issues = issues_across(&mut tx, &rows, repos).await?;
        tx.commit().await.map_err(db)?;
        issues
            .into_iter()
            .zip(&rows)
            .map(|((repo, issue), row)| {
                Ok(BoardItem {
                    repo,
                    issue,
                    status: status_id(row.get("status_id"))?,
                })
            })
            .collect()
    }

    async fn count_board_items(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
    ) -> Result<Vec<(Option<u64>, u64)>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let board = one(&mut conn, org, number).await?;
        let (team, all) = scope(repos);
        let rows = sqlx::query(
            "SELECT b.status_id, count(*) AS items
             FROM board_items b JOIN issues i ON i.repo = b.repo AND i.number = b.number
             WHERE b.board_id = $1 AND b.kind = 'issue' AND i.repo = ANY($3)
               AND (i.repo = ANY($2) OR i.visibility = 'public')
             GROUP BY b.status_id ORDER BY b.status_id NULLS FIRST",
        )
        .bind(key(board.id))
        .bind(&team)
        .bind(&all)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|row| {
                let items = stored(row.get::<i64, _>("items"), "items")?;
                Ok((status_id(row.get("status_id"))?, items))
            })
            .collect()
    }

    async fn issue_boards(
        &self,
        org: &AccountId,
        repo: &RepoId,
        issue: u64,
    ) -> Result<Vec<IssueBoard>> {
        let rows = sqlx::query(
            "SELECT b.number, b.title, s.id AS status_id, s.name AS status_name
             FROM board_items i JOIN boards b ON b.id = i.board_id
             LEFT JOIN board_statuses s ON s.id = i.status_id
             WHERE b.owner_account_id = $1 AND i.repo = $2 AND i.kind = 'issue' AND i.number = $3
             ORDER BY b.number",
        )
        .bind(org.as_str())
        .bind(repo.as_str())
        .bind(key(issue))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|row| {
                Ok(IssueBoard {
                    number: stored(row.get::<i64, _>("number"), "number")?,
                    title: row.get("title"),
                    status: status_column(row, "status_id", "status_name")?,
                })
            })
            .collect()
    }

    async fn board_item_events(
        &self,
        org: &AccountId,
        after: Option<u64>,
        limit: usize,
    ) -> Result<Vec<BoardItemEvent>> {
        let known: Vec<&str> = BoardItemEventKind::ALL.iter().map(|k| k.as_str()).collect();
        let sql = format!(
            "{}{}{}{}{}",
            "SELECT e.id, e.board_id, e.number, e.title, e.repo, e.item_number, e.kind, e.at, e.status_id,
                 e.status_name, e.from_id, e.from_name, ",
            name!("e", "actor"),
            " AS actor, ",
            name!("e", "acting_admin"),
            " AS acting_admin FROM board_item_events e
             WHERE e.owner_account_id = $1 AND e.id > $2 AND e.kind = ANY($3) AND e.item_kind = 'issue'
             ORDER BY e.id LIMIT $4",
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
            let Some(kind) = BoardItemEventKind::stored(row.get("kind")) else {
                continue;
            };
            events.push(BoardItemEvent {
                id: stored(row.get::<i64, _>("id"), "id")?,
                board_id: stored(row.get::<i64, _>("board_id"), "board_id")?,
                number: stored(row.get::<i64, _>("number"), "number")?,
                title: row.get("title"),
                repo: RepoId::new(row.get::<String, _>("repo")),
                issue: stored(row.get::<i64, _>("item_number"), "item_number")?,
                kind,
                actor: UserId::new(row.get::<String, _>("actor")),
                acting_admin: row
                    .get::<Option<String>, _>("acting_admin")
                    .map(UserId::new),
                at: row.get("at"),
                status: status_column(row, "status_id", "status_name")?,
                from: status_column(row, "from_id", "from_name")?,
            });
        }
        Ok(events)
    }
}
