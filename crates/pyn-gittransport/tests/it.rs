//! The crate's integration tests as one binary (docs/ci.md): every tests/*.rs is a module here.

mod common;

mod exchange;
mod http;
mod lfs;
mod lfs_locks;
mod ssh;
