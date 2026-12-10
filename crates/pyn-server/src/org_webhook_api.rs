//! An organization's own webhooks: events about the organization and its repositories, managed by its owners.

use crate::extract::{Path, Query};
use crate::json::Json;
use crate::two_factor_api::require_fresh;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use pyn_core::{CreateWebhook, SubscriptionUpdate, UserId};
use pyn_proto as api;

use crate::caller::OrgCaller;
use crate::webhook_api::{
    DeliveryParams, check_known_types, delivery_dto, event_type_infos, parse_status, webhook_dto,
};
use crate::{ApiResult, AppState};

fn check_types(org: &str, types: &[String]) -> ApiResult<()> {
    check_known_types(
        types,
        api::EventScope::Organization,
        &format!("/v1/orgs/{org}/webhooks/event-types"),
    )?;
    Ok(())
}

#[utoipa::path(get, tag = "Organization webhooks", summary = "List organization webhook event types", path = "/v1/orgs/{org}/webhooks/event-types", operation_id = "list_org_webhook_event_types",
    params(("org" = String, Path, description = "the organization's name")),
    responses((status = 200, body = Vec<api::WebhookEventTypeInfo>, description = "every type an organization webhook may list, in the documented order, with a one-line description"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner, or a credential without the organization's administration grant (forbidden)"),
              (status = 404, body = api::ErrorBody, description = "org_not_found")))]
pub(crate) async fn list_org_webhook_event_types(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path(org): Path<String>,
) -> ApiResult<Json<Vec<api::WebhookEventTypeInfo>>> {
    s.access
        .require_org_webhooks(&who, &UserId::new(org))
        .await?;
    Ok(Json(event_type_infos(api::EventScope::Organization)))
}

#[utoipa::path(post, tag = "Organization webhooks", summary = "Create an organization webhook", path = "/v1/orgs/{org}/webhooks", operation_id = "create_org_webhook",
    params(("org" = String, Path, description = "the organization's name")),
    request_body = api::CreateWebhookRequest,
    responses((status = 201, body = api::CreatedWebhook, description = "the signing secret is shown once"),
              (status = 400, body = api::ErrorBody, description = "invalid_request: bad name, url (https only, no user info or fragment) or an event type that is not an organization event"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner, forbidden or fresh_check_required"),
              (status = 404, body = api::ErrorBody, description = "org_not_found"),
              (status = 409, body = api::ErrorBody, description = "webhook_limit_reached: the organization is at its cap; owner_frozen"),
              (status = 501, body = api::ErrorBody, description = "secret_key_required: the server has no PYN_SECRET_KEY")))]
pub(crate) async fn create_org_webhook(
    State(s): State<AppState>,
    headers: HeaderMap,
    OrgCaller(who): OrgCaller,
    Path(org): Path<String>,
    Json(req): Json<api::CreateWebhookRequest>,
) -> ApiResult<(StatusCode, Json<api::CreatedWebhook>)> {
    require_fresh(&s, &who, &headers).await?;
    check_types(&org, &req.event_types)?;
    let (detail, issued) = s
        .access
        .create_org_webhook(
            &who,
            &UserId::new(org),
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

#[utoipa::path(get, tag = "Organization webhooks", summary = "List organization webhooks", path = "/v1/orgs/{org}/webhooks", operation_id = "list_org_webhooks",
    params(("org" = String, Path, description = "the organization's name")),
    responses((status = 200, body = Vec<api::Webhook>, description = "oldest first; secret values are never returned"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner, or a credential without the organization's administration grant (forbidden)"),
              (status = 404, body = api::ErrorBody, description = "org_not_found")))]
pub(crate) async fn list_org_webhooks(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path(org): Path<String>,
) -> ApiResult<Json<Vec<api::Webhook>>> {
    let all = s.access.list_org_webhooks(&who, &UserId::new(org)).await?;
    Ok(Json(all.into_iter().map(webhook_dto).collect()))
}

#[utoipa::path(get, tag = "Organization webhooks", summary = "Get an organization webhook", path = "/v1/orgs/{org}/webhooks/{id}", operation_id = "get_org_webhook",
    params(("org" = String, Path, description = "the organization's name"),
           ("id" = i64, Path, description = "the webhook's id")),
    responses((status = 200, body = api::Webhook),
              (status = 403, body = api::ErrorBody, description = "not_org_owner, or a credential without the organization's administration grant (forbidden)"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, or webhook_not_found when it is not a webhook of this organization")))]
pub(crate) async fn get_org_webhook(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, id)): Path<(String, i64)>,
) -> ApiResult<Json<api::Webhook>> {
    let detail = s
        .access
        .get_org_webhook(&who, &UserId::new(org), id)
        .await?;
    Ok(Json(webhook_dto(detail)))
}

#[utoipa::path(patch, tag = "Organization webhooks", summary = "Update an organization webhook", path = "/v1/orgs/{org}/webhooks/{id}", operation_id = "update_org_webhook",
    params(("org" = String, Path, description = "the organization's name"),
           ("id" = i64, Path, description = "the webhook's id")),
    request_body = api::UpdateWebhookRequest,
    responses((status = 200, body = api::Webhook),
              (status = 400, body = api::ErrorBody, description = "invalid_request: nothing to change, or a bad name, url or an event type that is not an organization event"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner or forbidden; fresh_check_required when url or event_types are sent"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, or webhook_not_found when it is not a webhook of this organization"),
              (status = 409, body = api::ErrorBody, description = "owner_frozen")))]
pub(crate) async fn update_org_webhook(
    State(s): State<AppState>,
    headers: HeaderMap,
    OrgCaller(who): OrgCaller,
    Path((org, id)): Path<(String, i64)>,
    Json(req): Json<api::UpdateWebhookRequest>,
) -> ApiResult<Json<api::Webhook>> {
    if req.url.is_some() || req.event_types.is_some() {
        require_fresh(&s, &who, &headers).await?;
    }
    check_types(&org, req.event_types.as_deref().unwrap_or_default())?;
    let update = SubscriptionUpdate {
        name: req.name,
        url: req.url,
        event_types: req.event_types,
        enabled: req.enabled,
    };
    let detail = s
        .access
        .update_org_webhook(&who, &UserId::new(org), id, update)
        .await?;
    Ok(Json(webhook_dto(detail)))
}

#[utoipa::path(delete, tag = "Organization webhooks", summary = "Delete an organization webhook", path = "/v1/orgs/{org}/webhooks/{id}", operation_id = "delete_org_webhook",
    params(("org" = String, Path, description = "the organization's name"),
           ("id" = i64, Path, description = "the webhook's id")),
    responses((status = 204, description = "its secrets and deliveries are deleted with it"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner, or a credential without the organization's administration grant (forbidden)"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, or webhook_not_found when it is not a webhook of this organization"),
              (status = 409, body = api::ErrorBody, description = "owner_frozen")))]
pub(crate) async fn delete_org_webhook(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, id)): Path<(String, i64)>,
) -> ApiResult<StatusCode> {
    s.access
        .delete_org_webhook(&who, &UserId::new(org), id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(post, tag = "Organization webhooks", summary = "Issue a new organization webhook signing secret", path = "/v1/orgs/{org}/webhooks/{id}/secrets", operation_id = "rotate_org_webhook_secret",
    params(("org" = String, Path, description = "the organization's name"),
           ("id" = i64, Path, description = "the webhook's id")),
    responses((status = 201, body = api::RotatedWebhookSecret, description = "adds a second active secret, shown once; deliveries carry a signature for each active secret until the old one is retired"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner, forbidden or fresh_check_required"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, or webhook_not_found when it is not a webhook of this organization"),
              (status = 409, body = api::ErrorBody, description = "webhook_secret_limit: two secrets are already active; retire one first; owner_frozen"),
              (status = 501, body = api::ErrorBody, description = "secret_key_required: the server has no PYN_SECRET_KEY")))]
pub(crate) async fn rotate_org_webhook_secret(
    State(s): State<AppState>,
    headers: HeaderMap,
    OrgCaller(who): OrgCaller,
    Path((org, id)): Path<(String, i64)>,
) -> ApiResult<(StatusCode, Json<api::RotatedWebhookSecret>)> {
    require_fresh(&s, &who, &headers).await?;
    let issued = s
        .access
        .rotate_org_webhook_secret(&who, &UserId::new(org), id)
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

#[utoipa::path(delete, tag = "Organization webhooks", summary = "Retire an organization webhook signing secret", path = "/v1/orgs/{org}/webhooks/{id}/secrets/{secret_id}", operation_id = "retire_org_webhook_secret",
    params(("org" = String, Path, description = "the organization's name"),
           ("id" = i64, Path, description = "the webhook's id"),
           ("secret_id" = i64, Path, description = "an active secret of that webhook")),
    responses((status = 204, description = "the secret stops signing deliveries"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner, forbidden or fresh_check_required"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, webhook_not_found, or webhook_secret_not_found when it is not an active secret of that webhook"),
              (status = 409, body = api::ErrorBody, description = "webhook_last_secret: rotate in a new secret first; owner_frozen")))]
pub(crate) async fn retire_org_webhook_secret(
    State(s): State<AppState>,
    headers: HeaderMap,
    OrgCaller(who): OrgCaller,
    Path((org, id, secret_id)): Path<(String, i64, i64)>,
) -> ApiResult<StatusCode> {
    require_fresh(&s, &who, &headers).await?;
    s.access
        .retire_org_webhook_secret(&who, &UserId::new(org), id, secret_id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, tag = "Organization webhooks", summary = "List an organization webhook's deliveries", path = "/v1/orgs/{org}/webhooks/{id}/deliveries", operation_id = "list_org_webhook_deliveries",
    params(("org" = String, Path, description = "the organization's name"),
           ("id" = i64, Path, description = "the webhook's id"),
           ("status" = Option<api::WebhookDeliveryStatus>, Query, description = "only deliveries in this status"),
           ("before" = Option<i64>, Query, description = "deliveries of events older than this event id"),
           ("limit" = Option<u32>, Query, description = "page size, default 50, max 200")),
    responses((status = 200, body = api::WebhookDeliveryPage, description = "newest event first; deliveries are kept 30 days"),
              (status = 400, body = api::ErrorBody, description = "invalid_request: unknown status"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner, or a credential without the organization's administration grant (forbidden)"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, or webhook_not_found when it is not a webhook of this organization")))]
pub(crate) async fn list_org_webhook_deliveries(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, id)): Path<(String, i64)>,
    Query(q): Query<DeliveryParams>,
) -> ApiResult<Json<api::WebhookDeliveryPage>> {
    let status = q.status.map(parse_status).transpose()?;
    let page = s
        .access
        .list_org_webhook_deliveries(&who, &UserId::new(org), id, status, q.before, q.limit)
        .await?;
    Ok(Json(api::WebhookDeliveryPage {
        deliveries: page.deliveries.into_iter().map(delivery_dto).collect(),
        next_before: page.next_before,
    }))
}

#[utoipa::path(post, tag = "Organization webhooks", summary = "Redeliver an organization webhook delivery", path = "/v1/orgs/{org}/webhooks/{id}/deliveries/{delivery_id}/redeliver", operation_id = "redeliver_org_webhook",
    params(("org" = String, Path, description = "the organization's name"),
           ("id" = i64, Path, description = "the webhook's id"),
           ("delivery_id" = String, Path, description = "the delivery's id, as sent in `Pyn-Delivery`")),
    responses((status = 200, body = api::WebhookDelivery, description = "back to pending with no attempts and due now; the delivery id is unchanged so receivers can dedupe"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner, or a credential without the organization's administration grant (forbidden)"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, webhook_not_found, or webhook_delivery_not_found when it is not a delivery of that webhook"),
              (status = 409, body = api::ErrorBody, description = "owner_frozen")))]
pub(crate) async fn redeliver_org_webhook(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, id, delivery_id)): Path<(String, i64, String)>,
) -> ApiResult<Json<api::WebhookDelivery>> {
    let d = s
        .access
        .redeliver_org_webhook(&who, &UserId::new(org), id, &delivery_id)
        .await?;
    Ok(Json(delivery_dto(d)))
}

#[utoipa::path(post, tag = "Organization webhooks", summary = "Send a test delivery to an organization webhook", path = "/v1/orgs/{org}/webhooks/{id}/ping", operation_id = "ping_org_webhook",
    params(("org" = String, Path, description = "the organization's name"),
           ("id" = i64, Path, description = "the webhook's id")),
    responses((status = 202, body = api::WebhookDelivery, description = "a `ping` event queued for this webhook alone, whatever event types it lists; it is signed and retried like any delivery"),
              (status = 403, body = api::ErrorBody, description = "not_org_owner, or a credential without the organization's administration grant (forbidden)"),
              (status = 404, body = api::ErrorBody, description = "org_not_found, or webhook_not_found when it is not a webhook of this organization"),
              (status = 409, body = api::ErrorBody, description = "webhook_disabled: enable it first; owner_frozen")))]
pub(crate) async fn ping_org_webhook(
    State(s): State<AppState>,
    OrgCaller(who): OrgCaller,
    Path((org, id)): Path<(String, i64)>,
) -> ApiResult<(StatusCode, Json<api::WebhookDelivery>)> {
    let d = s
        .access
        .ping_org_webhook(&who, &UserId::new(org), id)
        .await?;
    Ok((StatusCode::ACCEPTED, Json(delivery_dto(d))))
}
