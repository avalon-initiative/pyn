use std::collections::HashMap;

use chrono::{DateTime, Utc};
use pyn_object::{FileMode, ObjectId};

use crate::error::{PynError, Result};
use crate::rules::PathFilter;
use crate::types::{RepoPath, Revision, RevisionId, UserId};

pub const HISTORY_DEFAULT_LIMIT: usize = 50;
pub const HISTORY_MAX_LIMIT: usize = 200;
/// Versions listed of each commit of a page counted in commits.
pub const HISTORY_COMMIT_REVISIONS: usize = 100;
/// A page counted in commits starts no further commit once it lists this many versions.
pub const HISTORY_PAGE_REVISIONS: usize = 2_000;
/// Commits one history request examines; a filter that matches little ends the page early with a cursor to resume.
pub const HISTORY_SCAN_BUDGET: usize = 2_000;
/// The most waiting commits a cursor may name.
const CURSOR_MAX_WAITING: usize = 10_000;

/// A commit as history reads walk it.
#[derive(Debug, Clone)]
pub struct HistoryCommit {
    /// The commit's number in the repository: a parent's is lower than its child's.
    pub number: u64,
    pub id: ObjectId,
    pub parents: Vec<ObjectId>,
    pub tree: ObjectId,
    /// The user who pushed it; `None` is unrecorded.
    pub pushed_by: Option<UserId>,
    pub created_at: DateTime<Utc>,
    pub changeset: Option<String>,
    /// The commit bytes, given when they may hold a restore header.
    pub raw: Option<Vec<u8>>,
    /// Whether the commit made a revision that is not recorded as shared.
    pub numbered: bool,
    /// Whether the store's path index covers the commit, and with it every ancestor.
    pub indexed: bool,
}

/// A version of a shared path, which its commit and path name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedVersion {
    pub path: RepoPath,
    /// For a deletion, `content` and `file_mode` are those of the version removed.
    pub content: ObjectId,
    pub file_mode: FileMode,
    pub deleted: bool,
    /// The user who pushed the commit.
    pub author: UserId,
    pub restored_from: Option<RevisionId>,
    pub changeset: Option<String>,
    pub commit: ObjectId,
    pub created_at: DateTime<Utc>,
}

/// One version history lists: a numbered revision, or a shared version read from its commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryEntry {
    Numbered(Box<Revision>),
    Shared(SharedVersion),
}

impl HistoryEntry {
    pub fn path(&self) -> &RepoPath {
        match self {
            Self::Numbered(r) => &r.path,
            Self::Shared(v) => &v.path,
        }
    }

    pub fn commit(&self) -> ObjectId {
        match self {
            Self::Numbered(r) => r.commit,
            Self::Shared(v) => v.commit,
        }
    }

    pub fn author(&self) -> &UserId {
        match self {
            Self::Numbered(r) => &r.author,
            Self::Shared(v) => &v.author,
        }
    }

    pub fn created_at(&self) -> DateTime<Utc> {
        match self {
            Self::Numbered(r) => r.created_at,
            Self::Shared(v) => v.created_at,
        }
    }

    pub fn content(&self) -> ObjectId {
        match self {
            Self::Numbered(r) => r.content,
            Self::Shared(v) => v.content,
        }
    }

    pub fn deleted(&self) -> bool {
        match self {
            Self::Numbered(r) => r.deleted,
            Self::Shared(v) => v.deleted,
        }
    }

    /// The revision number; `None` for a shared version.
    pub fn number(&self) -> Option<RevisionId> {
        match self {
            Self::Numbered(r) => Some(r.id),
            Self::Shared(_) => None,
        }
    }
}

/// Where a history listing, newest first, goes on: the commits still to walk and the position among them. The string
/// form is opaque to clients.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryCursor {
    /// Commit numbers, highest first.
    pub waiting: Vec<u64>,
    /// Path history: numbered revisions of commits numbered below this remain.
    pub below: Option<u64>,
    /// Repository history: the newest waiting commit's paths sorting before this one remain.
    pub after: Option<RepoPath>,
}

impl HistoryCursor {
    pub fn encode(&self) -> String {
        let mut above = None;
        let gaps: Vec<String> = self
            .waiting
            .iter()
            .map(|n| {
                let gap = above.map_or(*n, |a: u64| a.saturating_sub(*n));
                above = Some(*n);
                gap.to_string()
            })
            .collect();
        format!(
            "{}/{}/{}",
            gaps.join("."),
            self.below.map_or_else(String::new, |b| b.to_string()),
            self.after.as_ref().map_or("", RepoPath::as_str)
        )
    }

    pub fn decode(s: &str) -> Result<Self> {
        let bad = || PynError::InvalidRequest(format!("invalid history cursor {s:?}"));
        let number = |n: &str| n.parse::<u64>().map_err(|_| bad());
        let mut parts = s.splitn(3, '/');
        let (Some(gaps), Some(below), Some(after)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(bad());
        };
        let mut waiting: Vec<u64> = Vec::new();
        for gap in gaps.split('.').filter(|g| !g.is_empty()) {
            let gap = number(gap)?;
            let next = match waiting.last() {
                None => Some(gap),
                Some(above) => above.checked_sub(gap).filter(|_| gap > 0),
            };
            waiting.push(next.ok_or_else(bad)?);
            if waiting.len() > CURSOR_MAX_WAITING {
                return Err(bad());
            }
        }
        let below = (!below.is_empty()).then(|| number(below)).transpose()?;
        if waiting.is_empty() && below.is_none() {
            return Err(bad());
        }
        let after = (!after.is_empty())
            .then(|| RepoPath::from_stored(after).map_err(|_| bad()))
            .transpose()?;
        Ok(Self {
            waiting,
            below,
            after,
        })
    }
}

/// Narrows repository history by path, author and time; `Default` keeps everything.
#[derive(Debug, Clone, Default)]
pub struct HistoryBy {
    pub path: Option<PathFilter>,
    /// Account names as written in the revisions; a revision by any of them matches.
    pub authors: Vec<String>,
    /// Revisions made at or after this instant.
    pub since: Option<DateTime<Utc>>,
    /// Revisions made at or before this instant.
    pub until: Option<DateTime<Utc>>,
}

impl HistoryBy {
    pub fn path(filter: PathFilter) -> Self {
        Self {
            path: Some(filter),
            ..Self::default()
        }
    }

    /// Whether an author or time bound is set.
    pub fn has_who_or_when(&self) -> bool {
        !self.authors.is_empty() || self.since.is_some() || self.until.is_some()
    }

    /// The version passes the author and time bounds; the path glob is applied by the walk.
    pub fn matches_who_and_when(&self, entry: &HistoryEntry) -> bool {
        (self.authors.is_empty() || self.authors.iter().any(|a| a == entry.author().as_str()))
            && self.since.is_none_or(|t| entry.created_at() >= t)
            && self.until.is_none_or(|t| entry.created_at() <= t)
    }
}

/// What the `limit` of a repository history page counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HistoryUnit {
    #[default]
    Revision,
    /// Whole commits: none is split between pages, and each lists at most `HISTORY_COMMIT_REVISIONS` versions. A page
    /// also ends once it lists `HISTORY_PAGE_REVISIONS`.
    Commit,
}

/// One page of history, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryPage {
    pub revisions: Vec<HistoryEntry>,
    /// The matching versions of each listed commit, those left out too; empty for a page counted in versions.
    pub counts: HashMap<ObjectId, u64>,
    /// Pass back as `before` for the next, older page; `None` on the last page.
    pub next: Option<HistoryCursor>,
}

/// The order of a path history page and the revision it continues from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathSeek {
    /// Oldest first, numbered above the id when one is given.
    After(Option<RevisionId>),
    /// Newest first, numbered below the id when one is given.
    Before(Option<RevisionId>),
}

/// One page of a path's revisions on a branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathHistoryPage {
    pub revisions: Vec<Revision>,
    /// The last revision of the page, to seek on from in the same direction; `None` on the last page.
    pub next: Option<RevisionId>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursors_round_trip_including_odd_paths_and_many_waiting_commits() {
        let path = RepoPath::new("a|b/c~d /e.txt").unwrap();
        for cursor in [
            HistoryCursor {
                waiting: (1..=3000).rev().map(|n| n * 7).collect(),
                below: None,
                after: Some(path),
            },
            HistoryCursor {
                waiting: Vec::new(),
                below: Some(4),
                after: None,
            },
        ] {
            assert_eq!(HistoryCursor::decode(&cursor.encode()).unwrap(), cursor);
        }
    }

    #[test]
    fn malformed_cursors_are_invalid_requests() {
        for bad in [
            "", "x", "0", "//", "a//", "3.0//", "3.9//", "3/x/", "3///a", "3",
        ] {
            let err = HistoryCursor::decode(bad).unwrap_err();
            assert!(matches!(err, PynError::InvalidRequest(_)), "{bad:?}");
        }
    }
}
