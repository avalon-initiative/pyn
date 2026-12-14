use pyn_postgres::PgMetadataStore;
use std::sync::Arc;

#[tokio::test(flavor = "multi_thread")]
#[ignore = "bench"]
async fn bench() {
    let url = std::env::var("PYN_DATABASE_URL").unwrap();
    let store = Arc::new(
        PgMetadataStore::connect_in_scratch_schema(&url)
            .await
            .unwrap(),
    );
    pyn_core::contract::bench_import(store).await;
}
