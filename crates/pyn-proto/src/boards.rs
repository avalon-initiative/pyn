//! Organization boards (`/v1/orgs/{org}/boards`), their statuses and the issues on them.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::{IssueCloseReason, IssueSummary};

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
    /// Moving an item here closes its issue with this reason; null closes nothing.
    #[serde(default)]
    #[schema(required = true)]
    pub closes_as: Option<IssueCloseReason>,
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

/// A status to add.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct NewBoardStatus {
    /// 1 to 64 characters on one line, unique on the board in any letter case.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closes_as: Option<IssueCloseReason>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UpdateBoardStatus {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `null` stops the status closing issues.
    #[serde(
        default,
        deserialize_with = "crate::present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<IssueCloseReason>)]
    pub closes_as: Option<Option<IssueCloseReason>>,
}

/// An organization's board automations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BoardSettings {
    /// Moving an item into a closing status closes its issue, and out of one reopens it.
    pub move_changes_state: bool,
    /// Reopening an issue returns its items in closing statuses to their earlier status.
    pub reopen_restores_status: bool,
}

/// What is omitted stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UpdateBoardSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub move_changes_state: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reopen_restores_status: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BoardStatusOrder {
    /// The id of every status of the board, once, in the new order.
    pub statuses: Vec<u64>,
}

/// An issue on a board.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BoardItem {
    pub owner: String,
    pub name: String,
    pub issue: IssueSummary,
    /// The id of its status on this board; null for none.
    #[schema(required = true)]
    pub status: Option<u64>,
    /// The number of the planned or running sprint it is in on this board.
    #[schema(required = true)]
    pub sprint: Option<u64>,
    /// Only when a completed sprint is listed: whether it was open then and carried over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carried_over: Option<bool>,
    /// Only when a completed sprint is listed: the name `status` had when it was completed, kept if that status was
    /// renamed or removed since.
    pub status_name: Option<String>,
    /// Whether the caller may move or change it on this board.
    #[serde(default)]
    #[schema(required = true)]
    pub can_edit: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BoardItemCount {
    /// A status id; null for no status.
    #[schema(required = true)]
    pub status: Option<u64>,
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BoardItemPage {
    /// In the order asked, the board's own unless `sort` says otherwise.
    pub items: Vec<BoardItem>,
    /// Pass as `after` to fetch the next page; null on the last page.
    #[schema(required = true)]
    pub next_after: Option<String>,
    /// The items matching the filter that the caller can read, across every page.
    pub total: u64,
    /// Per status, whatever `status` asks but narrowed by `q` and `sprint`: no status first, then the board's order.
    pub counts: Vec<BoardItemCount>,
    /// Only with `group`: the matching items per value, across every page; none first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groups: Option<Vec<BoardItemGroup>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BoardItemGroup {
    /// As a filter names it: a status, login or `@org/team`, label, repository, sprint number, milestone or type.
    #[schema(required = true)]
    pub value: Option<String>,
    pub count: u64,
}

/// Another item of the board.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BoardItemRef {
    /// One of the organization's repositories.
    pub repo: String,
    pub issue: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct MoveBoardItem {
    /// The item it is placed behind; the start of the board if null or omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<BoardItemRef>,
    /// A status id, or `null` for none; omitted leaves it.
    #[serde(
        default,
        deserialize_with = "crate::present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<u64>)]
    pub status: Option<Option<u64>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BoardFilterValues {
    /// What may follow the key's colon; quote one holding a space or comma.
    pub values: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SetBoardItem {
    /// The id of a status of the board; none if null or omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u64>,
}

/// A board an issue is on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct IssueBoard {
    pub number: u64,
    pub title: String,
    /// The issue's status there; null for none.
    #[schema(required = true)]
    pub status: Option<BoardStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct IssueBoardList {
    /// By board number.
    pub boards: Vec<IssueBoard>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum BoardViewLayout {
    Table,
    Board,
    Roadmap,
}

/// A saved view of a board.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BoardView {
    pub id: u64,
    pub name: String,
    pub layout: BoardViewLayout,
    /// As `q` of the items list. `@hidden` stands for a name the caller may not read.
    pub filter: String,
    /// As `sort` of the items list; null for the board's own order.
    #[schema(required = true)]
    pub sort: Option<String>,
    /// As `group` of the items list.
    #[schema(required = true)]
    pub group: Option<String>,
    /// A `group` key the items are sliced by.
    #[schema(required = true)]
    pub slice: Option<String>,
    pub hidden_fields: Vec<String>,
    /// Fields it does not name follow the named ones.
    pub column_order: Vec<String>,
    /// Send it back to save changes.
    pub version: u64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BoardViewList {
    /// In the board's order.
    pub views: Vec<BoardView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CreateBoardView {
    /// 1 to 64 characters on one line.
    pub name: String,
    /// The id of a view to start from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<u64>,
    /// `table` if neither it nor `from` is sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<BoardViewLayout>,
    /// At most 1024 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slice: Option<String>,
    /// Of number, title, status, type, assignee, label, repo, sprint, milestone, created and updated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden_fields: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column_order: Option<Vec<String>>,
}

/// What is omitted stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UpdateBoardView {
    /// The `version` the view was read at.
    pub version: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<BoardViewLayout>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
    /// `null` goes back to the board's own order.
    #[serde(
        default,
        deserialize_with = "crate::present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>)]
    pub sort: Option<Option<String>>,
    /// `null` stops grouping.
    #[serde(
        default,
        deserialize_with = "crate::present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>)]
    pub group: Option<Option<String>>,
    /// `null` stops slicing.
    #[serde(
        default,
        deserialize_with = "crate::present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>)]
    pub slice: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden_fields: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column_order: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BoardViewOrder {
    /// The id of every view of the board, once, in the new order.
    pub views: Vec<u64>,
}
