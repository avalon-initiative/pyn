//! Instance announcements: any signed-in user reads them, server administrators publish and remove them.

use crate::json::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use pyn_core::Announcement;
use pyn_proto as api;
use serde::Deserialize;

use crate::caller::{AdminCaller, AnyCaller};
use crate::{ApiResult, AppState};

fn dto(a: Announcement) -> api::Announcement {
    api::Announcement {
        id: a.id,
        title: a.title,
        link: a.link,
        created_by: a.created_by.to_string(),
        created_at: a.created_at,
    }
}

#[derive(Deserialize)]
pub(crate) struct ListParams {
    before: Option<i64>,
    limit: Option<usize>,
}

#[utoipa::path(get, path = "/v1/announcements", operation_id = "list_announcements",
    params(("before" = Option<i64>, Query, description = "announcements older than this id"),
           ("limit" = Option<usize>, Query, description = "page size, default 20, max 100")),
    responses((status = 200, body = api::AnnouncementPage, description = "the server's announcements, newest first")))]
pub(crate) async fn list_announcements(
    State(s): State<AppState>,
    AnyCaller(_): AnyCaller,
    Query(q): Query<ListParams>,
) -> ApiResult<Json<api::AnnouncementPage>> {
    let limit = q.limit.unwrap_or(20).clamp(1, 100);
    let mut found = s.access.list_announcements(q.before, limit + 1).await?;
    let next_before = if found.len() > limit {
        found.truncate(limit);
        found.last().map(|e| e.id)
    } else {
        None
    };
    Ok(Json(api::AnnouncementPage {
        announcements: found.into_iter().map(dto).collect(),
        next_before,
    }))
}

#[utoipa::path(post, path = "/v1/admin/announcements", operation_id = "create_announcement",
    request_body = api::CreateAnnouncementRequest, responses(
    (status = 201, body = api::Announcement, description = "published to every signed-in user"),
    (status = 400, body = api::ErrorBody, description = "invalid_request: a title that is blank, over 200 characters or holds control characters, or a link that is not an http or https address"),
    (status = 403, body = api::ErrorBody, description = "server_admin_required: also for any service credential or narrower token"),
))]
pub(crate) async fn create_announcement(
    State(s): State<AppState>,
    AdminCaller(who): AdminCaller,
    Json(req): Json<api::CreateAnnouncementRequest>,
) -> ApiResult<(StatusCode, Json<api::Announcement>)> {
    let made = s
        .access
        .create_announcement(&who, &req.title, req.link.as_deref())
        .await?;
    Ok((StatusCode::CREATED, Json(dto(made))))
}

#[utoipa::path(delete, path = "/v1/admin/announcements/{id}", operation_id = "delete_announcement",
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
