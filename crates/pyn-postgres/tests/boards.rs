//! Boards against the real keys: what goes with an organization or a team, and what outlives a person (#3000).

use std::sync::Arc;

use chrono::Utc;
use pyn_core::board::{BoardScope, NewBoard};
use pyn_core::board_item::{ItemNarrow, SprintScope};
use pyn_core::issue::{IssueRepos, IssueType, IssueViewer, IssueVisibility, NewIssue};
use pyn_core::sprint::NewSprint;
use pyn_core::{AccessStore, AccountId, Actor, MetadataStore, PynError, RepoId, TeamId, UserId};
use pyn_postgres::PgMetadataStore;

const TABLES: [&str; 10] = [
    "boards",
    "board_numbers",
    "board_teams",
    "board_statuses",
    "board_events",
    "board_items",
    "board_item_events",
    "sprints",
    "sprint_numbers",
    "sprint_events",
];

async fn run(store: &PgMetadataStore, sql: &str) {
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .execute(store.pool())
        .await
        .unwrap();
}

async fn count(store: &PgMetadataStore, from: &str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {from}")))
        .fetch_one(store.pool())
        .await
        .unwrap()
}

/// A store with the keys the contract schemas drop, the organization `acme` and its team `t1`.
async fn world() -> PgMetadataStore {
    let url = std::env::var("PYN_DATABASE_URL").expect("PYN_DATABASE_URL must be set");
    let store = PgMetadataStore::connect_in_scratch_schema(&url)
        .await
        .unwrap();
    for (table, key) in [
        ("boards", "owner_account"),
        ("board_numbers", "owner_account"),
        ("board_events", "owner_account"),
        ("sprint_events", "owner_account"),
    ] {
        run(
            &store,
            &format!(
                "ALTER TABLE {table} ADD CONSTRAINT {table}_{key}_fk FOREIGN KEY (owner_account_id)
                 REFERENCES users (account_id) ON DELETE CASCADE"
            ),
        )
        .await;
    }
    run(
        &store,
        "ALTER TABLE board_teams ADD CONSTRAINT board_teams_team_fk FOREIGN KEY (team_id)
         REFERENCES teams (team_id) ON DELETE CASCADE",
    )
    .await;
    run(
        &store,
        "INSERT INTO users (id, account_id, kind, created_at)
         VALUES ('acme', 'o-acme', 'org', now()), ('alice', 'u-alice', 'user', now())",
    )
    .await;
    run(
        &store,
        "INSERT INTO teams (org, slug, name, created_at, team_id) VALUES ('acme', 'art', 'Art', now(), 't1')",
    )
    .await;
    store
}

fn org() -> AccountId {
    AccountId::new("o-acme")
}

fn board(team: Option<&str>) -> NewBoard {
    NewBoard {
        title: "Plan".into(),
        description: String::new(),
        team: team.map(TeamId::new),
        now: Utc::now(),
    }
}

/// A team board of `alice` with one status, and an issue on it in that status.
async fn team_board(store: &PgMetadataStore) {
    let alice = UserId::new("alice");
    let actor = Actor::from(&alice);
    store
        .boards()
        .create_board(&org(), board(Some("t1")), actor)
        .await
        .unwrap()
        .unwrap();
    store
        .boards()
        .add_board_status(&org(), 1, "Todo", None, actor, Utc::now())
        .await
        .unwrap();
    let sprint = NewSprint {
        title: "one".into(),
        starts_on: Utc::now().date_naive(),
        ends_on: Utc::now().date_naive(),
        now: Utc::now(),
    };
    store
        .boards()
        .create_sprint(&org(), 1, sprint, actor)
        .await
        .unwrap();
    let repo = RepoId::new("game");
    let new = NewIssue {
        title: "t".into(),
        body: String::new(),
        issue_type: IssueType::default(),
        visibility: IssueVisibility::Public,
        author: alice.clone(),
        acting_admin: None,
        now: Utc::now(),
        labels: Vec::new(),
        assignees: Vec::new(),
    };
    store.issues().create_issue(&repo, new).await.unwrap();
    let todo = store.boards().board(&org(), 1).await.unwrap().statuses[0].id;
    store
        .boards()
        .set_board_item(
            &org(),
            1,
            &repo,
            1,
            Some(todo),
            IssueViewer::Team,
            actor,
            Utc::now(),
        )
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn an_organizations_boards_go_with_its_account() {
    let store = world().await;
    team_board(&store).await;
    run(&store, "DELETE FROM users WHERE id = 'acme'").await;
    for table in TABLES {
        assert_eq!(count(&store, table).await, 0, "{table}");
    }
    let alice = UserId::new("alice");
    let after = store
        .boards()
        .create_board(&org(), board(None), Actor::from(&alice))
        .await
        .unwrap();
    assert!(after.is_none(), "no board of a deleted account");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn a_deleted_teams_board_stays_a_team_board_with_no_team() {
    let store = world().await;
    team_board(&store).await;
    run(&store, "DELETE FROM teams WHERE team_id = 't1'").await;
    let kept = store.boards().board(&org(), 1).await.unwrap();
    assert_eq!((kept.scope, kept.teams.len()), (BoardScope::Teams, 0));
    assert_eq!(kept.statuses.len(), 1);

    let alice = UserId::new("alice");
    let gone = store
        .boards()
        .create_board(&org(), board(Some("t1")), Actor::from(&alice))
        .await
        .unwrap();
    assert!(gone.is_none());
    assert_eq!(count(&store, "boards").await, 1);
}

/// A row of any other role, as a later release writes for a joined team, gives that team's leads nothing.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn only_the_creating_team_is_loaded_with_a_board() {
    let store = world().await;
    team_board(&store).await;
    run(
        &store,
        "INSERT INTO teams (org, slug, name, created_at, team_id) VALUES ('acme', 'code', 'Code', now(), 't0')",
    )
    .await;
    run(
        &store,
        "INSERT INTO board_teams (board_id, team_id, role) SELECT id, 't0', 'joined' FROM boards",
    )
    .await;
    let creator = [TeamId::new("t1")];
    assert_eq!(
        store.boards().board(&org(), 1).await.unwrap().teams,
        creator
    );
    assert_eq!(
        store.boards().boards(&org()).await.unwrap()[0].teams,
        creator
    );

    run(&store, "DELETE FROM teams WHERE team_id = 't1'").await;
    let kept = store.boards().board(&org(), 1).await.unwrap();
    assert_eq!((kept.scope, kept.teams.len()), (BoardScope::Teams, 0));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn board_history_keeps_the_name_of_a_deleted_account() {
    let store = world().await;
    team_board(&store).await;
    let actors = || async {
        let events = store.boards().board_events(&org(), None, 10).await.unwrap();
        events
            .iter()
            .map(|e| e.actor.to_string())
            .collect::<Vec<_>>()
    };
    let movers = || async {
        let events = store.boards().board_item_events(&org(), None, 10).await;
        let events = events.unwrap().into_iter();
        events.map(|e| e.actor.to_string()).collect::<Vec<_>>()
    };
    let planners = || async {
        let events = store.boards().sprint_events(&org(), None, 10).await;
        let events = events.unwrap().into_iter();
        events.map(|e| e.actor.to_string()).collect::<Vec<_>>()
    };
    run(&store, "UPDATE users SET id = 'alicia' WHERE id = 'alice'").await;
    assert_eq!(planners().await, ["alicia"]);
    assert_eq!(movers().await, ["alicia"]);
    assert_eq!(actors().await, ["alicia", "alicia"]);
    run(&store, "DELETE FROM users WHERE id = 'alicia'").await;
    assert_eq!(actors().await, ["alicia", "alicia"]);
    assert_eq!(movers().await, ["alicia"]);
    assert_eq!(planners().await, ["alicia"]);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn board_writes_wait_for_the_organizations_deletion_holding_nothing() {
    let store = Arc::new(world().await);
    team_board(&store).await;
    let mut deleting = store.pool().begin().await.unwrap();
    sqlx::query("SELECT 1 FROM users WHERE id = 'acme' FOR UPDATE")
        .execute(&mut *deleting)
        .await
        .unwrap();
    let writes = tokio::spawn({
        let store = store.clone();
        async move {
            let alice = UserId::new("alice");
            let (boards, actor, org) = (store.boards(), Actor::from(&alice), org());
            tokio::join!(
                boards.create_board(&org, board(Some("t1")), actor),
                boards.add_board_status(&org, 1, "Done", None, actor, Utc::now()),
            )
        }
    });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(!writes.is_finished());
    for table in ["boards", "board_numbers", "teams"] {
        let sql = format!("SELECT 1 FROM {table} FOR UPDATE NOWAIT");
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(&mut *deleting)
            .await
            .unwrap();
    }
    sqlx::query("DELETE FROM users WHERE id = 'acme'")
        .execute(&mut *deleting)
        .await
        .unwrap();
    deleting.commit().await.unwrap();
    let (made, added) = writes.await.unwrap();
    assert!(made.unwrap().is_none());
    assert!(matches!(added, Err(PynError::BoardNotFound(1))));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn a_team_deletion_waits_for_the_organizations_holding_nothing() {
    let store = Arc::new(world().await);
    team_board(&store).await;
    let mut deleting = store.pool().begin().await.unwrap();
    sqlx::query("SELECT 1 FROM users WHERE id = 'acme' FOR UPDATE")
        .execute(&mut *deleting)
        .await
        .unwrap();
    let removal = tokio::spawn({
        let store = store.clone();
        async move {
            store
                .delete_team_with_events(&UserId::new("acme"), "art", &[])
                .await
        }
    });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(!removal.is_finished());
    for table in ["teams", "board_teams"] {
        let sql = format!("SELECT 1 FROM {table} FOR UPDATE NOWAIT");
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(&mut *deleting)
            .await
            .unwrap();
    }
    deleting.commit().await.unwrap();
    assert!(removal.await.unwrap().unwrap());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn writes_to_a_boards_items_wait_for_a_repository_delete_holding_nothing() {
    let store = Arc::new(world().await);
    team_board(&store).await;
    let todo = store.boards().board(&org(), 1).await.unwrap().statuses[0].id;
    for deletes_board in [false, true] {
        // The lock a repository delete takes before it touches the repository's rows.
        let mut deleting = store.pool().begin().await.unwrap();
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('repo-live:game', 0))")
            .execute(&mut *deleting)
            .await
            .unwrap();
        let write = tokio::spawn({
            let store = store.clone();
            async move {
                let alice = UserId::new("alice");
                let (boards, actor, now) = (store.boards(), Actor::from(&alice), Utc::now());
                match deletes_board {
                    false => boards
                        .remove_board_status(&org(), 1, todo, None, actor, now)
                        .await
                        .map(drop),
                    true => boards.delete_board(&org(), 1, actor, now).await.map(drop),
                }
            }
        });
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        assert!(!write.is_finished());
        for table in ["boards", "board_statuses", "board_items"] {
            let sql = format!("SELECT 1 FROM {table} FOR UPDATE NOWAIT");
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .execute(&mut *deleting)
                .await
                .unwrap();
        }
        deleting.commit().await.unwrap();
        write.await.unwrap().unwrap();
    }
    assert_eq!(count(&store, "board_items").await, 0);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn a_deleted_assignees_name_still_finds_their_sprint_issues() {
    let store = world().await;
    team_board(&store).await;
    let (repo, alice) = (RepoId::new("game"), UserId::new("alice"));
    let actor = Actor::from(&alice);
    let (boards, issues) = (store.boards(), store.issues());
    boards
        .add_sprint_item(&org(), 1, 1, &repo, 1, IssueViewer::Team, actor, Utc::now())
        .await
        .unwrap();
    issues
        .set_issue_assignee(&repo, 1, &alice, true, actor, Utc::now(), IssueViewer::Team)
        .await
        .unwrap();
    let repos = IssueRepos {
        team: vec![repo],
        outsider: Vec::new(),
    };
    let found = || async {
        let narrow = ItemNarrow {
            state: None,
            assignee: Some(&alice),
        };
        let listed = boards
            .list_sprint_items(&org(), 1, &repos, SprintScope::All, narrow, None, 10)
            .await
            .unwrap();
        let sprints = boards.sprints_with_items(&org(), 1, &repos, narrow).await;
        (listed.len(), sprints.unwrap().len())
    };
    run(&store, "DELETE FROM users WHERE id = 'alice'").await;
    assert_eq!(found().await, (1, 1));

    // The name given out again takes nothing over.
    run(
        &store,
        "INSERT INTO users (id, created_at) VALUES ('alice', now())",
    )
    .await;
    assert_eq!(found().await, (0, 0));
}

/// A move rewrites the ranks of other repositories' items, so it waits for a deletion of any of them.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn a_move_holds_every_repository_on_the_board() {
    let store = Arc::new(world().await);
    team_board(&store).await;
    // As a board holding a second repository's item.
    run(
        &store,
        "INSERT INTO board_items (board_id, repo, kind, number) SELECT id, 'moving-tools', 'issue', 1 FROM boards",
    )
    .await;
    let mut deletion = store.pool().begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('repo-live:moving-tools', 0))")
        .execute(&mut *deletion)
        .await
        .unwrap();
    let moving = tokio::spawn({
        let store = store.clone();
        async move {
            let alice = UserId::new("alice");
            let repo = RepoId::new("game");
            let actor = Actor::from(&alice);
            let (org, boards) = (org(), store.boards());
            boards
                .move_board_item(
                    &org,
                    1,
                    &repo,
                    1,
                    None,
                    None,
                    IssueViewer::Team,
                    actor,
                    Utc::now(),
                )
                .await
        }
    });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(!moving.is_finished(), "the move did not wait");
    deletion.commit().await.unwrap();
    moving.await.unwrap().unwrap();
}
