//! Board items in PostgreSQL. Writes take the repository, then the organization, then its boards.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use pyn_core::board::{Board, BoardStatus};
use pyn_core::board_item::{
    BoardItem, BoardItemEvent, BoardItemEventKind, BoardItemPage, BoardItemStore, IssueBoard,
    ItemNarrow, SprintClose, SprintRef, SprintScope,
};
use pyn_core::board_query::{GroupCount, GroupKey, ItemPlace, ItemQuery, ItemRef};
use pyn_core::issue::{CloseReason, Issue, IssueRepos, IssueState, IssueStateChange, IssueViewer};
use pyn_core::paging::ItemCursor;
use pyn_core::{AccountId, Actor, PynError, RepoId, Result, UserId};
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, PgConnection, Postgres, Row, Transaction};

use super::{PgMetadataStore, db, hold_repo};
use crate::board_query;
use crate::boards::{hold_boards, one, status_column, status_of};
use crate::issues::{
    across_select, assignee_name, bound_search, change_state, hold_org, issues_across, locked,
    name, not_retaken, scope, search_error,
};
use crate::num::{key, row_limit, stored};

/// `held`: the board's issues of a sprint scope (`$10`, `$11`, or as named), a completed one's from history.
macro_rules! held_items {
    () => {
        held_items!("$10", "$11")
    };
    ($scope:literal, $sprint:literal) => {
        concat!(
            "WITH held AS (
                SELECT b.repo, b.number, b.status_id, s.number AS sprint, NULL::boolean AS carried, b.rank,
                    NULL::text AS status_name, NULL::text AS state, NULL::text AS reason,
                    NULL::timestamptz AS closed
                FROM board_items b LEFT JOIN sprints s ON s.id = b.sprint_id
                WHERE b.board_id = $1 AND b.kind = 'issue'
                  AND (", $scope, " = 'all' OR (", $scope, " = 'backlog' AND b.sprint_id IS NULL)
                       OR (", $scope, " = 'open' AND b.sprint_id = ", $sprint, "))
                UNION ALL
                SELECT e.repo, e.item_number, e.status_id, s.number, e.kind = 'sprint_carried', b.rank,
                    e.status_name, CASE e.kind WHEN 'sprint_finished' THEN 'closed' ELSE 'open' END,
                    e.state_reason, e.closed_at
                FROM board_item_events e
                LEFT JOIN board_items b ON b.board_id = e.board_id AND b.repo = e.repo
                    AND b.kind = e.item_kind AND b.number = e.item_number
                LEFT JOIN sprints s ON s.id = b.sprint_id
                WHERE ", $scope, " = 'completed' AND e.board_id = $1 AND e.from_sprint_id = ", $sprint, "
                  AND e.item_kind = 'issue' AND e.kind IN ('sprint_finished', 'sprint_carried'))
             "
        )
    };
}

pub(crate) use held_items;

/// The scope and sprint id `held_items` takes.
pub(crate) fn scoped(sprint: SprintScope) -> (&'static str, Option<i64>) {
    match sprint {
        SprintScope::All => ("all", None),
        SprintScope::Backlog => ("backlog", None),
        SprintScope::Open(id) => ("open", Some(key(id))),
        SprintScope::Completed(id) => ("completed", Some(key(id))),
        SprintScope::Nothing => ("nothing", None),
    }
}

fn sprint_column(row: &PgRow, id: &str, number: &str, title: &str) -> Result<Option<SprintRef>> {
    let Some(found) = row.get::<Option<i64>, _>(id) else {
        return Ok(None);
    };
    Ok(Some(SprintRef {
        id: stored(found, "sprint id")?,
        number: stored(
            row.get::<Option<i64>, _>(number).unwrap_or_default(),
            "sprint number",
        )?,
        title: row.get::<Option<String>, _>(title).unwrap_or_default(),
    }))
}

/// Records that the issue left the sprint it is in on the board, if it is in one.
async fn leave_sprint(
    tx: &mut Transaction<'_, Postgres>,
    org: &AccountId,
    board: &Board,
    (repo, issue): (&RepoId, u64),
    actor: Actor<'_>,
    at: DateTime<Utc>,
) -> Result<()> {
    let found = sqlx::query(
        "SELECT s.id, s.number, s.title FROM board_items i JOIN sprints s ON s.id = i.sprint_id
         WHERE i.board_id = $1 AND i.repo = $2 AND i.kind = 'issue' AND i.number = $3",
    )
    .bind(key(board.id))
    .bind(repo.as_str())
    .bind(key(issue))
    .fetch_optional(&mut **tx)
    .await
    .map_err(db)?;
    let Some(row) = found else { return Ok(()) };
    let Some(left) = sprint_column(&row, "id", "number", "title")? else {
        return Ok(());
    };
    let kind = BoardItemEventKind::SprintRemoved;
    let item = (repo, issue);
    record_sprint(tx, org, board, item, kind, actor, at, None, Some(&left)).await
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn record_sprint(
    tx: &mut Transaction<'_, Postgres>,
    org: &AccountId,
    board: &Board,
    (repo, issue): (&RepoId, u64),
    kind: BoardItemEventKind,
    actor: Actor<'_>,
    at: DateTime<Utc>,
    sprint: Option<&SprintRef>,
    from: Option<&SprintRef>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO board_item_events (owner_account_id, board_id, number, title, repo, item_kind, item_number,
             kind, actor, actor_account_id, acting_admin, acting_admin_account_id, at, sprint_id, sprint_number,
             sprint_title, from_sprint_id, from_sprint_number, from_sprint_title)
         VALUES ($1, $2, $3, $4, $5, 'issue', $6, $7, $8, (SELECT account_id FROM users WHERE id = $8),
             $9, (SELECT account_id FROM users WHERE id = $9), $10, $11, $12, $13, $14, $15, $16)",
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
    .bind(sprint.map(|s| key(s.id)))
    .bind(sprint.map(|s| key(s.number)))
    .bind(sprint.map(|s| s.title.as_str()))
    .bind(from.map(|s| key(s.id)))
    .bind(from.map(|s| key(s.number)))
    .bind(from.map(|s| s.title.as_str()))
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    Ok(())
}

impl PgMetadataStore {
    /// A transaction holding the item's repository, the issue `viewer` sees and then the organization's boards, with
    /// board `number`.
    pub(crate) async fn write_item(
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

pub(crate) fn status_id(found: Option<i64>) -> Result<Option<u64>> {
    found.map(|id| stored(id, "status_id")).transpose()
}

fn close_column(row: &PgRow, reason: &str, at: &str) -> SprintClose {
    SprintClose {
        reason: row
            .get::<Option<String>, _>(reason)
            .and_then(|r| CloseReason::stored(&r)),
        at: row.get(at),
    }
}

/// The rows of a page as items.
async fn items_from(
    conn: &mut PgConnection,
    rows: &[PgRow],
    repos: &IssueRepos,
) -> Result<Vec<BoardItem>> {
    let issues = issues_across(conn, rows, repos).await?;
    issues
        .into_iter()
        .zip(rows)
        .map(|((repo, issue), row)| {
            let mut item = BoardItem {
                repo,
                issue,
                status: status_id(row.get("status_id"))?,
                sprint: row
                    .get::<Option<i64>, _>("sprint")
                    .map(|n| stored(n, "number"))
                    .transpose()?,
                carried_over: None,
                status_name: row.get("status_name"),
            };
            if let Some(carried) = row.get::<Option<bool>, _>("carried") {
                let close = close_column(row, "reason", "closed");
                item.as_recorded((!carried).then_some(close));
            }
            Ok(item)
        })
        .collect()
}

/// Puts the locked issue on the board, or moves it, with `status`; true when it reopened it.
#[allow(clippy::too_many_arguments)]
async fn put_item(
    tx: &mut Transaction<'_, Postgres>,
    org: &AccountId,
    board: &Board,
    repo: &RepoId,
    found: &Issue,
    status: Option<u64>,
    actor: Actor<'_>,
    now: DateTime<Utc>,
) -> Result<bool> {
    let issue = found.number;
    let to = status.map(|id| status_of(board, id)).transpose()?;
    let held = sqlx::query(
        "SELECT status_id, earlier_status_id FROM board_items
         WHERE board_id = $1 AND repo = $2 AND kind = 'issue' AND number = $3",
    )
    .bind(key(board.id))
    .bind(repo.as_str())
    .bind(key(issue))
    .fetch_optional(&mut **tx)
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
    let old = old_id.map(|id| status_of(board, id)).transpose()?;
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
    .execute(&mut **tx)
    .await
    .map_err(db)?;
    let kind = match held {
        None => BoardItemEventKind::Added,
        Some(_) => BoardItemEventKind::Changed,
    };
    let item = (repo, issue);
    record(tx, org, board, item, kind, actor, now, to, old).await?;
    let moves: bool = sqlx::query_scalar(
        "SELECT move_changes_state FROM board_numbers WHERE owner_account_id = $1",
    )
    .bind(org.as_str())
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    let change = match (moves, reason) {
        (true, Some(reason)) => Some(IssueStateChange::Close(reason)),
        (true, None) if was_closing => Some(IssueStateChange::Reopen),
        _ => None,
    };
    let mut reopened = false;
    if let Some(change) = change {
        let changed = change_state(tx, repo, found, change, actor, now).await?;
        reopened = changed && change == IssueStateChange::Reopen;
    }
    Ok(reopened)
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
        let reopened = put_item(&mut tx, org, &board, repo, &found, status, actor, now).await?;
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
        leave_sprint(&mut tx, org, &board, (repo, issue), actor, now).await?;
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

    async fn board_item_sprint(
        &self,
        org: &AccountId,
        number: u64,
        repo: &RepoId,
        issue: u64,
    ) -> Result<Option<u64>> {
        let found: Option<i64> = sqlx::query_scalar(
            "SELECT s.number FROM board_items i JOIN boards b ON b.id = i.board_id
             JOIN sprints s ON s.id = i.sprint_id
             WHERE b.owner_account_id = $1 AND b.number = $2 AND i.repo = $3 AND i.kind = 'issue' AND i.number = $4",
        )
        .bind(org.as_str())
        .bind(key(number))
        .bind(repo.as_str())
        .bind(key(issue))
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?;
        found.map(|n| stored(n, "number")).transpose()
    }

    async fn board_item_repos(&self, org: &AccountId, number: u64) -> Result<Vec<RepoId>> {
        let found: Vec<String> = sqlx::query_scalar(
            "SELECT i.repo COLLATE \"C\" AS repo FROM board_items i JOIN boards b ON b.id = i.board_id
             WHERE b.owner_account_id = $1 AND b.number = $2
             UNION
             SELECT e.repo COLLATE \"C\" FROM board_item_events e
             JOIN boards b ON b.id = e.board_id
             WHERE b.owner_account_id = $1 AND b.number = $2 AND e.from_sprint_id IS NOT NULL
               AND e.kind IN ('sprint_finished', 'sprint_carried')
             ORDER BY 1",
        )
        .bind(org.as_str())
        .bind(key(number))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        Ok(found.into_iter().map(RepoId::new).collect())
    }

    async fn list_board_items(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        query: &ItemQuery,
        after: Option<&str>,
        limit: usize,
    ) -> Result<BoardItemPage> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        let board = one(&mut tx, org, number).await?;
        let cursor_key: Vec<u8> = sqlx::query_scalar("SELECT cursor_key FROM boards WHERE id = $1")
            .bind(key(board.id))
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
        let cursor_key: [u8; 32] = cursor_key
            .try_into()
            .map_err(|_| PynError::Storage("a board's cursor key is not 32 bytes".into()))?;
        let after = after
            .map(|c| ItemPlace::open(c, &cursor_key, board.id, query.sort))
            .transpose()?;
        let searching = board_query::searches(query);
        if searching {
            bound_search(&mut tx).await?;
        }
        let found = board_query::page_rows(
            &mut tx,
            &board,
            repos,
            query,
            after.as_ref(),
            limit.saturating_add(1),
        );
        let mut rows = found.await.map_err(|e| search_error(e, searching))?;
        let more = rows.len() > limit;
        rows.truncate(limit);
        let next_after = rows
            .last()
            .filter(|_| more)
            .map(|row| board_query::place(row)?.seal(&cursor_key, board.id, query.sort))
            .transpose()?;
        let items = items_from(&mut tx, &rows, repos).await?;
        tx.commit().await.map_err(db)?;
        Ok(BoardItemPage { items, next_after })
    }

    async fn move_board_item(
        &self,
        org: &AccountId,
        number: u64,
        repo: &RepoId,
        issue: u64,
        status: Option<Option<u64>>,
        after: Option<&ItemRef>,
        viewer: IssueViewer,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        let (mut tx, found, board) = self.write_move(org, number, repo, issue, viewer).await?;
        let rank = "SELECT rank FROM board_items
             WHERE board_id = $1 AND repo = $2 AND kind = 'issue' AND number = $3";
        let not_on = || PynError::InvalidRequest("the issue is not on the board".into());
        let on: Option<i64> = sqlx::query_scalar(rank)
            .bind(key(board.id))
            .bind(repo.as_str())
            .bind(key(issue))
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?;
        on.ok_or_else(not_on)?;
        let behind: i64 = match after {
            None => 0,
            Some(a) => sqlx::query_scalar(rank)
                .bind(key(board.id))
                .bind(a.repo.as_str())
                .bind(key(a.number))
                .fetch_optional(&mut *tx)
                .await
                .map_err(db)?
                .ok_or_else(not_on)?,
        };
        let mut reopened = false;
        if let Some(status) = status {
            reopened = put_item(&mut tx, org, &board, repo, &found, status, actor, now).await?;
        }
        if !after.is_some_and(|a| a.repo == *repo && a.number == issue) {
            // The items between take each other's ranks, so no new rank is made.
            sqlx::query(
                "WITH placed AS (
                    SELECT repo, kind, number, row_number() OVER (ORDER BY
                        CASE WHEN moved THEN $4 ELSE rank END, moved) AS place
                    FROM (SELECT *, repo = $2 AND kind = 'issue' AND number = $3 AS moved
                          FROM board_items WHERE board_id = $1) x),
                 ranks AS (SELECT rank, row_number() OVER (ORDER BY rank) AS place
                           FROM board_items WHERE board_id = $1)
                 UPDATE board_items b SET rank = r.rank FROM placed p JOIN ranks r USING (place)
                 WHERE b.board_id = $1 AND b.repo = p.repo AND b.kind = p.kind AND b.number = p.number
                   AND b.rank <> r.rank",
            )
            .bind(key(board.id))
            .bind(repo.as_str())
            .bind(key(issue))
            .bind(behind)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        }
        tx.commit().await.map_err(db)?;
        Ok(reopened)
    }

    async fn list_sprint_items(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        sprint: SprintScope,
        narrow: ItemNarrow<'_>,
        after: Option<&ItemCursor>,
        limit: usize,
    ) -> Result<Vec<BoardItem>> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        let board = one(&mut tx, org, number).await?;
        let (team, all) = scope(repos);
        let (scope_name, sprint_id) = scoped(sprint);
        let rows = sqlx::query(concat!(
            held_items!(),
            across_select!(),
            ", b.status_id, b.sprint, b.carried, b.status_name, b.reason, b.closed FROM held b
             JOIN issues i ON i.repo = b.repo AND i.number = b.number
             WHERE i.repo = ANY($3) AND (i.repo = ANY($2) OR i.visibility = 'public')
               AND ($4::timestamptz IS NULL OR i.created_at < $4
                    OR (i.created_at = $4 AND (i.repo > $5 OR (i.repo = $5 AND i.number < $6))))
               AND ($7::text IS NULL OR COALESCE(b.state, i.state) = $7)
               AND ($8::text IS NULL OR EXISTS (SELECT 1 FROM item_assignees a
                    WHERE a.repo = i.repo AND a.kind = 'issue' AND a.number = i.number AND ",
            assignee_name!(),
            " = $8",
            not_retaken!("a.account_id", "$8"),
            "))
             ORDER BY i.created_at DESC, i.repo, i.number DESC LIMIT $9"
        ))
        .bind(key(board.id))
        .bind(&team)
        .bind(&all)
        .bind(after.map(|c| c.at))
        .bind(after.map(|c| c.repo.as_str()))
        .bind(after.map(|c| key(c.number)))
        .bind(narrow.state.map(IssueState::as_str))
        .bind(narrow.assignee.map(UserId::as_str))
        .bind(row_limit(limit))
        .bind(scope_name)
        .bind(sprint_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?;
        let found = items_from(&mut tx, &rows, repos).await?;
        tx.commit().await.map_err(db)?;
        Ok(found)
    }

    async fn sprints_with_items(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        narrow: ItemNarrow<'_>,
    ) -> Result<Vec<u64>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let board = one(&mut conn, org, number).await?;
        let (team, all) = scope(repos);
        let found: Vec<i64> = sqlx::query_scalar(concat!(
            "WITH held AS (
                SELECT sprint_id AS sprint, repo, number, NULL::text AS state FROM board_items
                WHERE board_id = $1 AND kind = 'issue' AND sprint_id IS NOT NULL
                UNION ALL
                SELECT from_sprint_id, repo, item_number,
                    CASE kind WHEN 'sprint_finished' THEN 'closed' ELSE 'open' END FROM board_item_events
                WHERE board_id = $1 AND item_kind = 'issue' AND from_sprint_id IS NOT NULL
                  AND kind IN ('sprint_finished', 'sprint_carried'))
             SELECT DISTINCT h.sprint FROM held h
             JOIN issues i ON i.repo = h.repo AND i.number = h.number
             WHERE i.repo = ANY($3) AND (i.repo = ANY($2) OR i.visibility = 'public')
               AND ($4::text IS NULL OR COALESCE(h.state, i.state) = $4)
               AND ($5::text IS NULL OR EXISTS (SELECT 1 FROM item_assignees a
                    WHERE a.repo = i.repo AND a.kind = 'issue' AND a.number = i.number AND ",
            assignee_name!(),
            " = $5",
            not_retaken!("a.account_id", "$5"),
            "))"
        ))
        .bind(key(board.id))
        .bind(&team)
        .bind(&all)
        .bind(narrow.state.map(IssueState::as_str))
        .bind(narrow.assignee.map(UserId::as_str))
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
        found
            .into_iter()
            .map(|id| stored(id, "sprint_id"))
            .collect()
    }

    async fn count_board_items(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        query: &ItemQuery,
    ) -> Result<Vec<(Option<u64>, u64)>> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        let board = one(&mut tx, org, number).await?;
        let searching = board_query::searches(query);
        if searching {
            bound_search(&mut tx).await?;
        }
        let rows = board_query::status_counts(&mut tx, &board, repos, query)
            .await
            .map_err(|e| search_error(e, searching))?;
        tx.commit().await.map_err(db)?;
        rows.iter().map(board_query::status_count).collect()
    }

    async fn group_board_items(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        query: &ItemQuery,
        group: GroupKey,
    ) -> Result<Vec<GroupCount>> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        let board = one(&mut tx, org, number).await?;
        let searching = board_query::searches(query);
        if searching {
            bound_search(&mut tx).await?;
        }
        let rows = board_query::group_counts(&mut tx, &board, repos, query, group)
            .await
            .map_err(|e| search_error(e, searching))?;
        tx.commit().await.map_err(db)?;
        rows.iter().map(board_query::group_count).collect()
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
                 e.status_name, e.from_id, e.from_name, e.sprint_id, e.sprint_number, e.sprint_title,
                 e.from_sprint_id, e.from_sprint_number, e.from_sprint_title, e.state_reason, e.closed_at, ",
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
                sprint: sprint_column(row, "sprint_id", "sprint_number", "sprint_title")?,
                from_sprint: sprint_column(
                    row,
                    "from_sprint_id",
                    "from_sprint_number",
                    "from_sprint_title",
                )?,
                closed: (kind == BoardItemEventKind::SprintFinished)
                    .then(|| close_column(row, "state_reason", "closed_at")),
            });
        }
        Ok(events)
    }
}
