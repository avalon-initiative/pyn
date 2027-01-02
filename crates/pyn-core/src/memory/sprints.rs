//! The in-memory sprint store.

use super::board_items::{completion, item_event};
use super::boards::ItemRow;
use super::boards::{BoardBook, take};
use super::*;
use crate::audit::Actor;
use crate::board::BoardStatus;
use crate::board_item::{BoardItemEvent, BoardItemEventKind, SprintClose, SprintRef};
use crate::issue::{IssueRepos, IssueState, IssueViewer};
use crate::sprint::{
    BOARD_SPRINTS_MAX, CarryTo, NewSprint, Sprint, SprintCounts, SprintEdit, SprintEvent,
    SprintEventKind, SprintStore, validate_sprint_dates,
};
use crate::types::AccountId;
use chrono::NaiveDate;

/// The sprints of one board.
#[derive(Default, Clone)]
pub(super) struct Sprints {
    /// The last sprint number given.
    last_number: u64,
    pub(super) rows: BTreeMap<u64, Sprint>,
}

fn event(
    board: (u64, u64),
    sprint: &Sprint,
    id: u64,
    kind: SprintEventKind,
    actor: Actor<'_>,
    at: DateTime<Utc>,
) -> SprintEvent {
    SprintEvent {
        id,
        board_id: board.0,
        board_number: board.1,
        sprint_id: sprint.id,
        number: sprint.number,
        kind,
        actor: actor.user.clone(),
        acting_admin: actor.acting_admin.cloned(),
        at,
        title: sprint.title.clone(),
        from: None,
        to: None,
    }
}

fn free(sprints: &Sprints, starts_on: NaiveDate, ends_on: NaiveDate, except: u64) -> Result<()> {
    match sprints
        .rows
        .values()
        .find(|s| s.number != except && s.overlaps(starts_on, ends_on))
    {
        Some(other) => Err(PynError::SprintOverlap(other.number)),
        None => Ok(()),
    }
}

/// How a sprint ends.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ending {
    Complete,
    Delete,
}

fn named(sprint: &Sprint) -> SprintRef {
    SprintRef {
        id: sprint.id,
        number: sprint.number,
        title: sprint.title.clone(),
    }
}

impl BoardBook {
    fn sprint_in(&self, board: u64, number: u64) -> Result<Sprint> {
        self.sprints
            .get(&board)
            .and_then(|s| s.rows.get(&number))
            .cloned()
            .ok_or(PynError::SprintNotFound(number))
    }

    pub(super) fn sprint_ref(&self, board: u64, id: u64) -> Option<SprintRef> {
        let rows = &self.sprints.get(&board)?.rows;
        rows.values().find(|s| s.id == id).map(named)
    }

    pub(super) fn sprint_number(&self, board: u64, id: u64) -> Option<u64> {
        self.sprint_ref(board, id).map(|s| s.number)
    }

    /// What completing the sprint recorded.
    pub(super) fn held_by(&self, board: u64, sprint: u64) -> impl Iterator<Item = &BoardItemEvent> {
        self.item_events.iter().filter(move |e| {
            e.number == board
                && completion(e.kind)
                && e.from_sprint.as_ref().is_some_and(|s| s.id == sprint)
        })
    }

    fn add_sprint(
        &mut self,
        board: u64,
        new: NewSprint,
        actor: Actor<'_>,
        ids: &mut u64,
    ) -> Result<Sprint> {
        let (at, sprints) = self.sprints_of(board)?;
        if sprints.rows.len() >= BOARD_SPRINTS_MAX {
            return Err(PynError::InvalidRequest(format!(
                "a board keeps at most {BOARD_SPRINTS_MAX} sprints"
            )));
        }
        free(sprints, new.starts_on, new.ends_on, 0)?;
        sprints.last_number += 1;
        let sprint = Sprint {
            id: take(ids),
            number: sprints.last_number,
            title: new.title,
            starts_on: new.starts_on,
            ends_on: new.ends_on,
            started_at: None,
            completed_at: None,
            created_at: new.now,
            updated_at: new.now,
        };
        sprints.rows.insert(sprint.number, sprint.clone());
        let mut e = event(
            at,
            &sprint,
            take(ids),
            SprintEventKind::Created,
            actor,
            new.now,
        );
        e.to = Some(sprint.planned());
        self.sprint_events.push(e);
        Ok(sprint)
    }

    /// The board's id and number, and its sprints.
    fn sprints_of(&mut self, board: u64) -> Result<((u64, u64), &mut Sprints)> {
        let id = self.row(board)?.id;
        Ok(((id, board), self.sprints.entry(board).or_default()))
    }
}

impl MemoryMetadataStore {
    /// Takes the issues out of the sprint, then completes or deletes it.
    #[allow(clippy::too_many_arguments)]
    fn end_sprint(
        &self,
        org: &AccountId,
        board: u64,
        number: u64,
        move_to: Option<CarryTo>,
        new: Option<NewSprint>,
        actor: Actor<'_>,
        now: DateTime<Utc>,
        ending: Ending,
    ) -> Result<(Sprint, Option<Sprint>)> {
        let mut st = self.state.locked();
        let mut ids = st.board_ids;
        let mut book = st.boards.get(org).cloned().unwrap_or_default();
        let held_by = book.row(board)?.clone();
        let mut sprint = book.sprint_in(board, number)?;
        if ending == Ending::Complete {
            sprint.check_complete()?;
        }
        let made = match new {
            Some(new) => {
                validate_sprint_dates(new.starts_on, new.ends_on)?;
                Some(book.add_sprint(board, new, actor, &mut ids)?)
            }
            None => None,
        };
        let move_to = made.as_ref().map(|s| CarryTo::Sprint(s.number)).or(move_to);
        sprint.check_carry(move_to)?;
        let target = match move_to {
            Some(CarryTo::Sprint(to)) if to == number => {
                return Err(PynError::InvalidRequest(
                    "move the issues to another sprint or to the backlog".into(),
                ));
            }
            Some(CarryTo::Sprint(to)) => {
                let target = book.sprint_in(board, to)?;
                if target.completed_at.is_some() {
                    return Err(PynError::SprintCompleted(to));
                }
                Some(target)
            }
            _ => None,
        };
        let left = named(&sprint);
        let mut moved = Vec::new();
        for ((b, repo, issue), held) in &mut book.items {
            if *b != board || held.sprint != Some(sprint.id) {
                continue;
            }
            let found = st.view(repo, *issue, IssueViewer::Team)?;
            let closed = found.state == IssueState::Closed;
            let to = target.as_ref().filter(|_| !closed);
            held.sprint = to.map(|s| s.id);
            let kind = match (ending, closed, to) {
                (Ending::Complete, true, _) => BoardItemEventKind::SprintFinished,
                (Ending::Complete, false, _) => BoardItemEventKind::SprintCarried,
                (Ending::Delete, _, Some(_)) => BoardItemEventKind::SprintMoved,
                (Ending::Delete, _, None) => BoardItemEventKind::SprintRemoved,
            };
            let completing = ending == Ending::Complete;
            let status = held_by.statuses.iter().find(|s| Some(s.id) == held.status);
            let status = status.filter(|_| completing).map(BoardStatus::named);
            let close = (completing && closed).then_some(SprintClose {
                reason: found.state_reason,
                at: found.closed_at,
            });
            moved.push((repo.clone(), *issue, kind, to.map(named), status, close));
        }
        for (repo, issue, kind, to, status, close) in moved {
            let mut e = item_event(
                &held_by,
                take(&mut ids),
                &repo,
                issue,
                kind,
                actor,
                now,
                status,
                None,
            );
            (e.sprint, e.from_sprint, e.closed) = (to, Some(left.clone()), close);
            book.item_events.push(e);
        }
        let sprints = book.sprints.entry(board).or_default();
        let kind = match ending {
            Ending::Complete => {
                sprint.completed_at = Some(now);
                sprint.updated_at = now;
                sprints.rows.insert(number, sprint.clone());
                SprintEventKind::Completed
            }
            Ending::Delete => {
                sprints.rows.remove(&number);
                SprintEventKind::Deleted
            }
        };
        let mut e = event(
            (held_by.id, board),
            &sprint,
            take(&mut ids),
            kind,
            actor,
            now,
        );
        if ending == Ending::Delete {
            e.from = Some(sprint.planned());
        }
        book.sprint_events.push(e);
        st.board_ids = ids;
        st.boards.insert(org.clone(), book);
        Ok((sprint, made))
    }

    /// Changes one sprint with `change`, which says what to record.
    fn sprint_write(
        &self,
        org: &AccountId,
        board: u64,
        number: u64,
        actor: Actor<'_>,
        now: DateTime<Utc>,
        change: impl FnOnce(&Sprints, &mut Sprint) -> Result<SprintEventKind>,
    ) -> Result<Sprint> {
        self.board_write(org, |book, ids| {
            let (at, sprints) = book.sprints_of(board)?;
            let mut next = sprints
                .rows
                .get(&number)
                .cloned()
                .ok_or(PynError::SprintNotFound(number))?;
            let kind = change(sprints, &mut next)?;
            next.updated_at = now;
            sprints.rows.insert(number, next.clone());
            let e = event(at, &next, take(ids), kind, actor, now);
            book.sprint_events.push(e);
            Ok(next)
        })
    }
}

#[async_trait]
impl SprintStore for MemoryMetadataStore {
    async fn create_sprint(
        &self,
        org: &AccountId,
        board: u64,
        new: NewSprint,
        actor: Actor<'_>,
    ) -> Result<Sprint> {
        validate_sprint_dates(new.starts_on, new.ends_on)?;
        self.board_write(org, |book, ids| book.add_sprint(board, new, actor, ids))
    }

    async fn sprint(&self, org: &AccountId, board: u64, number: u64) -> Result<Sprint> {
        self.sprints(org, board)
            .await?
            .into_iter()
            .find(|s| s.number == number)
            .ok_or(PynError::SprintNotFound(number))
    }

    async fn sprints(&self, org: &AccountId, board: u64) -> Result<Vec<Sprint>> {
        let st = self.state.locked();
        let book = st
            .boards
            .get(org)
            .filter(|b| b.rows.contains_key(&board))
            .ok_or(PynError::BoardNotFound(board))?;
        Ok(book
            .sprints
            .get(&board)
            .map(|s| s.rows.values().cloned().collect())
            .unwrap_or_default())
    }

    async fn edit_sprint(
        &self,
        org: &AccountId,
        board: u64,
        number: u64,
        edit: SprintEdit,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<(Sprint, Sprint)> {
        self.board_write(org, |book, ids| {
            let (at, sprints) = book.sprints_of(board)?;
            let before = sprints
                .rows
                .get(&number)
                .cloned()
                .ok_or(PynError::SprintNotFound(number))?;
            let mut after = before.clone();
            if let Some(title) = edit.title {
                after.title = title;
            }
            after.starts_on = edit.starts_on.unwrap_or(after.starts_on);
            after.ends_on = edit.ends_on.unwrap_or(after.ends_on);
            if after == before {
                return Ok((before, after));
            }
            validate_sprint_dates(after.starts_on, after.ends_on)?;
            free(sprints, after.starts_on, after.ends_on, number)?;
            after.updated_at = now;
            sprints.rows.insert(number, after.clone());
            let changes = [
                (
                    SprintEventKind::Retitled,
                    before.title.clone(),
                    after.title.clone(),
                ),
                (
                    SprintEventKind::Rescheduled,
                    before.planned(),
                    after.planned(),
                ),
            ];
            for (kind, from, to) in changes {
                if from != to {
                    let mut e = event(at, &after, take(ids), kind, actor, now);
                    (e.from, e.to) = (Some(from), Some(to));
                    book.sprint_events.push(e);
                }
            }
            Ok((before, after))
        })
    }

    async fn delete_sprint(
        &self,
        org: &AccountId,
        board: u64,
        number: u64,
        move_to: Option<CarryTo>,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<Sprint> {
        let kind = Ending::Delete;
        let ended = self.end_sprint(org, board, number, move_to, None, actor, now, kind)?;
        Ok(ended.0)
    }

    async fn start_sprint(
        &self,
        org: &AccountId,
        board: u64,
        number: u64,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<Sprint> {
        self.sprint_write(org, board, number, actor, now, |sprints, sprint| {
            sprint.check_start()?;
            if let Some(other) = sprints.rows.values().find(|s| s.is_running()) {
                return Err(PynError::SprintRunning(other.number));
            }
            sprint.started_at = Some(now);
            Ok(SprintEventKind::Started)
        })
    }

    async fn complete_sprint(
        &self,
        org: &AccountId,
        board: u64,
        number: u64,
        move_to: Option<CarryTo>,
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<Sprint> {
        let kind = Ending::Complete;
        let ended = self.end_sprint(org, board, number, move_to, None, actor, now, kind)?;
        Ok(ended.0)
    }

    async fn complete_sprint_into_new(
        &self,
        org: &AccountId,
        board: u64,
        number: u64,
        new: NewSprint,
        actor: Actor<'_>,
    ) -> Result<(Sprint, Sprint)> {
        let (now, kind) = (new.now, Ending::Complete);
        let ended = self.end_sprint(org, board, number, None, Some(new), actor, now, kind)?;
        match ended {
            (done, Some(made)) => Ok((done, made)),
            (done, None) => Err(PynError::SprintNotFound(done.number)),
        }
    }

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
    ) -> Result<()> {
        let mut st = self.state.locked();
        st.require_board_issue(repo, issue, viewer)?;
        let mut ids = st.board_ids;
        let book = st.boards.get_mut(org);
        let book = book.ok_or(PynError::BoardNotFound(board))?;
        let held_by = book.row(board)?.clone();
        let sprint = book.sprint_in(board, number)?;
        if sprint.completed_at.is_some() {
            return Err(PynError::SprintCompleted(number));
        }
        let elsewhere = book.items.iter().find_map(|((b, r, i), held)| {
            let id = held
                .sprint
                .filter(|_| *b != board && r == repo && *i == issue)?;
            Some((*b, book.sprint_number(*b, id)?))
        });
        if let Some((other, sprint)) = elsewhere {
            return Err(PynError::IssueInSprint {
                board: other,
                sprint,
            });
        }
        let key = (board, repo.clone(), issue);
        let held = book.items.get(&key).copied();
        if held.is_some_and(|h| h.sprint == Some(sprint.id)) {
            return Ok(());
        }
        if held.is_none() {
            let kind = BoardItemEventKind::Added;
            let added = item_event(
                &held_by,
                take(&mut ids),
                repo,
                issue,
                kind,
                actor,
                now,
                None,
                None,
            );
            book.item_events.push(added);
        }
        let from = held
            .and_then(|h| h.sprint)
            .and_then(|id| book.sprint_ref(board, id));
        let kind = match from {
            Some(_) => BoardItemEventKind::SprintMoved,
            None => BoardItemEventKind::SprintAdded,
        };
        let mut e = item_event(
            &held_by,
            take(&mut ids),
            repo,
            issue,
            kind,
            actor,
            now,
            None,
            None,
        );
        e.sprint = Some(named(&sprint));
        e.from_sprint = from;
        book.item_events.push(e);
        let rank = take(&mut ids);
        let last = || ItemRow {
            rank,
            ..ItemRow::default()
        };
        book.items.entry(key).or_insert_with(last).sprint = Some(sprint.id);
        st.board_ids = ids;
        Ok(())
    }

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
    ) -> Result<bool> {
        let mut st = self.state.locked();
        st.require_board_issue(repo, issue, viewer)?;
        let mut ids = st.board_ids;
        let book = st.boards.get_mut(org);
        let book = book.ok_or(PynError::BoardNotFound(board))?;
        let held_by = book.row(board)?.clone();
        let sprint = book.sprint_in(board, number)?;
        if sprint.completed_at.is_some() {
            return Err(PynError::SprintCompleted(number));
        }
        let Some(held) = book
            .items
            .get_mut(&(board, repo.clone(), issue))
            .filter(|h| h.sprint == Some(sprint.id))
        else {
            return Ok(false);
        };
        held.sprint = None;
        let kind = BoardItemEventKind::SprintRemoved;
        let mut e = item_event(
            &held_by,
            take(&mut ids),
            repo,
            issue,
            kind,
            actor,
            now,
            None,
            None,
        );
        e.from_sprint = Some(named(&sprint));
        book.item_events.push(e);
        st.board_ids = ids;
        Ok(true)
    }

    async fn sprint_counts(
        &self,
        org: &AccountId,
        board: u64,
        repos: &IssueRepos,
    ) -> Result<Vec<SprintCounts>> {
        let st = self.state.locked();
        let book = st
            .boards
            .get(org)
            .filter(|b| b.rows.contains_key(&board))
            .ok_or(PynError::BoardNotFound(board))?;
        let open_now = book.items.iter().filter_map(|((b, repo, issue), held)| {
            (*b == board).then_some((held.sprint?, repo, *issue, None))
        });
        let completed = book
            .item_events
            .iter()
            .filter(|e| e.number == board && completion(e.kind))
            .filter_map(|e| {
                let closed = e.kind == BoardItemEventKind::SprintFinished;
                Some((e.from_sprint.as_ref()?.id, &e.repo, e.issue, Some(closed)))
            });
        let mut out: BTreeMap<u64, SprintCounts> = BTreeMap::new();
        for (sprint_id, repo, issue, was_closed) in open_now.chain(completed) {
            if st.ensure_not_deleted(repo).is_err() {
                continue;
            }
            let Ok(found) = st.view(repo, issue, IssueViewer::Team) else {
                continue;
            };
            let counts = out.entry(sprint_id).or_insert(SprintCounts {
                sprint_id,
                ..SprintCounts::default()
            });
            counts.all += 1;
            let readable = repos
                .viewer(repo)
                .is_some_and(|v| st.view(repo, issue, v).is_ok());
            if readable {
                match was_closed.unwrap_or(found.state == IssueState::Closed) {
                    true => counts.closed += 1,
                    false => counts.open += 1,
                }
            }
        }
        Ok(out.into_values().collect())
    }

    async fn sprint_events(
        &self,
        org: &AccountId,
        after: Option<u64>,
        limit: usize,
    ) -> Result<Vec<SprintEvent>> {
        let st = self.state.locked();
        Ok(st
            .boards
            .get(org)
            .map(|b| {
                b.sprint_events
                    .iter()
                    .filter(|e| after.is_none_or(|a| e.id > a))
                    .take(limit)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default())
    }
}
