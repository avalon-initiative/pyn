//! Board items in memory.

use super::boards::ItemRow;
use super::*;
use crate::audit::Actor;
use crate::board::BoardStatus;
use crate::board_item::{
    BoardItem, BoardItemEvent, BoardItemEventKind, BoardItemFilter, BoardItemStore, IssueBoard,
    ItemNarrow, SprintScope,
};
use crate::issue::{Issue, IssueRepos, IssueStateChange, IssueViewer};
use crate::paging::ItemCursor;
use crate::sync::Locked;
use crate::types::AccountId;

impl State {
    /// The board's items of `repos` that their viewer sees, narrowed by sprint.
    fn board_items(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        sprint: SprintScope,
    ) -> Result<Vec<BoardItem>> {
        let book = self.boards.get(org);
        let book = book
            .filter(|b| b.rows.contains_key(&number))
            .ok_or(PynError::BoardNotFound(number))?;
        let item = |repo: &RepoId, issue: u64, held: Option<&ItemRow>, carried_over| {
            let found = self.view(repo, issue, repos.viewer(repo)?).ok()?;
            Some(BoardItem {
                repo: repo.clone(),
                issue: found,
                status: held.and_then(|h| h.status),
                sprint: held
                    .and_then(|h| h.sprint)
                    .and_then(|id| book.sprint_number(number, id)),
                carried_over,
            })
        };
        if let SprintScope::Completed(id) = sprint {
            return Ok(book
                .held_by(number, id)
                .filter_map(|e| {
                    let held = book.items.get(&(number, e.repo.clone(), e.issue));
                    let carried = e.kind == BoardItemEventKind::SprintCarried;
                    item(&e.repo, e.issue, held, Some(carried))
                })
                .collect());
        }
        Ok(book
            .items
            .iter()
            .filter(|((board, _, _), held)| {
                *board == number
                    && match sprint {
                        SprintScope::All => true,
                        SprintScope::Backlog => held.sprint.is_none(),
                        SprintScope::Open(id) => held.sprint == Some(id),
                        SprintScope::Completed(_) | SprintScope::Nothing => false,
                    }
            })
            .filter_map(|((_, repo, issue), held)| item(repo, *issue, Some(held), None))
            .collect())
    }

    /// Returns the issue's items in closing statuses to their earlier status, where the organization wants that.
    pub(super) fn restore_cards(
        &mut self,
        repo: &RepoId,
        issue: u64,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) {
        let mut ids = self.board_ids;
        for book in self.boards.values_mut() {
            if !book.settings.reopen_restores_status {
                continue;
            }
            for ((number, r, i), held) in &mut book.items {
                if r != repo || *i != issue {
                    continue;
                }
                let Some(board) = book.rows.get(number) else {
                    continue;
                };
                let find = |id: Option<u64>| board.statuses.iter().find(|s| Some(s.id) == id);
                let Some(closing) = find(held.status).filter(|s| s.closes_as.is_some()) else {
                    continue;
                };
                let back = find(held.earlier).filter(|s| s.closes_as.is_none());
                held.status = back.map(|s| s.id);
                held.earlier = None;
                ids += 1;
                book.item_events.push(item_event(
                    board,
                    ids,
                    repo,
                    issue,
                    BoardItemEventKind::Changed,
                    actor,
                    now,
                    back.map(BoardStatus::named),
                    Some(closing.named()),
                ));
            }
        }
        self.board_ids = ids;
    }

    /// `IssueNotFound` unless `viewer` sees the issue.
    pub(super) fn require_board_issue(
        &self,
        repo: &RepoId,
        issue: u64,
        viewer: IssueViewer,
    ) -> Result<()> {
        self.ensure_not_deleted(repo)?;
        self.view(repo, issue, viewer).map(drop)
    }
}

/// Whether the event says a completed sprint held the item.
pub(super) fn completion(kind: BoardItemEventKind) -> bool {
    matches!(
        kind,
        BoardItemEventKind::SprintFinished | BoardItemEventKind::SprintCarried
    )
}

/// An event of the item `(repo, issue)` on `board`.
#[allow(clippy::too_many_arguments)]
pub(super) fn item_event(
    board: &crate::board::Board,
    id: u64,
    repo: &RepoId,
    issue: u64,
    kind: BoardItemEventKind,
    actor: Actor<'_>,
    at: DateTime<Utc>,
    status: Option<BoardStatus>,
    from: Option<BoardStatus>,
) -> BoardItemEvent {
    BoardItemEvent {
        id,
        board_id: board.id,
        number: board.number,
        title: board.title.clone(),
        repo: repo.clone(),
        issue,
        kind,
        actor: actor.user.clone(),
        acting_admin: actor.acting_admin.cloned(),
        at,
        status,
        from,
        sprint: None,
        from_sprint: None,
    }
}

fn takes(narrow: ItemNarrow<'_>, issue: &Issue) -> bool {
    narrow.state.is_none_or(|s| issue.state == s)
        && narrow.assignee.is_none_or(|a| issue.assignees.contains(a))
}

#[async_trait]
impl BoardItemStore for MemoryMetadataStore {
    async fn set_board_item(
        &self,
        org: &AccountId,
        number: u64,
        repo: &RepoId,
        issue: u64,
        status: Option<u64>,
        viewer: IssueViewer,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        let mut st = self.state.locked();
        st.require_board_issue(repo, issue, viewer)?;
        let mut ids = st.board_ids;
        let book = st.boards.get_mut(org);
        let book = book.ok_or(PynError::BoardNotFound(number))?;
        let board = book.row(number)?.clone();
        let named = |id: u64| board.statuses.iter().find(|s| s.id == id);
        let to = status
            .map(|id| named(id).ok_or(PynError::BoardStatusNotFound(id)))
            .transpose()?;
        let key = (number, repo.clone(), issue);
        let held = book.items.get(&key).copied();
        if held.is_some_and(|h| h.status == status) {
            return Ok(false);
        }
        let old = held.and_then(|h| h.status).and_then(named);
        let reason = to.and_then(|s| s.closes_as);
        let was_closing = old.is_some_and(|s| s.closes_as.is_some());
        let earlier = match (reason, was_closing) {
            (None, _) => None,
            (Some(_), true) => held.and_then(|h| h.earlier),
            (Some(_), false) => old.map(|s| s.id),
        };
        let sprint = held.and_then(|h| h.sprint);
        let row = ItemRow {
            status,
            earlier,
            sprint,
        };
        book.items.insert(key, row);
        let kind = match held {
            None => BoardItemEventKind::Added,
            Some(_) => BoardItemEventKind::Changed,
        };
        ids += 1;
        book.item_events.push(item_event(
            &board,
            ids,
            repo,
            issue,
            kind,
            actor,
            now,
            to.map(BoardStatus::named),
            old.map(BoardStatus::named),
        ));
        let change = match (book.settings.move_changes_state, reason) {
            (true, Some(reason)) => Some(IssueStateChange::Close(reason)),
            (true, None) if was_closing => Some(IssueStateChange::Reopen),
            _ => None,
        };
        st.board_ids = ids;
        let Some(change) = change else {
            return Ok(false);
        };
        let changed = st.change_issue_state(repo, issue, change, actor, now, viewer)?;
        Ok(changed && change == IssueStateChange::Reopen)
    }

    async fn remove_board_item(
        &self,
        org: &AccountId,
        number: u64,
        repo: &RepoId,
        issue: u64,
        viewer: IssueViewer,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        let mut st = self.state.locked();
        st.require_board_issue(repo, issue, viewer)?;
        let id = st.board_ids + 1;
        let book = st.boards.get_mut(org);
        let book = book.ok_or(PynError::BoardNotFound(number))?;
        let board = book.row(number)?.clone();
        let Some(old) = book.items.remove(&(number, repo.clone(), issue)) else {
            return Ok(false);
        };
        let had = board.statuses.iter().find(|s| Some(s.id) == old.status);
        let had = had.map(BoardStatus::named);
        let mut id = id;
        if let Some(sprint) = old.sprint.and_then(|s| book.sprint_ref(number, s)) {
            let kind = BoardItemEventKind::SprintRemoved;
            let mut e = item_event(&board, id, repo, issue, kind, actor, now, None, None);
            e.from_sprint = Some(sprint);
            book.item_events.push(e);
            id += 1;
        }
        let kind = BoardItemEventKind::Removed;
        book.item_events.push(item_event(
            &board, id, repo, issue, kind, actor, now, had, None,
        ));
        st.board_ids = id;
        Ok(true)
    }

    async fn board_item_sprint(
        &self,
        org: &AccountId,
        number: u64,
        repo: &RepoId,
        issue: u64,
    ) -> Result<Option<u64>> {
        let st = self.state.locked();
        Ok(st.boards.get(org).and_then(|b| {
            let held = b.items.get(&(number, repo.clone(), issue))?;
            b.sprint_number(number, held.sprint?)
        }))
    }

    async fn board_item_repos(&self, org: &AccountId, number: u64) -> Result<Vec<RepoId>> {
        let st = self.state.locked();
        let Some(book) = st.boards.get(org) else {
            return Ok(Vec::new());
        };
        let held = book
            .item_events
            .iter()
            .filter(|e| e.number == number && completion(e.kind))
            .map(|e| &e.repo);
        let repos: BTreeSet<RepoId> = book
            .items
            .keys()
            .filter(|(board, _, _)| *board == number)
            .map(|(_, repo, _)| repo)
            .chain(held)
            .cloned()
            .collect();
        Ok(repos.into_iter().collect())
    }

    async fn list_board_items(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        filter: BoardItemFilter,
        sprint: SprintScope,
        after: Option<&ItemCursor>,
        limit: usize,
    ) -> Result<Vec<BoardItem>> {
        let mut found = self
            .state
            .locked()
            .board_items(org, number, repos, sprint)?;
        found.retain(|i| {
            filter.takes(i.status)
                && after.is_none_or(|c| c.precedes(i.issue.created_at, &i.repo, i.issue.number))
        });
        found.sort_by(|a, b| {
            (b.issue.created_at, &a.repo, b.issue.number).cmp(&(
                a.issue.created_at,
                &b.repo,
                a.issue.number,
            ))
        });
        found.truncate(limit);
        Ok(found)
    }

    async fn list_sprint_items(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        sprint: SprintScope,
        narrow: ItemNarrow<'_>,
        after: Option<&ItemCursor>,
        limit: usize,
    ) -> Result<Vec<BoardItem>> {
        let filter = BoardItemFilter::All;
        let mut found = self
            .list_board_items(org, number, repos, filter, sprint, after, usize::MAX)
            .await?;
        found.retain(|i| takes(narrow, &i.issue));
        found.truncate(limit);
        Ok(found)
    }

    async fn sprints_with_items(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        narrow: ItemNarrow<'_>,
    ) -> Result<Vec<u64>> {
        let st = self.state.locked();
        let ids: Vec<u64> = st
            .boards
            .get(org)
            .and_then(|b| b.sprints.get(&number))
            .map(|s| s.rows.values().map(|s| s.id).collect())
            .unwrap_or_default();
        let mut out = Vec::new();
        for id in ids {
            let open = st.board_items(org, number, repos, SprintScope::Open(id))?;
            let done = st.board_items(org, number, repos, SprintScope::Completed(id))?;
            if open.iter().chain(&done).any(|i| takes(narrow, &i.issue)) {
                out.push(id);
            }
        }
        Ok(out)
    }

    async fn count_board_items(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        sprint: SprintScope,
    ) -> Result<Vec<(Option<u64>, u64)>> {
        let mut counts: BTreeMap<Option<u64>, u64> = BTreeMap::new();
        let found = self
            .state
            .locked()
            .board_items(org, number, repos, sprint)?;
        for item in found {
            *counts.entry(item.status).or_default() += 1;
        }
        Ok(counts.into_iter().collect())
    }

    async fn issue_boards(
        &self,
        org: &AccountId,
        repo: &RepoId,
        issue: u64,
    ) -> Result<Vec<IssueBoard>> {
        let st = self.state.locked();
        let Some(book) = st.boards.get(org) else {
            return Ok(Vec::new());
        };
        Ok(book
            .rows
            .values()
            .filter_map(|board| {
                let held = book.items.get(&(board.number, repo.clone(), issue))?;
                Some(IssueBoard {
                    number: board.number,
                    title: board.title.clone(),
                    status: board
                        .statuses
                        .iter()
                        .find(|s| Some(s.id) == held.status)
                        .cloned(),
                })
            })
            .collect())
    }

    async fn board_item_events(
        &self,
        org: &AccountId,
        after: Option<u64>,
        limit: usize,
    ) -> Result<Vec<BoardItemEvent>> {
        let st = self.state.locked();
        Ok(st
            .boards
            .get(org)
            .into_iter()
            .flat_map(|b| &b.item_events)
            .filter(|e| after.is_none_or(|a| e.id > a))
            .take(limit)
            .cloned()
            .collect())
    }
}
