#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    reason = "integration tests are outside the runtime panic lints (docs/ci.md)"
)]

use std::sync::Arc;

use pyn_core::ObjectBackend;
use pyn_fs::FsObjectStore;

async fn fs() -> (Arc<dyn ObjectBackend>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let store = FsObjectStore::open(dir.path().join("objects"))
        .await
        .unwrap();
    (Arc::new(store), dir)
}

pyn_core::object_store_contract_tests!(fs());
