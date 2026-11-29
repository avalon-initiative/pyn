//! Instance announcements: short notes a server administrator publishes to every signed-in user.

use chrono::{DateTime, Utc};

use crate::error::{PynError, Result};
use crate::types::UserId;

/// The longest title, in characters.
pub const ANNOUNCEMENT_TITLE_CHARS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Announcement {
    /// Assigned by the store, increasing, so a higher id is a newer announcement.
    pub id: i64,
    pub title: String,
    /// An `http` or `https` address.
    pub link: Option<String>,
    pub created_by: UserId,
    pub created_at: DateTime<Utc>,
}

/// An announcement to store; the store assigns the id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAnnouncement {
    pub title: String,
    pub link: Option<String>,
    pub created_by: UserId,
    pub created_at: DateTime<Utc>,
}

/// Trims the title: 1 to `ANNOUNCEMENT_TITLE_CHARS` characters, no control characters.
pub fn validate_title(title: &str) -> Result<String> {
    let title = title.trim();
    if title.is_empty()
        || title.chars().count() > ANNOUNCEMENT_TITLE_CHARS
        || title.chars().any(char::is_control)
    {
        return Err(PynError::InvalidRequest(format!(
            "an announcement title is 1 to {ANNOUNCEMENT_TITLE_CHARS} characters without control characters"
        )));
    }
    Ok(title.to_string())
}

/// A blank link is none; any other must be an `http` or `https` address.
pub fn validate_link(link: Option<&str>) -> Result<Option<String>> {
    match link.map(str::trim) {
        None | Some("") => Ok(None),
        Some(url) => crate::profile::link("link", url).map(Some),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_is_trimmed_and_bounded() {
        assert_eq!(validate_title("  Maintenance  ").unwrap(), "Maintenance");
        let longest = "é".repeat(ANNOUNCEMENT_TITLE_CHARS);
        assert_eq!(validate_title(&longest).unwrap(), longest);
        for bad in ["", "   ", "a\nb", &"x".repeat(ANNOUNCEMENT_TITLE_CHARS + 1)] {
            assert!(validate_title(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_link_is_http_or_https_and_blank_is_none() {
        assert_eq!(validate_link(None).unwrap(), None);
        assert_eq!(validate_link(Some("  ")).unwrap(), None);
        assert_eq!(
            validate_link(Some(" https://example.com/notes ")).unwrap(),
            Some("https://example.com/notes".into())
        );
        assert!(validate_link(Some("http://example.com")).is_ok());
        for bad in [
            "javascript:alert(1)",
            "ftp://example.com",
            "example.com",
            "https://user:pw@example.com",
            "https://exa mple.com",
        ] {
            assert!(validate_link(Some(bad)).is_err(), "{bad}");
        }
    }
}
