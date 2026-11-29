//! The crate's integration tests as one binary (docs/ci.md): every tests/*.rs is a module here.

mod access;
mod account_deletion;
mod audit;
mod contract;
mod database_time;
mod ratelimit;
mod scratch;
mod starter_policy;
mod webhook;
mod webhook_admin;
mod webhook_outbox;
