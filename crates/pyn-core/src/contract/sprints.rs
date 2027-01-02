//! Sprints every `MetadataStore` must satisfy.

use chrono::NaiveDate;

use super::{Store, at, user};
use crate::audit::Actor;
use crate::board::{BoardStore, NewBoard};
use crate::sprint::{NewSprint, SprintEdit, SprintEventKind};
use crate::types::AccountId;
use crate::{PynError, UserId};

fn acme() -> AccountId {
    AccountId::new("o-acme")
}

fn day(d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2027, 1, d).unwrap_or_default()
}

fn new_sprint(title: &str, from: u32, to: u32) -> NewSprint {
    NewSprint {
        title: title.into(),
        starts_on: day(from),
        ends_on: day(to),
        now: at(1),
    }
}

async fn boards_of(boards: &dyn BoardStore, who: &UserId, count: usize) {
    for _ in 0..count {
        let new = NewBoard {
            title: "b".into(),
            description: String::new(),
            team: None,
            now: at(0),
        };
        boards
            .create_board(&acme(), new, Actor::from(who))
            .await
            .unwrap();
    }
}

pub async fn sprints_number_per_board_and_their_planned_days_do_not_overlap(store: Store) {
    let boards = store.boards();
    let alice = user("alice");
    let by = Actor::from(&alice);
    boards_of(boards, &alice, 2).await;
    let make = |board, from, to| {
        let org = acme();
        async move {
            boards
                .create_sprint(&org, board, new_sprint("s", from, to), by)
                .await
        }
    };
    assert_eq!(make(1, 1, 14).await.unwrap().number, 1);
    assert_eq!(make(2, 1, 14).await.unwrap().number, 1);
    assert_eq!(make(1, 15, 28).await.unwrap().number, 2);
    for (from, to) in [(14, 14), (10, 20), (1, 31), (28, 30)] {
        let over = make(1, from, to).await;
        assert!(
            matches!(over, Err(PynError::SprintOverlap(_))),
            "{from} {to}"
        );
    }
    let backwards = make(1, 31, 30).await;
    assert!(matches!(backwards, Err(PynError::InvalidRequest(_))));
    for year in [-9999, 10000] {
        let far = chrono::NaiveDate::from_ymd_opt(year, 1, 1).unwrap();
        let mut new = new_sprint("s", 1, 2);
        (new.starts_on, new.ends_on) = (far, far);
        let refused = boards.create_sprint(&acme(), 1, new, by).await;
        assert!(
            matches!(refused, Err(PynError::InvalidRequest(_))),
            "{year}"
        );
    }

    let org = acme();
    let moved = |to| SprintEdit {
        ends_on: Some(day(to)),
        ..SprintEdit::default()
    };
    let over = boards.edit_sprint(&org, 1, 1, moved(15), by, at(2)).await;
    assert!(matches!(over, Err(PynError::SprintOverlap(2))));
    // Its own days are free to it.
    let (before, after) = boards
        .edit_sprint(&org, 1, 1, moved(10), by, at(2))
        .await
        .unwrap();
    assert_eq!((before.ends_on, after.ends_on), (day(14), day(10)));
    assert_eq!(boards.sprint(&org, 1, 1).await.unwrap(), after);

    // A number is not given twice, and a deleted sprint's days are free.
    boards.delete_sprint(&org, 1, 2, by, at(3)).await.unwrap();
    assert!(matches!(
        boards.sprint(&org, 1, 2).await,
        Err(PynError::SprintNotFound(2))
    ));
    assert_eq!(make(1, 15, 28).await.unwrap().number, 3);
    let listed = boards.sprints(&org, 1).await.unwrap();
    assert_eq!(listed.iter().map(|s| s.number).collect::<Vec<_>>(), [1, 3]);
    assert!(matches!(
        boards.sprints(&org, 9).await,
        Err(PynError::BoardNotFound(9))
    ));
    assert!(matches!(
        make(9, 1, 2).await,
        Err(PynError::BoardNotFound(9))
    ));
}

pub async fn one_sprint_runs_on_a_board_and_a_completed_one_does_not_restart(store: Store) {
    let boards = store.boards();
    let alice = user("alice");
    let by = Actor::from(&alice);
    boards_of(boards, &alice, 2).await;
    let org = acme();
    for (board, from) in [(1, 1), (1, 11), (2, 1)] {
        boards
            .create_sprint(&org, board, new_sprint("s", from, from + 5), by)
            .await
            .unwrap();
    }
    let early = boards.complete_sprint(&org, 1, 1, by, at(2)).await;
    assert!(matches!(early, Err(PynError::SprintNotStarted(1))));

    // Planned dates start nothing, and do not limit when a sprint is started.
    let started = boards.start_sprint(&org, 1, 2, by, at(2)).await.unwrap();
    assert!(started.is_running());
    assert_eq!(started.started_at, Some(at(2)));
    let twice = boards.start_sprint(&org, 1, 2, by, at(3)).await;
    assert!(matches!(twice, Err(PynError::SprintStarted(2))));
    let second = boards.start_sprint(&org, 1, 1, by, at(3)).await;
    assert!(matches!(second, Err(PynError::SprintRunning(2))));
    boards.start_sprint(&org, 2, 1, by, at(3)).await.unwrap();

    let done = boards.complete_sprint(&org, 1, 2, by, at(4)).await.unwrap();
    assert_eq!(done.completed_at, Some(at(4)));
    for again in [
        boards.start_sprint(&org, 1, 2, by, at(5)).await,
        boards.complete_sprint(&org, 1, 2, by, at(5)).await,
    ] {
        assert!(matches!(again, Err(PynError::SprintCompleted(2))));
    }
    boards.start_sprint(&org, 1, 1, by, at(5)).await.unwrap();
    let missing = boards.start_sprint(&org, 1, 7, by, at(5)).await;
    assert!(matches!(missing, Err(PynError::SprintNotFound(7))));
}

pub async fn a_sprints_history_outlives_it_and_its_board(store: Store) {
    use SprintEventKind::*;
    let boards = store.boards();
    let (alice, carol) = (user("alice"), user("carol"));
    let by = Actor::from(&carol);
    boards_of(boards, &alice, 1).await;
    let org = acme();
    let made = boards
        .create_sprint(&org, 1, new_sprint("one", 1, 14), by)
        .await
        .unwrap();
    let edit = SprintEdit {
        title: Some("first".into()),
        ends_on: Some(day(12)),
        ..SprintEdit::default()
    };
    boards
        .edit_sprint(&org, 1, 1, edit.clone(), by, at(2))
        .await
        .unwrap();
    // Nothing to change, nothing recorded.
    boards
        .edit_sprint(&org, 1, 1, edit, by, at(3))
        .await
        .unwrap();
    boards.start_sprint(&org, 1, 1, by, at(4)).await.unwrap();
    boards.complete_sprint(&org, 1, 1, by, at(5)).await.unwrap();
    boards.delete_sprint(&org, 1, 1, by, at(6)).await.unwrap();
    boards
        .create_sprint(&org, 1, new_sprint("two", 1, 14), by)
        .await
        .unwrap();
    boards
        .delete_board(&org, 1, Actor::from(&alice), at(7))
        .await
        .unwrap();
    assert!(matches!(
        boards.sprints(&org, 1).await,
        Err(PynError::BoardNotFound(1))
    ));

    let events = boards.sprint_events(&org, None, 100).await.unwrap();
    assert_eq!(
        events.iter().map(|e| e.kind).collect::<Vec<_>>(),
        [
            Created,
            Retitled,
            Rescheduled,
            Started,
            Completed,
            Deleted,
            Created
        ]
    );
    assert!(events.windows(2).all(|w| w[0].id < w[1].id));
    assert!(
        events
            .iter()
            .all(|e| e.board_number == 1 && e.actor == carol)
    );
    assert!(events[..6].iter().all(|e| e.sprint_id == made.id));
    assert_eq!(events[1].from.as_deref(), Some("one"));
    assert_eq!(events[1].to.as_deref(), Some("first"));
    assert_eq!(events[2].from.as_deref(), Some("2027-01-01..2027-01-14"));
    assert_eq!(events[2].to.as_deref(), Some("2027-01-01..2027-01-12"));
    assert_eq!((events[5].title.as_str(), events[5].at), ("first", at(6)));
    let rest = boards
        .sprint_events(&org, Some(events[4].id), 1)
        .await
        .unwrap();
    assert_eq!(rest, [events[5].clone()]);
    // A name only history holds is still taken.
    assert!(store.author_appears(&carol).await.unwrap());
}
