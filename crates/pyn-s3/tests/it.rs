//! The crate's integration tests as one binary (docs/ci.md): every tests/*.rs is a module here.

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

mod common;

mod contract;
mod in_process;
mod real_endpoint;
mod scripted;
mod tls;
