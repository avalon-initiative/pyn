//! Instance announcements (`/v1/announcements`, `/v1/admin/announcements`).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::present;

/// A note a server administrator published to every signed-in user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Announcement {
    /// Increasing: a higher id is a newer announcement.
    pub id: i64,
    /// 1 to 200 characters, plain text.
    pub title: String,
    /// The start of the body as one line of plain text with the Markdown syntax removed, at most 200 characters and an
    /// ellipsis; empty when the body holds no text, null when there is no body.
    #[schema(required = true)]
    pub excerpt: Option<String>,
    /// The whole Markdown body. Null in a list page (use `excerpt` and read the announcement by id) and when there is
    /// no body.
    #[schema(required = true)]
    pub body: Option<String>,
    /// An `http` or `https` address; null when there is none.
    #[schema(required = true)]
    pub link: Option<String>,
    /// The administrator who published it.
    pub created_by: String,
    pub created_at: DateTime<Utc>,
    /// When it drops out of the list for everyone but administrators; null when it stays until deleted.
    #[schema(required = true)]
    pub expires_at: Option<DateTime<Utc>>,
    /// Whether `expires_at` has passed by the server's clock; only an administrator sees an expired one.
    pub expired: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AnnouncementPage {
    /// Newest first.
    pub announcements: Vec<Announcement>,
    /// Pass as `before` to fetch the next, older page; null on the last page.
    #[schema(required = true)]
    pub next_before: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CreateAnnouncementRequest {
    /// Trimmed; 1 to 200 characters without control characters.
    pub title: String,
    /// Markdown, at most 65536 bytes without control characters other than newline and tab; blank or left out for
    /// none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// An `http` or `https` address, at most 200 bytes; blank or left out for none.
    #[serde(default)]
    pub link: Option<String>,
    /// Hours from now until it expires, 1 to 8760. Left out: 168 (7 days); `null`: it never expires.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<u32>)]
    pub expires_in_hours: Option<Option<u32>>,
}

/// Fields left out stay as they are.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UpdateAnnouncementRequest {
    /// Trimmed; 1 to 200 characters without control characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Markdown as on create; `null` or blank removes it.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>)]
    pub body: Option<Option<String>>,
    /// An `http` or `https` address; `null` or blank removes it.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>)]
    pub link: Option<Option<String>>,
    /// Hours from now until it expires, 1 to 8760, which extends or shortens it and revives an expired one; `null`
    /// removes the expiry.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<u32>)]
    pub expires_in_hours: Option<Option<u32>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_left_out_expiry_differs_from_a_null_one() {
        let left_out: CreateAnnouncementRequest = serde_json::from_str(r#"{"title":"t"}"#).unwrap();
        assert_eq!(left_out.expires_in_hours, None);
        let never: CreateAnnouncementRequest =
            serde_json::from_str(r#"{"title":"t","expires_in_hours":null}"#).unwrap();
        assert_eq!(never.expires_in_hours, Some(None));
        let round = serde_json::to_string(&never).unwrap();
        assert!(round.contains(r#""expires_in_hours":null"#), "{round}");
        let update: UpdateAnnouncementRequest =
            serde_json::from_str(r#"{"body":null,"expires_in_hours":24}"#).unwrap();
        assert_eq!(
            (
                update.title,
                update.body,
                update.link,
                update.expires_in_hours
            ),
            (None, Some(None), None, Some(Some(24)))
        );
    }
}
