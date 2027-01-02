//! Issues on organization boards: read on the board and checkin on the issue's repository put and move them.

use super::mine::{ISSUES_READ, page};
use super::*;
use crate::access::{Identity, Permission};
use crate::board::BoardStatus;
use crate::board_item::{BoardItemFilter, IssueBoard};
use crate::issue::{ISSUE_PAGE_DEFAULT, ISSUE_PAGE_MAX, Issue, IssueCaller, IssueHost, IssueWrite};
use crate::paging::ItemCursor;
use crate::types::AccountId;

/// An issue on a board, with its repository.
#[derive(Debug)]
pub struct BoardItemView {
    pub repo: RepoRecord,
    pub issue: Issue,
    pub status: Option<u64>,
}

/// A page of a board's items and the counts of all the caller can read.
#[derive(Debug)]
pub struct BoardItems {
    pub page: MinePage<(Issue, Option<u64>)>,
    /// No status first, then every status in the board's order.
    pub counts: Vec<(Option<u64>, u64)>,
}

/// An issue a caller may put on a board of `org`.
struct ItemWrite {
    org: AccountId,
    repo: OpenRepo,
    caller: IssueCaller,
    statuses: Vec<BoardStatus>,
}

impl Repositories {
    pub async fn list_board_items(
        &self,
        who: &Identity,
        org: &UserId,
        number: u64,
        filter: BoardItemFilter,
        after: Option<&str>,
        limit: Option<usize>,
    ) -> Result<BoardItems> {
        let after = after.map(ItemCursor::parse).transpose()?;
        let limit = limit.unwrap_or(ISSUE_PAGE_DEFAULT).clamp(1, ISSUE_PAGE_MAX);
        let (member, board) = self.readable_board(who, org, number).await?;
        if let BoardItemFilter::Status(id) = filter
            && !board.statuses.iter().any(|s| s.id == id)
        {
            return Err(PynError::BoardStatusNotFound(id));
        }
        let store = self.meta.boards();
        let ids = store.board_item_repos(&member.org, number).await?;
        let listed = self.listable(&ids, Some(who), ISSUES_READ).await?;
        let repos = self.issue_repos(Some(who), &listed).await?;
        let found = store
            .list_board_items(
                &member.org,
                number,
                &repos,
                filter,
                after.as_ref(),
                limit + 1,
            )
            .await?;
        let held = store.count_board_items(&member.org, number, &repos).await?;
        let total = held
            .iter()
            .filter(|(status, _)| filter.takes(*status))
            .map(|(_, n)| n)
            .sum();
        let counts = std::iter::once(None)
            .chain(board.statuses.iter().map(|s| Some(s.id)))
            .map(|id| {
                let found = held.iter().find(|(status, _)| *status == id);
                (id, found.map_or(0, |(_, n)| *n))
            })
            .collect();
        let records = listed.into_iter().map(|(r, _)| (r.id.clone(), r)).collect();
        let reads_teams = self.access.reads_teams(who, org).await?;
        let found = found
            .into_iter()
            .map(|mut i| {
                if !reads_teams {
                    i.issue.team_assignees.clear();
                }
                (i.repo, (i.issue, i.status))
            })
            .collect();
        let page = page(found, limit, total, &records, |(i, _)| {
            (i.created_at, i.number)
        });
        Ok(BoardItems { page, counts })
    }

    async fn item_write(
        &self,
        who: &Identity,
        org: &UserId,
        number: u64,
        repo: &str,
        host: &dyn IssueHost,
    ) -> Result<ItemWrite> {
        let member = self
            .board_member(who, org)
            .await?
            .ok_or(PynError::BoardNotFound(number))?;
        self.writable_boards(org).await?;
        let board = self.meta.boards().board(&member.org, number).await?;
        let (repo_open, principal) = self.open_visible(org.as_str(), repo, Some(who)).await?;
        let record = &repo_open.record;
        if &record.owner != org {
            return Err(PynError::RepoNotFound(format!("{org}/{repo}")));
        }
        let caller = self
            .access
            .issue_caller(&record.id, &record.owner, Some(who), principal)
            .await?;
        let (person, _) = caller.writer()?;
        repo_open.service.ensure_writable().await?;
        if !caller.rights.triage {
            return Err(PynError::Forbidden(Permission::Checkin));
        }
        host.count_issue_write(&person.user, IssueWrite::Change, caller.rights.team)
            .await?;
        Ok(ItemWrite {
            org: member.org,
            repo: repo_open,
            caller,
            statuses: board.statuses,
        })
    }

    /// Puts an issue on the board, or moves it, with `status` or none; a closing status closes it, leaving one reopens it.
    #[allow(clippy::too_many_arguments)]
    pub async fn set_board_item(
        &self,
        who: &Identity,
        org: &UserId,
        number: u64,
        repo: &str,
        issue: u64,
        status: Option<u64>,
        host: &dyn IssueHost,
    ) -> Result<BoardItemView> {
        let w = self.item_write(who, org, number, repo, host).await?;
        if let Some(id) = status
            && !w.statuses.iter().any(|s| s.id == id)
        {
            return Err(PynError::BoardStatusNotFound(id));
        }
        let (_, actor) = w.caller.writer()?;
        // Read first, so a failed re-read after the move cannot skip the cleanup.
        let mut before = w.repo.service.get_issue(&w.caller, issue).await?;
        let reopened = self
            .meta
            .boards()
            .set_board_item(
                &w.org,
                number,
                &w.repo.record.id,
                issue,
                status,
                w.caller.rights.viewer(),
                actor,
                self.clock.now(),
            )
            .await?;
        if reopened {
            w.repo
                .service
                .clean_reopened(&mut before, actor, host)
                .await;
        }
        let issue = w.repo.service.get_issue(&w.caller, issue).await?;
        Ok(BoardItemView {
            repo: w.repo.record,
            issue,
            status,
        })
    }

    /// Takes an issue off the board; nothing changes if it is not on it.
    pub async fn remove_board_item(
        &self,
        who: &Identity,
        org: &UserId,
        number: u64,
        repo: &str,
        issue: u64,
        host: &dyn IssueHost,
    ) -> Result<()> {
        let w = self.item_write(who, org, number, repo, host).await?;
        let (_, actor) = w.caller.writer()?;
        self.meta
            .boards()
            .remove_board_item(
                &w.org,
                number,
                &w.repo.record.id,
                issue,
                w.caller.rights.viewer(),
                actor,
                self.clock.now(),
            )
            .await?;
        Ok(())
    }

    /// The boards an issue is on that the caller may read; none to anyone outside the organization.
    pub async fn issue_boards(
        &self,
        who: Option<&Identity>,
        repo: &OpenRepo,
        caller: &IssueCaller,
        issue: u64,
    ) -> Result<Vec<IssueBoard>> {
        repo.service.get_issue(caller, issue).await?;
        let (Some(who), Some(_)) = (who, &caller.org) else {
            return Ok(Vec::new());
        };
        let Some(member) = self.board_member(who, &repo.record.owner).await? else {
            return Ok(Vec::new());
        };
        self.meta
            .boards()
            .issue_boards(&member.org, &repo.record.id, issue)
            .await
    }
}
