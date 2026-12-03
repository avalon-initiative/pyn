use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};

use crate::error::Result;

/// Events counted under one key in the current window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateState {
    pub count: u32,
    pub resets_at: DateTime<Utc>,
}

/// Fixed-window counters keyed by string. `now` comes from the caller's `Clock`.
#[async_trait]
pub trait RateLimitStore: Send + Sync {
    /// Counts one event; a window that has ended starts over at one. Returns the state including this event.
    async fn hit(&self, key: &str, window: Duration, now: DateTime<Utc>) -> Result<RateState>;

    /// The live window for the key, if any, without counting.
    async fn state(&self, key: &str, now: DateTime<Utc>) -> Result<Option<RateState>>;

    /// Takes one event back from the live window, dropping the window when it empties.
    async fn refund(&self, key: &str, now: DateTime<Utc>) -> Result<()>;

    async fn reset(&self, key: &str) -> Result<()>;

    /// Removes every window that ended at or before `now`.
    async fn sweep(&self, now: DateTime<Utc>) -> Result<()>;
}

/// Holds a request back without refusing it; the server sleeps, tests record.
#[async_trait]
pub trait Pause: Send + Sync {
    async fn pause(&self, time: std::time::Duration);
}

/// Does not wait.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoPause;

#[async_trait]
impl Pause for NoPause {
    async fn pause(&self, _: std::time::Duration) {}
}

const MAX_SIGN_IN_DELAY_DOUBLINGS: u32 = 3;

/// The delay before checking a password: none for the first `free` attempts, then 1, 2, 4 and at most 8 seconds.
pub(crate) fn sign_in_delay(attempts: u32, free: u32) -> std::time::Duration {
    match attempts.checked_sub(free) {
        None | Some(0) => std::time::Duration::ZERO,
        Some(over) => {
            std::time::Duration::from_secs(1 << (over - 1).min(MAX_SIGN_IN_DELAY_DOUBLINGS))
        }
    }
}
