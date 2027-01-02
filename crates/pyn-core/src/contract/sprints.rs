//! Sprints every `MetadataStore` must satisfy.

use chrono::NaiveDate;

use super::board_items::{closes, team_of, world};
use super::{Store, at, delete_repo, user};
use crate::audit::Actor;
use crate::board::{BoardStatusEdit, BoardStore, NewBoard};
use crate::board_item::{BoardItemEventKind, ItemNarrow, SprintRef, SprintScope};
use crate::board_query::{Clause, GroupKey, ItemQuery, Test};
use crate::issue::{CloseReason, IssueRepos, IssueState, IssueStateChange, IssueViewer};
use crate::sprint::{CarryTo, NewSprint, SprintEdit, SprintEventKind};
use crate::types::AccountId;
use crate::{PynError, RepoId, Result, UserId};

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
    boards
        .delete_sprint(&org, 1, 2, Some(CarryTo::Backlog), by, at(3))
        .await
        .unwrap();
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
    let early = boards.complete_sprint(&org, 1, 1, None, by, at(2)).await;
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

    let done = boards
        .complete_sprint(&org, 1, 2, Some(CarryTo::Backlog), by, at(4))
        .await
        .unwrap();
    assert_eq!(done.completed_at, Some(at(4)));
    for again in [
        boards.start_sprint(&org, 1, 2, by, at(5)).await,
        boards.complete_sprint(&org, 1, 2, None, by, at(5)).await,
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
    boards
        .complete_sprint(&org, 1, 1, Some(CarryTo::Backlog), by, at(5))
        .await
        .unwrap();
    boards
        .delete_sprint(&org, 1, 1, None, by, at(6))
        .await
        .unwrap();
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

/// `board_items::world` with sprints 1 and 2 on board 1, and `Done` closing. Returns the id of `Done`.
async fn sprint_world(store: &Store) -> u64 {
    let (_, done) = world(store).await;
    let boards = store.boards();
    let alice = user("alice");
    let reason = Some(CloseReason::Completed);
    closes(boards, 1, done, reason).await;
    for from in [1, 11] {
        let new = new_sprint("s", from, from + 5);
        let by = Actor::from(&alice);
        boards.create_sprint(&acme(), 1, new, by).await.unwrap();
    }
    done
}

async fn join(
    boards: &dyn BoardStore,
    board: u64,
    sprint: u64,
    repo: &str,
    issue: u64,
) -> Result<()> {
    let alice = user("alice");
    let (org, repo, by) = (acme(), RepoId::new(repo), Actor::from(&alice));
    boards
        .add_sprint_item(
            &org,
            board,
            sprint,
            &repo,
            issue,
            IssueViewer::Team,
            by,
            at(9),
        )
        .await
}

/// `(repository, issue, sprint, carried over)` of a scope, by repository and issue.
async fn held(
    boards: &dyn BoardStore,
    scope: SprintScope,
) -> Vec<(String, u64, Option<u64>, Option<bool>)> {
    let repos = team_of(&[RepoId::new("game"), RepoId::new("other")]);
    let query = ItemQuery {
        sprint: scope,
        ..ItemQuery::default()
    };
    let mut found: Vec<_> = boards
        .list_board_items(&acme(), 1, &repos, &query, None, 100)
        .await
        .unwrap()
        .items
        .into_iter()
        .map(|i| (i.repo.to_string(), i.issue.number, i.sprint, i.carried_over))
        .collect();
    found.sort();
    found
}

async fn kinds(boards: &dyn BoardStore) -> Vec<BoardItemEventKind> {
    let events = boards.board_item_events(&acme(), None, 1000).await.unwrap();
    events.into_iter().map(|e| e.kind).collect()
}

pub async fn a_sprints_items_narrow_in_the_store(store: Store) {
    let done = sprint_world(&store).await;
    let boards = store.boards();
    let alice = user("alice");
    let by = Actor::from(&alice);
    let org = acme();
    join(boards, 1, 1, "game", 1).await.unwrap();
    join(boards, 1, 2, "game", 2).await.unwrap();
    join(boards, 1, 2, "other", 1).await.unwrap();
    let game = RepoId::new("game");
    boards
        .set_board_item(&org, 1, &game, 1, Some(done), IssueViewer::Team, by, at(9))
        .await
        .unwrap();
    let repos = team_of(&[game.clone(), RepoId::new("other")]);
    let (first, second) = (
        boards.sprint(&org, 1, 1).await.unwrap().id,
        boards.sprint(&org, 1, 2).await.unwrap().id,
    );
    let holding = async |repos: &IssueRepos, state, assignee| {
        let narrow = ItemNarrow { state, assignee };
        let mut ids = boards
            .sprints_with_items(&org, 1, repos, narrow)
            .await
            .unwrap();
        ids.sort_unstable();
        ids
    };
    let closed = Some(IssueState::Closed);
    assert_eq!(holding(&repos, None, None).await, [first, second]);
    assert_eq!(holding(&repos, closed, None).await, [first]);
    assert!(holding(&repos, None, Some(&alice)).await.is_empty());
    assert!(holding(&IssueRepos::default(), None, None).await.is_empty());

    // A completed sprint still holds what it held.
    boards.start_sprint(&org, 1, 1, by, at(9)).await.unwrap();
    let back = Some(CarryTo::Backlog);
    boards
        .complete_sprint(&org, 1, 1, back, by, at(10))
        .await
        .unwrap();
    assert_eq!(holding(&repos, closed, None).await, [first]);
    let narrow = ItemNarrow {
        state: Some(IssueState::Open),
        assignee: None,
    };
    let scope = SprintScope::Open(second);
    let page = boards
        .list_sprint_items(&org, 1, &repos, scope, narrow, None, 1)
        .await
        .unwrap();
    assert_eq!(page.len(), 1);
    let none = boards
        .list_sprint_items(
            &org,
            1,
            &repos,
            SprintScope::Completed(first),
            narrow,
            None,
            9,
        )
        .await
        .unwrap();
    assert!(none.is_empty());
}

pub async fn an_issue_is_in_one_open_sprint(store: Store) {
    use BoardItemEventKind::*;
    sprint_world(&store).await;
    let boards = store.boards();
    let alice = user("alice");
    let by = Actor::from(&alice);
    boards_of(boards, &alice, 1).await;
    let org = acme();
    let (game, viewer) = (RepoId::new("game"), IssueViewer::Team);
    let new = new_sprint("elsewhere", 1, 5);
    boards.create_sprint(&org, 2, new, by).await.unwrap();

    join(boards, 1, 1, "game", 1).await.unwrap();
    join(boards, 1, 1, "game", 1).await.unwrap();
    join(boards, 1, 2, "game", 1).await.unwrap();
    assert_eq!(
        boards.board_item_sprint(&org, 1, &game, 1).await.unwrap(),
        Some(2)
    );
    assert_eq!(kinds(boards).await, [Added, SprintAdded, SprintMoved]);
    let taken = join(boards, 2, 1, "game", 1).await;
    assert!(matches!(
        taken,
        Err(PynError::IssueInSprint {
            board: 1,
            sprint: 2
        })
    ));
    assert!(matches!(
        join(boards, 1, 9, "game", 1).await,
        Err(PynError::SprintNotFound(9))
    ));

    let left = |sprint| boards.remove_sprint_item(&org, 1, sprint, &game, 1, viewer, by, at(9));
    assert!(!left(1).await.unwrap());
    assert!(left(2).await.unwrap());
    assert_eq!(held(boards, SprintScope::Backlog).await.len(), 1);
    join(boards, 2, 1, "game", 1).await.unwrap();

    // Taking it off a board takes it out of that board's sprint.
    boards
        .remove_board_item(&org, 2, &game, 1, viewer, by, at(9))
        .await
        .unwrap();
    join(boards, 1, 1, "game", 1).await.unwrap();
    // A sprint not completed asks where open issues go even with none, so the answer tells of no hidden ones.
    let refused = boards.delete_sprint(&org, 1, 2, None, by, at(9)).await;
    assert!(matches!(refused, Err(PynError::InvalidRequest(_))));
    let back = Some(CarryTo::Backlog);
    boards
        .delete_sprint(&org, 1, 2, back, by, at(9))
        .await
        .unwrap();
}

pub async fn a_sprint_ends_by_saying_where_its_open_issues_go(store: Store) {
    use BoardItemEventKind::*;
    let done = sprint_world(&store).await;
    let boards = store.boards();
    let alice = user("alice");
    let by = Actor::from(&alice);
    let org = acme();
    join(boards, 1, 1, "game", 1).await.unwrap();
    join(boards, 1, 1, "game", 2).await.unwrap();
    join(boards, 1, 1, "other", 1).await.unwrap();
    let game = RepoId::new("game");
    boards
        .set_board_item(&org, 1, &game, 1, Some(done), IssueViewer::Team, by, at(9))
        .await
        .unwrap();
    boards.start_sprint(&org, 1, 1, by, at(9)).await.unwrap();

    let before = kinds(boards).await;
    for refused in [
        boards.complete_sprint(&org, 1, 1, None, by, at(9)).await,
        boards.delete_sprint(&org, 1, 1, None, by, at(9)).await,
    ] {
        assert!(matches!(refused, Err(PynError::InvalidRequest(_))));
    }
    let own = boards
        .complete_sprint(&org, 1, 1, Some(CarryTo::Sprint(1)), by, at(9))
        .await;
    assert!(matches!(own, Err(PynError::InvalidRequest(_))));
    assert_eq!(kinds(boards).await, before);
    assert!(boards.sprint(&org, 1, 1).await.unwrap().is_running());

    let to = Some(CarryTo::Sprint(2));
    let first = boards
        .complete_sprint(&org, 1, 1, to, by, at(10))
        .await
        .unwrap();
    let what = [
        ("game".to_string(), 1, None, Some(false)),
        ("game".to_string(), 2, Some(2), Some(true)),
        ("other".to_string(), 1, Some(2), Some(true)),
    ];
    assert_eq!(held(boards, SprintScope::Completed(first.id)).await, what);
    let closed = join(boards, 1, 1, "other", 2).await;
    assert!(matches!(closed, Err(PynError::SprintCompleted(1))));
    let into = boards
        .delete_sprint(&org, 1, 2, Some(CarryTo::Sprint(1)), by, at(10))
        .await;
    assert!(matches!(into, Err(PynError::SprintCompleted(1))));

    // `other` is not read, and `game` only as an outsider, who does not see internal issue 2.
    let outsider = IssueRepos {
        team: Vec::new(),
        outsider: vec![game.clone()],
    };
    let counts = boards.sprint_counts(&org, 1, &outsider).await.unwrap();
    let of = |open, closed, all| (open, closed, all);
    let found: Vec<_> = counts.iter().map(|c| of(c.open, c.closed, c.all)).collect();
    assert_eq!(found, [(0, 1, 3), (0, 0, 2)]);

    let second = boards.sprint(&org, 1, 2).await.unwrap();
    boards.start_sprint(&org, 1, 2, by, at(11)).await.unwrap();
    let back = Some(CarryTo::Backlog);
    boards
        .delete_sprint(&org, 1, 2, back, by, at(12))
        .await
        .unwrap();
    assert_eq!(held(boards, SprintScope::Open(second.id)).await, []);
    assert_eq!(held(boards, SprintScope::Backlog).await.len(), 3);

    // Deleting a completed sprint keeps the record of what it held.
    boards
        .delete_sprint(&org, 1, 1, None, by, at(13))
        .await
        .unwrap();
    assert_eq!(
        held(boards, SprintScope::Completed(first.id)).await.len(),
        3
    );
    let events = boards.board_item_events(&org, None, 1000).await.unwrap();
    let carried: Vec<_> = events
        .iter()
        .filter(|e| e.kind == SprintCarried)
        .map(|e| {
            let number = |s: &Option<SprintRef>| s.as_ref().map(|s| s.number);
            (e.issue, number(&e.from_sprint), number(&e.sprint))
        })
        .collect();
    assert_eq!(carried, [(2, Some(1), Some(2)), (1, Some(1), Some(2))]);
    assert_eq!(
        events.iter().filter(|e| e.kind == SprintFinished).count(),
        1
    );
    assert_eq!(events.iter().filter(|e| e.kind == SprintRemoved).count(), 2);

    // A deleted repository's issues leave every count.
    delete_repo(&store, &RepoId::new("other")).await;
    let counts = boards.sprint_counts(&org, 1, &outsider).await.unwrap();
    assert_eq!(counts.iter().map(|c| c.all).collect::<Vec<_>>(), [2]);
}

pub async fn a_sprint_completes_into_a_new_one_or_not_at_all(store: Store) {
    sprint_world(&store).await;
    let boards = store.boards();
    let alice = user("alice");
    let by = Actor::from(&alice);
    let org = acme();
    join(boards, 1, 1, "game", 1).await.unwrap();

    let next = |from, to| new_sprint("next", from, to);
    let early = boards
        .complete_sprint_into_new(&org, 1, 1, next(29, 30), by)
        .await;
    assert!(matches!(early, Err(PynError::SprintNotStarted(1))));
    boards.start_sprint(&org, 1, 1, by, at(9)).await.unwrap();

    let before = (
        boards.sprints(&org, 1).await.unwrap(),
        boards.sprint_events(&org, None, 1000).await.unwrap(),
        kinds(boards).await,
    );
    let planned = &before.0[0];
    let overlapping = NewSprint {
        starts_on: planned.starts_on,
        ends_on: planned.ends_on,
        ..next(29, 30)
    };
    let refused = boards
        .complete_sprint_into_new(&org, 1, 1, overlapping, by)
        .await;
    assert!(matches!(refused, Err(PynError::SprintOverlap(_))));
    let after = (
        boards.sprints(&org, 1).await.unwrap(),
        boards.sprint_events(&org, None, 1000).await.unwrap(),
        kinds(boards).await,
    );
    assert_eq!(after, before);

    let (done, made) = boards
        .complete_sprint_into_new(&org, 1, 1, next(29, 30), by)
        .await
        .unwrap();
    assert!(done.completed_at.is_some() && made.started_at.is_none());
    assert_eq!(boards.sprint(&org, 1, made.number).await.unwrap(), made);
    let open = [("game".to_string(), 1, Some(made.number), None)];
    assert_eq!(held(boards, SprintScope::Open(made.id)).await, open);
    let carried = [("game".to_string(), 1, Some(made.number), Some(true))];
    assert_eq!(held(boards, SprintScope::Completed(done.id)).await, carried);
}

pub async fn a_completed_sprint_keeps_what_it_recorded(store: Store) {
    let done = sprint_world(&store).await;
    let boards = store.boards();
    let alice = user("alice");
    let by = Actor::from(&alice);
    let (org, game, viewer) = (acme(), RepoId::new("game"), IssueViewer::Team);
    let todo = boards.board(&org, 1).await.unwrap().statuses[0].id;
    let put = |issue, status| {
        boards.set_board_item(&org, 1, &game, issue, Some(status), viewer, by, at(9))
    };
    join(boards, 1, 1, "game", 1).await.unwrap();
    join(boards, 1, 1, "game", 2).await.unwrap();
    put(1, done).await.unwrap();
    put(2, todo).await.unwrap();
    boards.start_sprint(&org, 1, 1, by, at(9)).await.unwrap();
    let to = Some(CarryTo::Sprint(2));
    let first = boards
        .complete_sprint(&org, 1, 1, to, by, at(10))
        .await
        .unwrap();

    // Everything changes afterwards: issue 1 reopens, issue 2 closes, `Todo` is renamed and `Done` removed.
    put(1, todo).await.unwrap();
    let close = IssueStateChange::Close(CloseReason::NotPlanned);
    store
        .issues()
        .set_issue_state(&game, 2, close, by, at(11), viewer)
        .await
        .unwrap();
    let rename = BoardStatusEdit {
        name: Some("Next".into()),
        closes_as: None,
    };
    boards
        .edit_board_status(&org, 1, todo, rename, by, at(11))
        .await
        .unwrap();
    boards
        .remove_board_status(&org, 1, done, None, by, at(11))
        .await
        .unwrap();

    let repos = team_of(std::slice::from_ref(&game));
    let recorded = async |test: Option<Test>| {
        let query = ItemQuery {
            sprint: SprintScope::Completed(first.id),
            clauses: test
                .into_iter()
                .map(|t| Clause {
                    negated: false,
                    any: vec![t.into()],
                })
                .collect(),
            ..ItemQuery::default()
        };
        let page = boards
            .list_board_items(&org, 1, &repos, &query, None, 100)
            .await
            .unwrap();
        let mut found: Vec<_> = page
            .items
            .into_iter()
            .map(|i| {
                let issue = i.issue;
                (
                    issue.number,
                    issue.state,
                    issue.state_reason,
                    i.status,
                    i.status_name,
                    i.carried_over,
                )
            })
            .collect();
        found.sort_by_key(|i| i.0);
        found
    };
    let finished = (
        1,
        IssueState::Closed,
        Some(CloseReason::Completed),
        Some(done),
        Some("Done".to_string()),
        Some(false),
    );
    let carried = (
        2,
        IssueState::Open,
        None,
        Some(todo),
        Some("Todo".to_string()),
        Some(true),
    );
    assert_eq!(recorded(None).await, [finished.clone(), carried.clone()]);
    let open = Some(Test::State(IssueState::Open));
    assert_eq!(recorded(open).await, std::slice::from_ref(&carried));
    let named = Some(Test::RecordedStatus("done".into()));
    assert_eq!(recorded(named).await, [finished]);
    let query = ItemQuery {
        sprint: SprintScope::Completed(first.id),
        ..ItemQuery::default()
    };
    let mut groups = boards
        .group_board_items(&org, 1, &repos, &query, GroupKey::Status)
        .await
        .unwrap();
    groups.sort();
    assert_eq!(groups, [(Some("Done".into()), 1), (Some("Todo".into()), 1)]);
    let narrow = ItemNarrow {
        state: Some(IssueState::Open),
        assignee: None,
    };
    let scope = SprintScope::Completed(first.id);
    let page = boards
        .list_sprint_items(&org, 1, &repos, scope, narrow, None, 9)
        .await
        .unwrap();
    assert_eq!(page.iter().map(|i| i.issue.number).collect::<Vec<_>>(), [2]);

    // The sprint that took issue 2 shows it as it is.
    let second = boards.sprint(&org, 1, 2).await.unwrap();
    let query = ItemQuery {
        sprint: SprintScope::Open(second.id),
        ..ItemQuery::default()
    };
    let page = boards
        .list_board_items(&org, 1, &repos, &query, None, 9)
        .await
        .unwrap();
    assert_eq!(page.items[0].issue.state, IssueState::Closed);
    assert_eq!(page.items[0].status_name, None);
}
