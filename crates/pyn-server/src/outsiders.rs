//! What a caller with no role in a public repository (`Principal::outsider`) is not shown: who holds a lock and since
//! when, and who did what. Every response carrying a lock holder or an actor passes through here; the fields are left
//! out, never blanked.

use pyn_proto as api;

pub(crate) trait Hide {
    fn hide_people(&mut self);
}

impl Hide for api::Lock {
    fn hide_people(&mut self) {
        self.owner = None;
        self.identity = None;
        self.acquired_at = None;
        self.expires_at = None;
        self.unmerged_changes.clear();
    }
}

impl Hide for api::ActivityEntry {
    fn hide_people(&mut self) {
        self.actor = None;
        self.actor_current = None;
        self.actor_public = None;
    }
}

impl Hide for api::RecentActivity {
    fn hide_people(&mut self) {
        self.actor = None;
        self.actor_current = None;
        self.actor_public = None;
        self.acting_admin = None;
        // A forced unlock's detail names the holder and carries a free-text reason.
        if self.action == pyn_core::AuditAction::ForceUnlock.to_string() {
            self.detail = "lock removed".to_string();
        }
    }
}

impl Hide for api::Event {
    fn hide_people(&mut self) {
        match &mut self.data {
            api::EventData::LockAcquired(d) => {
                d.holder = None;
                d.acting_admin = None;
            }
            api::EventData::LockReleased(d) => {
                d.holder = None;
                d.acting_admin = None;
            }
            api::EventData::LockExpired(d) => d.holder = None,
            api::EventData::LockForced(d) => {
                d.holder = None;
                d.actor = None;
                d.acting_admin = None;
                d.reason = None;
            }
            _ => {}
        }
    }
}
