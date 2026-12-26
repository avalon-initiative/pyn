//! History listings give the same answers without the records of shared versions.

use std::sync::Arc;

use pyn_core::contract::{
    Forget, Store, a_file_deleted_long_ago_is_listed_on_the_first_page, merged_history,
    path_that_changes_mode,
};
use pyn_postgres::PgMetadataStore;

async fn pg() -> (Store, Forget) {
    let url = std::env::var("PYN_DATABASE_URL").expect("PYN_DATABASE_URL must be set");
    let store = Arc::new(
        PgMetadataStore::connect_in_scratch_schema(&url)
            .await
            .unwrap(),
    );
    let pool = store.pool().clone();
    let forget = Box::pin(async move {
        let gone = sqlx::query("DELETE FROM revisions WHERE mode = 'shared'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(gone.rows_affected() > 0);
    });
    (store, forget)
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn merged_history_needs_no_shared_records() {
    let (store, forget) = pg().await;
    merged_history(store, forget).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn a_path_that_changes_mode_needs_no_shared_records() {
    let (store, forget) = pg().await;
    path_that_changes_mode(store, forget).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn a_deleted_files_history_needs_no_walk_to_the_removal() {
    let (store, _) = pg().await;
    a_file_deleted_long_ago_is_listed_on_the_first_page(store).await;
}
