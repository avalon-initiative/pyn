//! Board items in memory.

use std::cmp::Ordering;
use std::sync::LazyLock;

use super::boards::{BoardBook, ItemRow};
use super::*;
use crate::audit::Actor;
use crate::board::BoardStatus;
use crate::board_item::{
    BoardItem, BoardItemEvent, BoardItemEventKind, BoardItemPage, BoardItemStore, IssueBoard,
    ItemNarrow, SprintScope,
};
use crate::board_query::{
    GroupCount, GroupKey, ItemPlace, ItemQuery, ItemRef, Sort, SortKey, SortValue, Test,
};
use crate::issue::{Issue, IssueRepos, IssueStateChange, IssueViewer};
use crate::paging::ItemCursor;
use crate::sync::Locked;
use crate::types::AccountId;

/// One key for the process, as nothing here outlives it.
static CURSOR_KEY: LazyLock<[u8; 32]> = LazyLock::new(|| {
    let mut key = [0u8; 32];
    // Without a random source the key stays zero, which only a test store meets.
    let _ = getrandom::fill(&mut key);
    key
});

/// A matched item with where it stands.
type Placed = (BoardItem, ItemPlace);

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
        let item = |repo: &RepoId, issue: u64, held: Option<&ItemRow>| {
            let found = self.view(repo, issue, repos.viewer(repo)?).ok()?;
            Some(BoardItem {
                repo: repo.clone(),
                issue: found,
                status: held.and_then(|h| h.status),
                sprint: held
                    .and_then(|h| h.sprint)
                    .and_then(|id| book.sprint_number(number, id)),
                carried_over: None,
                status_name: None,
            })
        };
        if let SprintScope::Completed(id) = sprint {
            return Ok(book
                .held_by(number, id)
                .filter_map(|e| {
                    let held = book.items.get(&(number, e.repo.clone(), e.issue));
                    let mut found = item(&e.repo, e.issue, held)?;
                    found.status = e.status.as_ref().map(|s| s.id);
                    found.status_name = e.status.as_ref().map(|s| s.name.clone());
                    found.as_recorded(e.closed);
                    Some(found)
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
            .filter_map(|((_, repo, issue), held)| item(repo, *issue, Some(held)))
            .collect())
    }

    /// Whether the item is what `test` says.
    fn holds(
        &self,
        book: &BoardBook,
        number: u64,
        item: &BoardItem,
        teams: bool,
        test: &Test,
    ) -> bool {
        let issue = &item.issue;
        let is = |held: &str, name: &str| held.to_lowercase() == *name;
        match test {
            Test::Status(id) => item.status == Some(*id),
            Test::HasStatus => item.status.is_some(),
            Test::RecordedStatus(name) => item.status_name.as_ref().is_some_and(|s| is(s, name)),
            Test::Repo(id) => item.repo == *id,
            Test::Label(name) => issue.labels.iter().any(|l| is(&l.name, name)),
            Test::HasLabel => !issue.labels.is_empty(),
            Test::Assignee(name) => issue.assignees.iter().any(|a| is(a.as_str(), name)),
            Test::Team(slug) => teams && issue.team_assignees.iter().any(|t| is(&t.slug, slug)),
            Test::HasAssignee => {
                !issue.assignees.is_empty() || (teams && !issue.team_assignees.is_empty())
            }
            Test::Milestone(title) => issue
                .milestone
                .as_ref()
                .is_some_and(|m| is(&m.title, title)),
            Test::HasMilestone => issue.milestone.is_some(),
            Test::Type(name) => is(issue.issue_type.as_str(), name),
            Test::State(state) => issue.state == *state,
            Test::Sprint(n) => item.sprint == Some(*n),
            Test::HeldSprint(id) => book
                .held_by(number, *id)
                .any(|e| e.repo == item.repo && e.issue == issue.number),
            Test::HasSprint => item.sprint.is_some(),
            Test::Text(text) => {
                issue.title.to_lowercase().contains(text.as_str())
                    || issue.body.to_lowercase().contains(text.as_str())
            }
            Test::Number(n) => issue.number == *n,
        }
    }

    /// The items of `query`'s sprint scope with their place, in no order, and those its clauses take.
    fn queried(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        query: &ItemQuery,
    ) -> Result<Vec<Placed>> {
        let all = self.board_items(org, number, repos, query.sprint)?;
        let book = self
            .boards
            .get(org)
            .ok_or(PynError::BoardNotFound(number))?;
        let statuses = &book
            .rows
            .get(&number)
            .ok_or(PynError::BoardNotFound(number))?
            .statuses;
        let placed: Vec<Placed> = all
            .into_iter()
            .map(|item| {
                let held = book
                    .items
                    .get(&(number, item.repo.clone(), item.issue.number));
                let rank = held.map_or(i64::MAX, |h| h.rank.cast_signed());
                let name = self.repos.get(&item.repo).map(|r| r.name.to_lowercase());
                let value = match query.sort.key {
                    SortKey::Manual => held.map(|h| SortValue::Number(h.rank.cast_signed())),
                    SortKey::Number => Some(SortValue::Number(item.issue.number.cast_signed())),
                    SortKey::Title => Some(SortValue::Text(item.issue.title.to_lowercase())),
                    SortKey::Status => statuses
                        .iter()
                        .position(|s| Some(s.id) == item.status)
                        .map(|at| SortValue::Number(at.try_into().unwrap_or(i64::MAX))),
                    SortKey::Type => Some(SortValue::Text(item.issue.issue_type.as_str().into())),
                    SortKey::Repo => name.map(SortValue::Text),
                    SortKey::Sprint => item.sprint.map(|n| SortValue::Number(n.cast_signed())),
                    SortKey::Milestone => {
                        let found = item.issue.milestone.as_ref();
                        found.map(|m| SortValue::Text(m.title.to_lowercase()))
                    }
                    SortKey::Assignee => {
                        let names = item.issue.assignees.iter();
                        names
                            .map(|a| a.as_str().to_lowercase())
                            .min()
                            .map(SortValue::Text)
                    }
                    SortKey::Created => {
                        Some(SortValue::Number(item.issue.created_at.timestamp_micros()))
                    }
                    SortKey::Updated => {
                        Some(SortValue::Number(item.issue.updated_at.timestamp_micros()))
                    }
                };
                let place = ItemPlace {
                    value,
                    rank,
                    repo: item.repo.to_string(),
                    number: item.issue.number,
                };
                (item, place)
            })
            .collect();
        Ok(placed
            .into_iter()
            .filter(|(item, _)| {
                let teams = query.teams.contains(&item.repo);
                query.clauses.iter().all(|c| {
                    c.negated
                        != c.any
                            .iter()
                            .any(|a| a.inverted != self.holds(book, number, item, teams, &a.test))
                })
            })
            .collect())
    }

    /// Puts the issue on the board, or moves it, with `status`; true when it reopened the issue.
    #[allow(clippy::too_many_arguments)]
    fn put_item(
        &mut self,
        org: &AccountId,
        number: u64,
        repo: &RepoId,
        issue: u64,
        status: Option<u64>,
        viewer: IssueViewer,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        let mut ids = self.board_ids;
        let book = self.boards.get_mut(org);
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
        ids += 1;
        let rank = held.map_or(ids, |h| h.rank);
        let row = ItemRow {
            status,
            earlier,
            sprint,
            rank,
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
        self.board_ids = ids;
        let Some(change) = change else {
            return Ok(false);
        };
        let changed = self.change_issue_state(repo, issue, change, actor, now, viewer)?;
        Ok(changed && change == IssueStateChange::Reopen)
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
        closed: None,
    }
}

fn not_on_board() -> PynError {
    PynError::InvalidRequest("the issue is not on the board".into())
}

fn compare(a: &ItemPlace, b: &ItemPlace, sort: Sort) -> Ordering {
    let value = match (&a.value, &b.value) {
        (Some(a), Some(b)) if sort.descending => b.cmp(a),
        (Some(a), Some(b)) => a.cmp(b),
        (a, b) => a.is_none().cmp(&b.is_none()),
    };
    value.then_with(|| (a.rank, &a.repo, a.number).cmp(&(b.rank, &b.repo, b.number)))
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
        st.put_item(org, number, repo, issue, status, viewer, actor, now)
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
        query: &ItemQuery,
        after: Option<&str>,
        limit: usize,
    ) -> Result<BoardItemPage> {
        let (board, mut found) = {
            let st = self.state.locked();
            let found = st.queried(org, number, repos, query)?;
            let book = st.boards.get(org);
            let board = book.and_then(|b| b.rows.get(&number));
            (board.ok_or(PynError::BoardNotFound(number))?.id, found)
        };
        let after = after
            .map(|c| ItemPlace::open(c, &CURSOR_KEY, board, query.sort))
            .transpose()?;
        found.retain(|(i, place)| {
            let behind = |a| compare(a, place, query.sort) == Ordering::Less;
            query.status.takes(i.status) && after.as_ref().is_none_or(behind)
        });
        found.sort_by(|a, b| compare(&a.1, &b.1, query.sort));
        let more = found.len() > limit;
        found.truncate(limit);
        let next_after = found
            .last()
            .filter(|_| more)
            .map(|(_, place)| place.seal(&CURSOR_KEY, board, query.sort))
            .transpose()?;
        Ok(BoardItemPage {
            items: found.into_iter().map(|(i, _)| i).collect(),
            next_after,
        })
    }

    async fn move_board_item(
        &self,
        org: &AccountId,
        number: u64,
        repo: &RepoId,
        issue: u64,
        status: Option<Option<u64>>,
        after: Option<&ItemRef>,
        viewer: IssueViewer,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<bool> {
        let mut st = self.state.locked();
        st.require_board_issue(repo, issue, viewer)?;
        let book = st.boards.get(org);
        let book = book.ok_or(PynError::BoardNotFound(number))?;
        let key = (number, repo.clone(), issue);
        let on = |repo: &RepoId, issue: u64| {
            let held = book.items.get(&(number, repo.clone(), issue));
            held.map(|h| h.rank).ok_or_else(not_on_board)
        };
        on(repo, issue)?;
        let behind = after.map(|a| on(&a.repo, a.number)).transpose()?;
        let mut reopened = false;
        if let Some(status) = status {
            reopened = st.put_item(org, number, repo, issue, status, viewer, actor, now)?;
        }
        if after.is_some_and(|a| a.repo == *repo && a.number == issue) {
            return Ok(reopened);
        }
        let book = st.boards.get_mut(org);
        let book = book.ok_or(PynError::BoardNotFound(number))?;
        let mut order: Vec<_> = book
            .items
            .iter()
            .filter(|(k, _)| k.0 == number)
            .map(|(k, h)| {
                let moved = *k == key;
                let at = if moved { behind.unwrap_or(0) } else { h.rank };
                ((at, moved), k.clone(), h.rank)
            })
            .collect();
        order.sort();
        let mut ranks: Vec<u64> = order.iter().map(|(_, _, rank)| *rank).collect();
        ranks.sort_unstable();
        for ((_, key, _), rank) in order.into_iter().zip(ranks) {
            if let Some(held) = book.items.get_mut(&key) {
                held.rank = rank;
            }
        }
        Ok(reopened)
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
        let mut found = self
            .state
            .locked()
            .board_items(org, number, repos, sprint)?;
        found.retain(|i| {
            takes(narrow, &i.issue)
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
        query: &ItemQuery,
    ) -> Result<Vec<(Option<u64>, u64)>> {
        let mut counts: BTreeMap<Option<u64>, u64> = BTreeMap::new();
        let found = self.state.locked().queried(org, number, repos, query)?;
        for (item, _) in found {
            *counts.entry(item.status).or_default() += 1;
        }
        Ok(counts.into_iter().collect())
    }

    async fn group_board_items(
        &self,
        org: &AccountId,
        number: u64,
        repos: &IssueRepos,
        query: &ItemQuery,
        group: GroupKey,
    ) -> Result<Vec<GroupCount>> {
        let st = self.state.locked();
        let found = st.queried(org, number, repos, query)?;
        let book = st.boards.get(org).ok_or(PynError::BoardNotFound(number))?;
        let statuses = &book
            .rows
            .get(&number)
            .ok_or(PynError::BoardNotFound(number))?
            .statuses;
        // By lowercase value, showing its least spelling.
        let mut counts: BTreeMap<Option<String>, (Option<String>, u64)> = BTreeMap::new();
        for (item, _) in found.iter().filter(|(i, _)| query.status.takes(i.status)) {
            let issue = &item.issue;
            let mut values: Vec<String> = match group {
                GroupKey::Status => {
                    let now = statuses.iter().find(|s| Some(s.id) == item.status);
                    let now = || now.map(|s| s.name.clone());
                    item.status_name.clone().or_else(now).into_iter().collect()
                }
                GroupKey::Assignee => {
                    let seen = query.teams.contains(&item.repo);
                    let teams = issue.team_assignees.iter().filter(|_| seen);
                    let teams = teams.map(|t| format!("@{}", t.slug));
                    issue
                        .assignees
                        .iter()
                        .map(|a| a.to_string())
                        .chain(teams)
                        .collect()
                }
                GroupKey::Label => issue.labels.iter().map(|l| l.name.clone()).collect(),
                GroupKey::Repo => st
                    .repos
                    .get(&item.repo)
                    .map(|r| r.name.clone())
                    .into_iter()
                    .collect(),
                GroupKey::Sprint => item.sprint.map(|n| n.to_string()).into_iter().collect(),
                GroupKey::Milestone => issue
                    .milestone
                    .as_ref()
                    .map(|m| m.title.clone())
                    .into_iter()
                    .collect(),
                GroupKey::Type => vec![issue.issue_type.as_str().into()],
            };
            let none = values.is_empty().then_some(None);
            for value in values.drain(..).map(Some).chain(none) {
                let key = value.as_ref().map(|v| v.to_lowercase());
                let held = counts.entry(key).or_insert_with(|| (value.clone(), 0));
                held.0 = held.0.take().min(value);
                held.1 += 1;
            }
        }
        Ok(counts.into_values().collect())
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
