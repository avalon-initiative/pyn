//! Board items every `MetadataStore` must satisfy.

use super::{Store, at, delete_repo, repo_record, user};
use crate::audit::Actor;
use crate::board::BoardStore;
use crate::board::{BoardSettingsEdit, BoardStatusEdit, NewBoard};
use crate::board_item::{BoardItemEventKind, BoardItemFilter, SprintScope};
use crate::issue::{
    CloseReason, IssueRepos, IssueState, IssueStateChange, IssueType, IssueViewer, IssueVisibility,
    NewIssue,
};
use crate::paging::ItemCursor;
use crate::types::AccountId;
use crate::{PynError, RepoId};

use IssueViewer::{Outsider, Team};

fn acme() -> AccountId {
    AccountId::new("o-acme")
}

fn game() -> RepoId {
    RepoId::new("game")
}

fn other() -> RepoId {
    RepoId::new("other")
}

pub(super) fn team_of(repos: &[RepoId]) -> IssueRepos {
    IssueRepos {
        team: repos.to_vec(),
        outsider: Vec::new(),
    }
}

/// Board 1 with `Todo` and `Done`, and the repositories `game` and `other` each with issue 1 (public) and 2 (internal).
pub(super) async fn world(store: &Store) -> (u64, u64) {
    let alice = user("alice");
    let boards = store.boards();
    let new = NewBoard {
        title: "Plan".into(),
        description: String::new(),
        team: None,
        now: at(0),
    };
    boards
        .create_board(&acme(), new, Actor::from(&alice))
        .await
        .unwrap();
    for name in ["Todo", "Done"] {
        boards
            .add_board_status(&acme(), 1, name, None, Actor::from(&alice), at(0))
            .await
            .unwrap();
    }
    let mut minute = 0;
    for repo in [game(), other()] {
        let record = repo_record(repo.as_str(), "acme", repo.as_str());
        store.create_repo(record).await.unwrap();
        for visibility in [IssueVisibility::Public, IssueVisibility::Internal] {
            minute += 1;
            let new = NewIssue {
                title: "t".into(),
                body: String::new(),
                issue_type: IssueType::default(),
                visibility,
                author: alice.clone(),
                acting_admin: None,
                now: at(minute),
            };
            store.issues().create_issue(&repo, new).await.unwrap();
        }
    }
    let held = boards.board(&acme(), 1).await.unwrap().statuses;
    (held[0].id, held[1].id)
}

async fn set(boards: &dyn BoardStore, repo: &RepoId, issue: u64, status: Option<u64>) {
    let alice = user("alice");
    boards
        .set_board_item(
            &acme(),
            1,
            repo,
            issue,
            status,
            Team,
            Actor::from(&alice),
            at(9),
        )
        .await
        .unwrap();
}

/// `(repository, issue, status)` of the page.
async fn listed(
    boards: &dyn BoardStore,
    repos: &IssueRepos,
    filter: BoardItemFilter,
) -> Vec<(String, u64, Option<u64>)> {
    boards
        .list_board_items(&acme(), 1, repos, filter, SprintScope::All, None, 100)
        .await
        .unwrap()
        .into_iter()
        .map(|i| (i.repo.to_string(), i.issue.number, i.status))
        .collect()
}

fn row(repo: &str, issue: u64, status: Option<u64>) -> (String, u64, Option<u64>) {
    (repo.into(), issue, status)
}

pub async fn board_items_are_listed_and_counted_only_as_far_as_the_reader_sees(store: Store) {
    let (todo, done) = world(&store).await;
    let boards = store.boards();
    set(boards, &game(), 1, Some(todo)).await;
    set(boards, &game(), 2, Some(done)).await;
    set(boards, &other(), 1, None).await;
    set(boards, &other(), 2, Some(todo)).await;

    let both = team_of(&[game(), other()]);
    let all = [
        row("other", 2, Some(todo)),
        row("other", 1, None),
        row("game", 2, Some(done)),
        row("game", 1, Some(todo)),
    ];
    assert_eq!(listed(boards, &both, BoardItemFilter::All).await, all);
    assert_eq!(
        listed(boards, &both, BoardItemFilter::Status(todo)).await,
        [all[0].clone(), all[3].clone()]
    );
    assert_eq!(
        listed(boards, &both, BoardItemFilter::NoStatus).await,
        [all[1].clone()]
    );
    let page = boards
        .list_board_items(
            &acme(),
            1,
            &both,
            BoardItemFilter::All,
            SprintScope::All,
            None,
            2,
        )
        .await
        .unwrap();
    let last = &page[1];
    let after = ItemCursor {
        at: last.issue.created_at,
        repo: last.repo.clone(),
        number: last.issue.number,
    };
    let rest = boards
        .list_board_items(
            &acme(),
            1,
            &both,
            BoardItemFilter::All,
            SprintScope::All,
            Some(&after),
            10,
        )
        .await
        .unwrap();
    assert_eq!((page.len(), rest.len()), (2, 2));

    let outsider = IssueRepos::one(&game(), Outsider);
    assert_eq!(
        listed(boards, &outsider, BoardItemFilter::All).await,
        [row("game", 1, Some(todo))]
    );
    assert!(
        listed(boards, &outsider, BoardItemFilter::Status(done))
            .await
            .is_empty()
    );
    let counts = boards
        .count_board_items(&acme(), 1, &both, SprintScope::All)
        .await
        .unwrap();
    assert_eq!(counts, [(None, 1), (Some(todo), 2), (Some(done), 1)]);
    let counts = boards
        .count_board_items(&acme(), 1, &outsider, SprintScope::All)
        .await
        .unwrap();
    assert_eq!(counts, [(Some(todo), 1)]);
    assert_eq!(
        boards.board_item_repos(&acme(), 1).await.unwrap(),
        [game(), other()]
    );
}

pub async fn an_item_has_one_status_of_its_board_or_none_and_each_change_is_recorded(store: Store) {
    use BoardItemEventKind::*;
    let (todo, done) = world(&store).await;
    let boards = store.boards();
    let alice = user("alice");
    let by = Actor::from(&alice);
    let org = acme();
    let put = |issue, status, viewer| {
        let repo = game();
        let org = &org;
        async move {
            boards
                .set_board_item(org, 1, &repo, issue, status, viewer, by, at(2))
                .await
        }
    };
    let unknown = put(1, Some(999_999), Team).await;
    assert!(matches!(
        unknown,
        Err(PynError::BoardStatusNotFound(999_999))
    ));
    let missing = put(9, None, Team).await;
    assert!(matches!(missing, Err(PynError::IssueNotFound(9))));
    let hidden = put(2, None, Outsider).await;
    assert!(matches!(hidden, Err(PynError::IssueNotFound(2))));
    assert!(
        boards
            .issue_boards(&org, &game(), 1)
            .await
            .unwrap()
            .is_empty()
    );

    put(1, None, Team).await.unwrap();
    put(1, None, Team).await.unwrap();
    put(1, Some(todo), Team).await.unwrap();
    put(1, Some(done), Team).await.unwrap();
    let on = boards.issue_boards(&org, &game(), 1).await.unwrap();
    assert_eq!(on.len(), 1);
    assert_eq!((on[0].number, on[0].title.as_str()), (1, "Plan"));
    assert_eq!(on[0].status.as_ref().map(|s| s.id), Some(done));
    for expected in [true, false] {
        let gone = boards
            .remove_board_item(&org, 1, &game(), 1, Team, by, at(3))
            .await
            .unwrap();
        assert_eq!(gone, expected);
    }
    let events = boards.board_item_events(&org, None, 100).await.unwrap();
    let seen: Vec<_> = events
        .iter()
        .map(|e| {
            let name = |s: &Option<crate::board::BoardStatus>| s.as_ref().map(|s| s.name.clone());
            (e.kind, name(&e.status), name(&e.from))
        })
        .collect();
    let named = |s: &str| Some(s.to_string());
    assert_eq!(
        seen,
        [
            (Added, None, None),
            (Changed, named("Todo"), None),
            (Changed, named("Done"), named("Todo")),
            (Removed, named("Done"), None),
        ]
    );
    assert!(
        events
            .iter()
            .all(|e| e.repo == game() && e.issue == 1 && e.actor == alice && e.title == "Plan")
    );
    let rest = boards
        .board_item_events(&org, Some(events[2].id), 1)
        .await
        .unwrap();
    assert_eq!(rest, [events[3].clone()]);
}

pub async fn removing_a_status_moves_its_items_and_records_it(store: Store) {
    let (todo, done) = world(&store).await;
    let boards = store.boards();
    let alice = user("alice");
    let by = Actor::from(&alice);
    set(boards, &game(), 1, Some(todo)).await;
    set(boards, &game(), 2, Some(todo)).await;
    set(boards, &other(), 1, Some(done)).await;
    let both = team_of(&[game(), other()]);
    boards
        .remove_board_status(&acme(), 1, todo, Some(done), by, at(10))
        .await
        .unwrap();
    let counts = boards
        .count_board_items(&acme(), 1, &both, SprintScope::All)
        .await
        .unwrap();
    assert_eq!(counts, [(Some(done), 3)]);
    boards
        .remove_board_status(&acme(), 1, done, None, by, at(11))
        .await
        .unwrap();
    let counts = boards
        .count_board_items(&acme(), 1, &both, SprintScope::All)
        .await
        .unwrap();
    assert_eq!(counts, [(None, 3)]);
    let events = boards.board_item_events(&acme(), None, 100).await.unwrap();
    let moves: Vec<_> = events
        .iter()
        .skip(3)
        .map(|e| {
            let id = |s: &Option<crate::board::BoardStatus>| s.as_ref().map(|s| s.id);
            (e.kind, id(&e.from), id(&e.status))
        })
        .collect();
    let changed = BoardItemEventKind::Changed;
    assert_eq!(moves.len(), 5);
    assert!(
        moves[..2]
            .iter()
            .all(|m| *m == (changed, Some(todo), Some(done)))
    );
    assert!(moves[2..].iter().all(|m| *m == (changed, Some(done), None)));
}

pub async fn items_go_with_their_board_or_repository_and_history_stays(store: Store) {
    let (todo, _) = world(&store).await;
    let boards = store.boards();
    let alice = user("alice");
    set(boards, &game(), 1, Some(todo)).await;
    set(boards, &other(), 1, Some(todo)).await;
    assert!(delete_repo(&store, &game()).await);
    assert_eq!(
        boards.board_item_repos(&acme(), 1).await.unwrap(),
        [other()]
    );
    boards
        .delete_board(&acme(), 1, Actor::from(&alice), at(12))
        .await
        .unwrap();
    assert!(
        boards
            .issue_boards(&acme(), &other(), 1)
            .await
            .unwrap()
            .is_empty()
    );
    let gone = boards
        .list_board_items(
            &acme(),
            1,
            &team_of(&[other()]),
            BoardItemFilter::All,
            SprintScope::All,
            None,
            10,
        )
        .await;
    assert!(matches!(gone, Err(PynError::BoardNotFound(1))));
    let events = boards.board_item_events(&acme(), None, 100).await.unwrap();
    assert_eq!(events.len(), 2);
}

pub(super) async fn closes(
    boards: &dyn BoardStore,
    board: u64,
    status: u64,
    reason: Option<CloseReason>,
) {
    let edit = BoardStatusEdit {
        name: None,
        closes_as: Some(reason),
    };
    boards
        .edit_board_status(
            &acme(),
            board,
            status,
            edit,
            Actor::from(&user("alice")),
            at(9),
        )
        .await
        .unwrap();
}

/// Moves issue 1 of `game`; true when that reopened it.
async fn moved(store: &Store, board: u64, status: Option<u64>) -> bool {
    let alice = user("alice");
    let by = Actor::from(&alice);
    store
        .boards()
        .set_board_item(&acme(), board, &game(), 1, status, Team, by, at(10))
        .await
        .unwrap()
}

async fn change(store: &Store, change: IssueStateChange) {
    let alice = user("alice");
    let by = Actor::from(&alice);
    store
        .issues()
        .set_issue_state(&game(), 1, change, by, at(11), Team)
        .await
        .unwrap();
}

async fn state_of(store: &Store) -> (IssueState, Option<CloseReason>) {
    let issue = store.issues().get_issue(&game(), 1, Team).await.unwrap();
    let issue = issue.unwrap();
    (issue.state, issue.state_reason)
}

/// The status of issue 1 of `game` on each board it is on.
async fn cards(store: &Store) -> Vec<Option<u64>> {
    let found = store.boards().issue_boards(&acme(), &game(), 1).await;
    let found = found.unwrap().into_iter();
    found.map(|b| b.status.map(|s| s.id)).collect()
}

const CLOSED: (IssueState, Option<CloseReason>) =
    (IssueState::Closed, Some(CloseReason::Completed));
const OPEN: (IssueState, Option<CloseReason>) = (IssueState::Open, None);

/// `world` with `Done` closing, and board 2 with `Shipped`, closing too; returns `Todo`, `Done` and `Shipped`.
async fn closing_world(store: &Store) -> (u64, u64, u64) {
    let (todo, done) = world(store).await;
    let boards = store.boards();
    let alice = user("alice");
    let new = NewBoard {
        title: "Release".into(),
        description: String::new(),
        team: None,
        now: at(0),
    };
    boards
        .create_board(&acme(), new, Actor::from(&alice))
        .await
        .unwrap();
    let reason = Some(CloseReason::Completed);
    let board = boards
        .add_board_status(&acme(), 2, "Shipped", reason, Actor::from(&alice), at(0))
        .await
        .unwrap();
    closes(boards, 1, done, reason).await;
    (todo, done, board.statuses[0].id)
}

pub async fn moving_into_a_closing_status_closes_the_issue_and_out_of_it_reopens(store: Store) {
    let (todo, done, _) = closing_world(&store).await;
    assert!(!moved(&store, 1, Some(todo)).await);
    assert_eq!(state_of(&store).await, OPEN);
    assert!(!moved(&store, 1, Some(done)).await);
    assert_eq!(state_of(&store).await, CLOSED);
    assert!(moved(&store, 1, Some(todo)).await);
    assert_eq!(state_of(&store).await, OPEN);

    // Closing elsewhere moves no card, and leaving a status that does not close reopens nothing.
    change(&store, IssueStateChange::Close(CloseReason::NotPlanned)).await;
    assert_eq!(cards(&store).await, [Some(todo)]);
    assert!(!moved(&store, 1, None).await);
    assert_eq!(state_of(&store).await.0, IssueState::Closed);
}

pub async fn reopening_returns_cards_in_closing_statuses_to_where_they_were(store: Store) {
    let (todo, done, shipped) = closing_world(&store).await;
    moved(&store, 1, Some(todo)).await;
    moved(&store, 2, None).await;
    moved(&store, 1, Some(done)).await;
    moved(&store, 2, Some(shipped)).await;
    assert_eq!(cards(&store).await, [Some(done), Some(shipped)]);
    change(&store, IssueStateChange::Reopen).await;
    assert_eq!(cards(&store).await, [Some(todo), None]);

    // Moving out on one board reopens, so the others come back too.
    moved(&store, 2, Some(shipped)).await;
    moved(&store, 1, Some(done)).await;
    assert!(moved(&store, 1, None).await);
    assert_eq!(cards(&store).await, [None, None]);

    let events = store.boards().board_item_events(&acme(), None, 100).await;
    let last = events.unwrap().pop().unwrap();
    assert_eq!((last.number, last.status), (2, None));
    assert_eq!(last.from.map(|s| s.id), Some(shipped));
}

pub async fn changing_or_removing_a_status_closes_and_reopens_nothing(store: Store) {
    let (todo, done, _) = closing_world(&store).await;
    let boards = store.boards();
    let alice = user("alice");
    moved(&store, 1, Some(todo)).await;
    closes(boards, 1, todo, Some(CloseReason::Duplicate)).await;
    assert_eq!(state_of(&store).await, OPEN);
    closes(boards, 1, todo, None).await;
    moved(&store, 1, Some(done)).await;
    closes(boards, 1, done, None).await;
    assert_eq!(state_of(&store).await, CLOSED);
    closes(boards, 1, done, Some(CloseReason::Completed)).await;

    // The earlier status is gone, so the card comes back with none.
    boards
        .remove_board_status(&acme(), 1, todo, None, Actor::from(&alice), at(12))
        .await
        .unwrap();
    assert_eq!(state_of(&store).await, CLOSED);
    change(&store, IssueStateChange::Reopen).await;
    assert_eq!(cards(&store).await, [None]);
}

pub async fn an_organization_can_turn_either_board_automation_off(store: Store) {
    let (todo, done, _) = closing_world(&store).await;
    let boards = store.boards();
    let only_restore = BoardSettingsEdit {
        move_changes_state: Some(false),
        reopen_restores_status: Some(true),
    };
    boards
        .set_board_settings(&acme(), only_restore)
        .await
        .unwrap();
    moved(&store, 1, Some(todo)).await;
    moved(&store, 1, Some(done)).await;
    assert_eq!(state_of(&store).await, OPEN);
    change(&store, IssueStateChange::Close(CloseReason::Completed)).await;
    assert!(!moved(&store, 1, Some(todo)).await);
    assert_eq!(state_of(&store).await, CLOSED);

    let only_move = BoardSettingsEdit {
        move_changes_state: Some(true),
        reopen_restores_status: Some(false),
    };
    boards.set_board_settings(&acme(), only_move).await.unwrap();
    moved(&store, 1, Some(done)).await;
    change(&store, IssueStateChange::Reopen).await;
    assert_eq!(cards(&store).await, [Some(done)]);
}
