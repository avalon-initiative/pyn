//! Issues on a board, each with one of the board's statuses or none (docs/concepts/boards.md).

use async_trait::async_trait;
use chrono::{DateTime, Utc};

use crate::Result;
use crate::audit::Actor;
use crate::board::BoardStatus;
use crate::board_query::{GroupCount, GroupKey, ItemQuery, ItemRef};
use crate::issue::{CloseReason, Issue, IssueRepos, IssueState, IssueViewer};
use crate::paging::ItemCursor;
use crate::types::{AccountId, RepoId, UserId};

/// Which of a board's items to list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BoardItemFilter {
    #[default]
    All,
    NoStatus,
    Status(u64),
}

impl BoardItemFilter {
    /// `none` or a status id.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "none" => Some(Self::NoStatus),
            _ => s.parse().ok().map(Self::Status),
        }
    }

    pub fn takes(self, status: Option<u64>) -> bool {
        match self {
            Self::All => true,
            Self::NoStatus => status.is_none(),
            Self::Status(id) => status == Some(id),
        }
    }
}

/// The sprint a caller asks a board's items for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SprintQuery {
    Current,
    /// Issues in no planned or running sprint.
    None,
    Number(u64),
}

impl SprintQuery {
    /// `current`, `none` or a sprint number.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "current" => Some(Self::Current),
            "none" => Some(Self::None),
            _ => s.parse().ok().map(Self::Number),
        }
    }
}

/// Which of a board's issues a store takes, by sprint id.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SprintScope {
    #[default]
    All,
    Backlog,
    /// Those in a planned or running sprint.
    Open(u64),
    /// Those a completed sprint held, on the board or not.
    Completed(u64),
    /// `current` on a board with no running sprint.
    Nothing,
}

/// What narrows a sprint's issues: the assignee now, and the state now or as a completed sprint recorded it.
#[derive(Debug, Clone, Copy, Default)]
pub struct ItemNarrow<'a> {
    pub state: Option<IssueState>,
    pub assignee: Option<&'a UserId>,
}

/// A sprint as history names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SprintRef {
    pub id: u64,
    pub number: u64,
    pub title: String,
}

/// An issue and the status it has on a board.
#[derive(Debug, Clone)]
pub struct BoardItem {
    pub repo: RepoId,
    pub issue: Issue,
    pub status: Option<u64>,
    /// The number of the planned or running sprint it is in.
    pub sprint: Option<u64>,
    /// In a completed sprint's list: whether it was open then and carried over.
    pub carried_over: Option<bool>,
    /// In a completed sprint's list: the name its status had then.
    pub status_name: Option<String>,
}

/// How an issue a completed sprint finished was closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SprintClose {
    pub reason: Option<CloseReason>,
    pub at: Option<DateTime<Utc>>,
}

impl BoardItem {
    /// Puts back what completing the sprint recorded; `closed` is none for an issue that was open.
    pub fn as_recorded(&mut self, closed: Option<SprintClose>) {
        self.carried_over = Some(closed.is_none());
        let issue = &mut self.issue;
        // Who closed it is known only while it is the same close.
        if closed.is_none_or(|c| c.at != issue.closed_at) {
            issue.closed_by = None;
        }
        issue.state = match closed {
            Some(_) => IssueState::Closed,
            None => IssueState::Open,
        };
        issue.state_reason = closed.and_then(|c| c.reason);
        issue.closed_at = closed.and_then(|c| c.at);
    }
}

/// A board an issue is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueBoard {
    pub number: u64,
    pub title: String,
    pub status: Option<BoardStatus>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardItemEventKind {
    Added,
    Changed,
    Removed,
    SprintAdded,
    SprintMoved,
    SprintRemoved,
    /// Closed when its sprint was completed.
    SprintFinished,
    /// Open when its sprint was completed.
    SprintCarried,
}

impl BoardItemEventKind {
    pub const ALL: [Self; 8] = [
        Self::Added,
        Self::Changed,
        Self::Removed,
        Self::SprintAdded,
        Self::SprintMoved,
        Self::SprintRemoved,
        Self::SprintFinished,
        Self::SprintCarried,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Changed => "changed",
            Self::Removed => "removed",
            Self::SprintAdded => "sprint_added",
            Self::SprintMoved => "sprint_moved",
            Self::SprintRemoved => "sprint_removed",
            Self::SprintFinished => "sprint_finished",
            Self::SprintCarried => "sprint_carried",
        }
    }

    /// `None` for a kind this release does not know.
    pub fn stored(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

/// What happened to an item, with ids and names as they were; kept apart from issue history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardItemEvent {
    /// Increasing.
    pub id: u64,
    pub board_id: u64,
    pub number: u64,
    /// The board's title at the time.
    pub title: String,
    pub repo: RepoId,
    pub issue: u64,
    pub kind: BoardItemEventKind,
    pub actor: UserId,
    pub acting_admin: Option<UserId>,
    pub at: DateTime<Utc>,
    /// The status after the event; for a removal or a completed sprint, the one the item had.
    pub status: Option<BoardStatus>,
    /// The status before a change.
    pub from: Option<BoardStatus>,
    /// The sprint it went to and the one it left, for the sprint kinds.
    pub sprint: Option<SprintRef>,
    pub from_sprint: Option<SprintRef>,
    /// For `SprintFinished`: how the issue was closed then.
    pub closed: Option<SprintClose>,
}

#[derive(Debug)]
pub struct BoardItemPage {
    pub items: Vec<BoardItem>,
    /// The cursor of the next page, when more follow.
    pub next_after: Option<String>,
}

/// Storage for board items, part of `BoardStore`. Every write is atomic and records its event; policy stays with the
/// caller. Only issues are items so far.
#[async_trait]
pub trait BoardItemStore: Send + Sync {
    /// Puts the issue on the board, or moves it, with `status` or none; the same status records nothing. A move into or
    /// out of a closing status closes or reopens the issue in the same step; true when it reopened it.
    /// `BoardNotFound`, `BoardStatusNotFound`, or `IssueNotFound` unless `viewer` sees the issue.
    #[allow(clippy::too_many_arguments)]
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
    ) -> Result<bool>;

    /// True when it was on the board. Errors as `set_board_item`.
    #[allow(clippy::too_many_arguments)]
    async fn remove_board_item(
        &self,
        org: &AccountId,
        number: u64,
        repo: &RepoId,
        issue: u64,
        viewer: IssueViewer,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<bool>;

    /// The number of the planned or running sprint the issue is in on the board.
    async fn board_item_sprint(
        &self,
        org: &AccountId,
        number: u64,
        repo: &RepoId,
        issue: u64,
    ) -> Result<Option<u64>>;

    /// The repositories with an issue on the board or in one of its completed sprints.
    async fn board_item_repos(&self, org: &AccountId, number: u64) -> Result<Vec<RepoId>>;

    /// A page of the issues of `repos` on the board that `query` takes, in its order, behind the cursor `after`.
    /// `InvalidRequest` for a cursor that is not of this board and order.
    #[allow(clippy::too_many_arguments)]
    async fn list_board_items(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        query: &ItemQuery,
        after: Option<&str>,
        limit: usize,
    ) -> Result<BoardItemPage>;

    /// Moves an item of the board behind `after`, or to the start, setting `status` if given as `set_board_item`
    /// does; true when it reopened the issue. `InvalidRequest` unless both are on the board.
    #[allow(clippy::too_many_arguments)]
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
    ) -> Result<bool>;

    /// The issues of a sprint scope that `narrow` takes, newest first, after the cursor `after`.
    #[allow(clippy::too_many_arguments)]
    async fn list_sprint_items(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        sprint: SprintScope,
        narrow: ItemNarrow<'_>,
        after: Option<&ItemCursor>,
        limit: usize,
    ) -> Result<Vec<BoardItem>>;

    /// The ids of the board's sprints that hold, or held when completed, an issue of `repos` that `narrow` takes.
    async fn sprints_with_items(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        narrow: ItemNarrow<'_>,
    ) -> Result<Vec<u64>>;

    /// How many items `query` takes have each status, whatever status it asks; a status with none may be left out.
    async fn count_board_items(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        query: &ItemQuery,
    ) -> Result<Vec<(Option<u64>, u64)>>;

    /// How many items `query` takes have each value of `group`, in no order; one with several counts in each.
    async fn group_board_items(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        query: &ItemQuery,
        group: GroupKey,
    ) -> Result<Vec<GroupCount>>;

    /// By board number.
    async fn issue_boards(
        &self,
        org: &AccountId,
        repo: &RepoId,
        issue: u64,
    ) -> Result<Vec<IssueBoard>>;

    /// Item events of the organization's boards, deleted ones too, oldest first, ids above `after`.
    async fn board_item_events(
        &self,
        org: &AccountId,
        after: Option<u64>,
        limit: usize,
    ) -> Result<Vec<BoardItemEvent>>;
}
