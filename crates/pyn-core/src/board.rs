//! Organization boards and the statuses their teams define (docs/concepts/boards.md).

use async_trait::async_trait;
use chrono::{DateTime, Utc};

use crate::audit::Actor;
use crate::board_item::BoardItemStore;
use crate::board_view::ViewStore;
use crate::issue::CloseReason;
use crate::sprint::SprintStore;
use crate::types::{AccountId, TeamId, UserId};
use crate::{PynError, Result};

/// Boards an organization keeps at most.
pub const ORG_BOARDS_MAX: usize = 100;
/// Statuses a board has at most.
pub const BOARD_STATUSES_MAX: usize = 50;
/// Characters in a board title.
pub const BOARD_TITLE_MAX: usize = 256;
/// Bytes in a board description.
pub const BOARD_DESCRIPTION_MAX: usize = 4096;
/// Characters in a status name.
pub const BOARD_STATUS_NAME_MAX: usize = 64;

/// Who a board is for; a team board whose team is deleted stays `Teams`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardScope {
    Organization,
    Teams,
}

impl BoardScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Organization => "organization",
            Self::Teams => "teams",
        }
    }

    /// An unknown scope reads as `Teams`, which only owners manage unless a team is named.
    pub fn stored(s: &str) -> Self {
        match s {
            "organization" => Self::Organization,
            _ => Self::Teams,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardStatus {
    /// Never given twice; kept through renames and reorders.
    pub id: u64,
    pub name: String,
    /// Moving an item here closes its issue with this reason; history leaves it out.
    pub closes_as: Option<CloseReason>,
}

impl BoardStatus {
    /// As history keeps it.
    pub fn named(&self) -> Self {
        Self {
            closes_as: None,
            ..self.clone()
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct BoardStatusEdit {
    pub name: Option<String>,
    /// `Some(None)` stops the status closing.
    pub closes_as: Option<Option<CloseReason>>,
}

/// An organization's board automations, both on until turned off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoardSettings {
    /// Moving an item into a closing status closes its issue, and out of one reopens it.
    pub move_changes_state: bool,
    /// Reopening an issue returns its items in closing statuses to their earlier status.
    pub reopen_restores_status: bool,
}

impl Default for BoardSettings {
    fn default() -> Self {
        Self {
            move_changes_state: true,
            reopen_restores_status: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct BoardSettingsEdit {
    pub move_changes_state: Option<bool>,
    pub reopen_restores_status: Option<bool>,
}

impl BoardSettingsEdit {
    pub fn applied(self, held: BoardSettings) -> BoardSettings {
        BoardSettings {
            move_changes_state: self.move_changes_state.unwrap_or(held.move_changes_state),
            reopen_restores_status: self
                .reopen_restores_status
                .unwrap_or(held.reopen_restores_status),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Board {
    pub id: u64,
    pub number: u64,
    pub title: String,
    pub description: String,
    pub scope: BoardScope,
    /// The owning team; empty for an organization board or once the team is deleted.
    pub teams: Vec<TeamId>,
    /// In the board's order.
    pub statuses: Vec<BoardStatus>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct NewBoard {
    pub title: String,
    pub description: String,
    pub team: Option<TeamId>,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone, Default)]
pub struct BoardEdit {
    pub title: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BoardEventKind {
    Created,
    Retitled,
    Described,
    Deleted,
    StatusAdded,
    StatusRenamed,
    StatusRemoved,
    StatusesReordered,
    StatusClosesAs,
}

impl BoardEventKind {
    pub const ALL: [Self; 9] = [
        Self::Created,
        Self::Retitled,
        Self::Described,
        Self::Deleted,
        Self::StatusAdded,
        Self::StatusRenamed,
        Self::StatusRemoved,
        Self::StatusesReordered,
        Self::StatusClosesAs,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Retitled => "retitled",
            Self::Described => "described",
            Self::Deleted => "deleted",
            Self::StatusAdded => "status_added",
            Self::StatusRenamed => "status_renamed",
            Self::StatusRemoved => "status_removed",
            Self::StatusesReordered => "statuses_reordered",
            Self::StatusClosesAs => "status_closes_as",
        }
    }

    /// `None` for a kind this release does not know.
    pub fn stored(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

/// What happened to a board, with ids and names as they were; kept after it is deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardEvent {
    /// Unique and increasing.
    pub id: u64,
    pub board_id: u64,
    pub number: u64,
    pub kind: BoardEventKind,
    pub actor: UserId,
    pub acting_admin: Option<UserId>,
    pub at: DateTime<Utc>,
    /// The board's title after the event.
    pub title: String,
    /// The status added, renamed (as named after), removed or given another close reason.
    pub status: Option<BoardStatus>,
    /// The title, description, status name or close reason before and after.
    pub from: Option<String>,
    pub to: Option<String>,
    /// Where a removed status's items went; none for "no status".
    pub moved_to: Option<BoardStatus>,
    /// Every status in the order a reorder left them.
    pub order: Vec<BoardStatus>,
}

/// A title is one line of 1 to `BOARD_TITLE_MAX` characters.
pub fn validate_board_title(title: &str) -> Result<String> {
    one_line(title, BOARD_TITLE_MAX, "a board title")
}

/// A status name is one line of 1 to `BOARD_STATUS_NAME_MAX` characters.
pub fn validate_status_name(name: &str) -> Result<String> {
    one_line(name, BOARD_STATUS_NAME_MAX, "a status name")
}

fn one_line(text: &str, max: usize, what: &str) -> Result<String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > max || text.chars().any(char::is_control) {
        return Err(PynError::InvalidRequest(format!(
            "{what} is 1 to {max} characters on one line"
        )));
    }
    Ok(text.to_string())
}

pub fn validate_board_description(text: &str) -> Result<()> {
    if text.len() > BOARD_DESCRIPTION_MAX
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
    {
        return Err(PynError::InvalidRequest(format!(
            "a board description is at most {BOARD_DESCRIPTION_MAX} bytes without control characters other than newline and tab"
        )));
    }
    Ok(())
}

/// Storage for boards, reached through `MetadataStore::boards`. Every write is an atomic check-and-write that records
/// its event; policy stays with the caller.
#[async_trait]
pub trait BoardStore: BoardItemStore + SprintStore + ViewStore {
    /// `None` if the organization or the team is gone. `InvalidRequest` past `ORG_BOARDS_MAX`.
    async fn create_board(
        &self,
        org: &AccountId,
        new: NewBoard,
        actor: Actor<'_>,
    ) -> Result<Option<Board>>;

    /// `BoardNotFound` if there is none with that number.
    async fn board(&self, org: &AccountId, number: u64) -> Result<Board>;

    /// By number.
    async fn boards(&self, org: &AccountId) -> Result<Vec<Board>>;

    /// The board before and after; an edit that changes nothing records nothing.
    async fn edit_board(
        &self,
        org: &AccountId,
        number: u64,
        edit: BoardEdit,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<(Board, Board)>;

    /// The board as it was.
    async fn delete_board(
        &self,
        org: &AccountId,
        number: u64,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<Board>;

    /// Adds a status last; `BoardStatusExists` for a name the board has in any letter case.
    async fn add_board_status(
        &self,
        org: &AccountId,
        number: u64,
        name: &str,
        closes_as: Option<CloseReason>,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<Board>;

    /// The status before, and the board; `BoardStatusNotFound` or `BoardStatusExists`. Closes and reopens nothing.
    async fn edit_board_status(
        &self,
        org: &AccountId,
        number: u64,
        status: u64,
        edit: BoardStatusEdit,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<(BoardStatus, Board)>;

    async fn board_settings(&self, org: &AccountId) -> Result<BoardSettings>;

    /// The settings before and after.
    async fn set_board_settings(
        &self,
        org: &AccountId,
        edit: BoardSettingsEdit,
    ) -> Result<(BoardSettings, BoardSettings)>;

    /// Removes a status, each of its items recorded as going to `move_to` or to no status. `BoardStatusNotFound` for either id,
    /// `InvalidRequest` when both are the same.
    async fn remove_board_status(
        &self,
        org: &AccountId,
        number: u64,
        status: u64,
        move_to: Option<u64>,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<(BoardStatus, Board)>;

    /// `InvalidRequest` unless `order` names each status once. True when the order changed.
    async fn reorder_board_statuses(
        &self,
        org: &AccountId,
        number: u64,
        order: &[u64],
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<(bool, Board)>;

    /// Events of the organization's boards, deleted ones too, oldest first, ids above `after`.
    async fn board_events(
        &self,
        org: &AccountId,
        after: Option<u64>,
        limit: usize,
    ) -> Result<Vec<BoardEvent>>;
}

/// `order` as the statuses it names, if it names each of `held` exactly once.
pub fn reordered(held: &[BoardStatus], order: &[u64]) -> Result<Vec<BoardStatus>> {
    let found: Vec<BoardStatus> = order
        .iter()
        .filter_map(|id| held.iter().find(|s| s.id == *id).cloned())
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    if order.len() != held.len()
        || found.len() != held.len()
        || !order.iter().all(|i| seen.insert(i))
    {
        return Err(PynError::InvalidRequest(
            "name each status of the board exactly once".into(),
        ));
    }
    Ok(found)
}
