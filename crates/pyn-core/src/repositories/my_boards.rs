//! The caller's boards, sprints and sprint issues across their organizations: nothing the board routes would not show.

use super::mine::ISSUES_READ;
use super::*;
use crate::access::Identity;
use crate::board::{Board, BoardStatus};
use crate::board_item::{BoardItem, BoardItemFilter, SprintScope};
use crate::issue::{ISSUE_PAGE_MAX, IssueRepos, IssueState};
use crate::paging::ItemCursor;
use crate::sprint::Sprint;

/// Which sprints a caller asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SprintPick {
    Current,
    Number(u64),
    /// A title, in any letter case.
    Title(String),
}

impl SprintPick {
    /// `current`, a number, else a title.
    pub fn parse(s: &str) -> Self {
        match s {
            "current" => Self::Current,
            _ => s
                .parse()
                .map_or_else(|_| Self::Title(s.to_lowercase()), Self::Number),
        }
    }

    fn takes(&self, sprint: &Sprint) -> bool {
        match self {
            Self::Current => sprint.is_running(),
            Self::Number(n) => sprint.number == *n,
            Self::Title(title) => sprint.title.to_lowercase() == *title,
        }
    }
}

/// What narrows the caller's boards; each is optional.
#[derive(Debug, Clone, Default)]
pub struct MyBoardQuery {
    pub org: Option<String>,
    /// The owner and name of a repository.
    pub repo: Option<(String, String)>,
    /// A board's number, or its title in any letter case.
    pub board: Option<String>,
    pub sprint: Option<SprintPick>,
}

impl MyBoardQuery {
    fn takes_org(&self, name: &str) -> bool {
        let repo = self.repo.as_ref().map(|(owner, _)| owner);
        (self.org.iter().chain(repo)).all(|o| o.eq_ignore_ascii_case(name))
    }

    fn takes_board(&self, board: &Board) -> bool {
        self.board.as_ref().is_none_or(|b| match b.parse::<u64>() {
            Ok(n) => board.number == n,
            Err(_) => board.title.to_lowercase() == b.to_lowercase(),
        })
    }
}

/// A board of one of the caller's organizations, with the sprints asked for.
#[derive(Debug)]
pub struct MyBoard {
    pub org: UserId,
    pub board: BoardView,
    pub sprints: Vec<SprintView>,
}

/// An issue of a sprint, with where it is.
#[derive(Debug)]
pub struct MySprintItem {
    pub org: UserId,
    pub board: u64,
    pub board_title: String,
    pub sprint: Sprint,
    pub repo: RepoRecord,
    pub item: BoardItem,
    pub status: Option<BoardStatus>,
}

#[derive(Debug)]
pub struct MySprintItems {
    pub items: Vec<MySprintItem>,
    pub next_after: Option<String>,
}

/// Where a page of sprint items ends: pages run by organization, board and sprint, then newest issue first.
struct Position {
    unit: (String, u64, u64),
    item: ItemCursor,
}

impl Position {
    fn parse(s: &str) -> Result<Self> {
        let bad = || PynError::InvalidRequest("after is not a cursor of this list".into());
        let mut parts = s.splitn(4, '/');
        let mut part = || parts.next().ok_or_else(bad);
        let org = part()?.to_string();
        let board = part()?.parse().map_err(|_| bad())?;
        let sprint = part()?.parse().map_err(|_| bad())?;
        Ok(Self {
            unit: (org, board, sprint),
            item: ItemCursor::parse(part()?)?,
        })
    }

    fn encode(&self) -> String {
        let (org, board, sprint) = &self.unit;
        format!("{org}/{board}/{sprint}/{}", self.item.encode())
    }
}

impl Repositories {
    /// The organizations asked for that the caller belongs to, by name.
    async fn my_board_orgs(&self, who: &Identity, query: &MyBoardQuery) -> Result<Vec<UserId>> {
        if matches!(who.credential, Credential::Service(_)) {
            return Ok(Vec::new());
        }
        let mut orgs: Vec<UserId> = self
            .access
            .orgs_of(&who.user)
            .await?
            .into_iter()
            .map(|(org, _)| org.user)
            .filter(|org| query.takes_org(org.as_str()))
            .collect();
        orgs.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        Ok(orgs)
    }

    /// The boards asked for, each organization's by number; with a sprint asked for, only those that have it.
    pub async fn my_boards(&self, who: &Identity, query: &MyBoardQuery) -> Result<Vec<MyBoard>> {
        let mut out = Vec::new();
        for org in self.my_board_orgs(who, query).await? {
            let Some(member) = self.board_member(who, &org).await? else {
                continue;
            };
            for board in self.meta.boards().boards(&member.org).await? {
                if !query.takes_board(&board) {
                    continue;
                }
                let mut sprints = self
                    .meta
                    .boards()
                    .sprints(&member.org, board.number)
                    .await?;
                if let Some(pick) = &query.sprint {
                    sprints.retain(|s| pick.takes(s));
                    if sprints.is_empty() {
                        continue;
                    }
                }
                let sprints = match &query.repo {
                    None => self.sprint_views(who, &member.org, &board, sprints).await?,
                    Some((_, name)) => {
                        let repos = self
                            .board_repos(who, &member.org, &board, Some(name))
                            .await?;
                        let counts = self
                            .meta
                            .boards()
                            .sprint_counts(&member.org, board.number, &repos.1)
                            .await?;
                        sprints
                            .into_iter()
                            .map(|sprint| {
                                let found = counts.iter().find(|c| c.sprint_id == sprint.id);
                                SprintView {
                                    open: found.map_or(0, |c| c.open),
                                    closed: found.map_or(0, |c| c.closed),
                                    hidden: None,
                                    sprint,
                                }
                            })
                            .collect()
                    }
                };
                out.push(MyBoard {
                    org: org.clone(),
                    board: member.view(who, &org, board),
                    sprints,
                });
            }
        }
        Ok(out)
    }

    /// The repositories on the board whose issues the caller may list, only `name` if given.
    async fn board_repos(
        &self,
        who: &Identity,
        org: &crate::types::AccountId,
        board: &Board,
        name: Option<&str>,
    ) -> Result<(Vec<RepoRecord>, IssueRepos)> {
        let ids = self
            .meta
            .boards()
            .board_item_repos(org, board.number)
            .await?;
        let mut listed = self.listable(&ids, Some(who), ISSUES_READ).await?;
        if let Some(name) = name {
            listed.retain(|(r, _)| r.name.eq_ignore_ascii_case(name));
        }
        let repos = self.issue_repos(Some(who), &listed).await?;
        Ok((listed.into_iter().map(|(r, _)| r).collect(), repos))
    }

    /// The issues of the sprints asked for, every sprint without one, after the cursor `after`.
    pub async fn my_sprint_items(
        &self,
        who: &Identity,
        query: &MyBoardQuery,
        assignee: Option<&UserId>,
        state: Option<IssueState>,
        after: Option<&str>,
        limit: usize,
    ) -> Result<MySprintItems> {
        let after = after.map(Position::parse).transpose()?;
        let limit = limit.clamp(1, ISSUE_PAGE_MAX);
        // One past the page, to know whether more follow.
        let mut found: Vec<(Position, MySprintItem)> = Vec::new();
        let store = self.meta.boards();
        'all: for org in self.my_board_orgs(who, query).await? {
            let Some(member) = self.board_member(who, &org).await? else {
                continue;
            };
            let reads_teams = self.access.reads_teams(who, &org).await?;
            for board in store.boards(&member.org).await? {
                if !query.takes_board(&board) {
                    continue;
                }
                let mut sprints = store.sprints(&member.org, board.number).await?;
                sprints.retain(|s| query.sprint.as_ref().is_none_or(|p| p.takes(s)));
                if sprints.is_empty() {
                    continue;
                }
                let name = query.repo.as_ref().map(|(_, name)| name.as_str());
                let (records, repos) = self.board_repos(who, &member.org, &board, name).await?;
                for sprint in sprints {
                    let unit = (org.to_string(), board.number, sprint.number);
                    let mut cursor = match &after {
                        Some(a) if unit < a.unit => continue,
                        Some(a) if unit == a.unit => Some(a.item.clone()),
                        _ => None,
                    };
                    let scope = match sprint.completed_at {
                        Some(_) => SprintScope::Completed(sprint.id),
                        None => SprintScope::Open(sprint.id),
                    };
                    loop {
                        let page = store
                            .list_board_items(
                                &member.org,
                                board.number,
                                &repos,
                                BoardItemFilter::All,
                                scope,
                                cursor.as_ref(),
                                ISSUE_PAGE_MAX,
                            )
                            .await?;
                        let full = page.len() == ISSUE_PAGE_MAX;
                        for mut item in page {
                            let at = ItemCursor {
                                at: item.issue.created_at,
                                repo: item.repo.clone(),
                                number: item.issue.number,
                            };
                            cursor = Some(at.clone());
                            if state.is_some_and(|s| item.issue.state != s)
                                || assignee.is_some_and(|a| !item.issue.assignees.contains(a))
                            {
                                continue;
                            }
                            let Some(repo) = records.iter().find(|r| r.id == item.repo) else {
                                continue;
                            };
                            if !reads_teams {
                                item.issue.team_assignees.clear();
                            }
                            let status = board.statuses.iter().find(|s| Some(s.id) == item.status);
                            found.push((
                                Position {
                                    unit: unit.clone(),
                                    item: at,
                                },
                                MySprintItem {
                                    org: org.clone(),
                                    board: board.number,
                                    board_title: board.title.clone(),
                                    sprint: sprint.clone(),
                                    repo: repo.clone(),
                                    status: status.cloned(),
                                    item,
                                },
                            ));
                            if found.len() > limit {
                                break 'all;
                            }
                        }
                        if !full {
                            break;
                        }
                    }
                }
            }
        }
        let more = found.len() > limit;
        found.truncate(limit);
        let next_after = found.last().filter(|_| more).map(|(p, _)| p.encode());
        Ok(MySprintItems {
            items: found.into_iter().map(|(_, i)| i).collect(),
            next_after,
        })
    }
}
