//! Webhooks owned by an organization (decision #2050): its owners alone manage them, and they receive that
//! organization's events only.

use axum::Router;
use axum::http::StatusCode;
use pyn_core::{AccessService, UserId, WebhookStore};
use pyn_proto as api;
use serde_json::{Value, json};

use crate::repo_webhooks::{World, deliveries, send, token_for, world};

const HOOKS: &str = "/v1/orgs/acme/webhooks";

async fn ok(app: &Router, who: &str, method: &str, uri: &str, body: Option<Value>) -> Vec<u8> {
    let r = send(app, who, method, uri, body).await;
    assert!(
        r.status.is_success(),
        "{method} {uri}: {}",
        String::from_utf8_lossy(&r.body)
    );
    r.body
}

async fn org(app: &Router, who: &str, name: &str) {
    ok(app, who, "POST", "/v1/orgs", Some(json!({"name": name}))).await;
}

async fn invite(app: &Router, owner: &str, org: &str, user: (&str, &str), role: &str) {
    let uri = format!("/v1/orgs/{org}/members");
    let body = json!({"user": user.0, "role": role});
    ok(app, owner, "POST", &uri, Some(body)).await;
    let accept = format!("/v1/me/invitations/{org}/accept");
    ok(app, user.1, "POST", &accept, None).await;
}

async fn hook(app: &Router, who: &str, base: &str, types: &[&str]) -> api::CreatedWebhook {
    let body = json!({"name": "ci", "url": "https://example.com/hook", "event_types": types});
    let r = send(app, who, "POST", base, Some(body)).await;
    assert_eq!(
        r.status,
        StatusCode::CREATED,
        "{}",
        String::from_utf8_lossy(&r.body)
    );
    r.json()
}

async fn token(app: &Router, who: &str, owner: &str, resource: &str, level: &str) -> String {
    let body = json!({
        "name": format!("{owner} {resource} {level}"),
        "owner": owner,
        "repository_access": {"mode": "public"},
        "permissions": [{"resource": resource, "level": level}],
    });
    let made = ok(app, who, "POST", "/v1/tokens", Some(body)).await;
    serde_json::from_slice::<api::CreatedToken>(&made)
        .unwrap()
        .token
}

/// Every route of the organization's webhooks, with whether it writes.
fn routes(base: &str, id: i64) -> Vec<(&'static str, String, Option<Value>, bool)> {
    let one = format!("{base}/{id}");
    let new = json!({"name": "x", "url": "https://example.com/"});
    vec![
        ("GET", format!("{base}/event-types"), None, false),
        ("GET", base.to_string(), None, false),
        ("GET", one.clone(), None, false),
        ("GET", format!("{one}/deliveries"), None, false),
        ("POST", base.to_string(), Some(new), true),
        ("PATCH", one.clone(), Some(json!({"enabled": false})), true),
        ("POST", format!("{one}/secrets"), None, true),
        ("DELETE", format!("{one}/secrets/1"), None, true),
        ("POST", format!("{one}/deliveries/x/redeliver"), None, true),
        ("POST", format!("{one}/ping"), None, true),
        ("DELETE", one, None, true),
    ]
}

#[tokio::test]
async fn an_owner_manages_webhooks_and_the_audit_log_names_who_changed_them() {
    let w = world((20, 200)).await;
    let (alice, bob) = (
        token_for(&w.app, "alice").await,
        token_for(&w.app, "bob").await,
    );
    org(&w.app, &alice, "acme").await;
    invite(&w.app, &alice, "acme", ("bob", &bob), "owner").await;

    let types = ok(&w.app, &alice, "GET", &format!("{HOOKS}/event-types"), None).await;
    let types: Vec<api::WebhookEventTypeInfo> = serde_json::from_slice(&types).unwrap();
    assert_eq!(
        types.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
        api::event_types_of(api::EventScope::Organization).collect::<Vec<_>>()
    );

    let made = hook(&w.app, &alice, HOOKS, &["repository.created"]).await;
    assert!(made.secret.starts_with("whsec_") && made.secret.len() == 6 + 64);
    let base = format!("{HOOKS}/{}", made.webhook.id);
    for uri in [HOOKS.to_string(), base.clone()] {
        let body = ok(&w.app, &bob, "GET", &uri, None).await;
        assert!(!String::from_utf8_lossy(&body).contains(&made.secret));
    }

    let body = json!({"name": "renamed", "url": "https://example.com/hook?token=hidden"});
    ok(&w.app, &bob, "PATCH", &base, Some(body)).await;
    let r = send(&w.app, &bob, "POST", &format!("{base}/secrets"), None).await;
    assert_eq!(r.status, StatusCode::CREATED);
    let rotated = r.json::<api::RotatedWebhookSecret>();
    assert_ne!(rotated.secret, made.secret);
    let r = send(&w.app, &bob, "POST", &format!("{base}/secrets"), None).await;
    assert!(r.is(StatusCode::CONFLICT, "webhook_secret_limit"));
    let first = format!("{base}/secrets/{}", made.webhook.secrets[0].id);
    ok(&w.app, &alice, "DELETE", &first, None).await;
    let last = format!("{base}/secrets/{}", rotated.secret_id);
    let r = send(&w.app, &alice, "DELETE", &last, None).await;
    assert!(r.is(StatusCode::CONFLICT, "webhook_last_secret"));

    let r = send(&w.app, &alice, "POST", &format!("{base}/ping"), None).await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    let ping = r.json::<api::WebhookDelivery>();
    let due = w
        .hooks
        .claim_due(10, chrono::Duration::minutes(1), chrono::Utc::now())
        .await
        .unwrap();
    let sent = due.iter().find(|d| d.delivery.id == ping.id).unwrap();
    let event: api::Event = serde_json::from_str(&sent.event.payload).unwrap();
    assert!(matches!(
        event.data,
        api::EventData::Ping(p) if p.owner == "acme" && p.repo.is_none() && p.actor == "alice"
    ));
    let uri = format!("{base}/deliveries/{}/redeliver", ping.id);
    ok(&w.app, &bob, "POST", &uri, None).await;
    let listed = deliveries(&w.app, &alice, &format!("{base}/deliveries")).await;
    assert_eq!(listed.len(), 1);

    ok(&w.app, &bob, "DELETE", &base, None).await;
    let r = send(&w.app, &alice, "GET", &base, None).await;
    assert!(r.is(StatusCode::NOT_FOUND, "webhook_not_found"));

    let audit = ok(&w.app, &alice, "GET", "/v1/orgs/acme/audit", None).await;
    let page: api::AuditPage = serde_json::from_slice(&audit).unwrap();
    for (action, actor) in [
        ("webhook_created", "alice"),
        ("webhook_updated", "bob"),
        ("webhook_secret_rotated", "bob"),
        ("webhook_secret_retired", "alice"),
        ("webhook_redelivered", "bob"),
        ("webhook_deleted", "bob"),
    ] {
        assert!(
            page.entries
                .iter()
                .any(|e| e.action == action && e.actor == actor),
            "{action} by {actor}"
        );
    }
    let text = String::from_utf8_lossy(&audit);
    for secret in [
        made.secret.as_str(),
        rotated.secret.as_str(),
        "token=hidden",
    ] {
        assert!(!text.contains(secret));
    }
}

#[tokio::test]
async fn only_owners_reach_an_organizations_webhooks() {
    let w = world((20, 200)).await;
    let (alice, bob, carol) = (
        token_for(&w.app, "alice").await,
        token_for(&w.app, "bob").await,
        token_for(&w.app, "carol").await,
    );
    org(&w.app, &alice, "acme").await;
    org(&w.app, &alice, "other").await;
    invite(&w.app, &alice, "acme", ("bob", &bob), "member").await;
    let made = hook(&w.app, &alice, HOOKS, &[]).await;
    let service = send(
        &w.app,
        "root",
        "POST",
        "/v1/admin/service-credentials",
        Some(json!({"name": "hooks", "scopes": ["manage_webhooks", "manage_organizations"]})),
    )
    .await
    .json::<api::CreatedServiceCredential>()
    .secret;
    let reader = token(&w.app, &alice, "acme", "org_administration", "read").await;
    let wrong_org = token(&w.app, &alice, "other", "org_administration", "write").await;
    let wrong_grant = token(&w.app, &alice, "acme", "org_members", "write").await;

    for (method, uri, body, writes) in routes(HOOKS, made.webhook.id) {
        let refused = [
            ("a member", &bob, "not_org_owner"),
            ("an outsider", &carol, "not_org_owner"),
            (
                "a server administrator",
                &"root".to_string(),
                "not_org_owner",
            ),
            ("another organization's token", &wrong_org, "forbidden"),
            ("a token without the grant", &wrong_grant, "forbidden"),
        ];
        for (who, credential, code) in refused {
            let r = send(&w.app, credential, method, &uri, body.clone()).await;
            assert!(
                r.is(StatusCode::FORBIDDEN, code),
                "{who}: {method} {uri}: {}",
                String::from_utf8_lossy(&r.body)
            );
        }
        let r = send(&w.app, &service, method, &uri, body.clone()).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "service: {method} {uri}");
        let r = send(&w.app, "", method, &uri, body.clone()).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{method} {uri}");
        let r = send(&w.app, &reader, method, &uri, body.clone()).await;
        if writes {
            assert!(r.is(StatusCode::FORBIDDEN, "forbidden"), "{method} {uri}");
        } else {
            assert_eq!(r.status, StatusCode::OK, "{method} {uri}");
        }
    }

    // A token acts with its creator's current role.
    let writer = token(&w.app, &alice, "acme", "org_administration", "write").await;
    ok(&w.app, &writer, "GET", HOOKS, None).await;
    let demote = json!({"role": "owner"});
    ok(
        &w.app,
        &alice,
        "PATCH",
        "/v1/orgs/acme/members/bob",
        Some(demote),
    )
    .await;
    ok(
        &w.app,
        &bob,
        "PATCH",
        "/v1/orgs/acme/members/alice",
        Some(json!({"role": "member"})),
    )
    .await;
    for credential in [&alice, &writer] {
        let r = send(&w.app, credential, "GET", HOOKS, None).await;
        assert!(r.is(StatusCode::FORBIDDEN, "not_org_owner"));
    }
    let listed = ok(&w.app, &bob, "GET", HOOKS, None).await;
    let listed: Vec<api::Webhook> = serde_json::from_slice(&listed).unwrap();
    assert!(listed.len() == 1 && listed[0].enabled && listed[0].created_by == "alice");
}

async fn disable(access: &AccessService, name: &str) {
    access
        .disable_account(
            &crate::repo_webhooks::identity("root"),
            &UserId::new(name),
            None,
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn a_webhook_belongs_to_one_organization_and_hears_only_its_events() {
    let World {
        app, hooks, access, ..
    } = world((20, 200)).await;
    let (alice, bob) = (token_for(&app, "alice").await, token_for(&app, "bob").await);
    org(&app, &alice, "acme").await;
    org(&app, &bob, "globex").await;
    let ours = hook(&app, &alice, HOOKS, &[]).await.webhook.id;
    let theirs = hook(&app, &bob, "/v1/orgs/globex/webhooks", &[])
        .await
        .webhook
        .id;
    let server = hook(&app, "root", "/v1/admin/webhooks", &[])
        .await
        .webhook
        .id;

    for id in [theirs, server] {
        let r = send(&app, &alice, "GET", &format!("{HOOKS}/{id}"), None).await;
        assert!(r.is(StatusCode::NOT_FOUND, "webhook_not_found"));
        let r = send(&app, &alice, "DELETE", &format!("{HOOKS}/{id}"), None).await;
        assert!(r.is(StatusCode::NOT_FOUND, "webhook_not_found"));
    }
    let r = send(
        &app,
        "root",
        "GET",
        &format!("/v1/admin/webhooks/{ours}"),
        None,
    )
    .await;
    assert!(r.is(StatusCode::NOT_FOUND, "webhook_not_found"));

    for event in ["lock.acquired", "account.created", "organization.deleted"] {
        let body = json!({"name": "x", "url": "https://example.com/", "event_types": [event]});
        let r = send(&app, &alice, "POST", HOOKS, Some(body)).await;
        assert!(r.is(StatusCode::BAD_REQUEST, "invalid_request"), "{event}");
        let body = json!({"event_types": [event]});
        let r = send(
            &app,
            &alice,
            "PATCH",
            &format!("{HOOKS}/{ours}"),
            Some(body),
        )
        .await;
        assert!(r.is(StatusCode::BAD_REQUEST, "invalid_request"), "{event}");
    }

    for (who, owner, name) in [
        (&alice, "acme", "game"),
        (&bob, "globex", "tool"),
        (&alice, "alice", "own"),
    ] {
        let body = json!({"name": name, "owner": owner, "visibility": "private"});
        ok(&app, who, "POST", "/v1/repos", Some(body)).await;
    }
    // The creator being disabled leaves the organization's webhook on.
    disable(&access, "alice").await;

    let due = hooks
        .claim_due(100, chrono::Duration::minutes(1), chrono::Utc::now())
        .await
        .unwrap();
    let heard = |id: i64| {
        due.iter()
            .filter(|d| d.subscription.id == id)
            .map(|d| {
                let event: api::Event = serde_json::from_str(&d.event.payload).unwrap();
                match event.data {
                    api::EventData::RepositoryCreated(r) => format!("{}/{}", r.owner, r.name),
                    other => other.event_type().to_string(),
                }
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(heard(ours), ["acme/game"]);
    assert_eq!(heard(theirs), ["globex/tool"]);
    assert!(hooks.get_subscription(ours).await.unwrap().unwrap().enabled);
}

#[tokio::test]
async fn an_organization_has_its_own_cap_on_webhooks() {
    let w = world((20, 200)).await;
    let alice = token_for(&w.app, "alice").await;
    org(&w.app, &alice, "acme").await;
    for _ in 0..pyn_core::DEFAULT_MAX_WEBHOOKS_PER_ORG {
        hook(&w.app, &alice, HOOKS, &[]).await;
    }
    let body = json!({"name": "x", "url": "https://example.com/"});
    let r = send(&w.app, &alice, "POST", HOOKS, Some(body)).await;
    assert!(r.is(StatusCode::CONFLICT, "webhook_limit_reached"));
}
