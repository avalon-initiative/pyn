//! The one enforcement point every branch write passes (docs/concepts/enforcement.md): the ways a branch moves, the
//! path rule every write applies, and what a store checks again inside the write's own transaction.

use crate::error::{PynError, Result};
use crate::review::{Review, ReviewRule};
use crate::types::{RepoPath, RevisionId, UserId};

/// Every way a branch moves. `ALL` lists each; the rule matrix (`contract::enforcement`) drives every one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum WritePath {
    /// `/checkin`: one revision.
    Checkin,
    /// `/changesets`: several paths, removals included, as one commit.
    Changeset,
    /// `/restore`: an older revision's content as a new revision.
    Restore,
    /// `/push` and `/push/packed`: client-built commits, merge commits and moves onto known commits.
    Push,
    /// `/merge`: a merge commit or a fast-forward.
    Merge,
    /// A pull request's merge: exactly the reviewed head, as a merge commit or a fast-forward.
    PullMerge,
    /// The conversion revisions an admitted policy commit makes on the default branch.
    Conversion,
}

impl WritePath {
    pub const ALL: [WritePath; 7] = [
        WritePath::Checkin,
        WritePath::Changeset,
        WritePath::Restore,
        WritePath::Push,
        WritePath::Merge,
        WritePath::PullMerge,
        WritePath::Conversion,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Checkin => "checkin",
            Self::Changeset => "changeset",
            Self::Restore => "restore",
            Self::Push => "push",
            Self::Merge => "merge",
            Self::PullMerge => "pull_merge",
            Self::Conversion => "conversion",
        }
    }
}

/// The policy file's pointers a write was judged under: at the default branch head and at the target branch head.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PolicyStamp {
    pub default: Option<RevisionId>,
    pub branch: Option<RevisionId>,
}

/// The review state a write was judged under: the repository's rule and, for a pull request's merge, its reviews.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReviewStamp {
    pub rule: ReviewRule,
    pub pull: Option<PullReviews>,
}

/// How many reviews a pull request has and how many of them are dismissed: any new review or dismissal changes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PullReviews {
    pub number: u64,
    pub reviews: u64,
    pub dismissed: u64,
}

impl PullReviews {
    /// The counts of pull request `number`'s reviews, which `reviews` holds among others.
    pub fn of(number: u64, reviews: &[Review]) -> Self {
        let mine = || reviews.iter().filter(|r| r.number == number);
        Self {
            number,
            reviews: mine().count() as u64,
            dismissed: mine().filter(|r| r.dismissed.is_some()).count() as u64,
        }
    }
}

/// What a store checks again inside a branch write's transaction, once its own preconditions hold and before it writes
/// anything: the policy file's pointers are still `stamp` and the review state still `review` (`PolicyChanged`), and
/// no path of `lock_checked` carries a live lock of anyone but `writer` (`LockHeld`). Only the enforcement point makes
/// one outside tests.
#[derive(Debug, Clone)]
pub struct WriteGuard {
    writer: UserId,
    stamp: Option<PolicyStamp>,
    review: Option<ReviewStamp>,
    lock_checked: Vec<RepoPath>,
}

impl WriteGuard {
    pub(crate) fn new(
        writer: UserId,
        stamp: Option<PolicyStamp>,
        review: Option<ReviewStamp>,
        lock_checked: Vec<RepoPath>,
    ) -> Self {
        let mut lock_checked = lock_checked;
        lock_checked.sort();
        lock_checked.dedup();
        Self {
            writer,
            stamp,
            review,
            lock_checked,
        }
    }

    /// A guard that checks nothing, for tests that drive a store directly.
    #[cfg(any(feature = "test-support", feature = "contract"))]
    pub fn unchecked(writer: &UserId) -> Self {
        Self::new(writer.clone(), None, None, Vec::new())
    }

    pub fn writer(&self) -> &UserId {
        &self.writer
    }

    pub fn stamp(&self) -> Option<PolicyStamp> {
        self.stamp
    }

    pub fn review(&self) -> Option<ReviewStamp> {
        self.review
    }

    /// The exclusive paths the write moves, sorted.
    pub fn lock_checked(&self) -> &[RepoPath] {
        &self.lock_checked
    }

    /// `PolicyChanged` unless the pointers a store read inside the write are the stamped ones.
    pub fn check_stamp(&self, actual: PolicyStamp) -> Result<()> {
        match self.stamp {
            Some(expected) if expected != actual => Err(PynError::PolicyChanged),
            _ => Ok(()),
        }
    }

    /// `PolicyChanged` unless the review state a store read inside the write is the stamped one.
    pub fn check_review(&self, actual: ReviewStamp) -> Result<()> {
        match self.review {
            Some(expected) if expected != actual => Err(PynError::PolicyChanged),
            _ => Ok(()),
        }
    }
}

/// A path a write may bring to a branch: one every client can materialize, on every platform (pyn#1752).
pub fn check_writable_path(path: &RepoPath) -> Result<()> {
    pyn_object::safepath::check_path_as(path.as_str().as_bytes(), true).map_err(|e| {
        PynError::UnwritablePath {
            path: path.to_string(),
            reason: e.to_string(),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> RepoPath {
        RepoPath::from_stored(s).unwrap()
    }

    #[test]
    fn paths_no_client_can_write_are_refused() {
        for bad in [
            ".pyn/hooks",
            ".PYN/x",
            ".pyn/PYN.toml",
            ".Pyn/pyn.toml",
            "pyn~1/x",
            "aux.txt",
            "Content/CON.uasset",
            "a:b",
            "name.",
            "name ",
            "C:x",
        ] {
            let err = check_writable_path(&p(bad)).unwrap_err();
            assert_eq!(err.code(), "invalid_path", "{bad}");
        }
        for ok in [
            ".pyn/pyn.toml",
            ".pyn/ignore",
            "Content/a.uasset",
            "src/main.rs",
            ".pynrc",
        ] {
            check_writable_path(&p(ok)).unwrap();
        }
    }

    #[test]
    fn a_stamp_only_refuses_a_different_policy() {
        let at = PolicyStamp {
            default: Some(RevisionId(3)),
            branch: None,
        };
        let g = WriteGuard::new(UserId::new("a"), Some(at), None, Vec::new());
        g.check_stamp(at).unwrap();
        let moved = PolicyStamp {
            default: Some(RevisionId(4)),
            ..at
        };
        assert!(matches!(g.check_stamp(moved), Err(PynError::PolicyChanged)));
        let none = WriteGuard::new(UserId::new("a"), None, None, Vec::new());
        none.check_stamp(moved).unwrap();
    }
}
