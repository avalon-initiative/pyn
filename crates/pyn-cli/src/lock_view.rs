//! A lock as the server may send it: without holder or times in a public repository the caller has no role in.

use pyn_proto as api;

/// Stands for a holder or actor the server leaves out.
pub const UNNAMED: &str = "someone";

pub trait LockView {
    fn holder(&self) -> &str;
    fn held_by(&self, user: &str) -> bool;
    /// The holder as the caller reads it: the account, or `you (agent-1)` for their own or one of their agents, the agent's name for another agent's lock.
    fn who(&self) -> String;
    /// The expiry in local time, `-` when it is left out.
    fn until(&self) -> String;
}

/// Finds out whether the run is an agent when a lock names one, so `who` can tell a sibling agent's lock from its own.
pub fn learn_viewer<'a>(api: &crate::client::Api, locks: impl IntoIterator<Item = &'a api::Lock>) {
    if locks.into_iter().any(|l| l.agent.is_some()) {
        let _ = crate::agents::caller(api);
    }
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
            Some(a) if self.yours == Some(true) || !crate::agents::is_agent() => {
                format!("you ({})", a.name)
            }
            Some(a) => a.name.clone(),
            None => self.holder().to_string(),
        }
    }

    fn until(&self) -> String {
        self.expires_at
            .map_or_else(|| "-".to_string(), crate::time::local)
    }
}

/// Whether the lock ends within the hour, or already has.
fn ends_soon(lock: &api::Lock) -> bool {
    lock.expires_at
        .is_some_and(|at| (at - chrono::Utc::now()).num_minutes() < 60)
}

/// A table of locks for standard output: `holder` is the column that names the holder and `expires` the one that
/// shows the expiry. Each lock belongs to the row of the same index, and is painted yours, theirs or ending soon.
pub fn table(
    header: &[&str],
    rows: &[Vec<String>],
    locks: &[Option<&api::Lock>],
    me: &dyn Fn() -> String,
    holder: usize,
    expires: Option<usize>,
) -> String {
    if !crate::colour::on(crate::colour::Stream::Out, &["color.ui"]) {
        return crate::table::render(header, rows);
    }
    let me = me();
    let cell = |row: usize, column: usize, text: &str| -> Option<String> {
        let lock = locks.get(row).copied().flatten();
        match lock {
            Some(l) if column == holder || Some(column) == expires => {
                let color = crate::colour::lock(l.held_by(&me), ends_soon(l));
                (!text.is_empty() && text != "-").then(|| crate::colour::paint(&color, text))
            }
            _ => crate::colour::word(text).map(|c| crate::colour::paint(&c, text)),
        }
    };
    crate::table::render_with(
        header,
        rows,
        &crate::table::Look {
            heading: crate::colour::heading(),
            cell: &cell,
        },
    )
}

/// [`table`], then printed, or `empty` alone without rows.
pub fn show(
    header: &[&str],
    rows: &[Vec<String>],
    locks: &[Option<&api::Lock>],
    me: &dyn Fn() -> String,
    holder: usize,
    expires: Option<usize>,
    empty: &str,
) {
    if rows.is_empty() {
        println!("{empty}");
    } else {
        println!("{}", table(header, rows, locks, me, holder, expires));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lock(yours: Option<bool>) -> api::Lock {
        api::Lock {
            yours,
            agent: Some(api::LockAgent {
                id: "t".into(),
                name: "agent-2".into(),
            }),
            path: "a".into(),
            owner: Some("alice".into()),
            identity: None,
            acquired_at: None,
            expires_at: None,
            unmerged_changes: Vec::new(),
        }
    }

    #[test]
    fn an_agent_lock_reads_as_yours_to_its_person_and_to_itself() {
        assert_eq!(lock(Some(true)).who(), "you (agent-2)");
        assert_eq!(lock(Some(false)).who(), "you (agent-2)");
    }
}
