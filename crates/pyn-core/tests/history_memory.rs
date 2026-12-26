//! History listings give the same answers without the records of shared versions.

use std::sync::Arc;

use pyn_core::contract::{merged_history, path_that_changes_mode};
use pyn_core::memory::MemoryMetadataStore;

fn store() -> (Arc<MemoryMetadataStore>, pyn_core::contract::Forget) {
    let store = Arc::new(MemoryMetadataStore::new());
    let forgetting = store.clone();
    let forget = Box::pin(async move { forgetting.forget_shared_revisions() });
    (store, forget)
}

#[tokio::test]
async fn merged_history_needs_no_shared_records() {
    let (store, forget) = store();
    merged_history(store, forget).await;
}

#[tokio::test]
async fn a_path_that_changes_mode_needs_no_shared_records() {
    let (store, forget) = store();
    path_that_changes_mode(store, forget).await;
}
