//! A board's sprints (`/v1/orgs/{org}/boards/{number}/sprints`).

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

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
