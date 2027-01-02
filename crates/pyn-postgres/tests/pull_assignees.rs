//! Pull request assignees of real accounts: the caller's list, renames, and deletes by the previous release (#2980).

use chrono::Utc;
use pyn_core::pull::{NewPull, PullFilter, PullRelation};
use pyn_core::{Actor, MetadataStore, RepoId, UserId};
use pyn_postgres::PgMetadataStore;

async fn run(store: &PgMetadataStore, sql: &str) {
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .execute(store.pool())
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn an_assignment_follows_the_account_and_goes_with_the_pull_request() {
    let url = std::env::var("PYN_DATABASE_URL").expect("PYN_DATABASE_URL must be set");
    let store = PgMetadataStore::connect_in_scratch_schema(&url)
        .await
        .unwrap();
    for name in ["alice", "bob"] {
        run(
            &store,
            &format!("INSERT INTO users (id, created_at) VALUES ('{name}', now())"),
        )
        .await;
    }
    let (repo, alice, bob) = (
        RepoId::new("game"),
        UserId::new("alice"),
        UserId::new("bob"),
    );
    let pulls = store.pulls();
    let new = NewPull {
        title: "t".into(),
        body: String::new(),
        draft: false,
        base: "main".into(),
        head: "f".into(),
        author: alice.clone(),
        acting_admin: None,
        now: Utc::now(),
    };
    pulls.create_pull(&repo, new, None).await.unwrap();
    pulls
        .set_pull_assignee(&repo, 1, &bob, true, Actor::from(&alice), Utc::now())
        .await
        .unwrap();

    let mine = PullRelation::AssignedOrReviewRequested;
    let game = std::slice::from_ref(&repo);
    let count = |who: UserId, assigned_in: Vec<RepoId>| {
        let store = &store;
        async move {
            let pulls = store.pulls();
            let listed = pulls
                .list_related_pulls(&who, mine, game, &assigned_in, None, None, 10)
                .await
                .unwrap();
            let count = pulls
                .count_related_pulls(&who, mine, game, &assigned_in, None)
                .await
                .unwrap();
            assert_eq!(count, listed.len() as u64);
            count
        }
    };
    assert_eq!(pulls.related_pull_repos(&bob, mine).await.unwrap(), game);
    assert_eq!(count(bob.clone(), game.to_vec()).await, 1);
    assert_eq!(count(bob.clone(), Vec::new()).await, 0);
    // Assigned and asked to review is still one pull request.
    pulls
        .request_reviews(&repo, 1, std::slice::from_ref(&bob), &alice, Utc::now())
        .await
        .unwrap();
    assert_eq!(count(bob.clone(), game.to_vec()).await, 1);

    run(&store, "UPDATE users SET id = 'rob' WHERE id = 'bob'").await;
    let rob = UserId::new("rob");
    let pull = pulls.get_pull(&repo, 1).await.unwrap().unwrap();
    assert_eq!(pull.assignees, std::slice::from_ref(&rob));
    let events = pulls.pull_events(&repo, 1, None, 10, true).await.unwrap();
    assert_eq!(events[0].subject, Some(rob.clone()));
    let filter = PullFilter {
        assignee: Some(rob.clone()),
        ..Default::default()
    };
    assert_eq!(pulls.count_pulls(&repo, &filter).await.unwrap(), 1);

    // A deleted account's name, given out again, takes nothing over.
    run(&store, "DELETE FROM pull_review_requests").await;
    run(&store, "DELETE FROM users WHERE id = 'rob'").await;
    run(
        &store,
        "INSERT INTO users (id, created_at) VALUES ('rob', now())",
    )
    .await;
    assert_eq!(pulls.count_pulls(&repo, &filter).await.unwrap(), 0);
    // The events keep the name the account had when it was deleted, by an older release too.
    let events = pulls.pull_events(&repo, 1, None, 10, true).await.unwrap();
    assert_eq!(events[0].subject, Some(rob.clone()));
    let indexed: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_indexes WHERE schemaname = current_schema() AND indexname IN
             ('pull_assignee_events_actor_idx', 'pull_assignee_events_subject_idx')",
    )
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(indexed, 2);
    assert_eq!(count(rob, game.to_vec()).await, 0);

    // The previous release deletes a repository's pull requests and knows nothing of the assignment events.
    run(&store, "DELETE FROM pull_requests WHERE repo = 'game'").await;
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM pull_assignee_events")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(left, 0);
}
