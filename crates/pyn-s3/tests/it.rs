//! The crate's integration tests as one binary (docs/ci.md): every tests/*.rs is a module here.

mod common;

mod contract;
mod in_process;
mod real_endpoint;
mod scripted;
