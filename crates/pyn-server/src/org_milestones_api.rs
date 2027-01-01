//! Milestones an organization shares across its repositories (`/v1/orgs/{org}/milestones`).

use axum::extract::State;
use axum::http::StatusCode;
use pyn_core::UserId;
use pyn_core::issue::{IssueState, MilestoneCursor};
use pyn_proto as api;
use serde::Deserialize;

use crate::caller::{OptionalCaller, OrgCaller};
use crate::extract::{Path, Query};
use crate::issues_api::{
    MilestoneQuery, issue_users, milestone_dto, milestone_edit, state_filter, summary_dto,
};
use crate::json::Json;
use crate::pulls_api::idents;
use crate::{ApiResult, AppState};

#[derive(Deserialize)]
pub(crate) struct IssuesQuery {
    state: Option<String>,
    after: Option<String>,
    limit: Option<usize>,
}

/// List an organization's milestones
///
/// By due date, the undated last. Members read every milestone; anyone else those holding an issue they can read. The
/// counts hold the issues the caller can read, across the organization's repositories.
#[utoipa::path(get, tag = "Issues", path = "/v1/orgs/{org}/milestones",
    params(("org" = String, Path, description = "the organization's name"),
           ("state" = Option<String>, Query, description = "open (the default), closed or all"),
           ("after" = Option<String>, Query, description = "the `next_after` of the previous page"),
           ("limit" = Option<usize>, Query, description = "1 to 100, default 30")),
    responses((status = 200, body = api::MilestonePage),
              (status = 400, body = api::ErrorBody, description = "invalid_request for an unknown state or cursor"),
              (status = 404, body = api::ErrorBody, description = "org_not_found")))]
pub(crate) async fn list_org_milestones(
    State(s): State<AppState>,
    OptionalCaller(who): OptionalCaller,
    Path(org): Path<String>,
    Query(q): Query<MilestoneQuery>,
) -> ApiResult<Json<api::MilestonePage>> {
    let state = state_filter(q.state.as_deref())?;
    let after = q.after.as_deref().map(MilestoneCursor::parse).transpose()?;
    let (found, total, limit) = s
        .repos
        .list_org_milestones(who.as_ref(), &UserId::new(org), state, after, q.limit)
        .await?;
    let next_after = (found.len() == limit)
        .then(|| found.last().map(|m| m.cursor().to_string()))
        .flatten();
    Ok(Json(api::MilestonePage {
        milestones: found.into_iter().map(milestone_dto).collect(),
        next_after,
        total,
    }))
}

/// One organization milestone
#[utoipa::path(get, tag = "Issues", path = "/v1/orgs/{org}/milestones/{milestone}",
    params(("org" = String, Path, description = "the organization's name"),
           ("milestone" = u64, Path, description = "the milestone's number")),
    responses((status = 200, body = api::Milestone),
              (status = 404, body = api::ErrorBody, description = "org_not_found, or milestone_not_found, also for one the caller may not read")))]
pub(crate) async fn get_org_milestone(
    State(s): State<AppState>,
    OptionalCaller(who): OptionalCaller,
    Path((org, milestone)): Path<(String, u64)>,
) -> ApiResult<Json<api::Milestone>> {
    let found = s
        .repos
        .get_org_milestone(who.as_ref(), &UserId::new(org), milestone)
        .await?;
    Ok(Json(milestone_dto(found)))
}

/// The issues of an organization milestone
///
/// Those the caller can read, across the organization's repositories, newest first.
#[utoipa::path(get, tag = "Issues", path = "/v1/orgs/{org}/milestones/{milestone}/issues",
    params(("org" = String, Path, description = "the organization's name"),
           ("milestone" = u64, Path, description = "the milestone's number"),
           ("state" = Option<String>, Query, description = "open or closed; both if omitted"),
           ("after" = Option<String>, Query, description = "the `next_after` of the previous page"),
           ("limit" = Option<usize>, Query, description = "1 to 100, default 30")),
    responses((status = 200, body = api::MyIssuePage, description = "newest first; `total` counts every page"),
              (status = 400, body = api::ErrorBody, description = "invalid_request for an unknown state or cursor"),
              (status = 404, body = api::ErrorBody, description = "org_not_found or milestone_not_found")))]
pub(crate) async fn org_milestone_issues(
    State(s): State<AppState>,
    OptionalCaller(who): OptionalCaller,
    Path((org, milestone)): Path<(String, u64)>,
    Query(q): Query<IssuesQuery>,
) -> ApiResult<Json<api::MyIssuePage>> {
    let state = q.state.as_deref().map(IssueState::parse).transpose()?;
    let page = s
        .repos
        .org_milestone_issues(
            who.as_ref(),
            &UserId::new(org),
            milestone,
            state,
            q.after.as_deref(),
            q.limit,
        )
        .await?;
    let users = page.items.iter().flat_map(|(_, i)| issue_users(i));
    let ids = idents(&s, users.collect()).await?;
    Ok(Json(api::MyIssuePage {
        issues: page
            .items
            .iter()
            .map(|(r, i)| api::MyIssue {
                owner: r.owner.to_string(),
                name: r.name.clone(),
                issue: summary_dto(i, &ids),
            })
            .collect(),
        next_after: page.next_after,
        total: page.total,
    }))
}

/// Create an organization milestone
#[utoipa::path(post, tag = "Issues", path = "/v1/orgs/{org}/milestones",
    params(("org" = String, Path, description = "the organization's name")),
    request_body = api::CreateMilestone,
    responses((status = 200, body = api::Milestone),
              (status = 400, body = api::ErrorBody, description = "invalid_request: bad title, description or date, or 1000 milestones already"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner, or a token without the organization's issues grant for every repository"),
              (status = 404, body = api::ErrorBody, description = "org_not_found"),
              (status = 409, body = api::ErrorBody, description = "milestone_exists"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts: the account's hourly limit")))]
pub(crate) async fn create_org_milestone(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path(org): Path<String>,
    Json(req): Json<api::CreateMilestone>,
) -> ApiResult<Json<api::Milestone>> {
    let made = s
        .repos
        .create_org_milestone(
            &who,
            &UserId::new(org),
            &req.title,
            req.description.unwrap_or_default(),
            req.due_on,
            s.access.as_ref(),
        )
        .await?;
    Ok(Json(milestone_dto(made)))
}

/// Edit, close or reopen an organization milestone
#[utoipa::path(patch, tag = "Issues", path = "/v1/orgs/{org}/milestones/{milestone}",
    params(("org" = String, Path, description = "the organization's name"),
           ("milestone" = u64, Path, description = "the milestone's number")),
    request_body = api::UpdateMilestone,
    responses((status = 200, body = api::Milestone),
              (status = 400, body = api::ErrorBody, description = "invalid_request: bad title, description or date"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner, or a token without the organization's issues grant for every repository"),
              (status = 404, body = api::ErrorBody, description = "org_not_found or milestone_not_found"),
              (status = 409, body = api::ErrorBody, description = "milestone_exists"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts: the account's hourly limit")))]
pub(crate) async fn update_org_milestone(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, milestone)): Path<(String, u64)>,
    Json(req): Json<api::UpdateMilestone>,
) -> ApiResult<Json<api::Milestone>> {
    let after = s
        .repos
        .edit_org_milestone(
            &who,
            &UserId::new(org),
            milestone,
            milestone_edit(req),
            s.access.as_ref(),
        )
        .await?;
    Ok(Json(milestone_dto(after)))
}

/// Delete an organization milestone
#[utoipa::path(delete, tag = "Issues", path = "/v1/orgs/{org}/milestones/{milestone}",
    params(("org" = String, Path, description = "the organization's name"),
           ("milestone" = u64, Path, description = "the milestone's number")),
    responses((status = 204, description = "its issues stay, in no milestone, each with a `demilestoned` event"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner, or a token without the organization's issues grant for every repository"),
              (status = 404, body = api::ErrorBody, description = "org_not_found or milestone_not_found"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts: the account's hourly limit")))]
pub(crate) async fn delete_org_milestone(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, milestone)): Path<(String, u64)>,
) -> ApiResult<StatusCode> {
    s.repos
        .delete_org_milestone(&who, &UserId::new(org), milestone, s.access.as_ref())
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
