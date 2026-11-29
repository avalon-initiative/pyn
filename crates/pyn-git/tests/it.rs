//! The crate's integration tests as one binary (docs/ci.md): every tests/*.rs is a module here.

mod common;

mod abbrev;
mod abbrev_work;
mod corrupt;
mod fixtures;
mod pack_io;
mod prefix;
mod reachable;
mod refs_write;
mod write;
