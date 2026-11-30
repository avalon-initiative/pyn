//! gitattributes evaluation and git's wildmatch, with no I/O: callers supply the `.gitattributes` text. Also the
//! `lockable` lint that compares the attribute with a policy's exclusive paths.

#![warn(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap
)]

pub mod attributes;
pub mod lockable;
pub mod wildmatch;
