//! A board's sprints: read by members, managed by whoever manages the board.

use super::*;
use crate::access::Identity;
use crate::issue::IssueHost;
use crate::sprint::{NewSprint, Sprint, SprintEdit, validate_sprint_dates, validate_sprint_title};
use chrono::NaiveDate;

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

    pub async fn list_sprints(
        &self,
        who: &Identity,
        org: &UserId,
        board: u64,
    ) -> Result<Vec<Sprint>> {
        let (member, _) = self.readable_board(who, org, board).await?;
        self.meta.boards().sprints(&member.org, board).await
    }

    pub async fn get_sprint(
        &self,
        who: &Identity,
        org: &UserId,
        board: u64,
        number: u64,
    ) -> Result<Sprint> {
        let (member, _) = self.readable_board(who, org, board).await?;
        self.meta.boards().sprint(&member.org, board, number).await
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
    ) -> Result<Sprint> {
        let title = validate_sprint_title(title)?;
        validate_sprint_dates(starts_on, ends_on)?;
        let (member, _) = self.managed_board(who, org, board, host).await?;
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
        Ok(made)
    }

    pub async fn edit_sprint(
        &self,
        who: &Identity,
        org: &UserId,
        board: u64,
        number: u64,
        mut edit: SprintEdit,
        host: &dyn IssueHost,
    ) -> Result<Sprint> {
        if let Some(title) = edit.title.take() {
            edit.title = Some(validate_sprint_title(&title)?);
        }
        let (member, _) = self.managed_board(who, org, board, host).await?;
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
        Ok(after)
    }

    pub async fn delete_sprint(
        &self,
        who: &Identity,
        org: &UserId,
        board: u64,
        number: u64,
        host: &dyn IssueHost,
    ) -> Result<()> {
        let (member, _) = self.managed_board(who, org, board, host).await?;
        let gone = self
            .meta
            .boards()
            .delete_sprint(&member.org, board, number, who.into(), self.clock.now())
            .await?;
        self.audit_sprint(who, org, board, &gone, "deleted").await
    }

    pub async fn start_sprint(
        &self,
        who: &Identity,
        org: &UserId,
        board: u64,
        number: u64,
        host: &dyn IssueHost,
    ) -> Result<Sprint> {
        let (member, _) = self.managed_board(who, org, board, host).await?;
        let started = self
            .meta
            .boards()
            .start_sprint(&member.org, board, number, who.into(), self.clock.now())
            .await?;
        self.audit_sprint(who, org, board, &started, "started")
            .await?;
        Ok(started)
    }

    pub async fn complete_sprint(
        &self,
        who: &Identity,
        org: &UserId,
        board: u64,
        number: u64,
        host: &dyn IssueHost,
    ) -> Result<Sprint> {
        let (member, _) = self.managed_board(who, org, board, host).await?;
        let completed = self
            .meta
            .boards()
            .complete_sprint(&member.org, board, number, who.into(), self.clock.now())
            .await?;
        self.audit_sprint(who, org, board, &completed, "completed")
            .await?;
        Ok(completed)
    }
}
