//! Instance announcements: any signed-in user reads the ones that have not expired, server administrators publish,
//! edit and remove them and see expired ones too.

use crate::extract::{Path, Query};
use crate::json::Json;
use axum::extract::State;
use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use pyn_core::announcement::excerpt;
use pyn_core::{Announcement, AnnouncementChange, AnnouncementDraft};
use pyn_proto as api;
use serde::Deserialize;

use crate::caller::{AdminCaller, AnyCaller};
use crate::{ApiResult, AppState};

/// `full` keeps the body; a list page carries the excerpt alone.
fn dto(a: Announcement, now: DateTime<Utc>, full: bool) -> api::Announcement {
    api::Announcement {
        id: a.id,
        expired: a.is_expired(now),
        title: a.title,
        excerpt: a.body.as_deref().map(excerpt),
        body: a.body.filter(|_| full),
        link: a.link,
        created_by: a.created_by.to_string(),
        created_at: a.created_at,
        expires_at: a.expires_at,
    }
}

#[derive(Deserialize)]
pub(crate) struct ListParams {
    before: Option<i64>,
    limit: Option<usize>,
}

impl ListParams {
    fn limit(&self) -> usize {
        self.limit.unwrap_or(20).clamp(1, 100)
    }
}

fn page(s: &AppState, mut found: Vec<Announcement>, limit: usize) -> api::AnnouncementPage {
    let next_before = if found.len() > limit {
        found.truncate(limit);
        found.last().map(|e| e.id)
    } else {
        None
    };
    let now = s.access.now();
    api::AnnouncementPage {
        announcements: found.into_iter().map(|a| dto(a, now, false)).collect(),
        next_before,
    }
}

#[utoipa::path(get, tag = "Account", summary = "List server announcements", path = "/v1/announcements", operation_id = "list_announcements",
    params(("before" = Option<i64>, Query, description = "announcements older than this id"),
           ("limit" = Option<usize>, Query, description = "page size, default 20, max 100")),
    responses((status = 200, body = api::AnnouncementPage, description = "the server's announcements that have not expired, newest first, each with an excerpt and no body")))]
pub(crate) async fn list_announcements(
    State(s): State<AppState>,
    AnyCaller(_): AnyCaller,
    Query(q): Query<ListParams>,
) -> ApiResult<Json<api::AnnouncementPage>> {
    let limit = q.limit();
    let found = s.access.list_announcements(q.before, limit + 1).await?;
    Ok(Json(page(&s, found, limit)))
}

#[utoipa::path(get, tag = "Account", summary = "Get one announcement", path = "/v1/announcements/{id}", operation_id = "get_announcement",
    params(("id" = i64, Path, description = "the announcement's id")),
    responses((status = 200, body = api::Announcement, description = "the announcement with its whole body"),
              (status = 404, body = api::ErrorBody, description = "announcement_not_found: also for an expired one, except to a server administrator")))]
pub(crate) async fn get_announcement(
    State(s): State<AppState>,
    AnyCaller(who): AnyCaller,
    Path(id): Path<i64>,
) -> ApiResult<Json<api::Announcement>> {
    let found = s.access.announcement(&who, id).await?;
    Ok(Json(dto(found, s.access.now(), true)))
}

#[utoipa::path(get, tag = "Administration", summary = "List all announcements, expired ones included", path = "/v1/admin/announcements", operation_id = "list_all_announcements",
    params(("before" = Option<i64>, Query, description = "announcements older than this id"),
           ("limit" = Option<usize>, Query, description = "page size, default 20, max 100")),
    responses((status = 200, body = api::AnnouncementPage, description = "every announcement, expired ones included and marked, newest first, each with an excerpt and no body"),
              (status = 403, body = api::ErrorBody, description = "server_admin_required")))]
pub(crate) async fn list_all_announcements(
    State(s): State<AppState>,
    AdminCaller(who): AdminCaller,
    Query(q): Query<ListParams>,
) -> ApiResult<Json<api::AnnouncementPage>> {
    let limit = q.limit();
    let found = s
        .access
        .list_all_announcements(&who, q.before, limit + 1)
        .await?;
    Ok(Json(page(&s, found, limit)))
}

#[utoipa::path(post, tag = "Administration", summary = "Create an announcement", path = "/v1/admin/announcements", operation_id = "create_announcement",
    request_body = api::CreateAnnouncementRequest, responses(
    (status = 201, body = api::Announcement, description = "published to every signed-in user until it expires"),
    (status = 400, body = api::ErrorBody, description = "invalid_request: a title that is blank, over 200 characters or holds control characters, a body over 65536 bytes or with control characters, a link that is not an http or https address, or an expiry outside 1 to 8760 hours"),
    (status = 403, body = api::ErrorBody, description = "server_admin_required: also for any service credential or narrower token"),
))]
pub(crate) async fn create_announcement(
    State(s): State<AppState>,
    AdminCaller(who): AdminCaller,
    Json(req): Json<api::CreateAnnouncementRequest>,
) -> ApiResult<(StatusCode, Json<api::Announcement>)> {
    let draft = AnnouncementDraft {
        title: req.title,
        body: req.body,
        link: req.link,
        expires_in_hours: req.expires_in_hours,
    };
    let made = s.access.create_announcement(&who, draft).await?;
    Ok((StatusCode::CREATED, Json(dto(made, s.access.now(), true))))
}

#[utoipa::path(patch, tag = "Administration", summary = "Update an announcement", path = "/v1/admin/announcements/{id}", operation_id = "update_announcement",
    params(("id" = i64, Path, description = "the announcement's id")),
    request_body = api::UpdateAnnouncementRequest, responses(
    (status = 200, body = api::Announcement, description = "the announcement as edited"),
    (status = 400, body = api::ErrorBody, description = "invalid_request: a field outside the bounds of create"),
    (status = 403, body = api::ErrorBody, description = "server_admin_required"),
    (status = 404, body = api::ErrorBody, description = "announcement_not_found"),
))]
pub(crate) async fn update_announcement(
    State(s): State<AppState>,
    AdminCaller(who): AdminCaller,
    Path(id): Path<i64>,
    Json(req): Json<api::UpdateAnnouncementRequest>,
) -> ApiResult<Json<api::Announcement>> {
    let change = AnnouncementChange {
        title: req.title,
        body: req.body,
        link: req.link,
        expires_in_hours: req.expires_in_hours,
    };
    let updated = s.access.update_announcement(&who, id, change).await?;
    Ok(Json(dto(updated, s.access.now(), true)))
}

#[utoipa::path(delete, tag = "Administration", summary = "Delete an announcement", path = "/v1/admin/announcements/{id}", operation_id = "delete_announcement",
    params(("id" = i64, Path, description = "the announcement's id")),
    responses((status = 204, description = "removed for everyone"),
              (status = 403, body = api::ErrorBody, description = "server_admin_required"),
              (status = 404, body = api::ErrorBody, description = "announcement_not_found")))]
pub(crate) async fn delete_announcement(
    State(s): State<AppState>,
    AdminCaller(who): AdminCaller,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    s.access.delete_announcement(&who, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
