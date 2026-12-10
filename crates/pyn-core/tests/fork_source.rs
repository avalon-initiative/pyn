use std::sync::Arc;

use pyn_core::contract::{Access, Store};
use pyn_core::memory::{MemoryAccessStore, MemoryMetadataStore};

#[tokio::test]
async fn a_fork_names_its_source_only_to_a_caller_who_may_know_of_it() {
    let meta: Store = Arc::new(MemoryMetadataStore::new());
    let access: Access = Arc::new(MemoryAccessStore::new());
    pyn_core::contract::a_fork_names_its_source_only_to_a_caller_who_may_know_of_it(meta, access)
        .await;
}
