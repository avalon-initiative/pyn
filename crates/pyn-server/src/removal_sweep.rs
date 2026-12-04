//! The server's retry of object removals: deleted repositories and owners, and replaced avatars.

use std::sync::Arc;
use std::time::Duration;

use pyn_core::Repositories;
use tokio::task::JoinHandle;

use crate::shutdown::Drain;

/// Runs a pass now and then every `every` until draining starts. The queue lives in the store, so a restart loses nothing.
pub fn spawn(repos: Arc<Repositories>, every: Duration, drain: Drain) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(every);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        while drain.tick(&mut tick).await {
            match repos.sweep_removals().await {
                Ok(sweep) if sweep.failed > 0 => {
                    tracing::warn!(pending = sweep.failed, "object removals are still pending");
                }
                Ok(_) => {}
                Err(e) => tracing::error!(error = %e, "object removal pass failed"),
            }
        }
    })
}
