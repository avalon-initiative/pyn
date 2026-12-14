use std::sync::Arc;

use pyn_core::contract::Store;
use pyn_postgres::PgMetadataStore;

async fn postgres() -> Store {
    let url = std::env::var("PYN_DATABASE_URL").expect("PYN_DATABASE_URL must be set");
    Arc::new(
        PgMetadataStore::connect_in_scratch_schema(&url)
            .await
            .unwrap(),
    )
}

pyn_core::contract_tests!(postgres(), #[ignore = "needs PYN_DATABASE_URL"]);

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn a_forks_audit_entry_names_only_a_public_source() {
    let url = std::env::var("PYN_DATABASE_URL").expect("PYN_DATABASE_URL must be set");
    let store = Arc::new(
        PgMetadataStore::connect_in_scratch_schema(&url)
            .await
            .unwrap(),
    );
    pyn_core::contract::a_forks_audit_entry_names_only_a_public_source(
        store.clone(),
        store.clone(),
        store,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn pull_activity_shares_the_audit_order() {
    let url = std::env::var("PYN_DATABASE_URL").expect("PYN_DATABASE_URL must be set");
    let store = Arc::new(
        PgMetadataStore::connect_in_scratch_schema(&url)
            .await
            .unwrap(),
    );
    pyn_core::contract::pull_activity_shares_the_audit_order(store.clone(), store).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn a_push_audits_in_its_own_transaction() {
    let url = std::env::var("PYN_DATABASE_URL").expect("PYN_DATABASE_URL must be set");
    let store = Arc::new(
        PgMetadataStore::connect_in_scratch_schema(&url)
            .await
            .unwrap(),
    );
    pyn_core::contract::a_push_audits_in_its_own_transaction(store.clone(), store).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn a_removed_policy_is_settled_once_at_upgrade() {
    let url = std::env::var("PYN_DATABASE_URL").expect("PYN_DATABASE_URL must be set");
    let store = Arc::new(
        PgMetadataStore::connect_in_scratch_schema(&url)
            .await
            .unwrap(),
    );
    let note = async || {
        let migration = concat!(
            "DROP TABLE removed_policies;",
            include_str!("../migrations/0110_removed_policies.sql")
        );
        sqlx::raw_sql(migration)
            .execute(store.pool())
            .await
            .unwrap();
    };
    pyn_core::contract::a_removed_policy_is_settled_once_at_upgrade(
        store.clone(),
        store.clone(),
        store.clone(),
        note,
    )
    .await;
}
