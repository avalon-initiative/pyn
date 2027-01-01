//! Board items in memory.

use super::*;
use crate::audit::Actor;
use crate::board::BoardStatus;
use crate::board_item::{
    BoardItem, BoardItemEvent, BoardItemEventKind, BoardItemFilter, BoardItemStore, IssueBoard,
};
use crate::issue::{Issue, IssueRepos, IssueViewer};
use crate::paging::ItemCursor;
use crate::sync::Locked;
use crate::types::AccountId;

impl State {
    /// The board's items of `repos` that their viewer sees, with each status.
    fn board_items(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
    ) -> Result<Vec<(RepoId, Issue, Option<u64>)>> {
        let book = self.boards.get(org);
        let book = book
            .filter(|b| b.rows.contains_key(&number))
            .ok_or(PynError::BoardNotFound(number))?;
        Ok(book
            .items
            .iter()
            .filter(|((board, _, _), _)| *board == number)
            .filter_map(|((_, repo, issue), status)| {
                let found = self.view(repo, *issue, repos.viewer(repo)?).ok()?;
                Some((repo.clone(), found, *status))
            })
            .collect())
    }

    /// `IssueNotFound` unless `viewer` sees the issue.
    fn require_board_issue(&self, repo: &RepoId, issue: u64, viewer: IssueViewer) -> Result<()> {
        self.ensure_not_deleted(repo)?;
        self.view(repo, issue, viewer).map(drop)
    }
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
    }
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
    ) -> Result<()> {
        let mut st = self.state.locked();
        st.require_board_issue(repo, issue, viewer)?;
        let mut ids = st.board_ids;
        let book = st.boards.get_mut(org);
        let book = book.ok_or(PynError::BoardNotFound(number))?;
        let board = book.row(number)?.clone();
        let named = |id: u64| board.statuses.iter().find(|s| s.id == id).cloned();
        let to = status
            .map(|id| named(id).ok_or(PynError::BoardStatusNotFound(id)))
            .transpose()?;
        let (kind, from) = match book.items.insert((number, repo.clone(), issue), status) {
            None => (BoardItemEventKind::Added, None),
            Some(old) if old == status => return Ok(()),
            Some(old) => (BoardItemEventKind::Changed, old.and_then(named)),
        };
        ids += 1;
        book.item_events.push(item_event(
            &board, ids, repo, issue, kind, actor, now, to, from,
        ));
        st.board_ids = ids;
        Ok(())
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
        let had = old.and_then(|o| board.statuses.iter().find(|s| s.id == o).cloned());
        let kind = BoardItemEventKind::Removed;
        book.item_events.push(item_event(
            &board, id, repo, issue, kind, actor, now, had, None,
        ));
        st.board_ids = id;
        Ok(true)
    }

    async fn board_item_repos(&self, org: &AccountId, number: u64) -> Result<Vec<RepoId>> {
        let st = self.state.locked();
        let repos: BTreeSet<RepoId> = st
            .boards
            .get(org)
            .into_iter()
            .flat_map(|b| b.items.keys())
            .filter(|(board, _, _)| *board == number)
            .map(|(_, repo, _)| repo.clone())
            .collect();
        Ok(repos.into_iter().collect())
    }

    async fn list_board_items(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        filter: BoardItemFilter,
        after: Option<&ItemCursor>,
        limit: usize,
    ) -> Result<Vec<BoardItem>> {
        let mut found = self.state.locked().board_items(org, number, repos)?;
        found.retain(|(r, i, status)| {
            filter.takes(*status) && after.is_none_or(|c| c.precedes(i.created_at, r, i.number))
        });
        found.sort_by(|(ra, a, _), (rb, b, _)| {
            (b.created_at, ra, b.number).cmp(&(a.created_at, rb, a.number))
        });
        found.truncate(limit);
        Ok(found
            .into_iter()
            .map(|(repo, issue, status)| BoardItem {
                repo,
                issue,
                status,
            })
            .collect())
    }

    async fn count_board_items(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
    ) -> Result<Vec<(Option<u64>, u64)>> {
        let mut counts: BTreeMap<Option<u64>, u64> = BTreeMap::new();
        for (_, _, status) in self.state.locked().board_items(org, number, repos)? {
            *counts.entry(status).or_default() += 1;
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
                let status = book.items.get(&(board.number, repo.clone(), issue))?;
                Some(IssueBoard {
                    number: board.number,
                    title: board.title.clone(),
                    status: board
                        .statuses
                        .iter()
                        .find(|s| Some(s.id) == *status)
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
