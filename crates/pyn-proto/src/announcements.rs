//! Instance announcements (`/v1/announcements`, `/v1/admin/announcements`).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// A short note a server administrator published to every signed-in user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Announcement {
    /// Increasing: a higher id is a newer announcement.
    pub id: i64,
    /// 1 to 200 characters, plain text.
    pub title: String,
    /// An `http` or `https` address; null when there is none.
    #[schema(required = true)]
    pub link: Option<String>,
    /// The administrator who published it.
    pub created_by: String,
    pub created_at: DateTime<Utc>,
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
    /// An `http` or `https` address, at most 200 bytes; blank or left out for none.
    #[serde(default)]
    pub link: Option<String>,
}
