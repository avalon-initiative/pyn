//! The in-memory sprint store.

use super::boards::{BoardBook, take};
use super::*;
use crate::audit::Actor;
use crate::sprint::{
    BOARD_SPRINTS_MAX, NewSprint, Sprint, SprintEdit, SprintEvent, SprintEventKind, SprintStore,
    validate_sprint_dates,
};
use crate::types::AccountId;
use chrono::NaiveDate;

/// The sprints of one board.
#[derive(Default, Clone)]
pub(super) struct Sprints {
    /// The last sprint number given.
    last_number: u64,
    rows: BTreeMap<u64, Sprint>,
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

impl BoardBook {
    /// The board's id and number, and its sprints.
    fn sprints_of(&mut self, board: u64) -> Result<((u64, u64), &mut Sprints)> {
        let id = self.row(board)?.id;
        Ok(((id, board), self.sprints.entry(board).or_default()))
    }
}

impl MemoryMetadataStore {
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
        self.board_write(org, |book, ids| {
            let (at, sprints) = book.sprints_of(board)?;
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
            book.sprint_events.push(e);
            Ok(sprint)
        })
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
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<Sprint> {
        self.board_write(org, |book, ids| {
            let (at, sprints) = book.sprints_of(board)?;
            let gone = sprints
                .rows
                .remove(&number)
                .ok_or(PynError::SprintNotFound(number))?;
            let mut e = event(at, &gone, take(ids), SprintEventKind::Deleted, actor, now);
            e.from = Some(gone.planned());
            book.sprint_events.push(e);
            Ok(gone)
        })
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
        actor: Actor<'_>,
        now: DateTime<Utc>,
    ) -> Result<Sprint> {
        self.sprint_write(org, board, number, actor, now, |_, sprint| {
            sprint.check_complete()?;
            sprint.completed_at = Some(now);
            Ok(SprintEventKind::Completed)
        })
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
