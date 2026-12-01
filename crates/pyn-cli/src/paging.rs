use std::collections::HashSet;

use anyhow::{Result, bail};

/// Follows a server's next-page cursors and refuses one that makes no progress, so a misbehaving server cannot keep
/// a paging loop requesting forever.
pub struct Pager {
    what: &'static str,
    scan: bool,
    next: Option<String>,
    seen: HashSet<String>,
}

impl Pager {
    /// A list whose every page but the last carries items: an empty page with a next cursor is an error.
    pub fn new(what: &'static str) -> Self {
        Self {
            what,
            scan: false,
            next: None,
            seen: HashSet::new(),
        }
    }

    /// A budgeted scan, whose pages may be empty while the cursor still moves on.
    pub fn scan(what: &'static str) -> Self {
        Self {
            scan: true,
            ..Self::new(what)
        }
    }

    /// The cursor to send for the next page; none for the first.
    pub fn cursor(&self) -> Option<&str> {
        self.next.as_deref()
    }

    /// Takes a page of `items` and its `next` cursor; true when there is another page to fetch.
    pub fn advance(&mut self, items: usize, next: Option<String>) -> Result<bool> {
        let Some(next) = next else {
            self.next = None;
            return Ok(false);
        };
        if items == 0 && !self.scan {
            bail!(
                "the server sent an empty {} page with a next cursor; stopped paging",
                self.what
            );
        }
        if !self.seen.insert(next.clone()) {
            bail!(
                "the server repeated a {} cursor without progress; stopped paging",
                self.what
            );
        }
        self.next = Some(next);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_follows_fresh_cursors_to_the_end() {
        let mut p = Pager::new("branch");
        assert_eq!(p.cursor(), None);
        assert!(p.advance(2, Some("a".into())).unwrap());
        assert_eq!(p.cursor(), Some("a"));
        assert!(p.advance(1, Some("b".into())).unwrap());
        assert!(!p.advance(0, None).unwrap());
        assert_eq!(p.cursor(), None);
    }

    #[test]
    fn an_empty_page_with_a_cursor_stops_a_list_but_not_a_scan() {
        let err = Pager::new("lock")
            .advance(0, Some("a".into()))
            .unwrap_err()
            .to_string();
        assert!(err.contains("empty lock page"), "{err}");
        assert!(Pager::scan("history").advance(0, Some("a".into())).unwrap());
    }

    #[test]
    fn a_repeated_or_cycling_cursor_stops_either_kind() {
        for mut p in [Pager::new("commit"), Pager::scan("commit")] {
            assert!(p.advance(1, Some("a".into())).unwrap());
            let err = p.advance(1, Some("a".into())).unwrap_err().to_string();
            assert!(err.contains("repeated a commit cursor"), "{err}");
        }
        let mut p = Pager::new("repo");
        assert!(p.advance(1, Some("a".into())).unwrap());
        assert!(p.advance(1, Some("b".into())).unwrap());
        assert!(p.advance(1, Some("a".into())).is_err());
    }
}
