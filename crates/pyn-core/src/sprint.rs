//! Sprints on a board, started and completed by hand (docs/concepts/boards.md).

use async_trait::async_trait;
use chrono::{DateTime, Datelike, NaiveDate, Utc};

use crate::audit::Actor;
use crate::issue::{IssueRepos, IssueViewer};
use crate::types::{AccountId, RepoId, UserId};
use crate::{PynError, Result};

/// Sprints a board keeps at most.
pub const BOARD_SPRINTS_MAX: usize = 1000;
/// Characters in a sprint title.
pub const SPRINT_TITLE_MAX: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sprint {
    pub id: u64,
    /// Per board, never given twice.
    pub number: u64,
    pub title: String,
    /// The planned dates, both inclusive; neither starts nor completes the sprint.
    pub starts_on: NaiveDate,
    pub ends_on: NaiveDate,
    pub started_at: Option<DateTime<Utc>>,
    pub completed_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Sprint {
    pub fn is_running(&self) -> bool {
        self.started_at.is_some() && self.completed_at.is_none()
    }

    pub fn overlaps(&self, starts_on: NaiveDate, ends_on: NaiveDate) -> bool {
        self.starts_on <= ends_on && starts_on <= self.ends_on
    }

    /// Refused once completed, or while already running.
    pub fn check_start(&self) -> Result<()> {
        match (self.started_at, self.completed_at) {
            (_, Some(_)) => Err(PynError::SprintCompleted(self.number)),
            (Some(_), None) => Err(PynError::SprintStarted(self.number)),
            (None, None) => Ok(()),
        }
    }

    pub fn check_complete(&self) -> Result<()> {
        match (self.started_at, self.completed_at) {
            (_, Some(_)) => Err(PynError::SprintCompleted(self.number)),
            (None, None) => Err(PynError::SprintNotStarted(self.number)),
            (Some(_), None) => Ok(()),
        }
    }

    /// Ending a sprint not yet completed needs `move_to`, whatever it holds: asking only for open issues would tell of
    /// ones the caller cannot read.
    pub fn check_carry(&self, move_to: Option<CarryTo>) -> Result<()> {
        if self.completed_at.is_none() && move_to.is_none() {
            let why = "move_to, a sprint number or \"backlog\", says where open issues go";
            return Err(PynError::InvalidRequest(why.into()));
        }
        Ok(())
    }

    /// The planned dates as history writes them.
    pub fn planned(&self) -> String {
        format!("{}..{}", self.starts_on, self.ends_on)
    }
}

#[derive(Debug, Clone)]
pub struct NewSprint {
    pub title: String,
    pub starts_on: NaiveDate,
    pub ends_on: NaiveDate,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Clone, Default)]
pub struct SprintEdit {
    pub title: Option<String>,
    pub starts_on: Option<NaiveDate>,
    pub ends_on: Option<NaiveDate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SprintEventKind {
    Created,
    Retitled,
    Rescheduled,
    Started,
    Completed,
    Deleted,
}

impl SprintEventKind {
    pub const ALL: [Self; 6] = [
        Self::Created,
        Self::Retitled,
        Self::Rescheduled,
        Self::Started,
        Self::Completed,
        Self::Deleted,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Retitled => "retitled",
            Self::Rescheduled => "rescheduled",
            Self::Started => "started",
            Self::Completed => "completed",
            Self::Deleted => "deleted",
        }
    }

    /// `None` for a kind this release does not know.
    pub fn stored(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

/// What happened to a sprint, as it was then; kept after the sprint or its board is deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SprintEvent {
    /// Unique and increasing.
    pub id: u64,
    pub board_id: u64,
    pub board_number: u64,
    pub sprint_id: u64,
    pub number: u64,
    pub kind: SprintEventKind,
    pub actor: UserId,
    pub acting_admin: Option<UserId>,
    pub at: DateTime<Utc>,
    /// The sprint's title after the event.
    pub title: String,
    /// The title or planned dates before and after.
    pub from: Option<String>,
    pub to: Option<String>,
}

/// A title is one line of 1 to `SPRINT_TITLE_MAX` characters.
pub fn validate_sprint_title(title: &str) -> Result<String> {
    let title = title.trim();
    if title.is_empty()
        || title.chars().count() > SPRINT_TITLE_MAX
        || title.chars().any(char::is_control)
    {
        return Err(PynError::InvalidRequest(format!(
            "a sprint title is 1 to {SPRINT_TITLE_MAX} characters on one line"
        )));
    }
    Ok(title.to_string())
}

pub fn validate_sprint_dates(starts_on: NaiveDate, ends_on: NaiveDate) -> Result<()> {
    if [starts_on, ends_on]
        .iter()
        .any(|d| !(1970..=9999).contains(&d.year()))
    {
        return Err(PynError::InvalidRequest(
            "a sprint is in the years 1970 to 9999".into(),
        ));
    }
    if ends_on < starts_on {
        return Err(PynError::InvalidRequest(
            "a sprint cannot end before it starts".into(),
        ));
    }
    Ok(())
}

/// Where the open issues of a sprint that ends go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CarryTo {
    Backlog,
    /// Another sprint of the board, by number.
    Sprint(u64),
}

impl CarryTo {
    /// `backlog` or a sprint number.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "backlog" => Some(Self::Backlog),
            _ => s.parse().ok().map(Self::Sprint),
        }
    }
}

/// The issues of one sprint: as they are, or as they were when it was completed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SprintCounts {
    pub sprint_id: u64,
    /// Open and closed ones of the repositories asked for.
    pub open: u64,
    pub closed: u64,
    /// Every one, of any repository not deleted.
    pub all: u64,
}

/// Storage for a board's sprints, part of `BoardStore`. Every write is an atomic check-and-write that records its
/// event; `BoardNotFound` or `SprintNotFound` for a number the organization or board does not have.
#[async_trait]
pub trait SprintStore: Send + Sync {
    /// `SprintOverlap` with another sprint's dates; `InvalidRequest` past `BOARD_SPRINTS_MAX` or for bad dates.
    async fn create_sprint(
        &self,
        org: &AccountId,
        board: u64,
        new: NewSprint,
        actor: Actor<'_>,
    ) -> Result<Sprint>;

    async fn sprint(&self, org: &AccountId, board: u64, number: u64) -> Result<Sprint>;

    /// By number.
    async fn sprints(&self, org: &AccountId, board: u64) -> Result<Vec<Sprint>>;

    /// The sprint before and after; an edit that changes nothing records nothing.
    async fn edit_sprint(
        &self,
        org: &AccountId,
        board: u64,
        number: u64,
        edit: SprintEdit,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<(Sprint, Sprint)>;

    /// The sprint as it was. Its issues leave it, open ones for `move_to`; `Sprint::check_carry` says when it is needed.
    async fn delete_sprint(
        &self,
        org: &AccountId,
        board: u64,
        number: u64,
        move_to: Option<CarryTo>,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<Sprint>;

    /// `SprintCompleted`, `SprintStarted`, or `SprintRunning` while another one of the board runs.
    async fn start_sprint(
        &self,
        org: &AccountId,
        board: u64,
        number: u64,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<Sprint>;

    /// `SprintCompleted` or `SprintNotStarted`. Issues leave it as for `delete_sprint`, recorded as what it held.
    async fn complete_sprint(
        &self,
        org: &AccountId,
        board: u64,
        number: u64,
        move_to: Option<CarryTo>,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<Sprint>;

    /// `create_sprint` then `complete_sprint` into it, as one write: the completed sprint and the new one.
    async fn complete_sprint_into_new(
        &self,
        org: &AccountId,
        board: u64,
        number: u64,
        new: NewSprint,
        actor: Actor<'_>,
    ) -> Result<(Sprint, Sprint)>;

    /// Puts the issue on the board if it is not, and into the sprint, from any other of the board. `SprintCompleted`,
    /// `IssueInSprint` for a sprint of another board, `IssueNotFound` unless `viewer` sees the issue.
    #[allow(clippy::too_many_arguments)]
    async fn add_sprint_item(
        &self,
        org: &AccountId,
        board: u64,
        number: u64,
        repo: &RepoId,
        issue: u64,
        viewer: IssueViewer,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<()>;

    /// True when it was in the sprint; it stays on the board. Errors as `add_sprint_item`.
    #[allow(clippy::too_many_arguments)]
    async fn remove_sprint_item(
        &self,
        org: &AccountId,
        board: u64,
        number: u64,
        repo: &RepoId,
        issue: u64,
        viewer: IssueViewer,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<bool>;

    /// The counts of each sprint of the board that has issues.
    async fn sprint_counts(
        &self,
        org: &AccountId,
        board: u64,
        repos: &IssueRepos,
    ) -> Result<Vec<SprintCounts>>;

    /// Sprint events of the organization's boards, deleted ones too, oldest first, ids above `after`.
    async fn sprint_events(
        &self,
        org: &AccountId,
        after: Option<u64>,
        limit: usize,
    ) -> Result<Vec<SprintEvent>>;
}
