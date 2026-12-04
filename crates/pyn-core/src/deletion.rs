//! Account deletion (decision #976): the scheduled-deletion record, name reservations and the store outcomes.

use chrono::{DateTime, Utc};
use pyn_object::ObjectId;

use crate::access::{AccountKind, AccountRecord};
use crate::access_service::AccessStore;
use crate::error::Result;
use crate::object::ObjectStore;
use crate::object_space::RepoScope;
use crate::types::{AccountId, UserId};

/// How long a purged account's name stays reserved, in days.
pub const NAME_RESERVATION_DAYS: i64 = 90;

/// A queued removal is repeated until this long after queueing, to catch uploads that raced the deletion.
pub const REMOVAL_SETTLE_HOURS: i64 = 1;

/// How long a replaced avatar is kept, so that a backup whose dump still names it can copy it.
pub const AVATAR_GRACE_HOURS: i64 = 24;

/// Object-store content waiting to be removed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Removal {
    /// A deleted repository's prefix.
    Repo(RepoScope),
    /// A deleted owner's avatar prefix, or the unreferenced avatars of a living one.
    Avatars(AccountId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedRemoval {
    pub removal: Removal,
    pub queued_at: DateTime<Utc>,
}

/// What one pass over the queued removals did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RemovalSweep {
    pub finished: usize,
    pub failed: usize,
}

/// The avatar the account or organization `owner` shows now; `None` also when there is no such account.
async fn referenced_avatar(
    access: &dyn AccessStore,
    owner: &AccountId,
) -> Result<Option<ObjectId>> {
    let Some(account) = access.account_by_id(owner).await? else {
        return Ok(None);
    };
    let avatar = match account.kind {
        AccountKind::Org => access.org_profile(&account.user).await?.avatar,
        AccountKind::User => access.profile(&account.user).await?.avatar,
    };
    Ok(avatar.map(|a| a.content))
}

/// Removes `id` from `owner`'s avatar store unless their profile shows it; an upload of the same bytes that records
/// during the removal gets them written back. Returns whether it is gone.
pub async fn remove_unreferenced_avatar(
    access: &dyn AccessStore,
    store: &dyn ObjectStore,
    owner: &AccountId,
    id: &ObjectId,
) -> Result<bool> {
    if referenced_avatar(access, owner).await? == Some(*id) {
        return Ok(false);
    }
    let Some(mut read) = store.read(id, None).await? else {
        return Ok(true);
    };
    let mut bytes = Vec::new();
    tokio::io::AsyncReadExt::read_to_end(&mut read.reader, &mut bytes)
        .await
        .map_err(|e| crate::PynError::Storage(e.to_string()))?;
    store.delete(id).await?;
    // A failed re-check restores too: keeping is the safe side.
    if !matches!(referenced_avatar(access, owner).await, Ok(now) if now != Some(*id)) {
        store.put_chunk(bytes).await?;
        return Ok(false);
    }
    Ok(true)
}

/// A deletion scheduled for an account: it stays disabled until `purge_at`, then is purged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountDeletion {
    pub user: UserId,
    /// The account itself or the administrator that scheduled it.
    pub requested_by: UserId,
    /// Self-service: the owner may sign in to restore the account until `purge_at`.
    pub by_owner: bool,
    pub reason: Option<String>,
    pub scheduled_at: DateTime<Utc>,
    pub purge_at: DateTime<Utc>,
}

/// A name held back after its account was purged. `until` is `None` once the name is known to appear in history
/// or the audit log, which keeps it reserved for good.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameReservation {
    /// Lowercase.
    pub name: String,
    pub reserved_at: DateTime<Utc>,
    pub until: Option<DateTime<Utc>>,
}

impl NameReservation {
    /// Whether the time-limited reservation still runs at `now`.
    pub fn holds_at(&self, now: DateTime<Utc>) -> bool {
        self.until.is_none_or(|until| until > now)
    }
}

/// The outcome of scheduling an account's deletion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeletionSchedule {
    Scheduled,
    NoAccount,
    /// The account is the only active administrator.
    LastAdmin,
}

/// The outcome of purging an account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountPurge {
    /// Gone; carries the record as it was.
    Purged(AccountRecord),
    NoAccount,
    /// Only a disabled account is purged.
    NotDisabled,
}

/// What stands in the way of purging an account.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PurgeBlockers {
    /// Repositories the account owns.
    pub repos: Vec<String>,
    /// Organizations the account is the only owner of.
    pub orgs: Vec<String>,
}

impl PurgeBlockers {
    pub fn is_empty(&self) -> bool {
        self.repos.is_empty() && self.orgs.is_empty()
    }
}

/// What one pass of the deletion task did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeletionSweep {
    pub purged: Vec<UserId>,
    /// Accounts due for purging that a rule held back, with the reason.
    pub blocked: Vec<(UserId, String)>,
    /// Stale schedules dropped because the account is no longer disabled.
    pub dropped: Vec<UserId>,
    /// Name reservations released because the name appears nowhere.
    pub names_released: usize,
}

impl DeletionSweep {
    pub fn is_empty(&self) -> bool {
        self.purged.is_empty()
            && self.blocked.is_empty()
            && self.dropped.is_empty()
            && self.names_released == 0
    }
}
