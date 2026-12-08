use chrono::{DateTime, SecondsFormat, Utc};

use crate::error::{PynError, Result};
use crate::rules::PathFilter;
use crate::types::{RepoPath, Revision, RevisionId};

pub const HISTORY_DEFAULT_LIMIT: usize = 50;
pub const HISTORY_MAX_LIMIT: usize = 200;
/// Rows one history request examines; a filter that matches little ends the page early with a cursor to resume.
pub const HISTORY_SCAN_BUDGET: usize = 20_000;

/// The matches a bounded scan found and, when the budget ran out before `limit` matches, where to resume.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryScan {
    pub revisions: Vec<Revision>,
    pub resume: Option<HistoryCursor>,
}

/// Position in repository history, newest first, ordered by (created_at, path, id) because revision ids are per path.
/// The string form is opaque to clients.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryCursor {
    pub created_at: DateTime<Utc>,
    pub path: RepoPath,
    pub id: RevisionId,
}

impl HistoryCursor {
    pub fn of(rev: &Revision) -> Self {
        Self {
            created_at: rev.created_at,
            path: rev.path.clone(),
            id: rev.id,
        }
    }

    pub(crate) fn sort_key(&self) -> (DateTime<Utc>, &str, RevisionId) {
        (self.created_at, self.path.as_str(), self.id)
    }

    pub fn encode(&self) -> String {
        let at = self.created_at.to_rfc3339_opts(SecondsFormat::Nanos, true);
        format!("{at}|{}|{}", self.id, self.path)
    }

    pub fn decode(s: &str) -> Result<Self> {
        let bad = || PynError::InvalidRequest(format!("invalid history cursor {s:?}"));
        let mut parts = s.splitn(3, '|');
        let (at, id, path) = (parts.next(), parts.next(), parts.next());
        let (Some(at), Some(id), Some(path)) = (at, id, path) else {
            return Err(bad());
        };
        Ok(Self {
            created_at: DateTime::parse_from_rfc3339(at)
                .map_err(|_| bad())?
                .with_timezone(&Utc),
            id: RevisionId(id.parse().map_err(|_| bad())?),
            path: RepoPath::from_stored(path).map_err(|_| bad())?,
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

    /// The revision passes the author and time bounds; the path glob is applied by the scan, which budgets around it.
    pub fn matches_who_and_when(&self, rev: &Revision) -> bool {
        (self.authors.is_empty() || self.authors.iter().any(|a| a == rev.author.as_str()))
            && self.since.is_none_or(|t| rev.created_at >= t)
            && self.until.is_none_or(|t| rev.created_at <= t)
    }
}

/// One page of repository history, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryPage {
    pub revisions: Vec<Revision>,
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

/// The opaque cursor after revision `id` of a path's history.
pub fn encode_path_cursor(id: RevisionId) -> String {
    id.0.to_string()
}

pub fn decode_path_cursor(s: &str) -> Result<RevisionId> {
    match s.parse::<u64>() {
        Ok(n) if n > 0 && n <= i64::MAX as u64 && !s.starts_with('+') => Ok(RevisionId(n)),
        _ => Err(PynError::InvalidRequest(format!(
            "invalid history cursor {s:?}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_cursors_are_revision_numbers() {
        assert_eq!(
            decode_path_cursor(&encode_path_cursor(RevisionId(7))).unwrap(),
            RevisionId(7)
        );
        for bad in [
            "",
            "0",
            "-1",
            "+1",
            "x",
            "1.5",
            "99999999999999999999",
            "9223372036854775808",
        ] {
            assert!(
                matches!(decode_path_cursor(bad), Err(PynError::InvalidRequest(_))),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn cursors_round_trip_including_odd_paths() {
        let cursor = HistoryCursor {
            created_at: "2026-10-08T09:00:00.123456789Z".parse().unwrap(),
            path: RepoPath::new("a|b/c d.txt").unwrap(),
            id: RevisionId(7),
        };
        assert_eq!(HistoryCursor::decode(&cursor.encode()).unwrap(), cursor);
    }

    #[test]
    fn malformed_cursors_are_invalid_requests() {
        for bad in [
            "",
            "x",
            "2026-10-08T09:00:00Z|1",
            "nope|1|a",
            "2026-10-08T09:00:00Z|x|a",
            "2026-10-08T09:00:00Z|1|/a",
        ] {
            let err = HistoryCursor::decode(bad).unwrap_err();
            assert!(matches!(err, PynError::InvalidRequest(_)), "{bad:?}");
        }
    }
}
