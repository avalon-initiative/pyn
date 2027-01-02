//! A board's sprints (`/v1/orgs/{org}/boards/{number}/sprints`).

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::{Board, BoardStatus, IssueSummary};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SprintState {
    Planned,
    Running,
    Completed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Sprint {
    /// Unique on the board and never given twice.
    pub number: u64,
    pub title: String,
    /// The first planned day.
    pub starts_on: NaiveDate,
    /// The last planned day.
    pub ends_on: NaiveDate,
    pub state: SprintState,
    /// When it was started by hand; null while planned.
    #[schema(required = true)]
    pub started_at: Option<DateTime<Utc>>,
    #[schema(required = true)]
    pub completed_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub issues: SprintIssues,
}

/// The issues of a sprint; for a completed one, as they were when it was completed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SprintIssues {
    /// Open ones the caller can read; in a completed sprint, those carried over.
    pub open: u64,
    pub closed: u64,
    /// How many the caller cannot read; null on a team's board.
    #[schema(required = true)]
    pub hidden: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SprintList {
    /// By number.
    pub sprints: Vec<Sprint>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CreateSprint {
    /// 1 to 256 characters on one line.
    pub title: String,
    pub starts_on: NaiveDate,
    /// Not before `starts_on`.
    pub ends_on: NaiveDate,
}

/// The completed sprint, and the one created to take its open issues.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CompletedSprint {
    #[serde(flatten)]
    pub sprint: Sprint,
    /// Present only with `move_to=new`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<Sprint>,
}

/// What is omitted stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UpdateSprint {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starts_on: Option<NaiveDate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends_on: Option<NaiveDate>,
}

/// A board of one of the caller's organizations, with its sprints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MyBoard {
    /// The organization's name.
    pub owner: String,
    pub board: Board,
    /// By number; those the request asked for.
    pub sprints: Vec<Sprint>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MyBoardList {
    /// By organization name, then board number.
    pub boards: Vec<MyBoard>,
    /// Pass as `after` to fetch the next page; null on the last page.
    #[schema(required = true)]
    pub next_after: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MySprint {
    pub number: u64,
    pub title: String,
    pub state: SprintState,
}

/// An issue of a sprint, with where it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MySprintItem {
    /// The organization that has the board and the repository.
    pub owner: String,
    /// The board's number.
    pub board: u64,
    pub board_title: String,
    pub sprint: MySprint,
    /// The repository's name.
    pub name: String,
    pub issue: IssueSummary,
    /// Its status on the board; null for none.
    #[schema(required = true)]
    pub status: Option<BoardStatus>,
    /// Only in a completed sprint: whether it was open then and carried over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carried_over: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MySprintItemPage {
    /// By organization, board and sprint, then newest issue first.
    pub items: Vec<MySprintItem>,
    /// Pass as `after` to fetch the next page; null on the last page.
    #[schema(required = true)]
    pub next_after: Option<String>,
}
