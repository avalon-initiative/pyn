//! The caller's own issues and pull requests across repositories.

use axum::extract::State;
use pyn_core::issue::{IssueRelation, IssueState};
use pyn_core::pull::{PullRelation, PullState};
use pyn_proto as api;
use serde::Deserialize;

use crate::caller::AnyCaller;
use crate::extract::Query;
use crate::json::Json;
use crate::pulls_api::idents;
use crate::{ApiResult, AppState, issues_api, pulls_api};

#[derive(Deserialize)]
pub(crate) struct IssuesQuery {
    relation: Option<String>,
    state: Option<String>,
    after: Option<String>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
pub(crate) struct PullsQuery {
    relation: Option<String>,
    state: Option<String>,
    after: Option<String>,
    limit: Option<usize>,
}

/// List the issues assigned to you or your teams
///
/// `relation=team_assigned` lists those assigned to a team you are in and not to you. Across every repository whose own issue list would answer the credential, with internal issues only where you hold a
/// role there.
#[utoipa::path(get, tag = "Issues", path = "/v1/me/issues",
    params(("relation" = Option<String>, Query, description = "assigned (the default) or team_assigned"),
           ("state" = Option<String>, Query, description = "open or closed; both if omitted"),
           ("after" = Option<String>, Query, description = "the `next_after` of the previous page"),
           ("limit" = Option<usize>, Query, description = "1 to 100, default 30")),
    responses((status = 200, body = api::MyIssuePage, description = "newest first; `total` counts every page"),
              (status = 400, body = api::ErrorBody, description = "invalid_request for an unknown relation, state or cursor"),
              (status = 401, body = api::ErrorBody)))]
pub(crate) async fn my_issues(
    State(s): State<AppState>,
    AnyCaller(who): AnyCaller,
    Query(q): Query<IssuesQuery>,
) -> ApiResult<Json<api::MyIssuePage>> {
    let relation = q
        .relation
        .as_deref()
        .map(IssueRelation::parse)
        .transpose()?;
    let state = q.state.as_deref().map(IssueState::parse).transpose()?;
    let page = s
        .repos
        .my_issues(
            &who,
            relation.unwrap_or_default(),
            state,
            q.after.as_deref(),
            q.limit.unwrap_or(30),
        )
        .await?;
    let users = page
        .items
        .iter()
        .flat_map(|(_, i)| issues_api::issue_users(i));
    let ids = idents(&s, users.collect()).await?;
    Ok(Json(api::MyIssuePage {
        issues: page
            .items
            .iter()
            .map(|(r, i)| api::MyIssue {
                owner: r.owner.to_string(),
                name: r.name.clone(),
                issue: issues_api::summary_dto(i, &ids),
            })
            .collect(),
        next_after: page.next_after,
        total: page.total,
    }))
}

/// List your pull requests
///
/// Those waiting for your review, those you opened, or those assigned to you or waiting for your review, across every repository whose own pull request list would answer
/// the credential.
#[utoipa::path(get, tag = "Pull requests", path = "/v1/me/pulls",
    params(("relation" = Option<String>, Query, description = "review_requested (the default), authored or assigned_or_review_requested"),
           ("state" = Option<String>, Query, description = "open, merged or closed; if omitted, every state for authored and open for the others"),
           ("after" = Option<String>, Query, description = "the `next_after` of the previous page"),
           ("limit" = Option<usize>, Query, description = "1 to 100, default 30")),
    responses((status = 200, body = api::MyPullRequestPage, description = "newest first; `total` counts every page"),
              (status = 400, body = api::ErrorBody, description = "invalid_request for an unknown relation, state or cursor"),
              (status = 401, body = api::ErrorBody)))]
pub(crate) async fn my_pulls(
    State(s): State<AppState>,
    AnyCaller(who): AnyCaller,
    Query(q): Query<PullsQuery>,
) -> ApiResult<Json<api::MyPullRequestPage>> {
    let relation = q.relation.as_deref().map(PullRelation::parse).transpose()?;
    let state = q.state.as_deref().map(PullState::parse).transpose()?;
    let page = s
        .repos
        .my_pulls(
            &who,
            relation.unwrap_or_default(),
            state,
            q.after.as_deref(),
            q.limit.unwrap_or(30),
        )
        .await?;
    let users = page
        .items
        .iter()
        .flat_map(|(_, p)| pulls_api::pull_users(p));
    let ids = idents(&s, users.collect()).await?;
    Ok(Json(api::MyPullRequestPage {
        pulls: page
            .items
            .iter()
            .map(|(r, p)| api::MyPullRequest {
                owner: r.owner.to_string(),
                name: r.name.clone(),
                pull: pulls_api::summary_dto(p, &ids),
            })
            .collect(),
        next_after: page.next_after,
        total: page.total,
    }))
}
