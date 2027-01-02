//! The in-memory board store.

use super::board_items::item_event;
use super::board_views::Views;
use super::sprints::Sprints;
use super::*;
use crate::audit::Actor;
use crate::board::{
    BOARD_STATUSES_MAX, Board, BoardEdit, BoardEvent, BoardEventKind, BoardScope, BoardSettings,
    BoardSettingsEdit, BoardStatus, BoardStatusEdit, BoardStore, NewBoard, ORG_BOARDS_MAX,
    reordered,
};
use crate::board_item::{BoardItemEvent, BoardItemEventKind};
use crate::issue::CloseReason;
use crate::sprint::SprintEvent;
use crate::sync::Locked;
use crate::types::AccountId;

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ItemRow {
    pub(super) status: Option<u64>,
    /// The status it had before a closing one.
    pub(super) earlier: Option<u64>,
    /// The id of the planned or running sprint it is in.
    pub(super) sprint: Option<u64>,
    /// Its place in the board's manual order.
    pub(super) rank: u64,
}

/// The boards of one organization and their history.
#[derive(Default, Clone)]
pub(super) struct BoardBook {
    /// The last board number given.
    last_number: u64,
    pub(super) rows: BTreeMap<u64, Board>,
    events: Vec<BoardEvent>,
    /// Each issue on a board, by board number, repository and issue number.
    pub(super) items: BTreeMap<(u64, RepoId, u64), ItemRow>,
    pub(super) settings: BoardSettings,
    pub(super) item_events: Vec<BoardItemEvent>,
    /// By board number.
    pub(super) sprints: BTreeMap<u64, Sprints>,
    pub(super) sprint_events: Vec<SprintEvent>,
    /// By board number, in their order.
    pub(super) views: BTreeMap<u64, Views>,
}

impl BoardBook {
    pub(super) fn names_person(&self, is: impl Fn(&UserId) -> bool) -> bool {
        self.events
            .iter()
            .any(|e| is(&e.actor) || e.acting_admin.as_ref().is_some_and(&is))
            || self
                .item_events
                .iter()
                .any(|e| is(&e.actor) || e.acting_admin.as_ref().is_some_and(&is))
            || self
                .sprint_events
                .iter()
                .any(|e| is(&e.actor) || e.acting_admin.as_ref().is_some_and(&is))
    }

    /// Takes a deleted repository's issues off every board.
    pub(super) fn forget_repo(&mut self, repo: &RepoId) {
        self.items.retain(|(_, r, _), _| r != repo);
    }

    pub(super) fn rename_user(&mut self, old: &UserId, new: &UserId) {
        let swap = |u: &mut UserId| {
            if u == old {
                *u = new.clone();
            }
        };
        for e in &mut self.events {
            swap(&mut e.actor);
            e.acting_admin.iter_mut().for_each(swap);
        }
        for e in &mut self.item_events {
            swap(&mut e.actor);
            e.acting_admin.iter_mut().for_each(swap);
        }
        for e in &mut self.sprint_events {
            swap(&mut e.actor);
            e.acting_admin.iter_mut().for_each(swap);
        }
    }

    pub(super) fn row(&mut self, number: u64) -> Result<&mut Board> {
        self.rows
            .get_mut(&number)
            .ok_or(PynError::BoardNotFound(number))
    }
}

/// An event of `board` with nothing but who and when.
fn event(
    board: &Board,
    id: u64,
    kind: BoardEventKind,
    actor: Actor<'_>,
    at: DateTime<Utc>,
) -> BoardEvent {
    BoardEvent {
        id,
        board_id: board.id,
        number: board.number,
        kind,
        actor: actor.user.clone(),
        acting_admin: actor.acting_admin.cloned(),
        at,
        title: board.title.clone(),
        status: None,
        from: None,
        to: None,
        moved_to: None,
        order: Vec::new(),
    }
}

fn name_taken(board: &Board, name: &str, except: Option<u64>) -> Result<()> {
    let lower = name.to_lowercase();
    match board
        .statuses
        .iter()
        .any(|s| Some(s.id) != except && s.name.to_lowercase() == lower)
    {
        true => Err(PynError::BoardStatusExists(name.to_string())),
        false => Ok(()),
    }
}

fn status_at(board: &Board, id: u64) -> Result<usize> {
    board
        .statuses
        .iter()
        .position(|s| s.id == id)
        .ok_or(PynError::BoardStatusNotFound(id))
}

impl MemoryMetadataStore {
    /// Runs `write` on the organization's book with a source of new ids; nothing is kept when it fails.
    pub(super) fn board_write<T>(
        &self,
        org: &AccountId,
        write: impl FnOnce(&mut BoardBook, &mut u64) -> Result<T>,
    ) -> Result<T> {
        let mut st = self.state.locked();
        let mut ids = st.board_ids;
        let mut book = st.boards.get(org).cloned().unwrap_or_default();
        let out = write(&mut book, &mut ids)?;
        st.board_ids = ids;
        st.boards.insert(org.clone(), book);
        Ok(out)
    }
}

pub(super) fn take(ids: &mut u64) -> u64 {
    *ids += 1;
    *ids
}

#[async_trait]
impl BoardStore for MemoryMetadataStore {
    async fn create_board(
        &self,
        org: &AccountId,
        new: NewBoard,
        actor: Actor<'_>,
    ) -> Result<Option<Board>> {
        self.board_write(org, |book, ids| {
            if book.rows.len() >= ORG_BOARDS_MAX {
                return Err(PynError::InvalidRequest(format!(
                    "an organization keeps at most {ORG_BOARDS_MAX} boards"
                )));
            }
            book.last_number += 1;
            let board = Board {
                id: take(ids),
                number: book.last_number,
                title: new.title,
                description: new.description,
                scope: match new.team {
                    Some(_) => BoardScope::Teams,
                    None => BoardScope::Organization,
                },
                teams: new.team.into_iter().collect(),
                statuses: Vec::new(),
                created_at: new.now,
                updated_at: new.now,
            };
            let mut made = event(&board, take(ids), BoardEventKind::Created, actor, new.now);
            made.to = Some(board.description.clone());
            book.events.push(made);
            book.rows.insert(board.number, board.clone());
            Ok(Some(board))
        })
    }

    async fn board(&self, org: &AccountId, number: u64) -> Result<Board> {
        let st = self.state.locked();
        st.boards
            .get(org)
            .and_then(|b| b.rows.get(&number))
            .cloned()
            .ok_or(PynError::BoardNotFound(number))
    }

    async fn boards(&self, org: &AccountId) -> Result<Vec<Board>> {
        let st = self.state.locked();
        Ok(st
            .boards
            .get(org)
            .map(|b| b.rows.values().cloned().collect())
            .unwrap_or_default())
    }

    async fn edit_board(
        &self,
        org: &AccountId,
        number: u64,
        edit: BoardEdit,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<(Board, Board)> {
        self.board_write(org, |book, ids| {
            let row = book.row(number)?;
            let before = row.clone();
            if let Some(title) = edit.title {
                row.title = title;
            }
            if let Some(description) = edit.description {
                row.description = description;
            }
            if *row == before {
                return Ok((before.clone(), before));
            }
            row.updated_at = now;
            let after = row.clone();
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
                    let mut e = event(&after, take(ids), kind, actor, now);
                    (e.from, e.to) = (Some(from.clone()), Some(to.clone()));
                    book.events.push(e);
                }
            }
            Ok((before, after))
        })
    }

    async fn delete_board(
        &self,
        org: &AccountId,
        number: u64,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<Board> {
        self.board_write(org, |book, ids| {
            let gone = book
                .rows
                .remove(&number)
                .ok_or(PynError::BoardNotFound(number))?;
            book.items.retain(|(board, _, _), _| *board != number);
            book.sprints.remove(&number);
            book.views.remove(&number);
            let mut e = event(&gone, take(ids), BoardEventKind::Deleted, actor, now);
            e.from = Some(gone.description.clone());
            book.events.push(e);
            Ok(gone)
        })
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
        self.board_write(org, |book, ids| {
            let row = book.row(number)?;
            name_taken(row, name, None)?;
            if row.statuses.len() >= BOARD_STATUSES_MAX {
                return Err(PynError::InvalidRequest(format!(
                    "a board has at most {BOARD_STATUSES_MAX} statuses"
                )));
            }
            let status = BoardStatus {
                id: take(ids),
                name: name.to_string(),
                closes_as,
            };
            row.statuses.push(status.clone());
            row.updated_at = now;
            let after = row.clone();
            let mut e = event(&after, take(ids), BoardEventKind::StatusAdded, actor, now);
            (e.to, e.status) = (Some(status.name.clone()), Some(status.named()));
            book.events.push(e);
            if let Some(reason) = closes_as {
                let mut e = event(
                    &after,
                    take(ids),
                    BoardEventKind::StatusClosesAs,
                    actor,
                    now,
                );
                (e.to, e.status) = (Some(reason.as_str().to_string()), Some(status.named()));
                book.events.push(e);
            }
            Ok(after)
        })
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
        self.board_write(org, |book, ids| {
            let row = book.row(number)?;
            let at = status_at(row, status)?;
            if let Some(name) = &edit.name {
                name_taken(row, name, Some(status))?;
            }
            let Some(held) = row.statuses.get_mut(at) else {
                return Err(PynError::BoardStatusNotFound(status));
            };
            let before = held.clone();
            if let Some(name) = edit.name {
                held.name = name;
            }
            if let Some(closes_as) = edit.closes_as {
                held.closes_as = closes_as;
            }
            let next = held.clone();
            if next == before {
                return Ok((before, row.clone()));
            }
            row.updated_at = now;
            let after = row.clone();
            let reason = |r: Option<CloseReason>| r.map(|r| r.as_str().to_string());
            let changes = [
                (
                    BoardEventKind::StatusRenamed,
                    Some(before.name.clone()),
                    Some(next.name.clone()),
                ),
                (
                    BoardEventKind::StatusClosesAs,
                    reason(before.closes_as),
                    reason(next.closes_as),
                ),
            ];
            for (kind, from, to) in changes {
                if from != to {
                    let mut e = event(&after, take(ids), kind, actor, now);
                    (e.from, e.to, e.status) = (from, to, Some(next.named()));
                    book.events.push(e);
                }
            }
            Ok((before, after))
        })
    }

    async fn board_settings(&self, org: &AccountId) -> Result<BoardSettings> {
        let st = self.state.locked();
        Ok(st.boards.get(org).map(|b| b.settings).unwrap_or_default())
    }

    async fn set_board_settings(
        &self,
        org: &AccountId,
        edit: BoardSettingsEdit,
    ) -> Result<(BoardSettings, BoardSettings)> {
        self.board_write(org, |book, _| {
            let before = book.settings;
            book.settings = edit.applied(before);
            Ok((before, book.settings))
        })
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
        self.board_write(org, |book, ids| {
            let row = book.row(number)?;
            let at = status_at(row, status)?;
            let moved_to = match move_to {
                Some(to) if to == status => return Err(same_status()),
                Some(to) => row.statuses.get(status_at(row, to)?).cloned(),
                None => None,
            };
            let gone = row.statuses.remove(at);
            row.updated_at = now;
            let after = row.clone();
            let closing =
                |s: &Option<BoardStatus>| s.as_ref().is_some_and(|s| s.closes_as.is_some());
            let keeps = gone.closes_as.is_some() && closing(&moved_to);
            for ((_, repo, issue), held) in book
                .items
                .iter_mut()
                .filter(|((board, _, _), held)| *board == number && held.status == Some(status))
            {
                held.status = move_to;
                held.earlier = held.earlier.filter(|_| keeps);
                book.item_events.push(item_event(
                    &after,
                    take(ids),
                    repo,
                    *issue,
                    BoardItemEventKind::Changed,
                    actor,
                    now,
                    moved_to.as_ref().map(BoardStatus::named),
                    Some(gone.named()),
                ));
            }
            let mut e = event(&after, take(ids), BoardEventKind::StatusRemoved, actor, now);
            (e.from, e.status, e.moved_to) = (
                Some(gone.name.clone()),
                Some(gone.named()),
                moved_to.as_ref().map(BoardStatus::named),
            );
            book.events.push(e);
            Ok((gone, after))
        })
    }

    async fn reorder_board_statuses(
        &self,
        org: &AccountId,
        number: u64,
        order: &[u64],
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<(bool, Board)> {
        self.board_write(org, |book, ids| {
            let row = book.row(number)?;
            let next = reordered(&row.statuses, order)?;
            if next == row.statuses {
                return Ok((false, row.clone()));
            }
            row.statuses = next.clone();
            row.updated_at = now;
            let after = row.clone();
            let mut e = event(
                &after,
                take(ids),
                BoardEventKind::StatusesReordered,
                actor,
                now,
            );
            e.order = next.iter().map(BoardStatus::named).collect();
            book.events.push(e);
            Ok((true, after))
        })
    }

    async fn board_events(
        &self,
        org: &AccountId,
        after: Option<u64>,
        limit: usize,
    ) -> Result<Vec<BoardEvent>> {
        let st = self.state.locked();
        Ok(st
            .boards
            .get(org)
            .map(|b| {
                b.events
                    .iter()
                    .filter(|e| after.is_none_or(|a| e.id > a))
                    .take(limit)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default())
    }
}

/// A removed status cannot take its own items.
fn same_status() -> PynError {
    PynError::InvalidRequest("move the items to another status or to none".into())
}
