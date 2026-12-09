//! A repository's own webhooks: lock and other repository events, managed by those who administer the repository.

use crate::extract::{Path, Query};
use crate::json::Json;
use crate::two_factor_api::require_fresh;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use pyn_core::{CreateWebhook, SubscriptionUpdate};
use pyn_proto as api;

use crate::caller::RepoCaller;
use crate::webhook_api::{
    DeliveryParams, check_known_types, delivery_dto, event_type_infos, parse_status, webhook_dto,
};
use crate::{ApiResult, AppState, RepoAddress};

fn list_path(owner: &str, name: &str) -> String {
    format!("/v1/repos/{owner}/{name}/webhooks/event-types")
}

fn check_types(repo: &RepoCaller, types: &[String]) -> ApiResult<()> {
    let record = &repo.repo.record;
    check_known_types(
        types,
        api::EventScope::Repository,
        &list_path(record.owner.as_str(), &record.name),
    )?;
    Ok(())
}

#[utoipa::path(get, tag = "Repository webhooks", summary = "List repository webhook event types", path = "/v1/repos/{owner}/{name}/webhooks/event-types", operation_id = "list_repo_webhook_event_types", params(RepoAddress),
    responses((status = 200, body = Vec<api::WebhookEventTypeInfo>, description = "every type a repository webhook may list, in the documented order, with a one-line description"),
              (status = 403, body = api::ErrorBody, description = "forbidden: needs the administration permission"),
              (status = 404, body = api::ErrorBody, description = "repo_not_found")))]
pub(crate) async fn list_repo_webhook_event_types(
    RepoCaller { principal, .. }: RepoCaller,
) -> ApiResult<Json<Vec<api::WebhookEventTypeInfo>>> {
    principal.require(pyn_core::Permission::ManageRoles)?;
    Ok(Json(event_type_infos(api::EventScope::Repository)))
}

#[utoipa::path(post, tag = "Repository webhooks", summary = "Create a repository webhook", path = "/v1/repos/{owner}/{name}/webhooks", operation_id = "create_repo_webhook", params(RepoAddress),
    request_body = api::CreateWebhookRequest, responses(
    (status = 201, body = api::CreatedWebhook, description = "the signing secret is shown once"),
    (status = 400, body = api::ErrorBody, description = "invalid_request: bad name, url (https only, no user info or fragment) or an event type that is not a repository event"),
    (status = 403, body = api::ErrorBody, description = "forbidden: needs the administration permission; fresh_check_required"),
    (status = 404, body = api::ErrorBody, description = "repo_not_found"),
    (status = 409, body = api::ErrorBody, description = "webhook_limit_reached: the repository or its owner is at the cap; owner_frozen; repo_read_only"),
    (status = 501, body = api::ErrorBody, description = "secret_key_required: the server has no PYN_SECRET_KEY"),
))]
pub(crate) async fn create_repo_webhook(
    State(s): State<AppState>,
    headers: HeaderMap,
    caller: RepoCaller,
    Json(req): Json<api::CreateWebhookRequest>,
) -> ApiResult<(StatusCode, Json<api::CreatedWebhook>)> {
    require_fresh(&s, &caller.identity, &headers).await?;
    check_types(&caller, &req.event_types)?;
    let (detail, issued) = s
        .access
        .create_repo_webhook(
            &caller.identity,
            &caller.principal,
            &caller.repo.record,
            CreateWebhook {
                name: req.name,
                url: req.url,
                event_types: req.event_types,
                enabled: req.enabled,
            },
        )
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(api::CreatedWebhook {
            webhook: webhook_dto(detail),
            secret: issued.value,
        }),
    ))
}

#[utoipa::path(get, tag = "Repository webhooks", summary = "List repository webhooks", path = "/v1/repos/{owner}/{name}/webhooks", operation_id = "list_repo_webhooks", params(RepoAddress),
    responses((status = 200, body = Vec<api::Webhook>, description = "oldest first; secret values are never returned"),
              (status = 403, body = api::ErrorBody, description = "forbidden: needs the administration permission"),
              (status = 404, body = api::ErrorBody, description = "repo_not_found")))]
pub(crate) async fn list_repo_webhooks(
    State(s): State<AppState>,
    caller: RepoCaller,
) -> ApiResult<Json<Vec<api::Webhook>>> {
    let all = s
        .access
        .list_repo_webhooks(&caller.principal, &caller.repo.record)
        .await?;
    Ok(Json(all.into_iter().map(webhook_dto).collect()))
}

#[utoipa::path(get, tag = "Repository webhooks", summary = "Get a repository webhook", path = "/v1/repos/{owner}/{name}/webhooks/{id}", operation_id = "get_repo_webhook",
    params(RepoAddress, ("id" = i64, Path, description = "the webhook's id")),
    responses((status = 200, body = api::Webhook),
              (status = 403, body = api::ErrorBody, description = "forbidden: needs the administration permission"),
              (status = 404, body = api::ErrorBody, description = "repo_not_found, or webhook_not_found when it is not a webhook of this repository")))]
pub(crate) async fn get_repo_webhook(
    State(s): State<AppState>,
    caller: RepoCaller,
    Path((_, _, id)): Path<(String, String, i64)>,
) -> ApiResult<Json<api::Webhook>> {
    let detail = s
        .access
        .get_repo_webhook(&caller.principal, &caller.repo.record, id)
        .await?;
    Ok(Json(webhook_dto(detail)))
}

#[utoipa::path(patch, tag = "Repository webhooks", summary = "Update a repository webhook", path = "/v1/repos/{owner}/{name}/webhooks/{id}", operation_id = "update_repo_webhook",
    params(RepoAddress, ("id" = i64, Path, description = "the webhook's id")),
    request_body = api::UpdateWebhookRequest, responses(
    (status = 200, body = api::Webhook),
    (status = 400, body = api::ErrorBody, description = "invalid_request: nothing to change, or a bad name, url or an event type that is not a repository event"),
    (status = 403, body = api::ErrorBody, description = "forbidden: needs the administration permission; fresh_check_required when url or event_types are sent"),
    (status = 404, body = api::ErrorBody, description = "repo_not_found, or webhook_not_found"),
    (status = 409, body = api::ErrorBody, description = "owner_frozen; repo_read_only"),
))]
pub(crate) async fn update_repo_webhook(
    State(s): State<AppState>,
    headers: HeaderMap,
    caller: RepoCaller,
    Path((_, _, id)): Path<(String, String, i64)>,
    Json(req): Json<api::UpdateWebhookRequest>,
) -> ApiResult<Json<api::Webhook>> {
    if req.url.is_some() || req.event_types.is_some() {
        require_fresh(&s, &caller.identity, &headers).await?;
    }
    check_types(&caller, req.event_types.as_deref().unwrap_or_default())?;
    let update = SubscriptionUpdate {
        name: req.name,
        url: req.url,
        event_types: req.event_types,
        enabled: req.enabled,
    };
    let detail = s
        .access
        .update_repo_webhook(
            &caller.identity,
            &caller.principal,
            &caller.repo.record,
            id,
            update,
        )
        .await?;
    Ok(Json(webhook_dto(detail)))
}

#[utoipa::path(delete, tag = "Repository webhooks", summary = "Delete a repository webhook", path = "/v1/repos/{owner}/{name}/webhooks/{id}", operation_id = "delete_repo_webhook",
    params(RepoAddress, ("id" = i64, Path, description = "the webhook's id")),
    responses((status = 204, description = "its secrets and deliveries are deleted with it"),
              (status = 403, body = api::ErrorBody, description = "forbidden: needs the administration permission"),
              (status = 404, body = api::ErrorBody, description = "repo_not_found, or webhook_not_found"),
              (status = 409, body = api::ErrorBody, description = "owner_frozen; repo_read_only")))]
pub(crate) async fn delete_repo_webhook(
    State(s): State<AppState>,
    caller: RepoCaller,
    Path((_, _, id)): Path<(String, String, i64)>,
) -> ApiResult<StatusCode> {
    s.access
        .delete_repo_webhook(&caller.identity, &caller.principal, &caller.repo.record, id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(post, tag = "Repository webhooks", summary = "Issue a new repository webhook signing secret", path = "/v1/repos/{owner}/{name}/webhooks/{id}/secrets", operation_id = "rotate_repo_webhook_secret",
    params(RepoAddress, ("id" = i64, Path, description = "the webhook's id")),
    responses((status = 201, body = api::RotatedWebhookSecret, description = "adds a second active secret, shown once; deliveries carry a signature for each active secret until the old one is retired"),
              (status = 403, body = api::ErrorBody, description = "forbidden: needs the administration permission; fresh_check_required"),
              (status = 404, body = api::ErrorBody, description = "repo_not_found, or webhook_not_found"),
              (status = 409, body = api::ErrorBody, description = "webhook_secret_limit: two secrets are already active; retire one first; owner_frozen; repo_read_only"),
              (status = 501, body = api::ErrorBody, description = "secret_key_required: the server has no PYN_SECRET_KEY")))]
pub(crate) async fn rotate_repo_webhook_secret(
    State(s): State<AppState>,
    headers: HeaderMap,
    caller: RepoCaller,
    Path((_, _, id)): Path<(String, String, i64)>,
) -> ApiResult<(StatusCode, Json<api::RotatedWebhookSecret>)> {
    require_fresh(&s, &caller.identity, &headers).await?;
    let issued = s
        .access
        .rotate_repo_webhook_secret(&caller.identity, &caller.principal, &caller.repo.record, id)
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(api::RotatedWebhookSecret {
            secret_id: issued.info.id,
            created_at: issued.info.created_at,
            secret: issued.value,
        }),
    ))
}

#[utoipa::path(delete, tag = "Repository webhooks", summary = "Retire a repository webhook signing secret", path = "/v1/repos/{owner}/{name}/webhooks/{id}/secrets/{secret_id}", operation_id = "retire_repo_webhook_secret",
    params(RepoAddress, ("id" = i64, Path, description = "the webhook's id"),
           ("secret_id" = i64, Path, description = "an active secret of that webhook")),
    responses((status = 204, description = "the secret stops signing deliveries"),
              (status = 403, body = api::ErrorBody, description = "forbidden: needs the administration permission; fresh_check_required"),
              (status = 404, body = api::ErrorBody, description = "repo_not_found, webhook_not_found, or webhook_secret_not_found when it is not an active secret of that webhook"),
              (status = 409, body = api::ErrorBody, description = "webhook_last_secret: rotate in a new secret first; owner_frozen; repo_read_only")))]
pub(crate) async fn retire_repo_webhook_secret(
    State(s): State<AppState>,
    headers: HeaderMap,
    caller: RepoCaller,
    Path((_, _, id, secret_id)): Path<(String, String, i64, i64)>,
) -> ApiResult<StatusCode> {
    require_fresh(&s, &caller.identity, &headers).await?;
    s.access
        .retire_repo_webhook_secret(
            &caller.identity,
            &caller.principal,
            &caller.repo.record,
            id,
            secret_id,
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, tag = "Repository webhooks", summary = "List a repository webhook's deliveries", path = "/v1/repos/{owner}/{name}/webhooks/{id}/deliveries", operation_id = "list_repo_webhook_deliveries",
    params(RepoAddress, ("id" = i64, Path, description = "the webhook's id"),
           ("status" = Option<api::WebhookDeliveryStatus>, Query, description = "only deliveries in this status"),
           ("before" = Option<i64>, Query, description = "deliveries of events older than this event id"),
           ("limit" = Option<u32>, Query, description = "page size, default 50, max 200")),
    responses((status = 200, body = api::WebhookDeliveryPage, description = "newest event first; deliveries are kept 30 days"),
              (status = 400, body = api::ErrorBody, description = "invalid_request: unknown status"),
              (status = 403, body = api::ErrorBody, description = "forbidden: needs the administration permission"),
              (status = 404, body = api::ErrorBody, description = "repo_not_found, or webhook_not_found")))]
pub(crate) async fn list_repo_webhook_deliveries(
    State(s): State<AppState>,
    caller: RepoCaller,
    Path((_, _, id)): Path<(String, String, i64)>,
    Query(q): Query<DeliveryParams>,
) -> ApiResult<Json<api::WebhookDeliveryPage>> {
    let status = q.status.map(parse_status).transpose()?;
    let page = s
        .access
        .list_repo_webhook_deliveries(
            &caller.principal,
            &caller.repo.record,
            id,
            status,
            q.before,
            q.limit,
        )
        .await?;
    Ok(Json(api::WebhookDeliveryPage {
        deliveries: page.deliveries.into_iter().map(delivery_dto).collect(),
        next_before: page.next_before,
    }))
}

#[utoipa::path(post, tag = "Repository webhooks", summary = "Redeliver a repository webhook delivery", path = "/v1/repos/{owner}/{name}/webhooks/{id}/deliveries/{delivery_id}/redeliver", operation_id = "redeliver_repo_webhook",
    params(RepoAddress, ("id" = i64, Path, description = "the webhook's id"),
           ("delivery_id" = String, Path, description = "the delivery's id, as sent in `Pyn-Delivery`")),
    responses((status = 200, body = api::WebhookDelivery, description = "back to pending with no attempts and due now; the delivery id is unchanged so receivers can dedupe"),
              (status = 403, body = api::ErrorBody, description = "forbidden: needs the administration permission"),
              (status = 404, body = api::ErrorBody, description = "repo_not_found, webhook_not_found, or webhook_delivery_not_found when it is not a delivery of that webhook"),
              (status = 409, body = api::ErrorBody, description = "owner_frozen; repo_read_only")))]
pub(crate) async fn redeliver_repo_webhook(
    State(s): State<AppState>,
    caller: RepoCaller,
    Path((_, _, id, delivery_id)): Path<(String, String, i64, String)>,
) -> ApiResult<Json<api::WebhookDelivery>> {
    let d = s
        .access
        .redeliver_repo_webhook(
            &caller.identity,
            &caller.principal,
            &caller.repo.record,
            id,
            &delivery_id,
        )
        .await?;
    Ok(Json(delivery_dto(d)))
}

#[utoipa::path(post, tag = "Repository webhooks", summary = "Send a test delivery to a repository webhook", path = "/v1/repos/{owner}/{name}/webhooks/{id}/ping", operation_id = "ping_repo_webhook",
    params(RepoAddress, ("id" = i64, Path, description = "the webhook's id")),
    responses((status = 202, body = api::WebhookDelivery, description = "a `ping` event queued for this webhook alone, whatever event types it lists; it is signed and retried like any delivery"),
              (status = 403, body = api::ErrorBody, description = "forbidden: needs the administration permission"),
              (status = 404, body = api::ErrorBody, description = "repo_not_found, or webhook_not_found"),
              (status = 409, body = api::ErrorBody, description = "webhook_disabled: enable it first; owner_frozen; repo_read_only")))]
pub(crate) async fn ping_repo_webhook(
    State(s): State<AppState>,
    caller: RepoCaller,
    Path((_, _, id)): Path<(String, String, i64)>,
) -> ApiResult<(StatusCode, Json<api::WebhookDelivery>)> {
    let d = s
        .access
        .ping_repo_webhook(&caller.identity, &caller.principal, &caller.repo.record, id)
        .await?;
    Ok((StatusCode::ACCEPTED, Json(delivery_dto(d))))
}
