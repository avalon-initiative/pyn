#![allow(dead_code)]

use std::sync::Arc;

use pyn_core::{AccountId, Area, ObjectBackend, ObjectStore, RepoId, RepoScope, Space};
use pyn_s3::S3ObjectStore;
#[allow(unused_imports)]
pub use pyn_s3::testing::{ACCESS_KEY, BUCKET, SECRET_KEY, Server};

/// The space the single-store tests use.
pub fn space() -> Space {
    let scope = RepoScope::new(AccountId::new("u1"), RepoId::new("r1"));
    Space::repo(&scope, Area::Content)
}

pub async fn in_process() -> (Arc<dyn ObjectBackend>, Server) {
    let server = Server::start();
    let store = S3ObjectStore::open(server.settings()).await.unwrap();
    (Arc::new(store), server)
}

pub async fn in_process_store() -> (Arc<dyn ObjectStore>, Server) {
    let (backend, server) = in_process().await;
    (backend.store(&space()), server)
}
