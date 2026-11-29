//! Test helpers shared by the workspace's tests (docs/ci.md). Only ever a dev-dependency: it spawns git and binds
//! ports, which no shipped crate may do.

pub mod fs;
pub mod gitsrv;
pub mod lfssrv;
pub mod lockssrv;
pub mod script;
pub mod server;
