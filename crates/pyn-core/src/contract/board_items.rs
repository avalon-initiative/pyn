//! Board items every `MetadataStore` must satisfy.

use super::{Store, at, delete_repo, repo_record, user};
use crate::audit::Actor;
use crate::board::BoardStore;
use crate::board::NewBoard;
use crate::board_item::{BoardItemEventKind, BoardItemFilter};
use crate::issue::{IssueRepos, IssueType, IssueViewer, IssueVisibility, NewIssue};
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

fn team_of(repos: &[RepoId]) -> IssueRepos {
    IssueRepos {
        team: repos.to_vec(),
        outsider: Vec::new(),
    }
}

/// Board 1 with `Todo` and `Done`, and the repositories `game` and `other` each with issue 1 (public) and 2 (internal).
async fn world(store: &Store) -> (u64, u64) {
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
            .add_board_status(&acme(), 1, name, Actor::from(&alice), at(0))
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
        .list_board_items(&acme(), 1, repos, filter, None, 100)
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
        .list_board_items(&acme(), 1, &both, BoardItemFilter::All, None, 2)
        .await
        .unwrap();
    let last = &page[1];
    let after = ItemCursor {
        at: last.issue.created_at,
        repo: last.repo.clone(),
        number: last.issue.number,
    };
    let rest = boards
        .list_board_items(&acme(), 1, &both, BoardItemFilter::All, Some(&after), 10)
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
    let counts = boards.count_board_items(&acme(), 1, &both).await.unwrap();
    assert_eq!(counts, [(None, 1), (Some(todo), 2), (Some(done), 1)]);
    let counts = boards
        .count_board_items(&acme(), 1, &outsider)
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
    let counts = boards.count_board_items(&acme(), 1, &both).await.unwrap();
    assert_eq!(counts, [(Some(done), 3)]);
    boards
        .remove_board_status(&acme(), 1, done, None, by, at(11))
        .await
        .unwrap();
    let counts = boards.count_board_items(&acme(), 1, &both).await.unwrap();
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
            None,
            10,
        )
        .await;
    assert!(matches!(gone, Err(PynError::BoardNotFound(1))));
    let events = boards.board_item_events(&acme(), None, 100).await.unwrap();
    assert_eq!(events.len(), 2);
}
