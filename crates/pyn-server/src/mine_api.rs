//! The caller's own issues and pull requests across repositories.

use axum::extract::State;
use pyn_core::issue::{IssueRelation, IssueState};
use pyn_core::pull::{PullRelation, PullState};
use pyn_core::{MyBoardQuery, PynError, SprintPick, UserId};
use pyn_proto as api;
use serde::Deserialize;

use crate::caller::AnyCaller;
use crate::extract::Query;
use crate::json::Json;
use crate::pulls_api::idents;
use crate::{ApiResult, AppState, board_items_api, boards_api, issues_api, pulls_api, sprints_api};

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

#[derive(Deserialize)]
pub(crate) struct BoardsQuery {
    org: Option<String>,
    repo: Option<String>,
    board: Option<String>,
    sprint: Option<String>,
    sprints: Option<bool>,
    after: Option<String>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
pub(crate) struct SprintItemsQuery {
    org: Option<String>,
    repo: Option<String>,
    board: Option<String>,
    sprint: Option<String>,
    assignee: Option<String>,
    state: Option<String>,
    after: Option<String>,
    limit: Option<usize>,
}

fn board_query(
    org: Option<String>,
    repo: Option<String>,
    board: Option<String>,
    sprint: Option<String>,
) -> ApiResult<MyBoardQuery> {
    let repo = match repo {
        None => None,
        Some(r) => match r.split_once('/') {
            Some((owner, name)) => Some((owner.to_string(), name.to_string())),
            None => return Err(PynError::InvalidRequest("repo is owner/name".into()).into()),
        },
    };
    Ok(MyBoardQuery {
        org,
        repo,
        board,
        sprint: sprint.as_deref().map(SprintPick::parse),
    })
}

/// List the boards and sprints of your organizations
///
/// Across every organization you belong to whose boards the credential may read, each narrowed by what is sent.
/// With `sprint`, only the boards that have such a sprint. With `repo`, sprint counts are that repository's.
/// `sprints=false` leaves sprints and counts out.
#[utoipa::path(get, tag = "Boards", path = "/v1/me/boards",
    params(("org" = Option<String>, Query, description = "only this organization's"),
           ("repo" = Option<String>, Query, description = "`owner/name`: the owner's boards, counting this repository's issues"),
           ("board" = Option<String>, Query, description = "a board's number, or its title in any letter case"),
           ("sprint" = Option<String>, Query, description = "`current` (the running ones), `open` (planned or running), a sprint's number, or its title in any letter case"),
           ("sprints" = Option<bool>, Query, description = "false: every board's `sprints` is empty; default true"),
           ("after" = Option<String>, Query, description = "the `next_after` of the previous page"),
           ("limit" = Option<usize>, Query, description = "1 to 100, default 30")),
    responses((status = 200, body = api::MyBoardList, description = "by organization, then board number"),
              (status = 400, body = api::ErrorBody, description = "invalid_request for a bad repo or cursor"),
              (status = 401, body = api::ErrorBody)))]
pub(crate) async fn my_boards(
    State(s): State<AppState>,
    AnyCaller(who): AnyCaller,
    Query(q): Query<BoardsQuery>,
) -> ApiResult<Json<api::MyBoardList>> {
    let query = board_query(q.org, q.repo, q.board, q.sprint)?;
    let found = s
        .repos
        .my_boards(
            &who,
            &query,
            q.sprints.unwrap_or(true),
            q.after.as_deref(),
            q.limit.unwrap_or(30),
        )
        .await?;
    Ok(Json(api::MyBoardList {
        next_after: found.next_after,
        boards: found
            .boards
            .into_iter()
            .map(|b| api::MyBoard {
                owner: b.org.to_string(),
                board: boards_api::board_dto(b.board),
                sprints: b.sprints.into_iter().map(sprints_api::sprint_dto).collect(),
            })
            .collect(),
    }))
}

/// List the issues of your sprints
///
/// The issues you can read in the sprints of the boards `/v1/me/boards` lists, by organization, board and sprint,
/// then newest first. A completed sprint lists what it held, with the state and status recorded when it was completed.
#[utoipa::path(get, tag = "Boards", path = "/v1/me/sprint-items",
    params(("org" = Option<String>, Query, description = "only this organization's"),
           ("repo" = Option<String>, Query, description = "`owner/name`: only this repository's issues"),
           ("board" = Option<String>, Query, description = "a board's number, or its title in any letter case"),
           ("sprint" = Option<String>, Query, description = "`current`, `open` (planned or running), a sprint's number or title; every sprint if omitted"),
           ("assignee" = Option<String>, Query, description = "only issues assigned to this account"),
           ("state" = Option<String>, Query, description = "open or closed; both if omitted"),
           ("after" = Option<String>, Query, description = "the `next_after` of the previous page"),
           ("limit" = Option<usize>, Query, description = "1 to 100, default 30")),
    responses((status = 200, body = api::MySprintItemPage),
              (status = 400, body = api::ErrorBody, description = "invalid_request for a bad repo, state or cursor"),
              (status = 401, body = api::ErrorBody)))]
pub(crate) async fn my_sprint_items(
    State(s): State<AppState>,
    AnyCaller(who): AnyCaller,
    Query(q): Query<SprintItemsQuery>,
) -> ApiResult<Json<api::MySprintItemPage>> {
    let query = board_query(q.org, q.repo, q.board, q.sprint)?;
    let state = q.state.as_deref().map(IssueState::parse).transpose()?;
    let assignee = q.assignee.as_deref().map(UserId::new);
    let page = s
        .repos
        .my_sprint_items(
            &who,
            &query,
            assignee.as_ref(),
            state,
            q.after.as_deref(),
            q.limit.unwrap_or(30),
        )
        .await?;
    let users = page
        .items
        .iter()
        .flat_map(|i| issues_api::issue_users(&i.item.issue));
    let ids = idents(&s, users.collect()).await?;
    Ok(Json(api::MySprintItemPage {
        items: page
            .items
            .into_iter()
            .map(|i| api::MySprintItem {
                owner: i.org.to_string(),
                board: i.board,
                board_title: i.board_title,
                sprint: api::MySprint {
                    number: i.sprint.number,
                    state: sprints_api::state_of(&i.sprint),
                    title: i.sprint.title,
                },
                name: i.repo.name,
                issue: issues_api::summary_dto(&i.item.issue, &ids),
                status: i.status.map(board_items_api::status_dto),
                carried_over: i.item.carried_over,
            })
            .collect(),
        next_after: page.next_after,
    }))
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
