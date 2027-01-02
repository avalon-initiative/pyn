//! Board items every `MetadataStore` must satisfy.

use super::{Store, at, delete_repo, repo_record, user};
use crate::audit::Actor;
use crate::board::BoardStore;
use crate::board::{BoardSettingsEdit, BoardStatusEdit, NewBoard};
use crate::board_item::{BoardItemEventKind, BoardItemFilter};
use crate::board_query::{Atom, Clause, GroupKey, ItemQuery, ItemRef, Sort, Test};
use crate::issue::{
    AssignedTeam, CloseReason, IssueEdit, IssueRepos, IssueState, IssueStateChange, IssueType,
    IssueViewer, IssueVisibility, NewIssue, NewLabel,
};
use crate::types::{AccountId, TeamId};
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
                labels: Vec::new(),
                assignees: Vec::new(),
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

fn status(status: BoardItemFilter) -> ItemQuery {
    ItemQuery {
        status,
        ..ItemQuery::default()
    }
}

/// `(repository, issue, status)` of the page.
async fn listed(
    boards: &dyn BoardStore,
    repos: &IssueRepos,
    filter: BoardItemFilter,
) -> Vec<(String, u64, Option<u64>)> {
    boards
        .list_board_items(&acme(), 1, repos, &status(filter), None, 100)
        .await
        .unwrap()
        .items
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
    // New items go last.
    let all = [
        row("game", 1, Some(todo)),
        row("game", 2, Some(done)),
        row("other", 1, None),
        row("other", 2, Some(todo)),
    ];
    assert_eq!(listed(boards, &both, BoardItemFilter::All).await, all);
    assert_eq!(
        listed(boards, &both, BoardItemFilter::Status(todo)).await,
        [all[0].clone(), all[3].clone()]
    );
    assert_eq!(
        listed(boards, &both, BoardItemFilter::NoStatus).await,
        [all[2].clone()]
    );
    let every = ItemQuery::default();
    let page = boards
        .list_board_items(&acme(), 1, &both, &every, None, 2)
        .await
        .unwrap();
    let rest = boards
        .list_board_items(&acme(), 1, &both, &every, page.next_after.as_deref(), 10)
        .await
        .unwrap();
    assert_eq!((page.items.len(), rest.items.len()), (2, 2));
    assert_eq!(rest.next_after, None);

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
        .count_board_items(&acme(), 1, &both, &ItemQuery::default())
        .await
        .unwrap();
    assert_eq!(counts, [(None, 1), (Some(todo), 2), (Some(done), 1)]);
    let counts = boards
        .count_board_items(&acme(), 1, &outsider, &ItemQuery::default())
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
        .count_board_items(&acme(), 1, &both, &ItemQuery::default())
        .await
        .unwrap();
    assert_eq!(counts, [(Some(done), 3)]);
    boards
        .remove_board_status(&acme(), 1, done, None, by, at(11))
        .await
        .unwrap();
    let counts = boards
        .count_board_items(&acme(), 1, &both, &ItemQuery::default())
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
    let repos = team_of(&[other()]);
    let gone = boards
        .list_board_items(&acme(), 1, &repos, &ItemQuery::default(), None, 10)
        .await;
    assert!(matches!(gone, Err(PynError::BoardNotFound(1))));
    let events = boards.board_item_events(&acme(), None, 100).await.unwrap();
    assert_eq!(events.len(), 2);
}

/// The items `query` takes, as `repo/number`, walking pages of one.
async fn walked(boards: &dyn BoardStore, repos: &IssueRepos, query: &ItemQuery) -> Vec<String> {
    let mut out = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let page = boards
            .list_board_items(&acme(), 1, repos, query, after.as_deref(), 1)
            .await
            .unwrap();
        let items = page.items.into_iter();
        out.extend(items.map(|i| format!("{}/{}", i.repo, i.issue.number)));
        after = page.next_after;
        if after.is_none() {
            return out;
        }
    }
}

fn any(negated: bool, tests: &[Test]) -> ItemQuery {
    let any = tests.iter().cloned().map(Atom::from).collect();
    ItemQuery {
        clauses: vec![Clause { negated, any }],
        teams: vec![game(), other()],
        ..ItemQuery::default()
    }
}

fn sorted(key: &str) -> ItemQuery {
    ItemQuery {
        sort: Sort::parse(key).unwrap(),
        ..ItemQuery::default()
    }
}

/// `world` with all four items on the board, `game/1` assigned, labelled and given a team, `game/2` closed.
async fn dressed(store: &Store) -> (u64, u64) {
    let (todo, done) = world(store).await;
    let boards = store.boards();
    let issues = store.issues();
    let alice = user("alice");
    let by = Actor::from(&alice);
    set(boards, &game(), 1, Some(todo)).await;
    set(boards, &game(), 2, Some(done)).await;
    set(boards, &other(), 1, None).await;
    set(boards, &other(), 2, Some(todo)).await;
    let label = NewLabel {
        name: "Bug".into(),
        color: "ff0000".into(),
        description: String::new(),
    };
    let label = issues.create_label(&game(), label).await.unwrap();
    issues
        .set_issue_label(&game(), 1, label.id, true, by, at(10), Team)
        .await
        .unwrap();
    issues
        .set_issue_assignee(&game(), 1, &alice, true, by, at(10), Team)
        .await
        .unwrap();
    let art = AssignedTeam {
        id: TeamId::new("t-art"),
        slug: "art".into(),
        name: "Art".into(),
    };
    issues
        .assign_issue_team(&other(), 1, &art, by, at(10), Team)
        .await
        .unwrap();
    let close = IssueStateChange::Close(CloseReason::Completed);
    issues
        .set_issue_state(&game(), 2, close, by, at(11), Team)
        .await
        .unwrap();
    let edit = IssueEdit {
        title: Some("Zebra".into()),
        body: Some("Stripes".into()),
        ..IssueEdit::default()
    };
    issues
        .edit_issue(&other(), 2, edit, by, at(12), Team)
        .await
        .unwrap();
    (todo, done)
}

pub async fn board_items_are_filtered_sorted_and_grouped_by_what_the_reader_sees(store: Store) {
    let (todo, _) = dressed(&store).await;
    let boards = store.boards();
    let both = team_of(&[game(), other()]);
    let all = ["game/1", "game/2", "other/1", "other/2"];
    let text = |s: &str| Test::Text(s.into());
    let cases: &[(bool, &[Test], &[&str])] = &[
        (false, &[Test::Status(todo)], &["game/1", "other/2"]),
        (true, &[Test::Status(todo)], &["game/2", "other/1"]),
        (false, &[Test::HasStatus], &["game/1", "game/2", "other/2"]),
        (false, &[Test::Repo(other())], &["other/1", "other/2"]),
        (false, &[Test::Label("bug".into())], &["game/1"]),
        (true, &[Test::HasLabel], &["game/2", "other/1", "other/2"]),
        (false, &[Test::Assignee("alice".into())], &["game/1"]),
        (false, &[Test::Team("art".into())], &["other/1"]),
        (false, &[Test::HasAssignee], &["game/1", "other/1"]),
        (false, &[Test::State(IssueState::Closed)], &["game/2"]),
        (false, &[Test::Type("issue".into())], &all),
        (false, &[text("zeb")], &["other/2"]),
        (false, &[text("stripe")], &["other/2"]),
        (false, &[Test::Number(2)], &["game/2", "other/2"]),
        (false, &[Test::Milestone("none".into())], &[]),
        (false, &[Test::HasSprint], &[]),
        (false, &[Test::Sprint(1), Test::HeldSprint(1)], &[]),
        (false, &[], &[]),
        (true, &[], &all),
    ];
    for (negated, tests, expected) in cases {
        let query = any(*negated, tests);
        assert_eq!(walked(boards, &both, &query).await, *expected, "{query:?}");
    }
    let mut unlabelled = any(false, &[Test::HasLabel]);
    unlabelled.clauses[0].any[0].inverted = true;
    assert_eq!(
        walked(boards, &both, &unlabelled).await,
        ["game/2", "other/1", "other/2"]
    );

    // Outside the team: no internal issues, no teams, in the list, the counts and the groups.
    let outsider = IssueRepos {
        team: Vec::new(),
        outsider: vec![game(), other()],
    };
    let mut query = any(false, &[Test::Team("art".into())]);
    query.teams.clear();
    assert!(walked(boards, &outsider, &query).await.is_empty());
    assert!(walked(boards, &both, &query).await.is_empty());
    assert_eq!(
        walked(boards, &outsider, &any(false, &[Test::Number(2)])).await,
        Vec::<String>::new()
    );
    let counts = boards
        .count_board_items(&acme(), 1, &outsider, &any(false, &[Test::HasStatus]))
        .await
        .unwrap();
    assert_eq!(counts, [(Some(todo), 1)]);

    for (sort, expected) in [
        ("manual", all),
        ("-manual", ["other/2", "other/1", "game/2", "game/1"]),
        // Ties go by the manual order either way.
        ("number", ["game/1", "other/1", "game/2", "other/2"]),
        ("-number", ["game/2", "other/2", "game/1", "other/1"]),
        ("-title", ["other/2", "game/1", "game/2", "other/1"]),
        ("status", ["game/1", "other/2", "game/2", "other/1"]),
        ("-status", ["game/2", "game/1", "other/2", "other/1"]),
        ("repo", all),
        ("assignee", all),
        ("-created", ["other/2", "other/1", "game/2", "game/1"]),
        ("milestone", all),
        ("sprint", all),
        ("type", all),
    ] {
        assert_eq!(
            walked(boards, &both, &sorted(sort)).await,
            expected,
            "{sort}"
        );
    }

    let groups = async |repos: &IssueRepos, query: &ItemQuery, key| {
        let mut found = boards
            .group_board_items(&acme(), 1, repos, query, key)
            .await
            .unwrap();
        found.sort();
        found
    };
    let named = |v: &str, n| (Some(v.to_string()), n);
    let every = any(true, &[]);
    assert_eq!(
        groups(&both, &every, GroupKey::Assignee).await,
        [(None, 2), named("@art", 1), named("alice", 1)]
    );
    assert_eq!(
        groups(&outsider, &ItemQuery::default(), GroupKey::Assignee).await,
        [(None, 1), named("alice", 1)]
    );
    assert_eq!(
        groups(&both, &every, GroupKey::Label).await,
        [(None, 3), named("Bug", 1)]
    );
    assert_eq!(
        groups(&both, &every, GroupKey::Status).await,
        [(None, 1), named("Done", 1), named("Todo", 2)]
    );
    assert_eq!(
        groups(&both, &every, GroupKey::Repo).await,
        [named("game", 2), named("other", 2)]
    );
    assert_eq!(
        groups(&both, &every, GroupKey::Type).await,
        [named("issue", 4)]
    );
    assert_eq!(groups(&both, &every, GroupKey::Sprint).await, [(None, 4)]);
    assert_eq!(
        groups(&both, &every, GroupKey::Milestone).await,
        [(None, 4)]
    );

    let first = async |key: &str| {
        let page = boards
            .list_board_items(&acme(), 1, &both, &sorted(key), None, 1)
            .await
            .unwrap();
        page.next_after.unwrap()
    };
    for cursor in [first("title").await, "2/game".to_string()] {
        let refused = boards
            .list_board_items(&acme(), 1, &both, &sorted("number"), Some(&cursor), 10)
            .await;
        assert!(matches!(refused, Err(PynError::InvalidRequest(_))));
    }
}

/// A cursor keeps its place, whatever became of the item it was made from.
pub async fn paging_goes_on_when_its_last_item_is_edited_moved_or_removed(store: Store) {
    dressed(&store).await;
    let boards = store.boards();
    let both = team_of(&[game(), other()]);
    let alice = user("alice");
    let by = Actor::from(&alice);
    let rest = async |query: &ItemQuery, after: &str| {
        let page = boards
            .list_board_items(&acme(), 1, &both, query, Some(after), 10)
            .await
            .unwrap();
        let named = page.items.iter();
        named
            .map(|i| format!("{}/{}", i.repo, i.issue.number))
            .collect::<Vec<_>>()
    };
    let two = async |query: &ItemQuery| {
        let page = boards
            .list_board_items(&acme(), 1, &both, query, None, 2)
            .await
            .unwrap();
        page.next_after.unwrap()
    };

    // By title: game/1 and game/2 are "t", as is other/1; other/2 is "Zebra".
    let title = sorted("title");
    let after = two(&title).await;
    let edit = IssueEdit {
        title: Some("zz".into()),
        ..IssueEdit::default()
    };
    let issues = store.issues();
    issues
        .edit_issue(&game(), 2, edit, by, at(20), Team)
        .await
        .unwrap();
    assert_eq!(rest(&title, &after).await, ["other/1", "other/2", "game/2"]);

    let manual = ItemQuery::default();
    let after = two(&manual).await;
    boards
        .move_board_item(&acme(), 1, &game(), 2, None, None, Team, by, at(21))
        .await
        .unwrap();
    assert_eq!(rest(&manual, &after).await, ["other/1", "other/2"]);
    boards
        .remove_board_item(&acme(), 1, &game(), 1, Team, by, at(22))
        .await
        .unwrap();
    assert_eq!(rest(&manual, &after).await, ["other/1", "other/2"]);
}

pub async fn a_moved_item_goes_behind_another_and_the_rest_keep_their_order(store: Store) {
    let (todo, done) = dressed(&store).await;
    let boards = store.boards();
    let both = team_of(&[game(), other()]);
    let alice = user("alice");
    let by = Actor::from(&alice);
    let item = |repo: RepoId, number| ItemRef { repo, number };
    let org = acme();
    let move_to = async |repo: RepoId, issue, status, after: Option<ItemRef>| {
        boards
            .move_board_item(
                &org,
                1,
                &repo,
                issue,
                status,
                after.as_ref(),
                Team,
                by,
                at(20),
            )
            .await
    };
    let order = async || walked(boards, &both, &ItemQuery::default()).await;

    move_to(other(), 2, None, None).await.unwrap();
    assert_eq!(order().await, ["other/2", "game/1", "game/2", "other/1"]);
    move_to(other(), 2, None, Some(item(game(), 2)))
        .await
        .unwrap();
    assert_eq!(order().await, ["game/1", "game/2", "other/2", "other/1"]);
    move_to(other(), 1, Some(Some(done)), Some(item(game(), 1)))
        .await
        .unwrap();
    assert_eq!(order().await, ["game/1", "other/1", "game/2", "other/2"]);
    let counts = boards
        .count_board_items(&acme(), 1, &both, &ItemQuery::default())
        .await
        .unwrap();
    assert_eq!(counts, [(Some(todo), 2), (Some(done), 2)]);
    move_to(other(), 1, Some(None), Some(item(other(), 1)))
        .await
        .unwrap();
    assert_eq!(order().await, ["game/1", "other/1", "game/2", "other/2"]);

    for (issue, after) in [(9, None), (1, Some(item(game(), 9)))] {
        let refused = move_to(game(), issue, None, after).await;
        assert!(refused.is_err());
    }
    // A removed item that comes back goes last.
    boards
        .remove_board_item(&acme(), 1, &game(), 1, Team, by, at(21))
        .await
        .unwrap();
    set(boards, &game(), 1, Some(todo)).await;
    assert_eq!(order().await, ["other/1", "game/2", "other/2", "game/1"]);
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
