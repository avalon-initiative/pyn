//! Lock-event long-polls share one head poll instead of querying per waiter, and the number of waiters is capped.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pyn_core::PynError;
use pyn_core::sync::Locked;
use tokio::sync::watch;

use crate::shutdown::Drain;

pub const DEFAULT_MAX_WAITERS: usize = 1000;
pub const DEFAULT_MAX_WAITERS_PER_CLIENT: usize = 20;
const POLL_EVERY: Duration = Duration::from_millis(500);

/// Reads the newest lock event id.
pub type HeadFn =
    Arc<dyn Fn() -> Pin<Box<dyn Future<Output = pyn_core::Result<i64>> + Send>> + Send + Sync>;

#[derive(Default)]
struct State {
    total: usize,
    clients: HashMap<String, usize>,
    polling: bool,
}

pub struct LockWaiters {
    max: usize,
    per_client: usize,
    state: Mutex<State>,
    head: watch::Sender<i64>,
}

/// A registered waiter; its slot frees on drop.
pub struct Waiter {
    hub: Arc<LockWaiters>,
    client: String,
    rx: watch::Receiver<i64>,
}

impl LockWaiters {
    pub fn new(max: usize, per_client: usize) -> Self {
        Self {
            max,
            per_client,
            state: Mutex::default(),
            head: watch::channel(0).0,
        }
    }

    /// Registers a waiter, or `ServerBusy` at a cap. Subscribes before the caller's next read, so a change after
    /// that read always wakes it. The first waiter starts the poll and the last one ends it.
    pub fn join(self: &Arc<Self>, client: Option<&str>, head: HeadFn) -> Result<Waiter, PynError> {
        let key = client.unwrap_or_default().to_string();
        let mut state = self.state.locked();
        let mine = state.clients.get(&key).copied().unwrap_or(0);
        if state.total >= self.max || mine >= self.per_client {
            return Err(PynError::ServerBusy);
        }
        state.total += 1;
        state.clients.insert(key.clone(), mine + 1);
        let rx = self.head.subscribe();
        if !state.polling {
            state.polling = true;
            tokio::spawn(self.clone().poll(head));
        }
        Ok(Waiter {
            hub: self.clone(),
            client: key,
            rx,
        })
    }

    async fn poll(self: Arc<Self>, head: HeadFn) {
        loop {
            tokio::time::sleep(POLL_EVERY).await;
            {
                let mut state = self.state.locked();
                if state.total == 0 {
                    state.polling = false;
                    return;
                }
            }
            match head().await {
                Ok(h) => {
                    self.head.send_if_modified(|v| {
                        let changed = *v != h;
                        *v = h;
                        changed
                    });
                }
                Err(e) => tracing::error!(error = %e, "lock event poll failed"),
            }
        }
    }

    fn leave(&self, client: &str) {
        let mut state = self.state.locked();
        state.total = state.total.saturating_sub(1);
        if let Some(n) = state.clients.get_mut(client) {
            *n -= 1;
            if *n == 0 {
                state.clients.remove(client);
            }
        }
    }
}

impl Waiter {
    /// Returns when the head may have moved, `limit` passed or the server started draining.
    pub async fn changed(&mut self, limit: Duration, drain: &Drain) {
        tokio::select! {
            _ = self.rx.changed() => {}
            _ = tokio::time::sleep(limit) => {}
            () = drain.started() => {}
        }
    }
}

impl Drop for Waiter {
    fn drop(&mut self) {
        self.hub.leave(&self.client);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};

    use super::*;

    fn counting(head: Arc<AtomicI64>, reads: Arc<AtomicUsize>) -> HeadFn {
        Arc::new(move || {
            let (head, reads) = (head.clone(), reads.clone());
            Box::pin(async move {
                reads.fetch_add(1, Ordering::SeqCst);
                Ok(head.load(Ordering::SeqCst))
            })
        })
    }

    #[tokio::test(start_paused = true)]
    async fn many_waiters_share_one_poll_and_wake_on_a_change() {
        let hub = Arc::new(LockWaiters::new(100, 100));
        let (head, reads) = (Arc::new(AtomicI64::new(0)), Arc::new(AtomicUsize::new(0)));
        let source = counting(head.clone(), reads.clone());
        let drain = Drain::default();
        let woken = Arc::new(AtomicUsize::new(0));
        let tasks: Vec<_> = (0..50)
            .map(|_| {
                let mut w = hub.join(None, source.clone()).unwrap();
                let (drain, woken) = (drain.clone(), woken.clone());
                tokio::spawn(async move {
                    w.changed(Duration::from_secs(25), &drain).await;
                    woken.fetch_add(1, Ordering::SeqCst);
                })
            })
            .collect();
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert!(
            reads.load(Ordering::SeqCst) <= 11,
            "one poll for all waiters"
        );
        head.store(7, Ordering::SeqCst);
        for t in tasks {
            t.await.unwrap();
        }
        assert_eq!(woken.load(Ordering::SeqCst), 50);
    }

    #[tokio::test(start_paused = true)]
    async fn the_caps_refuse_and_a_dropped_waiter_frees_its_slot() {
        let hub = Arc::new(LockWaiters::new(3, 2));
        let source = counting(Arc::default(), Arc::default());
        let a = hub.join(Some("1.1.1.1"), source.clone()).unwrap();
        let _b = hub.join(Some("1.1.1.1"), source.clone()).unwrap();
        assert!(matches!(
            hub.join(Some("1.1.1.1"), source.clone()),
            Err(PynError::ServerBusy)
        ));
        let _c = hub.join(Some("2.2.2.2"), source.clone()).unwrap();
        assert!(matches!(
            hub.join(Some("3.3.3.3"), source.clone()),
            Err(PynError::ServerBusy)
        ));
        drop(a);
        assert!(hub.join(Some("3.3.3.3"), source).is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn the_poll_stops_when_nobody_waits() {
        let hub = Arc::new(LockWaiters::new(10, 10));
        let reads = Arc::new(AtomicUsize::new(0));
        let source = counting(Arc::default(), reads.clone());
        drop(hub.join(None, source.clone()).unwrap());
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert_eq!(reads.load(Ordering::SeqCst), 0);
        assert!(!hub.state.locked().polling);
        let _w = hub.join(None, source).unwrap();
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(reads.load(Ordering::SeqCst) > 0);
    }
}
