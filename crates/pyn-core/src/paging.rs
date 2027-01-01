//! Cursor paging over ordered listings: the page cut and the cursors the listings share.

use chrono::{DateTime, Utc};

use crate::error::{PynError, Result};
use crate::types::{RepoId, UserId};

/// Keeps the first `limit` items (at least one) and, when more follow, the cursor of the last one kept.
pub fn cut<T>(
    mut items: Vec<T>,
    limit: usize,
    cursor: impl Fn(&T) -> String,
) -> (Vec<T>, Option<String>) {
    let limit = limit.max(1);
    if items.len() <= limit {
        return (items, None);
    }
    items.truncate(limit);
    let next = items.last().map(cursor);
    (items, next)
}

fn invalid(cursor: &str) -> PynError {
    PynError::InvalidRequest(format!("invalid cursor {cursor:?}"))
}

/// An `owner/name` cursor.
pub fn repo_cursor(cursor: &str) -> Result<(UserId, &str)> {
    cursor
        .split_once('/')
        .map(|(owner, name)| (UserId::new(owner), name))
        .ok_or_else(|| invalid(cursor))
}

/// An `owner/name/path` cursor: the repository's address and the path in it.
pub fn repo_path_cursor(cursor: &str) -> Result<(String, &str)> {
    let (owner, rest) = cursor.split_once('/').ok_or_else(|| invalid(cursor))?;
    let (name, path) = rest.split_once('/').ok_or_else(|| invalid(cursor))?;
    Ok((format!("{owner}/{name}"), path))
}

/// The cursor of a newest-first listing keyed by time, then repository id.
pub fn time_cursor(at: DateTime<Utc>, repo: &RepoId) -> String {
    format!(
        "{}/{}",
        at.to_rfc3339_opts(chrono::SecondsFormat::Nanos, true),
        repo.as_str()
    )
}

/// A cursor's repository id; a NUL is refused here, before the database refuses it.
fn cursor_repo(repo: &str, cursor: &str) -> Result<RepoId> {
    match repo.contains('\0') {
        true => Err(invalid(cursor)),
        false => Ok(RepoId::new(repo)),
    }
}

pub fn parse_time_cursor(cursor: &str) -> Result<(DateTime<Utc>, RepoId)> {
    let (at, repo) = cursor.split_once('/').ok_or_else(|| invalid(cursor))?;
    let at = DateTime::parse_from_rfc3339(at).map_err(|_| invalid(cursor))?;
    Ok((at.with_timezone(&Utc), cursor_repo(repo, cursor)?))
}

/// Whether `(at, repo)` comes after the cursor in newest-first, then id order.
pub fn older_than(at: DateTime<Utc>, repo: &RepoId, cursor: &(DateTime<Utc>, RepoId)) -> bool {
    at < cursor.0 || (at == cursor.0 && repo > &cursor.1)
}

/// The place in a newest-first list of items of many repositories: by creation, then repository id, then number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemCursor {
    pub at: DateTime<Utc>,
    pub repo: RepoId,
    pub number: u64,
}

impl ItemCursor {
    pub fn encode(&self) -> String {
        let at = self.at.to_rfc3339_opts(chrono::SecondsFormat::Nanos, true);
        format!("{at}/{}/{}", self.number, self.repo.as_str())
    }

    pub fn parse(cursor: &str) -> Result<Self> {
        let mut parts = cursor.splitn(3, '/');
        let (Some(at), Some(number), Some(repo)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(invalid(cursor));
        };
        let at = DateTime::parse_from_rfc3339(at).map_err(|_| invalid(cursor))?;
        Ok(Self {
            at: at.with_timezone(&Utc),
            repo: cursor_repo(repo, cursor)?,
            number: number.parse().map_err(|_| invalid(cursor))?,
        })
    }

    /// Whether the item comes after this one in the list.
    pub fn precedes(&self, at: DateTime<Utc>, repo: &RepoId, number: u64) -> bool {
        at < self.at
            || (at == self.at
                && (repo > &self.repo || (repo == &self.repo && number < self.number)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn a_cut_names_the_last_kept_item_only_when_more_follow() {
        let key = |n: &u32| n.to_string();
        assert_eq!(cut(vec![1, 2, 3], 2, key), (vec![1, 2], Some("2".into())));
        assert_eq!(cut(vec![1, 2], 2, key), (vec![1, 2], None));
        assert_eq!(cut(vec![1, 2], 0, key), (vec![1], Some("1".into())));
    }

    #[test]
    fn cursors_round_trip_and_refuse_what_does_not_parse() {
        assert_eq!(
            repo_path_cursor("o/r/Content/a b.umap").unwrap(),
            ("o/r".to_string(), "Content/a b.umap")
        );
        assert!(repo_path_cursor("o/r").is_err());
        assert!(repo_cursor("noslash").is_err());
        let at = Utc.timestamp_opt(1_700_000_000, 123_456_789).unwrap();
        let id = RepoId::new("r1");
        assert_eq!(parse_time_cursor(&time_cursor(at, &id)).unwrap(), (at, id));
        assert!(parse_time_cursor("yesterday/r1").is_err());
        assert!(parse_time_cursor("2026-01-01T00:00:00Z/r\0").is_err());
        assert!(ItemCursor::parse("2026-01-01T00:00:00Z/7/r\0").is_err());
        let item = ItemCursor {
            at,
            repo: RepoId::new("r1"),
            number: 7,
        };
        assert_eq!(ItemCursor::parse(&item.encode()).unwrap(), item);
        assert!(ItemCursor::parse("yesterday/7/r1").is_err());
    }
}
