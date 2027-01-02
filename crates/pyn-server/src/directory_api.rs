//! The organization directory and the caller's own contact details.

use crate::extract::{Path, Query};
use crate::json::Json;
use axum::extract::State;
use pyn_core::{ContactDetails, DirectoryPerson, UserId};
use pyn_proto as api;
use serde::Deserialize;

use crate::caller::{AccountCaller, OrgCaller};
use crate::self_service_api::public_identity;
use crate::{ApiResult, AppState};

#[derive(Deserialize)]
pub(crate) struct DirectoryQuery {
    q: Option<String>,
    after: Option<String>,
    limit: Option<usize>,
}

fn identity(p: DirectoryPerson) -> api::PublicIdentity {
    public_identity(&p.user, p.profile)
}

fn contact_dto(c: ContactDetails) -> api::ContactDetails {
    api::ContactDetails {
        email: c.email,
        phone: c.phone,
        chat: c.chat,
    }
}

#[utoipa::path(get, tag = "Directory", summary = "Search the people of an organization", path = "/v1/orgs/{org}/directory/people",
    params(("org" = String, Path, description = "the organization's name"),
           ("q" = Option<String>, Query, description = "part of a user name or display name, at most 64 characters"),
           ("after" = Option<String>, Query, description = "the previous page's `next_after`"),
           ("limit" = Option<usize>, Query, description = "page size, default 50, max 200")),
    responses((status = 200, body = api::DirectoryPeoplePage, description = "active members by user name"),
              (status = 400, body = api::ErrorBody, description = "invalid_request: `q` is too long"),
              (status = 403, body = api::ErrorBody, description = "a token without the organization grant"),
              (status = 404, body = api::ErrorBody, description = "org_not_found: no such organization, or the caller is not a member")))]
pub(crate) async fn people(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path(org): Path<String>,
    Query(q): Query<DirectoryQuery>,
) -> ApiResult<Json<api::DirectoryPeoplePage>> {
    let (found, next_after) = s
        .access
        .directory_search_people(
            &who,
            &UserId::new(org),
            q.q.as_deref(),
            q.after.as_deref(),
            crate::page_size(q.limit),
        )
        .await?;
    Ok(Json(api::DirectoryPeoplePage {
        people: found.into_iter().map(identity).collect(),
        next_after,
    }))
}

#[utoipa::path(get, tag = "Directory", summary = "Get a person's contact card", path = "/v1/orgs/{org}/directory/people/{user}",
    params(("org" = String, Path, description = "the organization's name"),
           ("user" = String, Path, description = "a member's user name")),
    responses((status = 200, body = api::DirectoryCard),
              (status = 403, body = api::ErrorBody, description = "a token without the organization grant"),
              (status = 404, body = api::ErrorBody, description = "org_not_found (also for a caller who is not a member) or user_not_found: not an active member")))]
pub(crate) async fn card(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, user)): Path<(String, String)>,
) -> ApiResult<Json<api::DirectoryCard>> {
    let card = s
        .access
        .directory_card(&who, &UserId::new(org), &UserId::new(user))
        .await?;
    Ok(Json(api::DirectoryCard {
        identity: identity(card.person),
        teams: (card.teams.into_iter())
            .map(|t| api::DirectoryCardTeam {
                slug: t.slug,
                name: t.name,
                lead: t.lead,
            })
            .collect(),
        contact: contact_dto(card.contact),
    }))
}

#[utoipa::path(get, tag = "Directory", summary = "Search the teams of an organization", path = "/v1/orgs/{org}/directory/teams",
    params(("org" = String, Path, description = "the organization's name"),
           ("q" = Option<String>, Query, description = "part of a team's name, slug or description, at most 64 characters"),
           ("after" = Option<String>, Query, description = "the previous page's `next_after`"),
           ("limit" = Option<usize>, Query, description = "page size, default 50, max 200")),
    responses((status = 200, body = api::DirectoryTeamPage, description = "teams by slug"),
              (status = 400, body = api::ErrorBody, description = "invalid_request: `q` is too long"),
              (status = 403, body = api::ErrorBody, description = "a token without the organization grant"),
              (status = 404, body = api::ErrorBody, description = "org_not_found: no such organization, or the caller is not a member")))]
pub(crate) async fn teams(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path(org): Path<String>,
    Query(q): Query<DirectoryQuery>,
) -> ApiResult<Json<api::DirectoryTeamPage>> {
    let (found, next_after) = s
        .access
        .directory_search_teams(
            &who,
            &UserId::new(org),
            q.q.as_deref(),
            q.after.as_deref(),
            crate::page_size(q.limit),
        )
        .await?;
    let teams = (found.into_iter())
        .map(|t| api::DirectoryTeamEntry {
            slug: t.team.slug,
            name: t.team.name,
            description: t.team.description,
            member_count: t.member_count as u64,
            leads: t.leads.into_iter().map(identity).collect(),
        })
        .collect();
    Ok(Json(api::DirectoryTeamPage { teams, next_after }))
}

#[utoipa::path(get, tag = "Directory", summary = "Get a team's directory page", path = "/v1/orgs/{org}/directory/teams/{team}",
    params(("org" = String, Path, description = "the organization's name"),
           ("team" = String, Path, description = "the team's slug")),
    responses((status = 200, body = api::DirectoryTeam, description = "leads first, then members, each by user name"),
              (status = 403, body = api::ErrorBody, description = "a token without the organization grant"),
              (status = 404, body = api::ErrorBody, description = "org_not_found (also for a caller who is not a member) or team_not_found")))]
pub(crate) async fn team(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, team)): Path<(String, String)>,
) -> ApiResult<Json<api::DirectoryTeam>> {
    let page = s
        .access
        .directory_team(&who, &UserId::new(org), &team)
        .await?;
    Ok(Json(api::DirectoryTeam {
        slug: page.team.slug,
        name: page.team.name,
        description: page.team.description,
        members: (page.members.into_iter())
            .map(|(p, lead)| api::DirectoryTeamMember {
                identity: identity(p),
                lead,
            })
            .collect(),
    }))
}

#[utoipa::path(get, tag = "Directory", summary = "Get your contact details", path = "/v1/me/contact",
    responses((status = 200, body = api::ContactDetails),
              (status = 401, body = api::ErrorBody),
              (status = 403, body = api::ErrorBody, description = "a token without the account grant")))]
pub(crate) async fn get_contact(
    State(s): State<AppState>,
    AccountCaller(who): AccountCaller,
) -> ApiResult<Json<api::ContactDetails>> {
    Ok(Json(contact_dto(s.access.own_contact(&who).await?)))
}

#[utoipa::path(put, tag = "Directory", summary = "Replace your contact details", path = "/v1/me/contact", request_body = api::ContactDetails,
    responses((status = 200, body = api::ContactDetails, description = "the stored details"),
              (status = 400, body = api::ErrorBody, description = "invalid_request: a field is too long, has control characters, or the email is not an address"),
              (status = 401, body = api::ErrorBody),
              (status = 403, body = api::ErrorBody, description = "a token without the account grant")))]
pub(crate) async fn put_contact(
    State(s): State<AppState>,
    AccountCaller(who): AccountCaller,
    Json(req): Json<api::ContactDetails>,
) -> ApiResult<Json<api::ContactDetails>> {
    let contact = ContactDetails {
        email: req.email,
        phone: req.phone,
        chat: req.chat,
    };
    Ok(Json(contact_dto(
        s.access.update_contact(&who, contact).await?,
    )))
}
