//! Issues on organization boards: read on the board and checkin on the issue's repository put and move them.

use super::mine::ISSUES_READ;
use super::*;
use crate::access::{Identity, Permission};
use crate::board::{Board, BoardStatus};
use crate::board_item::{
    BoardItem, BoardItemFilter, BoardItemPage, IssueBoard, SprintQuery, SprintScope,
};
use crate::board_query::{
    BOARD_FILTER_VALUES_MAX, Filter, FilterKey, GroupCount, GroupKey, ItemQuery, ItemRef, Names,
    Sort, order_groups,
};
use crate::issue::{
    ISSUE_PAGE_DEFAULT, ISSUE_PAGE_MAX, Issue, IssueCaller, IssueHost, IssueRepos, IssueWrite,
};
use crate::types::AccountId;

/// An issue on a board, with its repository.
#[derive(Debug)]
pub struct BoardItemView {
    pub repo: RepoRecord,
    pub issue: Issue,
    pub status: Option<u64>,
    /// The number of the planned or running sprint it is in.
    pub sprint: Option<u64>,
}

/// What a caller asks of a board's items, the texts as sent.
#[derive(Debug, Clone, Copy, Default)]
pub struct BoardItemsAsk<'a> {
    pub status: BoardItemFilter,
    pub sprint: Option<SprintQuery>,
    pub filter: Option<&'a str>,
    pub sort: Option<&'a str>,
    pub group: Option<&'a str>,
    pub after: Option<&'a str>,
    pub limit: Option<usize>,
}

/// A page of a board's items and the counts of those the caller can read.
#[derive(Debug)]
pub struct BoardItems {
    /// Each with whether the caller may change it.
    pub items: Vec<(RepoRecord, BoardItem, bool)>,
    pub next_after: Option<String>,
    /// Across every page.
    pub total: u64,
    /// No status first, then every status in the board's order; whatever status was asked.
    pub counts: Vec<(Option<u64>, u64)>,
    pub groups: Option<Vec<GroupCount>>,
}

/// A board as one caller reads its items: every list, count and value starts from these repositories.
struct BoardRead {
    org: AccountId,
    board: Board,
    listed: Vec<(RepoRecord, Principal)>,
    repos: IssueRepos,
    /// Where team assignees show.
    teams: Vec<RepoId>,
}

/// An issue a caller may put on a board of `org`.
struct ItemWrite {
    org: AccountId,
    repo: OpenRepo,
    caller: IssueCaller,
    statuses: Vec<BoardStatus>,
}

impl Repositories {
    async fn board_read(&self, who: &Identity, org: &UserId, number: u64) -> Result<BoardRead> {
        let (member, board) = self.readable_board(who, org, number).await?;
        let store = self.meta.boards();
        let ids = store.board_item_repos(&member.org, number).await?;
        let listed = self.listable(&ids, Some(who), ISSUES_READ).await?;
        let repos = self.issue_repos(Some(who), &listed).await?;
        let teams = match self.access.reads_teams(who, org).await? {
            true => repos.team.clone(),
            false => Vec::new(),
        };
        Ok(BoardRead {
            org: member.org,
            board,
            listed,
            repos,
            teams,
        })
    }

    pub async fn list_board_items(
        &self,
        who: &Identity,
        org: &UserId,
        number: u64,
        ask: BoardItemsAsk<'_>,
    ) -> Result<BoardItems> {
        let limit = ask
            .limit
            .unwrap_or(ISSUE_PAGE_DEFAULT)
            .clamp(1, ISSUE_PAGE_MAX);
        let filter = ask
            .filter
            .map(Filter::parse)
            .transpose()?
            .unwrap_or_default();
        let sort = ask.sort.map(Sort::parse).transpose()?.unwrap_or_default();
        let group = ask.group.map(GroupKey::parse).transpose()?;
        let read = self.board_read(who, org, number).await?;
        let store = self.meta.boards();
        let sprints = match filter.tokens.is_empty() {
            true => Vec::new(),
            false => store.sprints(&read.org, number).await?,
        };
        let repos: Vec<_> = read
            .listed
            .iter()
            .map(|(r, _)| (r.id.clone(), r.name.clone()))
            .collect();
        let mut names = Names {
            org: org.as_str(),
            me: &who.user,
            statuses: &read.board.statuses,
            repos: &repos,
            sprints: &sprints,
            recorded: false,
        };
        let sprint = match ask.sprint {
            None => names
                .completed_sprint(&filter)
                .map_or(SprintScope::All, SprintScope::Completed),
            Some(SprintQuery::None) => SprintScope::Backlog,
            Some(SprintQuery::Current) => {
                let sprints = store.sprints(&read.org, number).await?;
                let running = sprints.iter().find(|s| s.is_running());
                running.map_or(SprintScope::Nothing, |s| SprintScope::Open(s.id))
            }
            Some(SprintQuery::Number(n)) => {
                let found = store.sprint(&read.org, number, n).await?;
                match found.completed_at {
                    Some(_) => SprintScope::Completed(found.id),
                    None => SprintScope::Open(found.id),
                }
            }
        };
        names.recorded = matches!(sprint, SprintScope::Completed(_));
        // A completed sprint may hold a status since removed.
        if let BoardItemFilter::Status(id) = ask.status
            && !names.recorded
            && !read.board.statuses.iter().any(|s| s.id == id)
        {
            return Err(PynError::BoardStatusNotFound(id));
        }
        let clauses = names.clauses(&filter);
        let query = ItemQuery {
            status: ask.status,
            sprint,
            clauses,
            sort,
            teams: read.teams.clone(),
        };
        let page = store
            .list_board_items(&read.org, number, &read.repos, &query, ask.after, limit)
            .await?;
        let held = store
            .count_board_items(&read.org, number, &read.repos, &query)
            .await?;
        let total = held
            .iter()
            .filter(|(status, _)| query.status.takes(*status))
            .map(|(_, n)| n)
            .sum();
        let on_board = |id: &Option<u64>| read.board.statuses.iter().any(|s| Some(s.id) == *id);
        let removed = held.iter().map(|(id, _)| *id);
        let counts = std::iter::once(None)
            .chain(read.board.statuses.iter().map(|s| Some(s.id)))
            .chain(removed.filter(|id| id.is_some() && !on_board(id)))
            .map(|id| {
                let found = held.iter().find(|(status, _)| *status == id);
                (id, found.map_or(0, |(_, n)| *n))
            })
            .collect();
        let groups = match group {
            None => None,
            Some(key) => {
                let mut groups = store
                    .group_board_items(&read.org, number, &read.repos, &query, key)
                    .await?;
                order_groups(key, &read.board.statuses, &mut groups);
                if key == GroupKey::Assignee {
                    name_teams(org, groups.iter_mut().filter_map(|(v, _)| v.as_mut()));
                }
                Some(groups)
            }
        };
        let BoardItemPage {
            items: found,
            next_after,
        } = page;
        let editable = self.editable(who, org, &read, &found).await?;
        let items = found
            .into_iter()
            .filter_map(|mut item| {
                let (record, _) = read.listed.iter().find(|(r, _)| r.id == item.repo)?;
                if !read.teams.contains(&item.repo) {
                    item.issue.team_assignees.clear();
                }
                let can_edit = editable.contains(&item.repo);
                Some((record.clone(), item, can_edit))
            })
            .collect();
        Ok(BoardItems {
            items,
            next_after,
            total,
            counts,
            groups,
        })
    }

    /// The repositories of `items` where `item_write` would let the caller through.
    async fn editable(
        &self,
        who: &Identity,
        org: &UserId,
        read: &BoardRead,
        items: &[BoardItem],
    ) -> Result<BTreeSet<RepoId>> {
        let mut out = BTreeSet::new();
        match self.writable_boards(org).await {
            Ok(()) => {}
            Err(PynError::OwnerFrozen { .. } | PynError::OrgDeleting(_)) => return Ok(out),
            Err(e) => return Err(e),
        }
        let held: BTreeSet<&RepoId> = items.iter().map(|i| &i.repo).collect();
        for (record, principal) in &read.listed {
            if !held.contains(&record.id) || &record.owner != org {
                continue;
            }
            let service = self.service_for(record).await?;
            if service.ensure_writable().await.is_err() {
                continue;
            }
            let caller = self
                .access
                .issue_caller(&record.id, &record.owner, Some(who), principal.clone())
                .await?;
            if caller.writer().is_ok() && caller.rights.triage {
                out.insert(record.id.clone());
            }
        }
        Ok(out)
    }

    /// The values a filter key offers, from what the caller may read; none for an unknown key.
    pub async fn board_filter_values(
        &self,
        who: &Identity,
        org: &UserId,
        number: u64,
        key: &str,
    ) -> Result<Vec<String>> {
        let read = self.board_read(who, org, number).await?;
        let words = |of: &[&str]| of.iter().map(|s| s.to_string()).collect();
        let Some(key) = FilterKey::parse(key) else {
            return Ok(Vec::new());
        };
        let group = match key {
            FilterKey::Status => {
                return Ok(read.board.statuses.into_iter().map(|s| s.name).collect());
            }
            FilterKey::Type => return Ok(words(&["epic", "issue", "task", "bug"])),
            FilterKey::Is => return Ok(words(&["open", "closed"])),
            FilterKey::No | FilterKey::Has => {
                return Ok(words(&[
                    "status",
                    "label",
                    "assignee",
                    "sprint",
                    "milestone",
                ]));
            }
            FilterKey::Date => return Ok(Vec::new()),
            FilterKey::Sprint => {
                let sprints = self.meta.boards().sprints(&read.org, number).await?;
                // A title that is a number or repeats would name another sprint.
                let titled = |title: &str| {
                    let lower = title.to_lowercase();
                    let same =
                        |s: &&crate::sprint::Sprint| s.title.to_lowercase() == lower.as_str();
                    title.parse::<u64>().is_err()
                        && !matches!(lower.as_str(), "current" | "open")
                        && !lower.starts_with('@')
                        && sprints.iter().filter(same).count() == 1
                };
                let named = sprints.iter().map(|s| match titled(&s.title) {
                    true => s.title.clone(),
                    false => s.number.to_string(),
                });
                let rolling = ["@current", "@next", "@previous"].map(str::to_string);
                return Ok(rolling.into_iter().chain(named).collect());
            }
            FilterKey::Assignee => GroupKey::Assignee,
            FilterKey::Label => GroupKey::Label,
            FilterKey::Repo => GroupKey::Repo,
            FilterKey::Milestone => GroupKey::Milestone,
        };
        let query = ItemQuery {
            teams: read.teams.clone(),
            ..ItemQuery::default()
        };
        let mut found = self
            .meta
            .boards()
            .group_board_items(&read.org, number, &read.repos, &query, group)
            .await?;
        order_groups(group, &read.board.statuses, &mut found);
        let mut values: Vec<String> = found.into_iter().filter_map(|(v, _)| v).collect();
        if key == FilterKey::Assignee {
            name_teams(org, values.iter_mut());
            values.insert(0, "@me".into());
        }
        values.truncate(BOARD_FILTER_VALUES_MAX);
        Ok(values)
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
        let sprint = self
            .meta
            .boards()
            .board_item_sprint(&w.org, number, &w.repo.record.id, issue)
            .await?;
        let issue = w.repo.service.get_issue(&w.caller, issue).await?;
        Ok(BoardItemView {
            repo: w.repo.record,
            issue,
            status,
            sprint,
        })
    }

    /// Moves an item behind `after` (a repository and issue of the board), or to the start; `status` as given.
    #[allow(clippy::too_many_arguments)]
    pub async fn move_board_item(
        &self,
        who: &Identity,
        org: &UserId,
        number: u64,
        repo: &str,
        issue: u64,
        after: Option<(&str, u64)>,
        status: Option<Option<u64>>,
        host: &dyn IssueHost,
    ) -> Result<BoardItemView> {
        let w = self.item_write(who, org, number, repo, host).await?;
        if let Some(Some(id)) = status
            && !w.statuses.iter().any(|s| s.id == id)
        {
            return Err(PynError::BoardStatusNotFound(id));
        }
        // Reading the item placed after is enough.
        let after = match after {
            None => None,
            Some((name, n)) => {
                let (open, principal) = self.open_visible(org.as_str(), name, Some(who)).await?;
                let record = &open.record;
                if &record.owner != org {
                    return Err(PynError::RepoNotFound(format!("{org}/{name}")));
                }
                let caller = self
                    .access
                    .issue_caller(&record.id, &record.owner, Some(who), principal)
                    .await?;
                open.service.get_issue(&caller, n).await?;
                Some(ItemRef {
                    repo: record.id.clone(),
                    number: n,
                })
            }
        };
        let (_, actor) = w.caller.writer()?;
        let mut before = w.repo.service.get_issue(&w.caller, issue).await?;
        let store = self.meta.boards();
        let id = &w.repo.record.id;
        let reopened = store
            .move_board_item(
                &w.org,
                number,
                id,
                issue,
                status,
                after.as_ref(),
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
        let sprint = store.board_item_sprint(&w.org, number, id, issue).await?;
        let on = store.issue_boards(&w.org, id, issue).await?;
        let status = on.into_iter().find(|b| b.number == number);
        let issue = w.repo.service.get_issue(&w.caller, issue).await?;
        Ok(BoardItemView {
            repo: w.repo.record,
            issue,
            status: status.and_then(|b| b.status).map(|s| s.id),
            sprint,
        })
    }

    /// Puts an issue into a planned or running sprint, and on the board if it is not there.
    #[allow(clippy::too_many_arguments)]
    pub async fn add_sprint_item(
        &self,
        who: &Identity,
        org: &UserId,
        number: u64,
        sprint: u64,
        repo: &str,
        issue: u64,
        host: &dyn IssueHost,
    ) -> Result<BoardItemView> {
        let w = self.item_write(who, org, number, repo, host).await?;
        let (_, actor) = w.caller.writer()?;
        let store = self.meta.boards();
        let id = &w.repo.record.id;
        store
            .add_sprint_item(
                &w.org,
                number,
                sprint,
                id,
                issue,
                w.caller.rights.viewer(),
                actor,
                self.clock.now(),
            )
            .await?;
        let on = store.issue_boards(&w.org, id, issue).await?;
        let status = on.into_iter().find(|b| b.number == number);
        let issue = w.repo.service.get_issue(&w.caller, issue).await?;
        Ok(BoardItemView {
            repo: w.repo.record,
            issue,
            status: status.and_then(|b| b.status).map(|s| s.id),
            sprint: Some(sprint),
        })
    }

    /// Takes an issue out of the sprint; it stays on the board.
    #[allow(clippy::too_many_arguments)]
    pub async fn remove_sprint_item(
        &self,
        who: &Identity,
        org: &UserId,
        number: u64,
        sprint: u64,
        repo: &str,
        issue: u64,
        host: &dyn IssueHost,
    ) -> Result<()> {
        let w = self.item_write(who, org, number, repo, host).await?;
        let (_, actor) = w.caller.writer()?;
        self.meta
            .boards()
            .remove_sprint_item(
                &w.org,
                number,
                sprint,
                &w.repo.record.id,
                issue,
                w.caller.rights.viewer(),
                actor,
                self.clock.now(),
            )
            .await?;
        Ok(())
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

/// A team's `@slug` as a filter names it, `@org/slug`.
fn name_teams<'a>(org: &UserId, values: impl Iterator<Item = &'a mut String>) {
    for value in values {
        if let Some(slug) = value.strip_prefix('@') {
            *value = format!("@{org}/{slug}");
        }
    }
}
