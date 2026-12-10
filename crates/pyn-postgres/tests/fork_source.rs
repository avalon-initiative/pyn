use std::sync::Arc;

use pyn_postgres::PgMetadataStore;

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn a_fork_names_its_source_only_to_a_caller_who_may_know_of_it() {
    let url = std::env::var("PYN_DATABASE_URL").expect("PYN_DATABASE_URL must be set");
    let store = Arc::new(
        PgMetadataStore::connect_in_scratch_schema(&url)
            .await
            .unwrap(),
    );
    pyn_core::contract::a_fork_names_its_source_only_to_a_caller_who_may_know_of_it(
        store.clone(),
        store,
    )
    .await;
}
