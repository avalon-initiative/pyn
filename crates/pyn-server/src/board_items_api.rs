//! Issues on organization boards, from the board and from the issue.

use axum::extract::State;
use axum::http::StatusCode;
use pyn_core::board::BoardStatus;
use pyn_core::board_item::{BoardItemFilter, SprintQuery};
use pyn_core::{BoardItemView, BoardItemsAsk, PynError, UserId};
use pyn_proto as api;
use serde::Deserialize;

use crate::caller::{OrgCaller, RepoReader};
use crate::extract::{Path, Query};
use crate::issues_api::{issue_users, reading, reason_dto, summary_dto};
use crate::json::Json;
use crate::pulls_api::idents;
use crate::{ApiResult, AppState};

#[derive(Deserialize)]
pub(crate) struct ItemsQuery {
    status: Option<String>,
    sprint: Option<String>,
    q: Option<String>,
    sort: Option<String>,
    group: Option<String>,
    after: Option<String>,
    limit: Option<usize>,
}

fn filter(status: Option<&str>) -> ApiResult<BoardItemFilter> {
    let Some(s) = status else {
        return Ok(BoardItemFilter::All);
    };
    BoardItemFilter::parse(s)
        .ok_or_else(|| PynError::InvalidRequest("status is a status id or \"none\"".into()).into())
}

fn sprint_query(sprint: Option<&str>) -> ApiResult<Option<SprintQuery>> {
    let Some(s) = sprint else { return Ok(None) };
    match SprintQuery::parse(s) {
        Some(q) => Ok(Some(q)),
        None => {
            let why = "sprint is a sprint number, \"current\" or \"none\"";
            Err(PynError::InvalidRequest(why.into()).into())
        }
    }
}

pub(crate) fn status_dto(s: BoardStatus) -> api::BoardStatus {
    api::BoardStatus {
        id: s.id,
        name: s.name,
        closes_as: s.closes_as.map(reason_dto),
    }
}

/// The issues on a board
///
/// Those the caller can read, in the board's manual order, with how many of them have each status. `q`, `status` and
/// `sprint` narrow them; a completed sprint lists what it held, on the board still or not, and `carried_over` says which
/// were open then. For it, `issue.state`,
/// `issue.state_reason`, `status` and `status_name` are as recorded when it was completed, also for a `q` whose `sprint:`
/// names only that sprint.
#[utoipa::path(get, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}/items",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number"),
           ("status" = Option<String>, Query, description = "a status id or `none`; every item if omitted"),
           ("sprint" = Option<String>, Query,
            description = "a sprint number, `current` (the running one) or `none` (in no planned or running sprint)"),
           ("q" = Option<String>, Query,
            description = "a filter: `key:value` tokens, `-` excludes, commas mean any of, quotes hold spaces; other words match title, body or issue number. Keys: status, label, assignee, repo, sprint, milestone, type, is, no, has"),
           ("sort" = Option<String>, Query,
            description = "manual (default), number, title, status, type, repo, sprint, milestone, assignee, created or updated; `-` in front for descending"),
           ("group" = Option<String>, Query,
            description = "status, assignee, label, repo, sprint, milestone or type: adds `groups`"),
           ("after" = Option<String>, Query, description = "the `next_after` of the previous page"),
           ("limit" = Option<usize>, Query, description = "1 to 100, default 30")),
    responses((status = 200, body = api::BoardItemPage),
              (status = 400, body = api::ErrorBody, description = "invalid_request for a bad status, sprint, sort, group or cursor, or a filter too long"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, board_not_found (also for a caller who is not a member), board_status_not_found or sprint_not_found")))]
pub(crate) async fn list_board_items(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number)): Path<(String, u64)>,
    Query(q): Query<ItemsQuery>,
) -> ApiResult<Json<api::BoardItemPage>> {
    let ask = BoardItemsAsk {
        status: filter(q.status.as_deref())?,
        sprint: sprint_query(q.sprint.as_deref())?,
        filter: q.q.as_deref(),
        sort: q.sort.as_deref(),
        group: q.group.as_deref(),
        after: q.after.as_deref(),
        limit: q.limit,
    };
    let found = s
        .repos
        .list_board_items(&who, &UserId::new(org), number, ask)
        .await?;
    let users = found
        .items
        .iter()
        .flat_map(|(_, i, _)| issue_users(&i.issue));
    let ids = idents(&s, users.collect()).await?;
    Ok(Json(api::BoardItemPage {
        items: found
            .items
            .iter()
            .map(|(r, item, can_edit)| api::BoardItem {
                owner: r.owner.to_string(),
                name: r.name.clone(),
                issue: summary_dto(&item.issue, &ids),
                status: item.status,
                sprint: item.sprint,
                carried_over: item.carried_over,
                status_name: item.status_name.clone(),
                can_edit: *can_edit,
            })
            .collect(),
        next_after: found.next_after,
        total: found.total,
        counts: found
            .counts
            .into_iter()
            .map(|(status, count)| api::BoardItemCount { status, count })
            .collect(),
        groups: found.groups.map(|groups| {
            let group = |(value, count)| api::BoardItemGroup { value, count };
            groups.into_iter().map(group).collect()
        }),
    }))
}

#[derive(Deserialize)]
pub(crate) struct ValuesQuery {
    /// Empty for none sent, which offers nothing.
    #[serde(default)]
    key: String,
}

/// The values a filter key offers
///
/// For suggestions, from only what the caller can read; none for a key there is no filter for.
#[utoipa::path(get, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}/filter-values",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number"),
           ("key" = String, Query, description = "a filter key, such as `label`")),
    responses((status = 200, body = api::BoardFilterValues),
              (status = 404, body = api::ErrorBody, description = "org_not_found or board_not_found (also for a caller who is not a member)")))]
pub(crate) async fn board_filter_values(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number)): Path<(String, u64)>,
    Query(q): Query<ValuesQuery>,
) -> ApiResult<Json<api::BoardFilterValues>> {
    let values = s
        .repos
        .board_filter_values(&who, &UserId::new(org), number, &q.key)
        .await?;
    Ok(Json(api::BoardFilterValues { values }))
}

/// Move an item in the board's order
///
/// The issue goes behind `after`, or to the start. With `status` it also takes that status, closing or reopening as
/// `PUT` does. Items the caller cannot read keep their order.
#[utoipa::path(post, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}/items/{repo}/{issue}/move",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number"),
           ("repo" = String, Path, description = "one of the organization's repositories"),
           ("issue" = u64, Path, description = "the issue's number there")),
    request_body = api::MoveBoardItem,
    responses((status = 200, body = api::BoardItem),
              (status = 400, body = api::ErrorBody, description = "invalid_request: the issue or `after` is not on the board"),
              (status = 403, body = api::ErrorBody, description = "forbidden: needs the checkin permission in the repository and the issues grant"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, board_not_found, board_status_not_found, repo_not_found or issue_not_found"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts: the account's hourly limit")))]
pub(crate) async fn move_board_item(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number, repo, issue)): Path<(String, u64, String, u64)>,
    Json(req): Json<api::MoveBoardItem>,
) -> ApiResult<Json<api::BoardItem>> {
    let (repos, access) = (s.repos.clone(), s.access.clone());
    let item = crate::to_completion(async move {
        let org = UserId::new(org);
        let after = req.after.as_ref().map(|a| (a.repo.as_str(), a.issue));
        repos
            .move_board_item(
                &who,
                &org,
                number,
                &repo,
                issue,
                after,
                req.status,
                access.as_ref(),
            )
            .await
    })
    .await?;
    item_dto(&s, item).await
}

/// Put an issue on a board, or move it
///
/// The issue gets the status sent, or none. A status with `closes_as` closes the issue, and leaving one reopens it,
/// unless the organization turned that off.
#[utoipa::path(put, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}/items/{repo}/{issue}",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number"),
           ("repo" = String, Path, description = "one of the organization's repositories"),
           ("issue" = u64, Path, description = "the issue's number there")),
    request_body = api::SetBoardItem,
    responses((status = 200, body = api::BoardItem),
              (status = 403, body = api::ErrorBody, description = "forbidden: needs the checkin permission in the repository and the issues grant"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, board_not_found, board_status_not_found, repo_not_found or issue_not_found"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts: the account's hourly limit")))]
pub(crate) async fn set_board_item(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number, repo, issue)): Path<(String, u64, String, u64)>,
    Json(req): Json<api::SetBoardItem>,
) -> ApiResult<Json<api::BoardItem>> {
    let (repos, access) = (s.repos.clone(), s.access.clone());
    let item = crate::to_completion(async move {
        let org = UserId::new(org);
        repos
            .set_board_item(
                &who,
                &org,
                number,
                &repo,
                issue,
                req.status,
                access.as_ref(),
            )
            .await
    })
    .await?;
    item_dto(&s, item).await
}

async fn item_dto(s: &AppState, item: BoardItemView) -> ApiResult<Json<api::BoardItem>> {
    let ids = idents(s, issue_users(&item.issue).collect()).await?;
    Ok(Json(api::BoardItem {
        owner: item.repo.owner.to_string(),
        name: item.repo.name,
        issue: summary_dto(&item.issue, &ids),
        status: item.status,
        sprint: item.sprint,
        carried_over: None,
        status_name: None,
        // Only a caller who may write gets this far.
        can_edit: true,
    }))
}

/// Put an issue in a sprint
///
/// It is put on the board too if it is not there. From another sprint of the board it moves.
#[utoipa::path(put, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}/sprints/{sprint}/items/{repo}/{issue}",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number"),
           ("sprint" = u64, Path, description = "the sprint's number on the board"),
           ("repo" = String, Path, description = "one of the organization's repositories"),
           ("issue" = u64, Path, description = "the issue's number there")),
    responses((status = 200, body = api::BoardItem),
              (status = 403, body = api::ErrorBody, description = "forbidden: needs the checkin permission in the repository and the issues grant"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, board_not_found, sprint_not_found, repo_not_found or issue_not_found"),
              (status = 409, body = api::ErrorBody, description = "sprint_completed, or issue_in_sprint: it is in a sprint of another board"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts: the account's hourly limit")))]
pub(crate) async fn add_sprint_item(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number, sprint, repo, issue)): Path<(String, u64, u64, String, u64)>,
) -> ApiResult<Json<api::BoardItem>> {
    let (repos, access) = (s.repos.clone(), s.access.clone());
    let item = crate::to_completion(async move {
        let org = UserId::new(org);
        repos
            .add_sprint_item(&who, &org, number, sprint, &repo, issue, access.as_ref())
            .await
    })
    .await?;
    item_dto(&s, item).await
}

/// Take an issue out of a sprint
///
/// It stays on the board.
#[utoipa::path(delete, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}/sprints/{sprint}/items/{repo}/{issue}",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number"),
           ("sprint" = u64, Path, description = "the sprint's number on the board"),
           ("repo" = String, Path, description = "one of the organization's repositories"),
           ("issue" = u64, Path, description = "the issue's number there")),
    responses((status = 204, description = "also when it was not in the sprint"),
              (status = 403, body = api::ErrorBody, description = "forbidden: needs the checkin permission in the repository and the issues grant"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, board_not_found, sprint_not_found, repo_not_found or issue_not_found"),
              (status = 409, body = api::ErrorBody, description = "sprint_completed"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts: the account's hourly limit")))]
pub(crate) async fn remove_sprint_item(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number, sprint, repo, issue)): Path<(String, u64, u64, String, u64)>,
) -> ApiResult<StatusCode> {
    s.repos
        .remove_sprint_item(
            &who,
            &UserId::new(org),
            number,
            sprint,
            &repo,
            issue,
            s.access.as_ref(),
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Take an issue off a board
#[utoipa::path(delete, tag = "Boards", path = "/v1/orgs/{org}/boards/{number}/items/{repo}/{issue}",
    params(("org" = String, Path, description = "the organization's name"),
           ("number" = u64, Path, description = "the board's number"),
           ("repo" = String, Path, description = "one of the organization's repositories"),
           ("issue" = u64, Path, description = "the issue's number there")),
    responses((status = 204, description = "also when it was not on the board"),
              (status = 403, body = api::ErrorBody, description = "forbidden: needs the checkin permission in the repository and the issues grant"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, board_not_found, repo_not_found or issue_not_found"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts: the account's hourly limit")))]
pub(crate) async fn remove_board_item(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, number, repo, issue)): Path<(String, u64, String, u64)>,
) -> ApiResult<StatusCode> {
    s.repos
        .remove_board_item(
            &who,
            &UserId::new(org),
            number,
            &repo,
            issue,
            s.access.as_ref(),
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The boards an issue is on
///
/// Empty for a caller who may not read the organization's boards, and where no organization owns the repository.
#[utoipa::path(get, tag = "Boards", path = "/v1/repos/{owner}/{name}/issues/{number}/boards",
    params(crate::RepoAddress, ("number" = u64, Path, description = "the issue's number")),
    responses((status = 200, body = api::IssueBoardList),
              (status = 404, body = api::ErrorBody, description = "repo_not_found or issue_not_found")))]
pub(crate) async fn issue_boards(
    State(s): State<AppState>,
    reader: RepoReader,
    Path((_, _, number)): Path<(String, String, u64)>,
) -> ApiResult<Json<api::IssueBoardList>> {
    let who = reader.identity.clone();
    let (repo, caller) = reading(&s, reader).await?;
    let found = s
        .repos
        .issue_boards(who.as_ref(), &repo, &caller, number)
        .await?;
    Ok(Json(api::IssueBoardList {
        boards: found
            .into_iter()
            .map(|b| api::IssueBoard {
                number: b.number,
                title: b.title,
                status: b.status.map(status_dto),
            })
            .collect(),
    }))
}
