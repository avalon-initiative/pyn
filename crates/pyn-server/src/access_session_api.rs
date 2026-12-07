//! Administrator access sessions (decision #1024): an administrator acts as an account for at most an hour, and the
//! account lists the sessions on it.

use crate::extract::{Path, Query};
use crate::json::Json;
use crate::two_factor_api::require_fresh;
use axum::extract::State;
use axum::http::header::SET_COOKIE;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use pyn_core::{
    AccessSessionRecord, AccessSessionView, TokenId, UserId, VERIFY_BUDGET, session_credential,
};
use pyn_proto as api;
use serde::Deserialize;

use crate::caller::{AdminCaller, FullScopeCaller};
use crate::client::ViaProxy;
use crate::session_api::{access_cookie, is_https, session_cookie, set_access_cookie};
use crate::{ApiResult, AppState};

fn info(view: AccessSessionView) -> api::AccessSessionInfo {
    let r = view.record;
    api::AccessSessionInfo {
        id: r.id.to_string(),
        admin: r.admin.to_string(),
        user: r.user.to_string(),
        reason: r.reason.to_string(),
        notes: r.notes,
        started_at: r.started_at,
        expires_at: r.expires_at,
        ended_at: r.ended_at,
        state: view.state.to_string(),
        reached: view
            .reached
            .into_iter()
            .map(|c| api::AccessSessionReach {
                method: c.method,
                route: c.route,
                target: c.target,
                refused: c.refused,
                count: c.count,
                first_at: c.first_at,
                last_at: c.last_at,
            })
            .collect(),
    }
}

pub(crate) fn active(r: &AccessSessionRecord, cookie: &str) -> api::ActiveAccessSession {
    api::ActiveAccessSession {
        csrf_token: session_credential::csrf_token(cookie),
        id: r.id.to_string(),
        admin: r.admin.to_string(),
        reason: r.reason.to_string(),
        notes: r.notes.clone(),
        started_at: r.started_at,
        expires_at: r.expires_at,
    }
}

fn started(record: AccessSessionRecord) -> AccessSessionView {
    AccessSessionView {
        record,
        reached: Vec::new(),
        state: "active",
    }
}

#[utoipa::path(post, tag = "Administration", summary = "Start an access session as another user", path = "/v1/admin/users/{user}/access-sessions", operation_id = "start_access_session",
    params(("user" = String, Path, description = "the account to act as")),
    request_body = api::StartAccessSessionRequest,
    responses(
    (status = 201, body = api::StartedAccessSession, description = "sets the HttpOnly pyn_access_session cookie, which switches this browser to the account; the credential is never in the body, and `csrf_token` is what writes must send while the cookie is held. The session ends by itself after an hour and is never extended"),
    (status = 400, body = api::ErrorBody, description = "invalid_request: an unknown reason, `other` without notes, notes over 500 characters, or the administrator's own account"),
    (status = 403, body = api::ErrorBody, description = "server_admin_required; web_session_required for any credential but a web session; access_session_not_allowed while in an access session; account_inactive for an account that is not active; fresh_check_required; or csrf_failed"),
    (status = 404, body = api::ErrorBody, description = "user_not_found"),
))]
pub(crate) async fn start(
    State(s): State<AppState>,
    headers: HeaderMap,
    ViaProxy(via_proxy): ViaProxy,
    AdminCaller(who): AdminCaller,
    Path(user): Path<String>,
    Json(req): Json<api::StartAccessSessionRequest>,
) -> ApiResult<Response> {
    require_fresh(&s, &who, &headers).await?;
    let (record, secret, max_age) = s
        .access
        .start_access_session(
            &who,
            session_cookie(&headers),
            &UserId::new(user),
            &req.reason,
            req.notes.as_deref(),
        )
        .await?;
    let body = api::StartedAccessSession {
        csrf_token: session_credential::csrf_token(&secret),
        info: info(started(record)),
    };
    let mut res = (StatusCode::CREATED, Json(body)).into_response();
    let secure = is_https(&s, &headers, via_proxy);
    res.headers_mut()
        .append(SET_COOKIE, set_access_cookie(&secret, max_age, secure));
    Ok(res)
}

#[utoipa::path(delete, tag = "Administration", summary = "Leave the current access session", path = "/v1/session/access", operation_id = "leave_access_session",
    responses(
    (status = 204, description = "ends the access session of this browser, if it still runs, and clears its cookie; the administrator's own session is untouched. Also the way to drop a cookie answered with access_session_ended"),
    (status = 403, body = api::ErrorBody, description = "csrf_failed or origin_not_allowed"),
))]
pub(crate) async fn leave(
    State(s): State<AppState>,
    ViaProxy(via_proxy): ViaProxy,
    headers: HeaderMap,
) -> ApiResult<Response> {
    if let Some(raw) = access_cookie(&headers) {
        s.access.leave_access_session(raw).await?;
    }
    let mut res = StatusCode::NO_CONTENT.into_response();
    let secure = is_https(&s, &headers, via_proxy);
    res.headers_mut()
        .append(SET_COOKIE, set_access_cookie("", 0, secure));
    Ok(res)
}

#[derive(Deserialize)]
pub(crate) struct ListParams {
    user: Option<String>,
    limit: Option<usize>,
}

#[utoipa::path(get, tag = "Administration", summary = "List access sessions", path = "/v1/admin/access-sessions", operation_id = "list_access_sessions",
    params(("user" = Option<String>, Query, description = "only sessions on this account"),
           ("limit" = Option<usize>, Query, description = "default 50, max 200")),
    responses((status = 200, body = Vec<api::AccessSessionInfo>, description = "newest first, with the routes each called"),
              (status = 403, body = api::ErrorBody, description = "server_admin_required"),
              (status = 404, body = api::ErrorBody, description = "user_not_found")))]
pub(crate) async fn list(
    State(s): State<AppState>,
    AdminCaller(who): AdminCaller,
    Query(q): Query<ListParams>,
) -> ApiResult<Json<Vec<api::AccessSessionInfo>>> {
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let user = q.user.map(UserId::new);
    let views = s
        .access
        .list_access_sessions(&who, user.as_ref(), limit)
        .await?;
    Ok(Json(views.into_iter().map(info).collect()))
}

#[utoipa::path(post, tag = "Administration", summary = "End an access session", path = "/v1/admin/access-sessions/{id}/end", operation_id = "end_access_session",
    params(("id" = String, Path, description = "the session id")),
    responses((status = 200, body = api::AccessSessionInfo, description = "stops working at once; ending a session that already stopped changes nothing. Any administrator may end any session"),
              (status = 403, body = api::ErrorBody, description = "server_admin_required"),
              (status = 404, body = api::ErrorBody, description = "access_session_not_found")))]
pub(crate) async fn end(
    State(s): State<AppState>,
    AdminCaller(who): AdminCaller,
    Path(id): Path<String>,
) -> ApiResult<Json<api::AccessSessionInfo>> {
    let view = s.access.end_access_session(&who, &TokenId(id)).await?;
    Ok(Json(info(view)))
}

#[utoipa::path(get, tag = "Account", summary = "List administrator access sessions on your account", path = "/v1/me/access-sessions", operation_id = "my_access_sessions",
    params(("limit" = Option<usize>, Query, description = "default 50, max 200")),
    responses((status = 200, body = Vec<api::AccessSessionInfo>, description = "every administrator access session on the signed-in account, newest first: the notification that one started. It cannot be turned off or dismissed"),
              (status = 403, body = api::ErrorBody, description = "forbidden for a token that is not full scope; access_session_not_allowed for an access session")))]
pub(crate) async fn mine(
    State(s): State<AppState>,
    FullScopeCaller(who): FullScopeCaller,
    Query(q): Query<LimitParam>,
) -> ApiResult<Json<Vec<api::AccessSessionInfo>>> {
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let views = s.access.my_access_sessions(&who, limit).await?;
    Ok(Json(views.into_iter().map(info).collect()))
}

#[derive(Deserialize)]
pub(crate) struct VerifyParams {
    cursor: Option<String>,
    paged: Option<bool>,
}

#[utoipa::path(get, tag = "Account", summary = "Verify your account's security log", path = "/v1/me/audit/verify", operation_id = "my_verify_audit",
    params(("cursor" = Option<String>, Query, description = "the previous step's next_cursor; omit for the first step"),
           ("paged" = Option<bool>, Query, description = "true to accept a partial report with next_cursor; otherwise a log that needs more than one step is invalid_request")),
    responses((status = 200, body = api::VerifyReport, description = "hash and link breaks, by event id"),
              (status = 400, body = api::ErrorBody, description = "invalid_request for a bad cursor, or when the check needs more than one step and paged is not set"),
              (status = 403, body = api::ErrorBody, description = "forbidden for a token that is not full scope; access_session_not_allowed for an access session"),
              (status = 429, body = api::ErrorBody, description = "too_many_attempts")))]
pub(crate) async fn verify_mine(
    State(s): State<AppState>,
    FullScopeCaller(who): FullScopeCaller,
    Query(q): Query<VerifyParams>,
) -> ApiResult<Json<api::VerifyReport>> {
    let report = s
        .access
        .verify_my_audit(&who, q.cursor.as_deref(), VERIFY_BUDGET)
        .await?;
    crate::verify_response(report, q.paged)
}

#[derive(Deserialize)]
pub(crate) struct LimitParam {
    limit: Option<usize>,
}
