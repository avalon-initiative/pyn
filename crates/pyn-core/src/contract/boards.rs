//! Boards every `MetadataStore` must satisfy.

use super::{Store, at, user};
use crate::audit::Actor;
use crate::board::{
    BoardEdit, BoardEventKind, BoardScope, BoardSettings, BoardSettingsEdit, BoardStatus,
    BoardStatusEdit, BoardStore, NewBoard, ORG_BOARDS_MAX,
};
use crate::types::{AccountId, TeamId};
use crate::{PynError, UserId};

// The accounts Postgres contract schemas hold.
fn acme() -> AccountId {
    AccountId::new("o-acme")
}

fn globex() -> AccountId {
    AccountId::new("o-globex")
}

fn new_board(title: &str, team: Option<&str>) -> NewBoard {
    NewBoard {
        title: title.into(),
        description: String::new(),
        team: team.map(TeamId::new),
        now: at(0),
    }
}

fn names(statuses: &[BoardStatus]) -> Vec<&str> {
    statuses.iter().map(|s| s.name.as_str()).collect()
}

fn renamed(name: &str) -> BoardStatusEdit {
    BoardStatusEdit {
        name: Some(name.into()),
        closes_as: None,
    }
}

async fn make(boards: &dyn BoardStore, org: &AccountId, title: &str, who: &UserId) -> u64 {
    boards
        .create_board(org, new_board(title, None), Actor::from(who))
        .await
        .unwrap()
        .unwrap()
        .number
}

pub async fn boards_number_per_organization_and_start_without_statuses(store: Store) {
    let boards = store.boards();
    let alice = user("alice");
    assert_eq!(make(boards, &acme(), "one", &alice).await, 1);
    let team = boards
        .create_board(&acme(), new_board("two", Some("t1")), Actor::from(&alice))
        .await
        .unwrap()
        .unwrap();
    assert_eq!((team.number, team.scope), (2, BoardScope::Teams));
    assert_eq!(team.teams, [TeamId::new("t1")]);
    assert_eq!(make(boards, &globex(), "one", &alice).await, 1);

    let first = boards.board(&acme(), 1).await.unwrap();
    assert_eq!(first.scope, BoardScope::Organization);
    assert!(first.teams.is_empty() && first.statuses.is_empty());

    // A number is not given twice.
    boards
        .delete_board(&acme(), 2, Actor::from(&alice), at(1))
        .await
        .unwrap();
    assert!(matches!(
        boards.board(&acme(), 2).await,
        Err(PynError::BoardNotFound(2))
    ));
    assert_eq!(make(boards, &acme(), "three", &alice).await, 3);
    let listed = boards.boards(&acme()).await.unwrap();
    assert_eq!(listed.iter().map(|b| b.number).collect::<Vec<_>>(), [1, 3]);
}

pub async fn an_organization_keeps_a_bounded_number_of_boards(store: Store) {
    let boards = store.boards();
    let alice = user("alice");
    for _ in 0..ORG_BOARDS_MAX {
        make(boards, &acme(), "b", &alice).await;
    }
    let over = boards
        .create_board(&acme(), new_board("b", None), Actor::from(&alice))
        .await;
    assert!(matches!(over, Err(PynError::InvalidRequest(_))));
}

pub async fn statuses_keep_their_ids_through_renames_and_reorders(store: Store) {
    let boards = store.boards();
    let alice = user("alice");
    let by = Actor::from(&alice);
    make(boards, &acme(), "b", &alice).await;
    for name in ["Todo", "Doing", "Done"] {
        boards
            .add_board_status(&acme(), 1, name, None, by, at(1))
            .await
            .unwrap();
    }
    let held = boards.board(&acme(), 1).await.unwrap().statuses;
    assert_eq!(names(&held), ["Todo", "Doing", "Done"]);
    let (todo, doing, done) = (held[0].id, held[1].id, held[2].id);

    let taken = boards
        .add_board_status(&acme(), 1, "todo", None, by, at(2))
        .await;
    assert!(matches!(taken, Err(PynError::BoardStatusExists(_))));
    let taken = boards
        .edit_board_status(&acme(), 1, doing, renamed("DONE"), by, at(2))
        .await;
    assert!(matches!(taken, Err(PynError::BoardStatusExists(_))));

    let (old, after) = boards
        .edit_board_status(&acme(), 1, doing, renamed("In review"), by, at(2))
        .await
        .unwrap();
    assert_eq!(old.name, "Doing");
    assert_eq!(after.statuses[1].id, doing);
    assert_eq!(after.updated_at, at(2));

    let (changed, after) = boards
        .reorder_board_statuses(&acme(), 1, &[done, todo, doing], by, at(3))
        .await
        .unwrap();
    assert!(changed);
    assert_eq!(names(&after.statuses), ["Done", "Todo", "In review"]);
    let (changed, _) = boards
        .reorder_board_statuses(&acme(), 1, &[done, todo, doing], by, at(4))
        .await
        .unwrap();
    assert!(!changed);
    for order in [
        vec![done, todo],
        vec![done, todo, todo],
        vec![done, todo, doing, 999_999],
    ] {
        let bad = boards
            .reorder_board_statuses(&acme(), 1, &order, by, at(4))
            .await;
        assert!(matches!(bad, Err(PynError::InvalidRequest(_))), "{order:?}");
    }
    // A later status goes last.
    let after = boards
        .add_board_status(&acme(), 1, "Blocked", None, by, at(5))
        .await
        .unwrap();
    assert_eq!(names(&after.statuses).last(), Some(&"Blocked"));
}

pub async fn removing_a_status_names_another_status_of_the_board_or_none(store: Store) {
    let boards = store.boards();
    let alice = user("alice");
    let by = Actor::from(&alice);
    for title in ["a", "b"] {
        make(boards, &acme(), title, &alice).await;
    }
    for (board, name) in [(1, "Todo"), (1, "Done"), (2, "Elsewhere")] {
        boards
            .add_board_status(&acme(), board, name, None, by, at(1))
            .await
            .unwrap();
    }
    let held = boards.board(&acme(), 1).await.unwrap().statuses;
    let other = boards.board(&acme(), 2).await.unwrap().statuses[0].id;
    let (todo, done) = (held[0].id, held[1].id);
    let org = acme();
    let remove = |status, to| boards.remove_board_status(&org, 1, status, to, by, at(2));

    let same = remove(todo, Some(todo)).await;
    assert!(matches!(same, Err(PynError::InvalidRequest(_))));
    for (status, to) in [(other, None), (todo, Some(other))] {
        let missing = remove(status, to).await;
        assert!(matches!(missing, Err(PynError::BoardStatusNotFound(id)) if id == other));
    }
    let (gone, after) = remove(todo, Some(done)).await.unwrap();
    assert_eq!(gone.name, "Todo");
    assert_eq!(names(&after.statuses), ["Done"]);
    let (_, after) = remove(done, None).await.unwrap();
    assert!(after.statuses.is_empty());
}

pub async fn a_boards_history_keeps_ids_and_names_after_it_is_gone(store: Store) {
    use BoardEventKind::*;
    let boards = store.boards();
    let (alice, admin) = (user("alice"), user("root"));
    let by = Actor::from(&alice);
    make(boards, &acme(), "Plan", &alice).await;
    for name in ["Todo", "Done"] {
        boards
            .add_board_status(&acme(), 1, name, None, by, at(1))
            .await
            .unwrap();
    }
    let held = boards.board(&acme(), 1).await.unwrap();
    let (todo, done) = (held.statuses[0].clone(), held.statuses[1].clone());
    boards
        .reorder_board_statuses(&acme(), 1, &[done.id, todo.id], by, at(2))
        .await
        .unwrap();
    boards
        .edit_board_status(&acme(), 1, todo.id, renamed("Next"), by, at(3))
        .await
        .unwrap();
    boards
        .remove_board_status(&acme(), 1, todo.id, Some(done.id), by, at(4))
        .await
        .unwrap();
    let edit = BoardEdit {
        title: Some("Roadmap".into()),
        description: Some("soon".into()),
    };
    let in_session = Actor {
        acting_admin: Some(&admin),
        ..by
    };
    boards
        .edit_board(&acme(), 1, edit.clone(), in_session, at(5))
        .await
        .unwrap();
    // Nothing to change, nothing recorded.
    boards
        .edit_board(&acme(), 1, edit, by, at(6))
        .await
        .unwrap();
    boards.delete_board(&acme(), 1, by, at(7)).await.unwrap();

    let events = boards.board_events(&acme(), None, 100).await.unwrap();
    assert_eq!(
        events.iter().map(|e| e.kind).collect::<Vec<_>>(),
        [
            Created,
            StatusAdded,
            StatusAdded,
            StatusesReordered,
            StatusRenamed,
            StatusRemoved,
            Retitled,
            Described,
            Deleted
        ]
    );
    assert!(events.windows(2).all(|w| w[0].id < w[1].id));
    assert!(
        events
            .iter()
            .all(|e| e.board_id == held.id && e.number == 1 && e.actor == alice)
    );
    assert_eq!(events[3].order, [done.clone(), todo.clone()]);
    let next = BoardStatus {
        id: todo.id,
        name: "Next".into(),
        closes_as: None,
    };
    assert_eq!(events[4].from.as_deref(), Some("Todo"));
    assert_eq!(events[4].status, Some(next.clone()));
    assert_eq!(
        (&events[5].status, &events[5].moved_to),
        (&Some(next), &Some(done))
    );
    assert_eq!(events[5].title, "Plan");
    assert_eq!(events[6].title, "Roadmap");
    assert_eq!(events[6].acting_admin.as_ref(), Some(&admin));
    assert_eq!(events[8].at, at(7));

    let rest = boards
        .board_events(&acme(), Some(events[6].id), 1)
        .await
        .unwrap();
    assert_eq!(rest, [events[7].clone()]);
    assert!(
        boards
            .board_events(&globex(), None, 100)
            .await
            .unwrap()
            .is_empty()
    );
}

pub async fn board_automations_are_on_until_an_organization_turns_them_off(store: Store) {
    let boards = store.boards();
    let on = BoardSettings::default();
    assert!(on.move_changes_state && on.reopen_restores_status);
    assert_eq!(boards.board_settings(&acme()).await.unwrap(), on);
    let off = BoardSettingsEdit {
        move_changes_state: Some(false),
        reopen_restores_status: None,
    };
    let (before, after) = boards.set_board_settings(&acme(), off).await.unwrap();
    assert_eq!((before, after), (on, off.applied(on)));
    assert_eq!(boards.board_settings(&acme()).await.unwrap(), after);
    assert_eq!(boards.board_settings(&globex()).await.unwrap(), on);
    // Settings made before any board leave the numbering as it was.
    assert_eq!(make(boards, &acme(), "one", &user("alice")).await, 1);
    assert_eq!(boards.board_settings(&acme()).await.unwrap(), after);
}
