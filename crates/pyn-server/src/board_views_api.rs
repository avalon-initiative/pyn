//! A board's saved views (`/v1/orgs/{org}/boards/{number}/views`).

use axum::extract::State;
use axum::http::StatusCode;
use pyn_core::board_view::{SavedView, ViewEdit, ViewLayout};
use pyn_core::{NewViewAsk, UserId};
use pyn_proto as api;

use crate::caller::OrgCaller;
use crate::extract::Path;
use crate::json::Json;
use crate::{ApiResult, AppState};

fn layout_in(layout: api::BoardViewLayout) -> ViewLayout {
    match layout {
        api::BoardViewLayout::Table => ViewLayout::Table,
        api::BoardViewLayout::Board => ViewLayout::Board,
        api::BoardViewLayout::Roadmap => ViewLayout::Roadmap,
    }
}

fn view_dto(v: SavedView) -> api::BoardView {
    let s = v.settings;
    api::BoardView {
        id: v.id,
        name: v.name,
        layout: match s.layout {
            ViewLayout::Table => api::BoardViewLayout::Table,
            ViewLayout::Board => api::BoardViewLayout::Board,
            ViewLayout::Roadmap => api::BoardViewLayout::Roadmap,
        },
        filter: s.filter,
        sort: s.sort,
        group: s.group,
        slice: s.slice,
        hidden_fields: s.hidden_fields,
        column_order: s.column_order,
        version: v.version,
        created_at: v.created_at,
        updated_at: v.updated_at,
    }
}

fn view_list(views: Vec<SavedView>) -> Json<api::BoardViewList> {
    Json(api::BoardViewList {
        views: views.into_iter().map(view_dto).collect(),
    })
}

/// List a board's saved views
///
/// In their order; empty until one is saved. A repository, label, milestone or team the caller may not read shows as
/// `@hidden` in `filter`.
#[utoipa::path(get, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}/views",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number")),
    responses((status = 200, body = api::BoardViewList),
              (status = 404, body = api::ErrorBody, description = "org_not_found or board_not_found, also for a caller who is not a member")))]
pub(crate) async fn list_board_views(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number)): Path<(String, u64)>,
) -> ApiResult<Json<api::BoardViewList>> {
    let found = s
        .repos
        .list_board_views(&who, &UserId::new(org), number)
        .await?;
    Ok(view_list(found))
}

/// Save a new view
///
/// Added last. With `from` it starts as that view, and only what is sent differs.
#[utoipa::path(post, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}/views",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number")),
    request_body = api::CreateBoardView,
    responses((status = 200, body = api::BoardView),
              (status = 400, body = api::ErrorBody, description = "invalid_request: bad name, filter, sort, group, slice or fields, or 50 views already"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner: neither an owner nor a lead of its team"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, board_not_found or board_view_not_found"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts: the account's hourly limit")))]
pub(crate) async fn create_board_view(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number)): Path<(String, u64)>,
    Json(req): Json<api::CreateBoardView>,
) -> ApiResult<Json<api::BoardView>> {
    let ask = NewViewAsk {
        from: req.from,
        edit: ViewEdit {
            name: Some(req.name),
            layout: req.layout.map(layout_in),
            filter: req.filter,
            sort: req.sort.map(Some),
            group: req.group.map(Some),
            slice: req.slice.map(Some),
            hidden_fields: req.hidden_fields,
            column_order: req.column_order,
            counts_unchanged: false,
        },
    };
    let made = s
        .repos
        .create_board_view(&who, &UserId::new(org), number, ask, s.access.as_ref())
        .await?;
    Ok(Json(view_dto(made)))
}

/// Save changes to a view
///
/// `version` is the one the view was read at. A `filter` sent back exactly as it was shown stays as stored.
#[utoipa::path(patch, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}/views/{view}",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number"),
           ("view" = u64, Path, description = "the view's id")),
    request_body = api::UpdateBoardView,
    responses((status = 200, body = api::BoardView),
              (status = 400, body = api::ErrorBody, description = "invalid_request: bad name, filter, sort, group, slice or fields"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner: neither an owner nor a lead of its team"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, board_not_found or board_view_not_found"),
              (status = 409, body = api::ErrorBody, description = "board_view_stale: changed since `version`"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts: the account's hourly limit")))]
pub(crate) async fn update_board_view(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number, view)): Path<(String, u64, u64)>,
    Json(req): Json<api::UpdateBoardView>,
) -> ApiResult<Json<api::BoardView>> {
    let edit = ViewEdit {
        name: req.name,
        layout: req.layout.map(layout_in),
        filter: req.filter,
        sort: req.sort,
        group: req.group,
        slice: req.slice,
        hidden_fields: req.hidden_fields,
        column_order: req.column_order,
        counts_unchanged: false,
    };
    let saved = s
        .repos
        .edit_board_view(
            &who,
            &UserId::new(org),
            number,
            view,
            req.version,
            edit,
            s.access.as_ref(),
        )
        .await?;
    Ok(Json(view_dto(saved)))
}

/// Delete a view
#[utoipa::path(delete, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}/views/{view}",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number"),
           ("view" = u64, Path, description = "the view's id")),
    responses((status = 204),
              (status = 403, body = api::ErrorBody, description = "not_org_owner: neither an owner nor a lead of its team"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, board_not_found or board_view_not_found"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts: the account's hourly limit")))]
pub(crate) async fn delete_board_view(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number, view)): Path<(String, u64, u64)>,
) -> ApiResult<StatusCode> {
    s.repos
        .delete_board_view(&who, &UserId::new(org), number, view, s.access.as_ref())
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Reorder a board's views
#[utoipa::path(put, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}/views/order",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number")),
    request_body = api::BoardViewOrder,
    responses((status = 200, body = api::BoardViewList),
              (status = 400, body = api::ErrorBody, description = "invalid_request: not each view once"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner: neither an owner nor a lead of its team"),
              (status = 404, body = api::ErrorBody, description = "org_not_found or board_not_found"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts: the account's hourly limit")))]
pub(crate) async fn reorder_board_views(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number)): Path<(String, u64)>,
    Json(req): Json<api::BoardViewOrder>,
) -> ApiResult<Json<api::BoardViewList>> {
    let views = s
        .repos
        .reorder_board_views(
            &who,
            &UserId::new(org),
            number,
            &req.views,
            s.access.as_ref(),
        )
        .await?;
    Ok(view_list(views))
}
