//! A board's sprints: read by members, managed by whoever manages the board.

use super::mine::ISSUES_READ;
use super::*;
use crate::access::Identity;
use crate::board::{Board, BoardScope};
use crate::issue::IssueHost;
use crate::sprint::{
    CarryTo, NewSprint, Sprint, SprintCounts, SprintEdit, validate_sprint_dates,
    validate_sprint_title,
};
use crate::types::AccountId;
use chrono::NaiveDate;

/// A sprint with the counts of its issues as one caller reads them.
#[derive(Debug, Clone)]
pub struct SprintView {
    pub sprint: Sprint,
    pub open: u64,
    pub closed: u64,
    /// Those the caller cannot read, told for organization boards only.
    pub hidden: Option<u64>,
}

/// Where issues go, as the audit log says it.
fn carried(move_to: Option<CarryTo>) -> String {
    match move_to {
        Some(CarryTo::Sprint(to)) => format!(", open issues to sprint {to}"),
        Some(CarryTo::Backlog) => ", open issues to the backlog".into(),
        None => String::new(),
    }
}

impl Repositories {
    async fn audit_sprint(
        &self,
        who: &Identity,
        org: &UserId,
        board: u64,
        sprint: &Sprint,
        what: &str,
    ) -> Result<()> {
        let detail = format!(
            "board {board} sprint {} {what}: {}",
            sprint.number, sprint.title
        );
        self.audit_board(who, org, detail).await
    }

    pub(super) async fn sprint_views(
        &self,
        who: &Identity,
        org: &AccountId,
        board: &Board,
        sprints: Vec<Sprint>,
    ) -> Result<Vec<SprintView>> {
        let store = self.meta.boards();
        let ids = store.board_item_repos(org, board.number).await?;
        let listed = self.listable(&ids, Some(who), ISSUES_READ).await?;
        let repos = self.issue_repos(Some(who), &listed).await?;
        let counts = store.sprint_counts(org, board.number, &repos).await?;
        let shows_hidden = board.scope == BoardScope::Organization;
        Ok(sprints
            .into_iter()
            .map(|sprint| {
                let found = counts.iter().find(|c| c.sprint_id == sprint.id);
                let SprintCounts {
                    open, closed, all, ..
                } = found.copied().unwrap_or_default();
                SprintView {
                    sprint,
                    open,
                    closed,
                    hidden: shows_hidden.then(|| all.saturating_sub(open + closed)),
                }
            })
            .collect())
    }

    async fn sprint_view(
        &self,
        who: &Identity,
        org: &AccountId,
        board: &Board,
        sprint: Sprint,
    ) -> Result<SprintView> {
        let mut views = self.sprint_views(who, org, board, vec![sprint]).await?;
        views.pop().ok_or(PynError::BoardNotFound(board.number))
    }

    pub async fn list_sprints(
        &self,
        who: &Identity,
        org: &UserId,
        board: u64,
    ) -> Result<Vec<SprintView>> {
        let (member, board) = self.readable_board(who, org, board).await?;
        let found = self
            .meta
            .boards()
            .sprints(&member.org, board.number)
            .await?;
        self.sprint_views(who, &member.org, &board, found).await
    }

    pub async fn get_sprint(
        &self,
        who: &Identity,
        org: &UserId,
        board: u64,
        number: u64,
    ) -> Result<SprintView> {
        let (member, board) = self.readable_board(who, org, board).await?;
        let found = self
            .meta
            .boards()
            .sprint(&member.org, board.number, number)
            .await?;
        self.sprint_view(who, &member.org, &board, found).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_sprint(
        &self,
        who: &Identity,
        org: &UserId,
        board: u64,
        title: &str,
        starts_on: NaiveDate,
        ends_on: NaiveDate,
        host: &dyn IssueHost,
    ) -> Result<SprintView> {
        let title = validate_sprint_title(title)?;
        validate_sprint_dates(starts_on, ends_on)?;
        let (member, held) = self.managed_board(who, org, board, host).await?;
        let new = NewSprint {
            title,
            starts_on,
            ends_on,
            now: self.clock.now(),
        };
        let made = self
            .meta
            .boards()
            .create_sprint(&member.org, board, new, who.into())
            .await?;
        self.audit_sprint(who, org, board, &made, "created").await?;
        self.sprint_view(who, &member.org, &held, made).await
    }

    pub async fn edit_sprint(
        &self,
        who: &Identity,
        org: &UserId,
        board: u64,
        number: u64,
        mut edit: SprintEdit,
        host: &dyn IssueHost,
    ) -> Result<SprintView> {
        if let Some(title) = edit.title.take() {
            edit.title = Some(validate_sprint_title(&title)?);
        }
        let (member, held) = self.managed_board(who, org, board, host).await?;
        let (before, after) = self
            .meta
            .boards()
            .edit_sprint(
                &member.org,
                board,
                number,
                edit,
                who.into(),
                self.clock.now(),
            )
            .await?;
        if before != after {
            self.audit_sprint(who, org, board, &after, "edited").await?;
        }
        self.sprint_view(who, &member.org, &held, after).await
    }

    pub async fn delete_sprint(
        &self,
        who: &Identity,
        org: &UserId,
        board: u64,
        number: u64,
        move_to: Option<CarryTo>,
        host: &dyn IssueHost,
    ) -> Result<()> {
        let (member, _) = self.managed_board(who, org, board, host).await?;
        let gone = self
            .meta
            .boards()
            .delete_sprint(
                &member.org,
                board,
                number,
                move_to,
                who.into(),
                self.clock.now(),
            )
            .await?;
        let what = format!("deleted{}", carried(move_to));
        self.audit_sprint(who, org, board, &gone, &what).await
    }

    pub async fn start_sprint(
        &self,
        who: &Identity,
        org: &UserId,
        board: u64,
        number: u64,
        host: &dyn IssueHost,
    ) -> Result<SprintView> {
        let (member, held) = self.managed_board(who, org, board, host).await?;
        let started = self
            .meta
            .boards()
            .start_sprint(&member.org, board, number, who.into(), self.clock.now())
            .await?;
        self.audit_sprint(who, org, board, &started, "started")
            .await?;
        self.sprint_view(who, &member.org, &held, started).await
    }

    pub async fn complete_sprint(
        &self,
        who: &Identity,
        org: &UserId,
        board: u64,
        number: u64,
        move_to: Option<CarryTo>,
        host: &dyn IssueHost,
    ) -> Result<SprintView> {
        let (member, held) = self.managed_board(who, org, board, host).await?;
        let completed = self
            .meta
            .boards()
            .complete_sprint(
                &member.org,
                board,
                number,
                move_to,
                who.into(),
                self.clock.now(),
            )
            .await?;
        let what = format!("completed{}", carried(move_to));
        self.audit_sprint(who, org, board, &completed, &what)
            .await?;
        self.sprint_view(who, &member.org, &held, completed).await
    }

    /// Plans a sprint and completes `number` into it, both or neither: the completed sprint and the new one.
    #[allow(clippy::too_many_arguments)]
    pub async fn complete_sprint_into_new(
        &self,
        who: &Identity,
        org: &UserId,
        board: u64,
        number: u64,
        title: &str,
        starts_on: NaiveDate,
        ends_on: NaiveDate,
        host: &dyn IssueHost,
    ) -> Result<(SprintView, SprintView)> {
        let title = validate_sprint_title(title)?;
        validate_sprint_dates(starts_on, ends_on)?;
        let (member, held) = self.managed_board(who, org, board, host).await?;
        let new = NewSprint {
            title,
            starts_on,
            ends_on,
            now: self.clock.now(),
        };
        let (completed, made) = self
            .meta
            .boards()
            .complete_sprint_into_new(&member.org, board, number, new, who.into())
            .await?;
        self.audit_sprint(who, org, board, &made, "created").await?;
        let what = format!("completed{}", carried(Some(CarryTo::Sprint(made.number))));
        self.audit_sprint(who, org, board, &completed, &what)
            .await?;
        let mut views = self
            .sprint_views(who, &member.org, &held, vec![completed, made])
            .await?;
        match (views.pop(), views.pop()) {
            (Some(made), Some(completed)) => Ok((completed, made)),
            _ => Err(PynError::BoardNotFound(board)),
        }
    }
}
