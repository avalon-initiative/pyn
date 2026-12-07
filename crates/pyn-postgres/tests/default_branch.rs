use std::sync::Arc;

use pyn_core::contract::{Access, Store};
use pyn_postgres::PgMetadataStore;

async fn pg() -> (Store, Access) {
    let url = std::env::var("PYN_DATABASE_URL").expect("PYN_DATABASE_URL must be set");
    let store = Arc::new(
        PgMetadataStore::connect_in_scratch_schema(&url)
            .await
            .unwrap(),
    );
    (store.clone(), store)
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn a_repository_takes_the_default_branch_it_is_created_with() {
    let (meta, access) = pg().await;
    pyn_core::contract::a_repository_takes_the_default_branch_it_is_created_with(meta, access)
        .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn changing_the_default_branch_keeps_locks_and_moves_the_policy_source() {
    let (meta, access) = pg().await;
    pyn_core::contract::changing_the_default_branch_keeps_locks_and_moves_the_policy_source(
        meta, access,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn a_default_change_that_would_change_policy_is_refused() {
    let (meta, access) = pg().await;
    pyn_core::contract::a_default_change_that_would_change_policy_is_refused(meta, access).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn a_default_change_that_would_alter_another_branchs_policy_is_refused() {
    let (meta, access) = pg().await;
    pyn_core::contract::a_default_change_that_would_alter_another_branchs_policy_is_refused(
        meta, access,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn a_repository_with_no_commits_takes_any_default_name() {
    let (meta, access) = pg().await;
    pyn_core::contract::a_repository_with_no_commits_takes_any_default_name(meta, access).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn a_write_judged_before_the_default_changed_is_refused() {
    let (meta, access) = pg().await;
    pyn_core::contract::a_write_judged_before_the_default_changed_is_refused(meta, access).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn a_default_change_anywhere_inside_a_policy_write_is_never_half_seen() {
    let (meta, access) = pg().await;
    pyn_core::contract::a_default_change_anywhere_inside_a_policy_write_is_never_half_seen(
        meta, access,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn a_branch_made_while_the_default_changes_is_checked_too() {
    let (meta, access) = pg().await;
    pyn_core::contract::a_branch_made_while_the_default_changes_is_checked_too(meta, access).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn a_fork_taken_while_the_default_changes_keeps_one_branch() {
    let (meta, access) = pg().await;
    pyn_core::contract::a_fork_taken_while_the_default_changes_keeps_one_branch(meta, access).await;
}
