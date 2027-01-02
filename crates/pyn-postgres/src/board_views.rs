//! Saved board views in PostgreSQL.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use pyn_core::board_view::{
    BOARD_VIEWS_MAX, SavedView, ViewEdit, ViewLayout, ViewSettings, ViewStore, check_view_order,
};
use pyn_core::{AccountId, PynError, Result};
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};

use super::{PgMetadataStore, db};
use crate::newer_values::known;
use crate::num::{key, stored};

fn view_from(row: &PgRow) -> Result<SavedView> {
    let layout = known::<ViewLayout>("view layout", row.get("layout"), "table");
    Ok(SavedView {
        id: stored(row.get::<i64, _>("id"), "id")?,
        name: row.get("name"),
        settings: ViewSettings {
            layout: layout.unwrap_or_default(),
            filter: row.get("filter"),
            sort: row.get("sort"),
            group: row.get("group_by"),
            slice: row.get("slice_by"),
            hidden_fields: row.get("hidden_fields"),
            column_order: row.get("column_order"),
        },
        version: stored(row.get::<i64, _>("version"), "version")?,
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    })
}

async fn load(conn: &mut PgConnection, board: u64) -> Result<Vec<SavedView>> {
    let rows = sqlx::query(
        "SELECT id, name, layout, filter, sort, group_by, slice_by, hidden_fields, column_order, version,
             created_at, updated_at
         FROM board_views WHERE board_id = $1 ORDER BY position, id",
    )
    .bind(key(board))
    .fetch_all(conn)
    .await
    .map_err(db)?;
    rows.iter().map(view_from).collect()
}

fn find(views: Vec<SavedView>, view: u64) -> Result<SavedView> {
    let found = views.into_iter().find(|v| v.id == view);
    found.ok_or(PynError::BoardViewNotFound(view))
}

#[async_trait]
impl ViewStore for PgMetadataStore {
    async fn views(&self, org: &AccountId, number: u64) -> Result<Vec<SavedView>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let board = crate::boards::one(&mut conn, org, number).await?;
        load(&mut conn, board.id).await
    }

    async fn create_view(
        &self,
        org: &AccountId,
        number: u64,
        name: &str,
        settings: ViewSettings,
        now: DateTime<Utc>,
    ) -> Result<SavedView> {
        let (mut tx, board) = self.write_board(org, number).await?;
        if load(&mut tx, board.id).await?.len() >= BOARD_VIEWS_MAX {
            return Err(PynError::InvalidRequest(format!(
                "a board has at most {BOARD_VIEWS_MAX} views"
            )));
        }
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO board_views (board_id, position, name, layout, filter, sort, group_by, slice_by,
                 hidden_fields, column_order, version, created_at, updated_at)
             VALUES ($1, (SELECT COALESCE(max(position), 0) + 1 FROM board_views WHERE board_id = $1),
                 $2, $3, $4, $5, $6, $7, $8, $9, 1, $10, $10) RETURNING id",
        )
        .bind(key(board.id))
        .bind(name)
        .bind(settings.layout.as_str())
        .bind(&settings.filter)
        .bind(&settings.sort)
        .bind(&settings.group)
        .bind(&settings.slice)
        .bind(&settings.hidden_fields)
        .bind(&settings.column_order)
        .bind(now)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let made = find(load(&mut tx, board.id).await?, stored(id, "id")?)?;
        tx.commit().await.map_err(db)?;
        Ok(made)
    }

    async fn edit_view(
        &self,
        org: &AccountId,
        number: u64,
        view: u64,
        version: u64,
        mut edit: ViewEdit,
        now: DateTime<Utc>,
    ) -> Result<(SavedView, SavedView)> {
        let (mut tx, board) = self.write_board(org, number).await?;
        let before = find(load(&mut tx, board.id).await?, view)?;
        if before.version != version {
            return Err(PynError::BoardViewStale(view));
        }
        let counts = edit.counts_unchanged;
        let name = edit.name.take().unwrap_or_else(|| before.name.clone());
        let settings = edit.applied(&before.settings);
        if !counts && name == before.name && settings == before.settings {
            return Ok((before.clone(), before));
        }
        sqlx::query(
            "UPDATE board_views SET name = $2, layout = $3, filter = $4, sort = $5, group_by = $6, slice_by = $7,
                 hidden_fields = $8, column_order = $9, version = version + 1, updated_at = $10
             WHERE id = $1",
        )
        .bind(key(view))
        .bind(&name)
        .bind(settings.layout.as_str())
        .bind(&settings.filter)
        .bind(&settings.sort)
        .bind(&settings.group)
        .bind(&settings.slice)
        .bind(&settings.hidden_fields)
        .bind(&settings.column_order)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let after = find(load(&mut tx, board.id).await?, view)?;
        tx.commit().await.map_err(db)?;
        Ok((before, after))
    }

    async fn delete_view(&self, org: &AccountId, number: u64, view: u64) -> Result<SavedView> {
        let (mut tx, board) = self.write_board(org, number).await?;
        let gone = find(load(&mut tx, board.id).await?, view)?;
        sqlx::query("DELETE FROM board_views WHERE id = $1")
            .bind(key(view))
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        tx.commit().await.map_err(db)?;
        Ok(gone)
    }

    async fn reorder_views(
        &self,
        org: &AccountId,
        number: u64,
        order: &[u64],
    ) -> Result<(bool, Vec<SavedView>)> {
        let (mut tx, board) = self.write_board(org, number).await?;
        let held: Vec<u64> = load(&mut tx, board.id)
            .await?
            .iter()
            .map(|v| v.id)
            .collect();
        check_view_order(&held, order)?;
        let ids: Vec<i64> = order.iter().map(|id| key(*id)).collect();
        sqlx::query(
            "UPDATE board_views SET position = array_position($2::bigint[], id) WHERE board_id = $1",
        )
        .bind(key(board.id))
        .bind(&ids)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let views = load(&mut tx, board.id).await?;
        tx.commit().await.map_err(db)?;
        Ok((held != order, views))
    }
}
