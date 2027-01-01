//! Teams of an organization and the roles they hold on its repositories.

use std::str::FromStr;

use crate::extract::Path;
use crate::json::Json;
use axum::extract::State;
use axum::http::StatusCode;
use pyn_core::{Role, TeamDetail, TeamRole, UserId};
use pyn_proto as api;

use crate::caller::{OrgCaller, RepoCaller};
use crate::{ApiResult, AppState, RepoAddress};

fn team_info(d: TeamDetail) -> api::TeamInfo {
    let member = |user: &UserId, role: TeamRole| api::TeamMember {
        user: user.to_string(),
        role: role.to_string(),
    };
    let (leads, others): (Vec<_>, Vec<_>) = d.members.iter().partition(|u| d.leads.contains(u));
    let member_roles = leads
        .into_iter()
        .map(|u| member(u, TeamRole::Lead))
        .chain(others.into_iter().map(|u| member(u, TeamRole::Member)))
        .collect();
    api::TeamInfo {
        id: d.team.id.to_string(),
        slug: d.team.slug,
        name: d.team.name,
        description: d.team.description,
        created_at: d.team.created_at,
        members: d.members.into_iter().map(|u| u.to_string()).collect(),
        member_roles,
        can_edit: d.can_edit,
        can_delete: d.can_delete,
        can_manage_members: d.can_manage_members,
        repos: d
            .repos
            .into_iter()
            .map(|(repo, role)| api::TeamRepo {
                repo: repo.address(),
                role: role.to_string(),
            })
            .collect(),
    }
}

#[utoipa::path(get, tag = "Teams", summary = "List an organization's teams", path = "/v1/orgs/{org}/teams",
    params(("org" = String, Path, description = "the organization's name")),
    responses((status = 200, body = Vec<api::TeamInfo>, description = "ordered by slug; any member of the organization may list; repositories the caller cannot open are left out"),
              (status = 403, body = api::ErrorBody, description = "not_org_member, or a token without the organization grant"),
              (status = 404, body = api::ErrorBody, description = "org_not_found")))]
pub(crate) async fn list_teams(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path(org): Path<String>,
) -> ApiResult<Json<Vec<api::TeamInfo>>> {
    let teams = s.access.teams(&who, &UserId::new(org)).await?;
    Ok(Json(teams.into_iter().map(team_info).collect()))
}

#[utoipa::path(post, tag = "Teams", summary = "Create a team", path = "/v1/orgs/{org}/teams",
    params(("org" = String, Path, description = "the organization's name")),
    request_body = api::CreateTeamRequest,
    responses((status = 201, body = api::TeamInfo, description = "carries the slug, derived from the name when left out"),
              (status = 400, body = api::ErrorBody, description = "invalid_request: bad name, slug or description, or no slug can be derived from the name"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner, or a token without the organization grant"),
              (status = 404, body = api::ErrorBody, description = "org_not_found"),
              (status = 409, body = api::ErrorBody, description = "team_exists: the message names the slug")))]
pub(crate) async fn create_team(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path(org): Path<String>,
    Json(req): Json<api::CreateTeamRequest>,
) -> ApiResult<(StatusCode, Json<api::TeamInfo>)> {
    let team = s
        .access
        .create_team(
            &who,
            &UserId::new(org),
            &req.name,
            req.slug.as_deref(),
            req.description.as_deref(),
        )
        .await?;
    Ok((StatusCode::CREATED, Json(team_info(team))))
}

#[utoipa::path(get, tag = "Teams", summary = "Get a team", path = "/v1/orgs/{org}/teams/{team}",
    params(("org" = String, Path, description = "the organization's name"),
           ("team" = String, Path, description = "the team's slug")),
    responses((status = 200, body = api::TeamInfo, description = "repositories the caller cannot open are left out"),
              (status = 403, body = api::ErrorBody, description = "not_org_member, or a token without the organization grant"),
              (status = 404, body = api::ErrorBody, description = "org_not_found or team_not_found")))]
pub(crate) async fn get_team(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, team)): Path<(String, String)>,
) -> ApiResult<Json<api::TeamInfo>> {
    let team = s.access.team(&who, &UserId::new(org), &team).await?;
    Ok(Json(team_info(team)))
}

#[utoipa::path(patch, tag = "Teams", summary = "Update a team", path = "/v1/orgs/{org}/teams/{team}",
    params(("org" = String, Path, description = "the organization's name"),
           ("team" = String, Path, description = "the team's slug")),
    request_body = api::UpdateTeamRequest,
    responses((status = 200, body = api::TeamInfo),
              (status = 400, body = api::ErrorBody, description = "invalid_request: bad name or description"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner (neither an owner nor a lead of the team), or a token without the organization grant"),
              (status = 404, body = api::ErrorBody, description = "org_not_found or team_not_found")))]
pub(crate) async fn update_team(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, team)): Path<(String, String)>,
    Json(req): Json<api::UpdateTeamRequest>,
) -> ApiResult<Json<api::TeamInfo>> {
    let team = s
        .access
        .update_team(
            &who,
            &UserId::new(org),
            &team,
            req.name.as_deref(),
            req.description.as_deref(),
        )
        .await?;
    Ok(Json(team_info(team)))
}

#[utoipa::path(delete, tag = "Teams", summary = "Delete a team", path = "/v1/orgs/{org}/teams/{team}",
    params(("org" = String, Path, description = "the organization's name"),
           ("team" = String, Path, description = "the team's slug")),
    responses((status = 204, description = "also removes the team's members and its roles on repositories"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner, or a token without the organization grant"),
              (status = 404, body = api::ErrorBody, description = "org_not_found or team_not_found")))]
pub(crate) async fn delete_team(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, team)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    let access = s.access.clone();
    crate::to_completion(async move { access.delete_team(&who, &UserId::new(org), &team).await })
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(put, tag = "Teams", summary = "Add a member to a team", path = "/v1/orgs/{org}/teams/{team}/members/{user}",
    params(("org" = String, Path, description = "the organization's name"),
           ("team" = String, Path, description = "the team's slug"),
           ("user" = String, Path, description = "an organization member's user name")),
    responses((status = 204, description = "adding someone already in the team changes nothing"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner (neither an owner nor a lead of the team), or a token without the organization grant"),
              (status = 404, body = api::ErrorBody, description = "org_not_found or team_not_found"),
              (status = 409, body = api::ErrorBody, description = "user_not_org_member: add them to the organization first")))]
pub(crate) async fn add_team_member(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, team, user)): Path<(String, String, String)>,
) -> ApiResult<StatusCode> {
    let access = s.access.clone();
    crate::to_completion(async move {
        access
            .add_team_member(&who, &UserId::new(org), &team, &UserId::new(user))
            .await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(put, tag = "Teams", summary = "Set a team member's role", path = "/v1/orgs/{org}/teams/{team}/members/{user}/role",
    params(("org" = String, Path, description = "the organization's name"),
           ("team" = String, Path, description = "the team's slug"),
           ("user" = String, Path, description = "the member's user name")),
    request_body = api::SetTeamMemberRoleRequest,
    responses((status = 204, description = "setting the role already held changes nothing"),
              (status = 400, body = api::ErrorBody, description = "invalid_request: the role is lead or member"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner (neither an owner nor a lead of the team), or a token without the organization grant"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, team_not_found or team_member_not_found")))]
pub(crate) async fn set_team_member_role(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, team, user)): Path<(String, String, String)>,
    Json(req): Json<api::SetTeamMemberRoleRequest>,
) -> ApiResult<StatusCode> {
    let role = TeamRole::from_str(&req.role)?;
    s.access
        .set_team_member_role(&who, &UserId::new(org), &team, &UserId::new(user), role)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(delete, tag = "Teams", summary = "Remove a member from a team", path = "/v1/orgs/{org}/teams/{team}/members/{user}",
    params(("org" = String, Path, description = "the organization's name"),
           ("team" = String, Path, description = "the team's slug"),
           ("user" = String, Path, description = "the member's user name")),
    responses((status = 204, description = "ends the access the person had through the team"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner (neither an owner nor a lead of the team), or a token without the organization grant"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, team_not_found or team_member_not_found")))]
pub(crate) async fn remove_team_member(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, team, user)): Path<(String, String, String)>,
) -> ApiResult<StatusCode> {
    let access = s.access.clone();
    crate::to_completion(async move {
        access
            .remove_team_member(&who, &UserId::new(org), &team, &UserId::new(user))
            .await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, tag = "Repository access", summary = "List the teams with access to a repository", path = "/v1/repos/{owner}/{name}/teams", params(RepoAddress),
    responses((status = 200, body = Vec<api::RepoTeam>, description = "the teams holding a role in the repository, ordered by slug; empty for a repository a user owns"),
              (status = 403, body = api::ErrorBody, description = "forbidden: needs manage_users"),
              (status = 404, body = api::ErrorBody, description = "repo_not_found")))]
pub(crate) async fn list_repo_teams(
    State(s): State<AppState>,
    RepoCaller {
        repo,
        principal: who,
        ..
    }: RepoCaller,
) -> ApiResult<Json<Vec<api::RepoTeam>>> {
    let teams = s.access.repo_teams(&who, &repo.record.id).await?;
    Ok(Json(
        teams
            .into_iter()
            .map(|(t, role)| api::RepoTeam {
                team_id: t.id.to_string(),
                slug: t.slug,
                name: t.name,
                description: t.description,
                role: role.to_string(),
            })
            .collect(),
    ))
}

#[utoipa::path(put, tag = "Repository access", summary = "Give a team a role in a repository", path = "/v1/repos/{owner}/{name}/teams/{team}", params(RepoAddress,
    ("team" = String, Path, description = "the slug of a team of the owning organization")),
    request_body = api::SetTeamRoleRequest,
    responses((status = 204, description = "sets or changes the team's role"),
              (status = 400, body = api::ErrorBody, description = "invalid_request (bad role) or not_org_repo (a user owns the repository)"),
              (status = 403, body = api::ErrorBody, description = "forbidden: needs manage_users and every permission the role grants; not_org_member: the caller is neither a member of the organization nor a server administrator, whether or not the team exists"),
              (status = 404, body = api::ErrorBody, description = "repo_not_found or team_not_found")))]
pub(crate) async fn set_repo_team(
    State(s): State<AppState>,
    RepoCaller {
        repo,
        principal: who,
        ..
    }: RepoCaller,
    Path((_, _, team)): Path<(String, String, String)>,
    Json(req): Json<api::SetTeamRoleRequest>,
) -> ApiResult<StatusCode> {
    let role = Role::from_str(&req.role)?;
    let access = s.access.clone();
    crate::to_completion(async move {
        access
            .set_team_access(&who, &repo.record.id, &team, role)
            .await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(delete, tag = "Repository access", summary = "Remove a team's access to a repository", path = "/v1/repos/{owner}/{name}/teams/{team}", params(RepoAddress,
    ("team" = String, Path, description = "the slug of a team of the owning organization")),
    responses((status = 204, description = "removing a team that holds no role changes nothing"),
              (status = 400, body = api::ErrorBody, description = "not_org_repo (a user owns the repository)"),
              (status = 403, body = api::ErrorBody, description = "forbidden: needs manage_users and every permission of the role being removed; not_org_member: the caller is neither a member of the organization nor a server administrator, whether or not the team exists"),
              (status = 404, body = api::ErrorBody, description = "repo_not_found or team_not_found")))]
pub(crate) async fn remove_repo_team(
    State(s): State<AppState>,
    RepoCaller {
        repo,
        principal: who,
        ..
    }: RepoCaller,
    Path((_, _, team)): Path<(String, String, String)>,
) -> ApiResult<StatusCode> {
    let access = s.access.clone();
    crate::to_completion(async move {
        access
            .remove_team_access(&who, &repo.record.id, &team)
            .await
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, tag = "Repository access", summary = "Get the role organization members have by default", path = "/v1/repos/{owner}/{name}/base-role", params(RepoAddress),
    responses((status = 200, body = api::RepoBaseRole, description = "the role every member of the owning organization holds; `null` for none and for a repository a user owns"),
              (status = 403, body = api::ErrorBody, description = "forbidden: needs manage_users"),
              (status = 404, body = api::ErrorBody, description = "repo_not_found")))]
pub(crate) async fn get_base_role(
    State(s): State<AppState>,
    RepoCaller {
        repo,
        principal: who,
        ..
    }: RepoCaller,
) -> ApiResult<Json<api::RepoBaseRole>> {
    let role = s.access.base_role(&who, &repo.record.id).await?;
    Ok(Json(api::RepoBaseRole {
        role: role.map(|r| r.to_string()),
    }))
}

#[utoipa::path(put, tag = "Repository access", summary = "Set the role organization members have by default", path = "/v1/repos/{owner}/{name}/base-role", params(RepoAddress),
    request_body = api::SetBaseRoleRequest,
    responses((status = 200, body = api::RepoBaseRole, description = "the base role after the change"),
              (status = 400, body = api::ErrorBody, description = "invalid_request (bad role) or not_org_repo (a user owns the repository)"),
              (status = 403, body = api::ErrorBody, description = "forbidden: needs manage_users and every permission of the new role and of the one it replaces"),
              (status = 404, body = api::ErrorBody, description = "repo_not_found"),
              (status = 409, body = api::ErrorBody, description = "owner_frozen")))]
pub(crate) async fn set_base_role(
    State(s): State<AppState>,
    RepoCaller {
        repo,
        principal: who,
        ..
    }: RepoCaller,
    Json(req): Json<api::SetBaseRoleRequest>,
) -> ApiResult<Json<api::RepoBaseRole>> {
    let role = req.role.as_deref().map(Role::from_str).transpose()?;
    let access = s.access.clone();
    let role =
        crate::to_completion(
            async move { access.set_base_role(&who, &repo.record.id, role).await },
        )
        .await?;
    Ok(Json(api::RepoBaseRole {
        role: role.map(|r| r.to_string()),
    }))
}
