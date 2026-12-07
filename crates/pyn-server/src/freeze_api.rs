//! Owner freeze: every write under a frozen user or organization is refused, reads continue. Repository restriction:
//! one repository disabled, or read-only.

use crate::extract::Path;
use crate::json::Json;
use axum::extract::State;
use pyn_core::{AccountKind, RepoRecord, RepoRestriction, RestrictionMode, UserId};
use pyn_proto as api;

use crate::caller::ServiceCaller;
use crate::{ApiResult, AppState, RepoAddress};

fn freeze_dto(owner: String, state: pyn_core::OwnerFreezeState) -> api::OwnerFreeze {
    api::OwnerFreeze {
        owner,
        owner_id: state.id.to_string(),
        kind: match state.kind {
            AccountKind::User => api::OwnerKind::User,
            AccountKind::Org => api::OwnerKind::Org,
        },
        frozen: state.frozen_at.is_some(),
        frozen_at: state.frozen_at,
        reason: state.reason,
    }
}

#[utoipa::path(get, tag = "Administration", summary = "Get whether an owner is frozen", path = "/v1/owners/{owner}/freeze", operation_id = "owner_freeze",
    params(("owner" = String, Path, description = "a user or organization name")),
    responses((status = 200, body = api::OwnerFreeze, description = "frozen is false, with a null time and reason, while the owner is not frozen"),
              (status = 403, body = api::ErrorBody, description = "not_namespace_owner (also for a name that does not exist): only the user themself, a member of the organization, an administrator or a service credential with manage_freeze may look; service_scope_required for a service credential without it; forbidden for a repository-scoped or otherwise limited token"),
              (status = 404, body = api::ErrorBody, description = "user_not_found, for an administrator or a service credential only")))]
pub(crate) async fn owner_freeze(
    State(s): State<AppState>,
    ServiceCaller(who): ServiceCaller,
    Path(owner): Path<String>,
) -> ApiResult<Json<api::OwnerFreeze>> {
    let state = s.access.owner_freeze(&who, &UserId::new(&owner)).await?;
    Ok(Json(freeze_dto(owner, state)))
}

#[utoipa::path(put, tag = "Administration", summary = "Freeze an owner", path = "/v1/admin/owners/{owner}/freeze", operation_id = "freeze_owner",
    params(("owner" = String, Path, description = "a user or organization name")),
    request_body = api::FreezeRequest, responses(
    (status = 200, body = api::OwnerFreeze, description = "every write under the owner is now refused with owner_frozen; freezing a frozen owner replaces the reason and time"),
    (status = 400, body = api::ErrorBody, description = "invalid_request: the reason is empty or over 512 bytes"),
    (status = 403, body = api::ErrorBody, description = "server_admin_required (also a service credential acting on an administrator), or service_scope_required for a service credential without manage_freeze"),
    (status = 404, body = api::ErrorBody, description = "user_not_found"),
))]
pub(crate) async fn freeze_owner(
    State(s): State<AppState>,
    ServiceCaller(who): ServiceCaller,
    Path(owner): Path<String>,
    Json(req): Json<api::FreezeRequest>,
) -> ApiResult<Json<api::OwnerFreeze>> {
    let state = s
        .access
        .freeze_owner(&who, &UserId::new(&owner), &req.reason)
        .await?;
    Ok(Json(freeze_dto(owner, state)))
}

#[utoipa::path(delete, tag = "Administration", summary = "Unfreeze an owner", path = "/v1/admin/owners/{owner}/freeze", operation_id = "unfreeze_owner",
    params(("owner" = String, Path, description = "a user or organization name")),
    responses(
    (status = 200, body = api::OwnerFreeze, description = "writes work again; unfreezing an owner that is not frozen changes nothing"),
    (status = 403, body = api::ErrorBody, description = "server_admin_required (also a service credential acting on an administrator), or service_scope_required for a service credential without manage_freeze"),
    (status = 404, body = api::ErrorBody, description = "user_not_found"),
))]
pub(crate) async fn unfreeze_owner(
    State(s): State<AppState>,
    ServiceCaller(who): ServiceCaller,
    Path(owner): Path<String>,
) -> ApiResult<Json<api::OwnerFreeze>> {
    let state = s.access.unfreeze_owner(&who, &UserId::new(&owner)).await?;
    Ok(Json(freeze_dto(owner, state)))
}

pub(crate) fn restriction_dto(r: RepoRestriction) -> api::RepoRestriction {
    api::RepoRestriction {
        mode: match r.mode {
            RestrictionMode::Disabled => api::RepoRestrictionMode::Disabled,
            RestrictionMode::ReadOnly => api::RepoRestrictionMode::ReadOnly,
        },
        reason: r.reason,
        restricted_at: r.at,
    }
}

fn restriction_state(record: RepoRecord) -> api::RepoRestrictionState {
    api::RepoRestrictionState {
        repository: record.address(),
        repo_id: record.id.to_string(),
        restriction: record.restriction.map(restriction_dto),
    }
}

#[utoipa::path(get, tag = "Administration", summary = "Get a repository's restriction", path = "/v1/admin/repos/{owner}/{name}/restriction", operation_id = "repo_restriction",
    params(RepoAddress),
    responses((status = 200, body = api::RepoRestrictionState, description = "restriction is null while the repository is not restricted"),
              (status = 403, body = api::ErrorBody, description = "server_admin_required, or service_scope_required for a service credential without manage_freeze"),
              (status = 404, body = api::ErrorBody, description = "repo_not_found")))]
pub(crate) async fn repo_restriction(
    State(s): State<AppState>,
    ServiceCaller(who): ServiceCaller,
    Path((owner, name)): Path<(String, String)>,
) -> ApiResult<Json<api::RepoRestrictionState>> {
    let record = s
        .access
        .repo_restriction(&who, &UserId::new(&owner), &name)
        .await?;
    Ok(Json(restriction_state(record)))
}

#[utoipa::path(put, tag = "Administration", summary = "Restrict a repository", path = "/v1/admin/repos/{owner}/{name}/restriction", operation_id = "restrict_repo",
    params(RepoAddress), request_body = api::RestrictRepoRequest, responses(
    (status = 200, body = api::RepoRestrictionState, description = "disabled: every read and write of the repository is refused with repo_disabled; read_only: every write with repo_read_only. Restricting a restricted repository replaces the mode, reason and time"),
    (status = 400, body = api::ErrorBody, description = "invalid_request: the reason is empty or over 512 bytes"),
    (status = 403, body = api::ErrorBody, description = "server_admin_required (also a service credential acting on an administrator), or service_scope_required for a service credential without manage_freeze"),
    (status = 404, body = api::ErrorBody, description = "repo_not_found"),
))]
pub(crate) async fn restrict_repo(
    State(s): State<AppState>,
    ServiceCaller(who): ServiceCaller,
    Path((owner, name)): Path<(String, String)>,
    Json(req): Json<api::RestrictRepoRequest>,
) -> ApiResult<Json<api::RepoRestrictionState>> {
    let mode = match req.mode {
        api::RepoRestrictionMode::Disabled => RestrictionMode::Disabled,
        api::RepoRestrictionMode::ReadOnly => RestrictionMode::ReadOnly,
    };
    let record = s
        .access
        .restrict_repo(&who, &UserId::new(&owner), &name, mode, &req.reason)
        .await?;
    Ok(Json(restriction_state(record)))
}

#[utoipa::path(delete, tag = "Administration", summary = "Lift a repository's restriction", path = "/v1/admin/repos/{owner}/{name}/restriction", operation_id = "lift_repo_restriction",
    params(RepoAddress), responses(
    (status = 200, body = api::RepoRestrictionState, description = "the repository works again; lifting from a repository that is not restricted changes nothing"),
    (status = 403, body = api::ErrorBody, description = "server_admin_required (also a service credential acting on an administrator), or service_scope_required for a service credential without manage_freeze"),
    (status = 404, body = api::ErrorBody, description = "repo_not_found"),
))]
pub(crate) async fn lift_repo_restriction(
    State(s): State<AppState>,
    ServiceCaller(who): ServiceCaller,
    Path((owner, name)): Path<(String, String)>,
) -> ApiResult<Json<api::RepoRestrictionState>> {
    let record = s
        .access
        .lift_repo_restriction(&who, &UserId::new(&owner), &name)
        .await?;
    Ok(Json(restriction_state(record)))
}
