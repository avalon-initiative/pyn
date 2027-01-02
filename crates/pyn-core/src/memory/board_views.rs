//! The in-memory saved view store.

use super::boards::take;
use super::*;
use crate::board_view::{
    BOARD_VIEWS_MAX, SavedView, ViewEdit, ViewSettings, ViewStore, check_view_order,
};
use crate::types::AccountId;

/// A board's views, in their order.
pub(super) type Views = Vec<SavedView>;

#[async_trait]
impl ViewStore for MemoryMetadataStore {
    async fn views(&self, org: &AccountId, number: u64) -> Result<Vec<SavedView>> {
        self.board_write(org, |book, _| {
            book.row(number)?;
            Ok(book.views.get(&number).cloned().unwrap_or_default())
        })
    }

    async fn create_view(
        &self,
        org: &AccountId,
        number: u64,
        name: &str,
        settings: ViewSettings,
        now: DateTime<Utc>,
    ) -> Result<SavedView> {
        self.board_write(org, |book, ids| {
            book.row(number)?;
            let views = book.views.entry(number).or_default();
            if views.len() >= BOARD_VIEWS_MAX {
                return Err(PynError::InvalidRequest(format!(
                    "a board has at most {BOARD_VIEWS_MAX} views"
                )));
            }
            let view = SavedView {
                id: take(ids),
                name: name.to_string(),
                settings,
                version: 1,
                created_at: now,
                updated_at: now,
            };
            views.push(view.clone());
            Ok(view)
        })
    }

    async fn edit_view(
        &self,
        org: &AccountId,
        number: u64,
        view: u64,
        version: u64,
        edit: ViewEdit,
        now: DateTime<Utc>,
    ) -> Result<(SavedView, SavedView)> {
        self.board_write(org, |book, _| {
            book.row(number)?;
            let views = book.views.entry(number).or_default();
            let held = views.iter_mut().find(|v| v.id == view);
            let held = held.ok_or(PynError::BoardViewNotFound(view))?;
            if held.version != version {
                return Err(PynError::BoardViewStale(view));
            }
            let before = held.clone();
            let mut edit = edit;
            let counts = edit.counts_unchanged;
            let name = edit.name.take().unwrap_or_else(|| before.name.clone());
            let settings = edit.applied(&before.settings);
            if counts || name != before.name || settings != before.settings {
                (held.name, held.settings) = (name, settings);
                held.version += 1;
                held.updated_at = now;
            }
            Ok((before, held.clone()))
        })
    }

    async fn delete_view(&self, org: &AccountId, number: u64, view: u64) -> Result<SavedView> {
        self.board_write(org, |book, _| {
            book.row(number)?;
            let views = book.views.entry(number).or_default();
            let found = views.iter().position(|v| v.id == view);
            Ok(views.remove(found.ok_or(PynError::BoardViewNotFound(view))?))
        })
    }

    async fn reorder_views(
        &self,
        org: &AccountId,
        number: u64,
        order: &[u64],
    ) -> Result<(bool, Vec<SavedView>)> {
        self.board_write(org, |book, _| {
            book.row(number)?;
            let views = book.views.entry(number).or_default();
            let held: Vec<u64> = views.iter().map(|v| v.id).collect();
            check_view_order(&held, order)?;
            views.sort_by_key(|v| order.iter().position(|id| *id == v.id));
            Ok((held != order, views.clone()))
        })
    }
}
