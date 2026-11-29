//! The address a `pyn-server` started on port 0 took, read from its standard output log.

use std::path::Path;
use std::process::Child;
use std::time::{Duration, Instant};

const LISTENING: &str = "pyn-server listening on ";

/// Waits until `child` logs its listening line to `log` and returns the bound address, or `None` once it exits
/// without binding. The deadline only guards against a hang.
pub fn bound_addr(child: &mut Child, log: &Path) -> Option<String> {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let exited = child.try_wait().unwrap().is_some();
        let text = std::fs::read_to_string(log).unwrap_or_default();
        if let Some((_, rest)) = text.split_once(LISTENING) {
            return Some(rest.split_whitespace().next().unwrap().to_string());
        }
        if exited {
            return None;
        }
        assert!(
            Instant::now() < deadline,
            "pyn-server never started: {text}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}
