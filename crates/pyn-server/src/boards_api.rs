//! Organization boards and their statuses (`/v1/orgs/{org}/boards`).

use axum::extract::State;
use axum::http::StatusCode;
use pyn_core::board::{BoardEdit, BoardScope, BoardSettings, BoardSettingsEdit, BoardStatusEdit};
use pyn_core::{BoardView, PynError, UserId};
use pyn_proto as api;
use serde::Deserialize;

use crate::caller::OrgCaller;
use crate::extract::{Path, Query};
use crate::issues_api::{reason_dto, reason_of};
use crate::json::Json;
use crate::{ApiResult, AppState};

#[derive(Deserialize)]
pub(crate) struct MoveQuery {
    move_to: String,
}

pub(crate) fn board_dto(view: BoardView) -> api::Board {
    let b = view.board;
    api::Board {
        number: b.number,
        title: b.title,
        description: b.description,
        scope: match b.scope {
            BoardScope::Organization => api::BoardScope::Organization,
            BoardScope::Teams => api::BoardScope::Teams,
        },
        team: view.team,
        statuses: b
            .statuses
            .into_iter()
            .map(|s| api::BoardStatus {
                id: s.id,
                name: s.name,
                closes_as: s.closes_as.map(reason_dto),
            })
            .collect(),
        created_at: b.created_at,
        updated_at: b.updated_at,
        can_manage: view.can_manage,
    }
}

/// `none` or a status id.
fn move_target(s: &str) -> ApiResult<Option<u64>> {
    if s == "none" {
        return Ok(None);
    }
    s.parse()
        .map(Some)
        .map_err(|_| PynError::InvalidRequest("move_to is a status id or \"none\"".into()).into())
}

/// List an organization's boards
///
/// By number. Only members of the organization read its boards.
#[utoipa::path(get, tag = "Boards", path = "/v1/orgs/{org}/boards",
    params(("org" = String, Path, description = "the organization's name")),
    responses((status = 200, body = api::BoardList),
              (status = 404, body = api::ErrorBody, description = "org_not_found, also for a caller who is not a member")))]
pub(crate) async fn list_boards(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path(org): Path<String>,
) -> ApiResult<Json<api::BoardList>> {
    let found = s.repos.list_boards(&who, &UserId::new(org)).await?;
    Ok(Json(api::BoardList {
        boards: found.into_iter().map(board_dto).collect(),
    }))
}

/// One board
#[utoipa::path(get, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number")),
    responses((status = 200, body = api::Board),
              (status = 404, body = api::ErrorBody, description = "org_not_found, or board_not_found, also for a caller who is not a member")))]
pub(crate) async fn get_board(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number)): Path<(String, u64)>,
) -> ApiResult<Json<api::Board>> {
    let found = s.repos.get_board(&who, &UserId::new(org), number).await?;
    Ok(Json(board_dto(found)))
}

/// Create a board
///
/// It has no statuses. Organization owners create any board, a team's leads one of their team.
#[utoipa::path(post, tag = "Boards", path = "/v1/orgs/{org}/boards",
    params(("org" = String, Path, description = "the organization's name")),
    request_body = api::CreateBoard,
    responses((status = 200, body = api::Board),
              (status = 400, body = api::ErrorBody, description = "invalid_request: bad title or description, or 100 boards already"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner, or a token without the organization's issues grant for every repository"),
              (status = 404, body = api::ErrorBody, description = "org_not_found or team_not_found"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts: the account's hourly limit")))]
pub(crate) async fn create_board(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path(org): Path<String>,
    Json(req): Json<api::CreateBoard>,
) -> ApiResult<Json<api::Board>> {
    let made = s
        .repos
        .create_board(
            &who,
            &UserId::new(org),
            &req.title,
            req.description.unwrap_or_default(),
            req.team.as_deref(),
            s.access.as_ref(),
        )
        .await?;
    Ok(Json(board_dto(made)))
}

/// Edit a board
#[utoipa::path(patch, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number")),
    request_body = api::UpdateBoard,
    responses((status = 200, body = api::Board),
              (status = 400, body = api::ErrorBody, description = "invalid_request: bad title or description"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner: neither an owner nor a lead of its team"),
              (status = 404, body = api::ErrorBody, description = "org_not_found or board_not_found"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts: the account's hourly limit")))]
pub(crate) async fn update_board(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number)): Path<(String, u64)>,
    Json(req): Json<api::UpdateBoard>,
) -> ApiResult<Json<api::Board>> {
    let edit = BoardEdit {
        title: req.title,
        description: req.description,
    };
    let after = s
        .repos
        .edit_board(&who, &UserId::new(org), number, edit, s.access.as_ref())
        .await?;
    Ok(Json(board_dto(after)))
}

/// Delete a board
#[utoipa::path(delete, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number")),
    responses((status = 204, description = "its statuses go with it; its history is kept"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner: neither an owner nor a lead of its team"),
              (status = 404, body = api::ErrorBody, description = "org_not_found or board_not_found"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts: the account's hourly limit")))]
pub(crate) async fn delete_board(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number)): Path<(String, u64)>,
) -> ApiResult<StatusCode> {
    s.repos
        .delete_board(&who, &UserId::new(org), number, s.access.as_ref())
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Add a status
///
/// It goes last.
#[utoipa::path(post, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}/statuses",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number")),
    request_body = api::NewBoardStatus,
    responses((status = 200, body = api::Board),
              (status = 400, body = api::ErrorBody, description = "invalid_request: bad name, or 50 statuses already"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner: neither an owner nor a lead of its team"),
              (status = 404, body = api::ErrorBody, description = "org_not_found or board_not_found"),
              (status = 409, body = api::ErrorBody, description = "board_status_exists"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts: the account's hourly limit")))]
pub(crate) async fn add_board_status(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number)): Path<(String, u64)>,
    Json(req): Json<api::NewBoardStatus>,
) -> ApiResult<Json<api::Board>> {
    let after = s
        .repos
        .add_board_status(
            &who,
            &UserId::new(org),
            number,
            &req.name,
            req.closes_as.map(reason_of),
            s.access.as_ref(),
        )
        .await?;
    Ok(Json(board_dto(after)))
}

/// Change a status
///
/// Its name, what it closes issues as, or both. No issue is closed or reopened.
#[utoipa::path(patch, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}/statuses/{status}",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number"),
           ("status" = u64, Path, description = "the status's id")),
    request_body = api::UpdateBoardStatus,
    responses((status = 200, body = api::Board),
              (status = 400, body = api::ErrorBody, description = "invalid_request: bad name"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner: neither an owner nor a lead of its team"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, board_not_found or board_status_not_found"),
              (status = 409, body = api::ErrorBody, description = "board_status_exists"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts: the account's hourly limit")))]
pub(crate) async fn update_board_status(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number, status)): Path<(String, u64, u64)>,
    Json(req): Json<api::UpdateBoardStatus>,
) -> ApiResult<Json<api::Board>> {
    let edit = BoardStatusEdit {
        name: req.name,
        closes_as: req.closes_as.map(|r| r.map(reason_of)),
    };
    let after = s
        .repos
        .edit_board_status(
            &who,
            &UserId::new(org),
            number,
            status,
            edit,
            s.access.as_ref(),
        )
        .await?;
    Ok(Json(board_dto(after)))
}

/// Remove a status
///
/// `move_to` is required: where its items go.
#[utoipa::path(delete, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}/statuses/{status}",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number"),
           ("status" = u64, Path, description = "the status's id"),
           ("move_to" = String, Query, description = "the id of another status of the board, or `none`")),
    responses((status = 200, body = api::Board),
              (status = 400, body = api::ErrorBody, description = "invalid_request: no or bad move_to"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner: neither an owner nor a lead of its team"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, board_not_found or board_status_not_found"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts: the account's hourly limit")))]
pub(crate) async fn remove_board_status(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number, status)): Path<(String, u64, u64)>,
    Query(q): Query<MoveQuery>,
) -> ApiResult<Json<api::Board>> {
    let move_to = move_target(&q.move_to)?;
    let after = s
        .repos
        .remove_board_status(
            &who,
            &UserId::new(org),
            number,
            status,
            move_to,
            s.access.as_ref(),
        )
        .await?;
    Ok(Json(board_dto(after)))
}

/// Reorder the statuses
#[utoipa::path(put, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}/statuses/order",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number")),
    request_body = api::BoardStatusOrder,
    responses((status = 200, body = api::Board),
              (status = 400, body = api::ErrorBody, description = "invalid_request: not each status of the board exactly once"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner: neither an owner nor a lead of its team"),
              (status = 404, body = api::ErrorBody, description = "org_not_found or board_not_found"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts: the account's hourly limit")))]
pub(crate) async fn reorder_board_statuses(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number)): Path<(String, u64)>,
    Json(req): Json<api::BoardStatusOrder>,
) -> ApiResult<Json<api::Board>> {
    let after = s
        .repos
        .reorder_board_statuses(
            &who,
            &UserId::new(org),
            number,
            &req.statuses,
            s.access.as_ref(),
        )
        .await?;
    Ok(Json(board_dto(after)))
}

fn settings_dto(s: BoardSettings) -> api::BoardSettings {
    api::BoardSettings {
        move_changes_state: s.move_changes_state,
        reopen_restores_status: s.reopen_restores_status,
    }
}

/// Get board automations
///
/// Both are on until an owner turns them off. Only members of the organization read them.
#[utoipa::path(get, tag = "Boards", path = "/v1/orgs/{org}/board-settings",
    params(("org" = String, Path, description = "the organization's name")),
    responses((status = 200, body = api::BoardSettings),
              (status = 404, body = api::ErrorBody, description = "org_not_found, also for a caller who is not a member")))]
pub(crate) async fn get_board_settings(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path(org): Path<String>,
) -> ApiResult<Json<api::BoardSettings>> {
    let found = s.repos.board_settings(&who, &UserId::new(org)).await?;
    Ok(Json(settings_dto(found)))
}

/// Set board automations
#[utoipa::path(put, tag = "Boards", path = "/v1/orgs/{org}/board-settings",
    params(("org" = String, Path, description = "the organization's name")),
    request_body = api::UpdateBoardSettings,
    responses((status = 200, body = api::BoardSettings, description = "the settings after the change"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner, agent_not_allowed, or a token without the organization grant"),
              (status = 404, body = api::ErrorBody, description = "org_not_found")))]
pub(crate) async fn set_board_settings(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path(org): Path<String>,
    Json(req): Json<api::UpdateBoardSettings>,
) -> ApiResult<Json<api::BoardSettings>> {
    let edit = BoardSettingsEdit {
        move_changes_state: req.move_changes_state,
        reopen_restores_status: req.reopen_restores_status,
    };
    let after = s
        .repos
        .set_board_settings(&who, &UserId::new(org), edit)
        .await?;
    Ok(Json(settings_dto(after)))
}
