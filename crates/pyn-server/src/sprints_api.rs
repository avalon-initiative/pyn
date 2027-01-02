//! A board's sprints (`/v1/orgs/{org}/boards/{number}/sprints`).

use axum::extract::State;
use axum::http::StatusCode;
use chrono::NaiveDate;
use pyn_core::sprint::{CarryTo, Sprint, SprintEdit};
use pyn_core::{PynError, SprintView, UserId};
use pyn_proto as api;
use serde::Deserialize;

use crate::caller::OrgCaller;
use crate::extract::{Path, Query};
use crate::json::Json;
use crate::{ApiResult, AppState};

pub(crate) fn state_of(s: &Sprint) -> api::SprintState {
    match (s.started_at, s.completed_at) {
        (_, Some(_)) => api::SprintState::Completed,
        (Some(_), None) => api::SprintState::Running,
        (None, None) => api::SprintState::Planned,
    }
}

pub(crate) fn sprint_dto(view: SprintView) -> api::Sprint {
    let s = view.sprint;
    let state = state_of(&s);
    api::Sprint {
        number: s.number,
        title: s.title,
        starts_on: s.starts_on,
        ends_on: s.ends_on,
        state,
        started_at: s.started_at,
        completed_at: s.completed_at,
        created_at: s.created_at,
        updated_at: s.updated_at,
        issues: api::SprintIssues {
            open: view.open,
            closed: view.closed,
            hidden: view.hidden,
        },
    }
}

#[derive(Deserialize)]
pub(crate) struct CarryQuery {
    move_to: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct CompleteQuery {
    move_to: Option<String>,
    title: Option<String>,
    starts_on: Option<NaiveDate>,
    ends_on: Option<NaiveDate>,
}

fn carry_to(move_to: Option<&str>) -> ApiResult<Option<CarryTo>> {
    let Some(s) = move_to else { return Ok(None) };
    match CarryTo::parse(s) {
        Some(to) => Ok(Some(to)),
        None => {
            let why = "move_to is a sprint number or \"backlog\"";
            Err(PynError::InvalidRequest(why.into()).into())
        }
    }
}

/// List a board's sprints
///
/// By number. Only members of the organization read them.
#[utoipa::path(get, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}/sprints",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number")),
    responses((status = 200, body = api::SprintList),
              (status = 404, body = api::ErrorBody, description = "org_not_found or board_not_found, also for a caller who is not a member")))]
pub(crate) async fn list_sprints(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number)): Path<(String, u64)>,
) -> ApiResult<Json<api::SprintList>> {
    let found = s
        .repos
        .list_sprints(&who, &UserId::new(org), number)
        .await?;
    Ok(Json(api::SprintList {
        sprints: found.into_iter().map(sprint_dto).collect(),
    }))
}

/// Create a sprint
///
/// It is planned; only starting it by hand starts it.
#[utoipa::path(post, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}/sprints",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number")),
    request_body = api::CreateSprint,
    responses((status = 200, body = api::Sprint),
              (status = 400, body = api::ErrorBody, description = "invalid_request: bad title, an end before the start, or 1000 sprints already"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner: neither an owner nor a lead of its team"),
              (status = 404, body = api::ErrorBody, description = "org_not_found or board_not_found"),
              (status = 409, body = api::ErrorBody, description = "sprint_dates_overlap"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts: the account's hourly limit")))]
pub(crate) async fn create_sprint(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number)): Path<(String, u64)>,
    Json(req): Json<api::CreateSprint>,
) -> ApiResult<Json<api::Sprint>> {
    let made = s
        .repos
        .create_sprint(
            &who,
            &UserId::new(org),
            number,
            &req.title,
            req.starts_on,
            req.ends_on,
            s.access.as_ref(),
        )
        .await?;
    Ok(Json(sprint_dto(made)))
}

/// One sprint
#[utoipa::path(get, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}/sprints/{sprint}",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number"),
           ("sprint" = u64, Path, description = "the sprint's number on the board")),
    responses((status = 200, body = api::Sprint),
              (status = 404, body = api::ErrorBody, description = "org_not_found, board_not_found or sprint_not_found, also for a caller who is not a member")))]
pub(crate) async fn get_sprint(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number, sprint)): Path<(String, u64, u64)>,
) -> ApiResult<Json<api::Sprint>> {
    let found = s
        .repos
        .get_sprint(&who, &UserId::new(org), number, sprint)
        .await?;
    Ok(Json(sprint_dto(found)))
}

/// Edit a sprint
///
/// Its title and planned dates; dates change nothing about whether it runs.
#[utoipa::path(patch, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}/sprints/{sprint}",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number"),
           ("sprint" = u64, Path, description = "the sprint's number on the board")),
    request_body = api::UpdateSprint,
    responses((status = 200, body = api::Sprint),
              (status = 400, body = api::ErrorBody, description = "invalid_request: bad title, or an end before the start"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner: neither an owner nor a lead of its team"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, board_not_found or sprint_not_found"),
              (status = 409, body = api::ErrorBody, description = "sprint_dates_overlap"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts: the account's hourly limit")))]
pub(crate) async fn update_sprint(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number, sprint)): Path<(String, u64, u64)>,
    Json(req): Json<api::UpdateSprint>,
) -> ApiResult<Json<api::Sprint>> {
    let edit = SprintEdit {
        title: req.title,
        starts_on: req.starts_on,
        ends_on: req.ends_on,
    };
    let after = s
        .repos
        .edit_sprint(
            &who,
            &UserId::new(org),
            number,
            sprint,
            edit,
            s.access.as_ref(),
        )
        .await?;
    Ok(Json(sprint_dto(after)))
}

/// Delete a sprint
///
/// Its issues stay on the board. Unless the sprint is completed, `move_to` is required, even with nothing open.
#[utoipa::path(delete, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}/sprints/{sprint}",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number"),
           ("sprint" = u64, Path, description = "the sprint's number on the board"),
           ("move_to" = Option<String>, Query, description = "another sprint's number or `backlog`, for its open issues; required unless completed")),
    responses((status = 204, description = "its history is kept"),
              (status = 400, body = api::ErrorBody, description = "invalid_request: no or bad move_to"),
              (status = 409, body = api::ErrorBody, description = "sprint_completed for the move_to sprint"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner: neither an owner nor a lead of its team"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, board_not_found or sprint_not_found"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts: the account's hourly limit")))]
pub(crate) async fn delete_sprint(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number, sprint)): Path<(String, u64, u64)>,
    Query(q): Query<CarryQuery>,
) -> ApiResult<StatusCode> {
    let move_to = carry_to(q.move_to.as_deref())?;
    let (repos, access) = (s.repos.clone(), s.access.clone());
    crate::to_completion(async move {
        let org = UserId::new(org);
        repos
            .delete_sprint(&who, &org, number, sprint, move_to, access.as_ref())
            .await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Start a sprint
///
/// One sprint runs on a board at a time.
#[utoipa::path(post, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}/sprints/{sprint}/start",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number"),
           ("sprint" = u64, Path, description = "the sprint's number on the board")),
    responses((status = 200, body = api::Sprint),
              (status = 403, body = api::ErrorBody, description = "not_org_owner: neither an owner nor a lead of its team"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, board_not_found or sprint_not_found"),
              (status = 409, body = api::ErrorBody, description = "sprint_running, sprint_already_started or sprint_completed"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts: the account's hourly limit")))]
pub(crate) async fn start_sprint(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number, sprint)): Path<(String, u64, u64)>,
) -> ApiResult<Json<api::Sprint>> {
    let after = s
        .repos
        .start_sprint(&who, &UserId::new(org), number, sprint, s.access.as_ref())
        .await?;
    Ok(Json(sprint_dto(after)))
}

/// Complete a sprint
///
/// A completed sprint cannot be started again, and keeps what it held. `move_to` is required, even with nothing open.
/// `move_to=new` with `title`, `starts_on` and `ends_on` plans that sprint and moves them into it, both or neither.
#[utoipa::path(post, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}/sprints/{sprint}/complete",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number"),
           ("sprint" = u64, Path, description = "the sprint's number on the board"),
           ("move_to" = String, Query, description = "another sprint's number, `backlog` or `new`, for its open issues"),
           ("title" = Option<String>, Query, description = "the new sprint's title, 1 to 256 characters on one line; with `new` only"),
           ("starts_on" = Option<NaiveDate>, Query, description = "its first planned day; with `new` only"),
           ("ends_on" = Option<NaiveDate>, Query, description = "its last planned day, not before `starts_on`; with `new` only")),
    responses((status = 200, body = api::CompletedSprint),
              (status = 400, body = api::ErrorBody, description = "invalid_request: no or bad move_to, or a bad or missing title or date"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner: neither an owner nor a lead of its team"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, board_not_found or sprint_not_found"),
              (status = 409, body = api::ErrorBody, description = "sprint_not_started, sprint_completed or sprint_dates_overlap"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts: the account's hourly limit")))]
pub(crate) async fn complete_sprint(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number, sprint)): Path<(String, u64, u64)>,
    Query(q): Query<CompleteQuery>,
) -> ApiResult<Json<api::CompletedSprint>> {
    let new = match (q.title, q.starts_on, q.ends_on) {
        (None, None, None) if q.move_to.as_deref() != Some("new") => None,
        (Some(title), Some(starts_on), Some(ends_on)) if q.move_to.as_deref() == Some("new") => {
            Some(api::CreateSprint {
                title,
                starts_on,
                ends_on,
            })
        }
        _ => {
            let why = "title, starts_on and ends_on go together with move_to=new";
            return Err(PynError::InvalidRequest(why.into()).into());
        }
    };
    let move_to = match new {
        Some(_) => None,
        None => carry_to(q.move_to.as_deref())?,
    };
    let (repos, access) = (s.repos.clone(), s.access.clone());
    let (after, made) = crate::to_completion(async move {
        let org = UserId::new(org);
        let host = access.as_ref();
        match new {
            Some(new) => {
                let (title, from, to) = (&new.title, new.starts_on, new.ends_on);
                let (after, made) = repos
                    .complete_sprint_into_new(&who, &org, number, sprint, title, from, to, host)
                    .await?;
                Ok((after, Some(made)))
            }
            None => {
                let after = repos
                    .complete_sprint(&who, &org, number, sprint, move_to, host)
                    .await?;
                Ok((after, None))
            }
        }
    })
    .await?;
    Ok(Json(api::CompletedSprint {
        sprint: sprint_dto(after),
        created: made.map(sprint_dto),
    }))
}
