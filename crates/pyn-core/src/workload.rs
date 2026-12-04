//! Marks work that no request waits for, so a store may give it capacity of its own.

use std::future::Future;

tokio::task_local! {
    static BACKGROUND: ();
}

/// Runs `work` as background work. The mark does not follow into tasks that `work` spawns.
pub async fn background<F: Future>(work: F) -> F::Output {
    BACKGROUND.scope((), work).await
}

pub fn is_background() -> bool {
    BACKGROUND.try_with(|_| ()).is_ok()
}
