//! Organization boards (`/v1/orgs/{org}/boards`) and their statuses.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum BoardScope {
    /// Managed by organization owners.
    Organization,
    /// A team's; managed by its leads and organization owners.
    Teams,
}

/// A status a board's team defined.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BoardStatus {
    /// Kept through renames and reorders.
    pub id: u64,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Board {
    /// Unique within the organization and never given twice.
    pub number: u64,
    pub title: String,
    pub description: String,
    pub scope: BoardScope,
    /// The slug of the owning team; null for an organization board, and once the team is deleted.
    #[schema(required = true)]
    pub team: Option<String>,
    /// In the board's order.
    pub statuses: Vec<BoardStatus>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Whether the caller may change the board and its statuses.
    pub can_manage: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BoardList {
    /// By number.
    pub boards: Vec<Board>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CreateBoard {
    /// 1 to 256 characters on one line.
    pub title: String,
    /// At most 4096 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The slug of the team that owns the board; an organization board if omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UpdateBoard {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// A status to add, or the new name of one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BoardStatusName {
    /// 1 to 64 characters on one line, unique on the board in any letter case.
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BoardStatusOrder {
    /// The id of every status of the board, once, in the new order.
    pub statuses: Vec<u64>,
}
