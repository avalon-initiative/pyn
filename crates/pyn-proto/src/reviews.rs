//! Pull request reviews (`/v1/repos/{owner}/{name}/pulls/{number}/reviews`, `/threads`, `/reviewers`) and the
//! repository's review rule (`/v1/repos/{owner}/{name}/review-rule`).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::PublicIdentity;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PullReviewState {
    Comment,
    Approve,
    RequestChanges,
}

/// Which file of the diff a line counts in: `left` the merge base's, `right` the head's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DiffSide {
    Left,
    Right,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PullReviewDismissal {
    pub by: PublicIdentity,
    pub at: DateTime<Utc>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PullReview {
    pub id: u64,
    pub reviewer: PublicIdentity,
    pub state: PullReviewState,
    pub body: String,
    /// The head commit it was given on.
    pub commit: String,
    pub submitted_at: DateTime<Utc>,
    /// Given on an earlier head commit than the pull request's head now.
    pub stale: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dismissed: Option<PullReviewDismissal>,
}

/// A comment on one line of the pull request's diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PullLineComment {
    /// A path the pull request changes (its new name when renamed).
    pub path: String,
    pub side: DiffSide,
    /// 1-based, in the file on `side`.
    pub line: u32,
    /// Markdown, up to 64 KiB.
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct SubmitPullReview {
    pub state: PullReviewState,
    /// Markdown; needed for `request_changes`, and for `comment` without line comments.
    #[serde(default)]
    pub body: Option<String>,
    /// The head commit the reviewer saw; a different head is `409 pull_head_moved`.
    #[serde(default)]
    pub commit: Option<String>,
    /// Line comments, each starting a thread; at most 100.
    #[serde(default)]
    pub comments: Vec<PullLineComment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DismissPullReview {
    /// Why it no longer counts.
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PullThreadComment {
    pub id: u64,
    pub author: PublicIdentity,
    pub body: String,
    pub created_at: DateTime<Utc>,
    /// The review it was submitted with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<u64>,
}

/// A thread of comments on one line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PullThread {
    pub id: u64,
    pub path: String,
    pub side: DiffSide,
    /// Where the line is in the diff now; null when outdated.
    #[schema(required = true)]
    pub line: Option<u32>,
    /// The line when the thread started.
    pub original_line: u32,
    /// The head commit the thread started on.
    pub commit: String,
    /// The line changed, or the path left the diff, since the thread started.
    pub outdated: bool,
    pub resolved: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_by: Option<PublicIdentity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<DateTime<Utc>>,
    /// Oldest first; the first starts the thread.
    pub comments: Vec<PullThreadComment>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CreatePullThread {
    #[serde(flatten)]
    pub comment: PullLineComment,
    /// The head commit the commenter saw; a different head is `409 pull_head_moved`.
    #[serde(default)]
    pub commit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ReplyPullThread {
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RequestPullReviewers {
    /// Account names, 1 to 20; each needs the checkin permission in the repository.
    pub reviewers: Vec<String>,
}

/// A team of the owning organization whose role here lets its members review. Reviews are requested from people,
/// so list its members with `team`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PullReviewerTeam {
    pub slug: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PullReviewerCandidates {
    /// Accounts that can be asked to review, ordered by name.
    pub reviewers: Vec<PublicIdentity>,
    /// Every matching team, on each page; empty for a personal repository, and for a caller who may not list the
    /// organization's teams.
    pub teams: Vec<PullReviewerTeam>,
    /// Pass as `after` to fetch the next page; null on the last page.
    #[schema(required = true)]
    pub next_after: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PullReviewRequest {
    pub reviewer: PublicIdentity,
    pub requested_by: PublicIdentity,
    pub requested_at: DateTime<Utc>,
}

/// The repository's rule for merging pull requests. Provisional: the first rule of the rulesets of decision #153.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PullReviewRule {
    /// Approvals from people other than the author, 0 to 10.
    pub required_approvals: u32,
    /// Only approvals given on the current head commit count.
    pub dismiss_stale_approvals: bool,
    /// A standing request for changes blocks the merge.
    pub block_on_requested_changes: bool,
}

/// A reviewer's standing review: their latest approval or request for changes unless dismissed, otherwise their
/// latest comment review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PullReviewer {
    pub reviewer: PublicIdentity,
    pub state: PullReviewState,
    pub review: u64,
    pub commit: String,
    pub submitted_at: DateTime<Utc>,
    pub stale: bool,
}

/// Why the review rule refuses the merge; the same code a merge answers with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub enum PullReviewBlock {
    #[serde(rename = "pull_approvals_required")]
    ApprovalsRequired,
    #[serde(rename = "pull_changes_requested")]
    ChangesRequested,
}

/// Where the reviews stand against the review rule, for the merge box.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PullReviewStatus {
    pub rule: PullReviewRule,
    /// Approvals that count toward `rule.required_approvals`.
    pub approvals: u32,
    /// Approvals given on an earlier head commit (counted unless the rule dismisses them).
    pub stale_approvals: u32,
    pub changes_requested_by: Vec<PublicIdentity>,
    pub reviewers: Vec<PullReviewer>,
    pub requested_reviewers: Vec<PullReviewRequest>,
    pub unresolved_threads: u32,
    /// Null when the rule lets it merge.
    #[schema(required = true)]
    pub blocked_by: Option<PullReviewBlock>,
}
