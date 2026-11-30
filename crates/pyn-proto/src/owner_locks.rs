//! Locks across one owner's repositories: the filtered list and the forced release of what it selects.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::Lock;

/// A live lock in one of the owner's repositories. In a public repository where the caller has no role, `lock`
/// carries only its path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct OwnerLock {
    /// The repository's owner.
    pub owner: String,
    /// The repository's name.
    pub name: String,
    pub lock: Lock,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct OwnerLockPage {
    /// Ordered by repository (`owner/name`), then path.
    pub locks: Vec<OwnerLock>,
    /// Pass as `after` to fetch the next page; null on the last page.
    #[schema(required = true)]
    pub next_after: Option<String>,
}

/// Selects the locks to remove in the owner's repositories where the caller holds a role, as the list's filters do. At
/// least one of `holder`, `repo`, `older_than_minutes`, `expiring_within_minutes` or `expiring` is required.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct OwnerForceUnlockRequest {
    /// Why the locks are removed; required and recorded in each repository's audit log.
    pub reason: String,
    /// Only locks this account holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holder: Option<String>,
    /// Only this repository of the owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// Only locks held at least this many minutes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub older_than_minutes: Option<u32>,
    /// Only leases ending within this many minutes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expiring_within_minutes: Option<u32>,
    /// Only leases ending within the server's `lock.expiring` lead; not with `expiring_within_minutes`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub expiring: bool,
}

/// A selected lock left in place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct OwnerLockRefusal {
    pub owner: String,
    pub name: String,
    pub path: String,
    /// `forbidden` (no `force_unlock` in that repository, or a token without `locks` admin) or `not_locked` (released
    /// or lapsed before it was reached).
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct OwnerForceUnlockResult {
    /// The locks removed, by repository then path, each as it was.
    pub released: Vec<OwnerLock>,
    /// The selected locks left in place, by repository then path; the others were still removed.
    pub refused: Vec<OwnerLockRefusal>,
}
