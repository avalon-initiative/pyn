//! A lock as the server may send it: without holder or times in a public repository the caller has no role in.

use pyn_proto as api;

/// Stands for a holder or actor the server leaves out.
pub const UNNAMED: &str = "someone";

pub trait LockView {
    fn holder(&self) -> &str;
    fn held_by(&self, user: &str) -> bool;
    /// The holder as the caller reads it: the account, or `you (agent-1)` for one of their agents.
    fn who(&self) -> String;
    /// The expiry in local time, `-` when it is left out.
    fn until(&self) -> String;
}

impl LockView for api::Lock {
    fn holder(&self) -> &str {
        self.owner.as_deref().unwrap_or(UNNAMED)
    }

    fn held_by(&self, user: &str) -> bool {
        self.yours
            .unwrap_or_else(|| self.owner.as_deref() == Some(user))
    }

    fn who(&self) -> String {
        match &self.agent {
            Some(a) => format!("you ({})", a.name),
            None => self.holder().to_string(),
        }
    }

    fn until(&self) -> String {
        self.expires_at
            .map_or_else(|| "-".to_string(), crate::time::local)
    }
}
