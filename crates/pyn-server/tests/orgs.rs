use std::sync::Arc;

use crate::cred;
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use cred::{Cred, WithCred};
use http_body_util::BodyExt;
use pyn_core::memory::{
    MemoryAccessStore, MemoryAuditStore, MemoryMetadataStore, MemoryObjectStore,
};
use pyn_core::{
    AccessConfig, AccessService, AccessStore, AuthProvider, OrgCreation, OrgDeleteMark,
    RegistrationMode, Repositories, Rules, SystemClock, UserId,
};
use pyn_proto as api;
use pyn_server::auth::{BearerAuth, DevHeaderAuth};
use pyn_server::{AppState, router};
use serde_json::json;
use tower::ServiceExt;

const PASSWORD: &str = "correct horse battery";

/// The app and a token for the administrator `root`.
async fn server_with_root(org_creation: OrgCreation) -> (Router, String) {
    let (app, root, _) = server_with_store(org_creation).await;
    (app, root)
}

async fn server_with_store(org_creation: OrgCreation) -> (Router, String, Arc<MemoryAccessStore>) {
    server_with_mode(org_creation, pyn_core::OrgMemberAdd::Invite).await
}

async fn server_with_mode(
    org_creation: OrgCreation,
    org_member_add: pyn_core::OrgMemberAdd,
) -> (Router, String, Arc<MemoryAccessStore>) {
    let clock = Arc::new(SystemClock);
    let objects = Arc::new(MemoryObjectStore::new());
    let audit = Arc::new(MemoryAuditStore::new());
    let meta = Arc::new(MemoryMetadataStore::new());
    let store = Arc::new(MemoryAccessStore::new());
    let access = Arc::new(
        AccessService::new(
            store.clone(),
            clock.clone(),
            Arc::new(pyn_core::MemoryLimitEvents::new()),
        )
        .with_config(AccessConfig {
            registration: RegistrationMode::Open,
            require_email_verification: false,
            org_creation,
            org_member_add,
            ..AccessConfig::default()
        })
        .with_registry(meta.clone())
        .with_audit(audit.clone()),
    );
    let root = access.admin_for_tests(&UserId::new("root")).await.unwrap();
    let repos = Arc::new(Repositories::new(
        meta,
        objects.clone(),
        audit,
        access.clone(),
        clock,
        Rules::empty(),
    ));
    let app = router(AppState {
        repos,
        objects,
        access: access.clone(),
        auth: Arc::new(BearerAuth { access }),
        dev_auth: Some(Arc::new(DevHeaderAuth) as Arc<dyn AuthProvider>),
        trusted_proxies: Default::default(),
        updates: None,
        storage: Default::default(),
        certificate: Default::default(),
        ready: Default::default(),
    });
    (app, root, store)
}

async fn server(org_creation: OrgCreation) -> Router {
    server_with_root(org_creation).await.0
}

/// Signs `name` up and returns a bearer token; unlike the development header it carries no admin rights.
async fn token_for(app: &Router, name: &str) -> String {
    let body = json!({"username": name, "password": PASSWORD});
    let r = call(app, "root", "POST", "/v1/register", Some(body.clone())).await;
    assert_eq!(r.status, StatusCode::CREATED);
    let r = call(app, "root", "POST", "/v1/login", Some(body)).await;
    r.json::<api::CreatedToken>().token
}

struct Reply {
    status: StatusCode,
    body: Vec<u8>,
}

impl Reply {
    fn json<T: serde::de::DeserializeOwned>(&self) -> T {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&self.body)))
    }

    fn code(&self) -> String {
        self.json::<api::ErrorBody>().code
    }
}

async fn call(
    app: &Router,
    user: &str,
    method: &str,
    uri: &str,
    body: Option<serde_json::Value>,
) -> Reply {
    let builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json");
    let builder = builder.cred(&Cred::who(user));
    let req = builder
        .body(Body::from(body.map(|b| b.to_string()).unwrap_or_default()))
        .unwrap();
    let r = app.clone().oneshot(req).await.unwrap();
    Reply {
        status: r.status(),
        body: r.into_body().collect().await.unwrap().to_bytes().to_vec(),
    }
}

async fn create_org(app: &Router, user: &str, name: &str) -> Reply {
    call(app, user, "POST", "/v1/orgs", Some(json!({ "name": name }))).await
}

#[tokio::test]
async fn creating_an_organization_makes_the_caller_its_owner() {
    let app = server(OrgCreation::Anyone).await;
    let r = create_org(&app, "alice", "acme").await;
    assert_eq!(r.status, StatusCode::CREATED);
    let org = r.json::<api::OrgInfo>();
    assert_eq!(
        (org.name.as_str(), org.role.as_deref()),
        ("acme", Some("owner"))
    );

    let r = call(&app, "alice", "GET", "/v1/orgs/acme", None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json::<api::OrgInfo>().role.as_deref(), Some("owner"));
    let r = call(&app, "bob", "GET", "/v1/orgs/acme", None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(
        r.json::<api::OrgInfo>().role,
        None,
        "a stranger sees no role"
    );

    create_org(&app, "alice", "beta").await;
    let r = call(&app, "alice", "GET", "/v1/orgs", None).await;
    let names: Vec<_> = r
        .json::<Vec<api::OrgInfo>>()
        .into_iter()
        .map(|o| o.name)
        .collect();
    assert_eq!(names, ["acme", "beta"]);
    let r = call(&app, "bob", "GET", "/v1/orgs", None).await;
    assert!(r.json::<Vec<api::OrgInfo>>().is_empty());

    let r = call(&app, "alice", "GET", "/v1/orgs/nobody", None).await;
    assert_eq!(
        (r.status, r.code().as_str()),
        (StatusCode::NOT_FOUND, "org_not_found")
    );
    let r = call(&app, "bob", "GET", "/v1/orgs/alice", None).await;
    assert_eq!(
        r.code(),
        "org_not_found",
        "a user name is not an organization"
    );
    let r = call(&app, "alice", "GET", "/v1/me", None).await;
    assert_eq!(r.status, StatusCode::OK);
}

#[tokio::test]
async fn names_are_validated_unique_and_not_reserved() {
    let app = server(OrgCreation::Anyone).await;
    create_org(&app, "alice", "acme").await;

    let r = create_org(&app, "bob", "acme").await;
    assert_eq!(
        (r.status, r.code().as_str()),
        (StatusCode::CONFLICT, "user_exists")
    );
    let r = create_org(&app, "bob", "alice").await;
    assert_eq!(r.status, StatusCode::CONFLICT, "a user's name is taken too");
    for name in ["_", "orgs", "settings", "admin", "-"] {
        let r = create_org(&app, "bob", name).await;
        assert_eq!(
            (r.status, r.code().as_str()),
            (StatusCode::BAD_REQUEST, "reserved_name"),
            "{name}"
        );
    }
    let r = create_org(&app, "bob", "Bad.Name").await;
    assert_eq!(
        (r.status, r.code().as_str()),
        (StatusCode::BAD_REQUEST, "invalid_request")
    );

    let r = call(
        &app,
        "root",
        "POST",
        "/v1/register",
        Some(json!({"username": "acme", "password": PASSWORD})),
    )
    .await;
    assert_eq!(
        (r.status, r.code().as_str()),
        (StatusCode::CONFLICT, "user_exists")
    );
    let r = call(
        &app,
        "root",
        "POST",
        "/v1/register",
        Some(json!({"username": "settings", "password": PASSWORD})),
    )
    .await;
    assert_eq!(
        (r.status, r.code().as_str()),
        (StatusCode::BAD_REQUEST, "reserved_name")
    );
}

#[tokio::test]
async fn an_organization_cannot_sign_in_or_be_acted_as() {
    let app = server(OrgCreation::Anyone).await;
    create_org(&app, "alice", "acme").await;

    let r = call(
        &app,
        "root",
        "POST",
        "/v1/login",
        Some(json!({"username": "acme", "password": PASSWORD})),
    )
    .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let r = call(&app, "acme", "GET", "/v1/me", None).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let r = call(&app, "root", "GET", "/v1/admin/users", None).await;
    let users = r.json::<Vec<api::AccountInfo>>();
    assert!(
        users.iter().all(|u| u.user != "acme"),
        "admin lists hold users only"
    );
    let r = call(
        &app,
        "root",
        "POST",
        "/v1/admin/users/acme/disable",
        Some(json!({})),
    )
    .await;
    assert_eq!(r.code(), "user_not_found");
}

#[tokio::test]
async fn repositories_in_an_organization_are_created_and_run_by_its_owners_and_refused_to_outsiders()
 {
    let app = server(OrgCreation::Anyone).await;
    let (alice, bob) = (token_for(&app, "alice").await, token_for(&app, "bob").await);
    create_org(&app, &alice, "acme").await;

    let r = call(
        &app,
        &bob,
        "POST",
        "/v1/repos",
        Some(json!({"starter_policy": false, "owner": "acme", "name": "game"})),
    )
    .await;
    assert_eq!(
        (r.status, r.code().as_str()),
        (StatusCode::FORBIDDEN, "not_org_member")
    );

    let r = call(
        &app,
        &alice,
        "POST",
        "/v1/repos",
        Some(json!({"starter_policy": false, "owner": "acme", "name": "game"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::CREATED);
    let repo = r.json::<api::RepoInfo>();
    assert_eq!(
        (repo.owner.as_str(), repo.role.as_deref()),
        ("acme", Some("admin"))
    );

    let r = call(&app, &alice, "GET", "/v1/repos", None).await;
    let repos = r.json::<api::RepoPage>().repos;
    assert_eq!(repos.len(), 1);
    assert_eq!(repos[0].role.as_deref(), Some("admin"));
    let r = call(&app, &alice, "GET", "/v1/repos/acme/game/me", None).await;
    assert_eq!(
        r.json::<api::Me>().permissions.len(),
        pyn_core::Permission::ALL.len()
    );
    let r = call(&app, &bob, "GET", "/v1/repos/acme/game", None).await;
    assert_eq!(
        r.status,
        StatusCode::NOT_FOUND,
        "private to everyone but its admins"
    );

    let r = call(
        &app,
        &alice,
        "PATCH",
        "/v1/repos/acme/game",
        Some(json!({"visibility": "public"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);

    let r = call(&app, &alice, "DELETE", "/v1/orgs/acme", None).await;
    assert_eq!(
        (r.status, r.code().as_str()),
        (StatusCode::CONFLICT, "org_not_empty")
    );
    let r = call(&app, &bob, "DELETE", "/v1/orgs/acme", None).await;
    assert_eq!(
        (r.status, r.code().as_str()),
        (StatusCode::FORBIDDEN, "not_org_owner")
    );

    let r = call(&app, &alice, "DELETE", "/v1/repos/acme/game", None).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = call(&app, &alice, "DELETE", "/v1/orgs/acme", None).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = call(&app, &alice, "GET", "/v1/orgs/acme", None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = call(&app, &alice, "DELETE", "/v1/orgs/acme", None).await;
    assert_eq!(r.code(), "org_not_found");
}

#[tokio::test]
async fn the_organization_log_lists_creation_for_owners_only() {
    let app = server(OrgCreation::Anyone).await;
    create_org(&app, "alice", "acme").await;

    let r = call(&app, "alice", "GET", "/v1/orgs/acme/audit", None).await;
    assert_eq!(r.status, StatusCode::OK);
    let page = r.json::<api::AuditPage>();
    assert_eq!(page.entries.len(), 1);
    assert_eq!(page.entries[0].action, "org_created");
    assert_eq!(page.entries[0].actor, "alice");

    let r = call(&app, "bob", "GET", "/v1/orgs/acme/audit", None).await;
    assert_eq!(
        (r.status, r.code().as_str()),
        (StatusCode::FORBIDDEN, "not_org_owner")
    );
    let r = call(&app, "root", "GET", "/v1/admin/audit", None).await;
    assert!(
        r.json::<api::AuditPage>().entries.is_empty(),
        "not in the server log"
    );
}

#[tokio::test]
async fn openapi_documents_the_organization_routes() {
    let app = server(OrgCreation::Anyone).await;
    let r = app
        .oneshot(Request::get("/openapi.json").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let doc: serde_json::Value =
        serde_json::from_slice(&r.into_body().collect().await.unwrap().to_bytes()).unwrap();
    for path in [
        "/v1/orgs",
        "/v1/orgs/{org}",
        "/v1/orgs/{org}/audit",
        "/v1/orgs/{org}/members",
        "/v1/orgs/{org}/members/{user}",
        "/v1/orgs/{org}/repo-policy",
        "/v1/orgs/{org}/repo-policy/rules/{effect}/{kind}/{subject}",
        "/v1/orgs/{org}/settings",
        "/v1/me/orgs",
    ] {
        assert!(doc["paths"].get(path).is_some(), "{path}");
    }
}

fn code(r: &Reply) -> (u16, String) {
    (r.status.as_u16(), r.code())
}

/// Invites `name` to `org` as `owner_token` and accepts as `name`.
async fn join(app: &Router, owner_token: &str, org: &str, name: &str, token: &str, role: &str) {
    let r = call(
        app,
        owner_token,
        "POST",
        &format!("/v1/orgs/{org}/members"),
        Some(json!({"user": name, "role": role})),
    )
    .await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.code());
    let r = call(
        app,
        token,
        "POST",
        &format!("/v1/me/invitations/{org}/accept"),
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.code());
}

async fn members(app: &Router, who: &str, org: &str) -> Vec<(String, String)> {
    let r = call(app, who, "GET", &format!("/v1/orgs/{org}/members"), None).await;
    assert_eq!(r.status, StatusCode::OK);
    r.json::<api::OrgMemberPage>()
        .members
        .into_iter()
        .map(|m| (m.user, m.role))
        .collect()
}

#[tokio::test]
async fn owners_manage_members_and_any_member_lists_them() {
    let app = server(OrgCreation::Anyone).await;
    let (alice, bob, carol) = (
        token_for(&app, "alice").await,
        token_for(&app, "bob").await,
        token_for(&app, "carol").await,
    );
    create_org(&app, &alice, "acme").await;
    let url = "/v1/orgs/acme/members";

    let r = call(&app, &bob, "GET", url, None).await;
    assert_eq!(code(&r), (403, "not_org_member".into()));
    let r = call(&app, &alice, "POST", url, Some(json!({"user": "bob"}))).await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    let invited = r.json::<api::OrgInvitation>();
    assert_eq!(
        (invited.user.as_str(), invited.role.as_str()),
        ("bob", "member"),
        "member is the default"
    );
    assert_eq!(
        members(&app, &alice, "acme").await.len(),
        1,
        "not a member yet"
    );
    let r = call(&app, &alice, "POST", url, Some(json!({"user": "bob"}))).await;
    assert_eq!(code(&r), (409, "already_invited".into()));
    let r = call(&app, &bob, "POST", "/v1/me/invitations/acme/accept", None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json::<api::OrgInfo>().role.as_deref(), Some("member"));
    let r = call(&app, &alice, "POST", url, Some(json!({"user": "bob"}))).await;
    assert_eq!(code(&r), (409, "already_org_member".into()));
    let r = call(&app, &bob, "GET", &format!("{url}?limit=1"), None).await;
    let first = r.json::<api::OrgMemberPage>();
    assert_eq!(first.members.len(), 1);
    assert_eq!(
        (first.members[0].user.as_str(), first.next_after.as_deref()),
        ("alice", Some("alice"))
    );
    let r = call(
        &app,
        &bob,
        "GET",
        &format!("{url}?limit=1&after=alice"),
        None,
    )
    .await;
    let last = r.json::<api::OrgMemberPage>();
    assert_eq!(
        (last.members[0].user.as_str(), last.next_after),
        ("bob", None)
    );
    let r = call(&app, &alice, "POST", url, Some(json!({"user": "nobody"}))).await;
    assert_eq!(code(&r), (404, "user_not_found".into()));
    let r = call(&app, &alice, "POST", url, Some(json!({"user": "acme"}))).await;
    assert_eq!(
        code(&r),
        (400, "invalid_request".into()),
        "an organization is no member"
    );
    let r = call(
        &app,
        &alice,
        "POST",
        url,
        Some(json!({"user": "carol", "role": "boss"})),
    )
    .await;
    assert_eq!(code(&r), (400, "invalid_request".into()));
    let r = call(&app, &bob, "POST", url, Some(json!({"user": "carol"}))).await;
    assert_eq!(code(&r), (403, "not_org_owner".into()));
    let r = call(&app, &carol, "POST", url, Some(json!({"user": "carol"}))).await;
    assert_eq!(code(&r), (403, "not_org_owner".into()));
    let r = call(
        &app,
        &alice,
        "POST",
        "/v1/orgs/nope/members",
        Some(json!({"user": "carol"})),
    )
    .await;
    assert_eq!(code(&r), (404, "org_not_found".into()));
    join(&app, &alice, "acme", "carol", &carol, "owner").await;

    for who in [&alice, &bob, &carol] {
        assert_eq!(
            members(&app, who, "acme").await,
            [
                ("alice".to_string(), "owner".to_string()),
                ("bob".to_string(), "member".to_string()),
                ("carol".to_string(), "owner".to_string())
            ]
        );
    }

    let r = call(
        &app,
        &bob,
        "PATCH",
        "/v1/orgs/acme/members/bob",
        Some(json!({"role": "owner"})),
    )
    .await;
    assert_eq!(code(&r), (403, "not_org_owner".into()));
    let r = call(
        &app,
        &alice,
        "PATCH",
        "/v1/orgs/acme/members/nobody",
        Some(json!({"role": "owner"})),
    )
    .await;
    assert_eq!(code(&r), (404, "org_member_not_found".into()));
    let r = call(
        &app,
        &alice,
        "PATCH",
        "/v1/orgs/acme/members/bob",
        Some(json!({"role": "owner"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json::<api::OrgMember>().role, "owner");

    let r = call(&app, &bob, "DELETE", "/v1/orgs/acme/members/carol", None).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = call(&app, &alice, "DELETE", "/v1/orgs/acme/members/carol", None).await;
    assert_eq!(code(&r), (404, "org_member_not_found".into()));
    let r = call(&app, &carol, "GET", url, None).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);

    let r = call(&app, &alice, "GET", "/v1/orgs/acme/audit", None).await;
    let actions: Vec<_> = r
        .json::<api::AuditPage>()
        .entries
        .into_iter()
        .map(|e| e.action)
        .collect();
    assert_eq!(
        actions,
        [
            "org_member_removed",
            "org_member_role_changed",
            "org_invitation_accepted",
            "org_member_invited",
            "org_invitation_accepted",
            "org_member_invited",
            "org_created"
        ]
    );
}

#[tokio::test]
async fn the_last_owner_cannot_leave_or_be_demoted() {
    let app = server(OrgCreation::Anyone).await;
    let (alice, bob) = (token_for(&app, "alice").await, token_for(&app, "bob").await);
    create_org(&app, &alice, "acme").await;
    join(&app, &alice, "acme", "bob", &bob, "member").await;

    let r = call(
        &app,
        &alice,
        "PATCH",
        "/v1/orgs/acme/members/alice",
        Some(json!({"role": "member"})),
    )
    .await;
    assert_eq!(code(&r), (409, "last_org_owner".into()));
    let r = call(&app, &alice, "DELETE", "/v1/orgs/acme/members/alice", None).await;
    assert_eq!(code(&r), (409, "last_org_owner".into()));
    let r = call(&app, &bob, "DELETE", "/v1/orgs/acme/members/bob", None).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "a member may leave");
    assert_eq!(members(&app, &alice, "acme").await.len(), 1);
}

#[tokio::test]
async fn my_orgs_lists_the_callers_organizations_with_their_role() {
    let app = server(OrgCreation::Anyone).await;
    let (alice, bob) = (token_for(&app, "alice").await, token_for(&app, "bob").await);
    create_org(&app, &alice, "acme").await;
    create_org(&app, &bob, "beta").await;
    join(&app, &bob, "beta", "alice", &alice, "member").await;

    let r = call(&app, &alice, "GET", "/v1/me/orgs", None).await;
    assert_eq!(r.status, StatusCode::OK);
    let orgs: Vec<_> = r
        .json::<Vec<api::OrgInfo>>()
        .into_iter()
        .map(|o| (o.name, o.role.unwrap()))
        .collect();
    assert_eq!(
        orgs,
        [
            ("acme".to_string(), "owner".to_string()),
            ("beta".to_string(), "member".to_string())
        ]
    );
    let r = call(&app, "nobody", "GET", "/v1/me/orgs", None).await;
    assert!(r.json::<Vec<api::OrgInfo>>().is_empty());
}

#[tokio::test]
async fn an_organization_lookup_shows_the_role_to_a_full_scope_caller_only() {
    let app = server(OrgCreation::Anyone).await;
    let (alice, bob) = (token_for(&app, "alice").await, token_for(&app, "bob").await);
    create_org(&app, &alice, "acme").await;
    join(&app, &alice, "acme", "bob", &bob, "member").await;
    call(
        &app,
        &alice,
        "POST",
        "/v1/repos",
        Some(json!({"starter_policy": false, "name": "own"})),
    )
    .await;
    let limited = call(
        &app,
        &alice,
        "POST",
        "/v1/tokens",
        Some(cred::token_body("t", ["alice/own"], ["read"])),
    )
    .await
    .json::<api::CreatedToken>()
    .token;

    let role = |r: Reply| {
        assert_eq!(r.status, StatusCode::OK);
        r.json::<api::OrgInfo>().role
    };
    let get = |who: String| {
        let app = app.clone();
        async move { call(&app, &who, "GET", "/v1/orgs/acme", None).await }
    };
    assert_eq!(role(get(alice.clone()).await).as_deref(), Some("owner"));
    assert_eq!(role(get(bob).await).as_deref(), Some("member"));
    let r = get(limited).await;
    assert_eq!(r.status, StatusCode::OK);
    let info = r.json::<api::OrgInfo>();
    assert_eq!(info.name, "acme");
    assert_eq!(info.role, None);
}

#[tokio::test]
async fn removal_drops_direct_grants_and_direct_grants_need_membership() {
    let app = server(OrgCreation::Anyone).await;
    let (alice, bob) = (token_for(&app, "alice").await, token_for(&app, "bob").await);
    token_for(&app, "carol").await;
    create_org(&app, &alice, "acme").await;
    call(
        &app,
        &alice,
        "POST",
        "/v1/repos",
        Some(json!({"starter_policy": false, "owner": "acme", "name": "game"})),
    )
    .await;
    join(&app, &alice, "acme", "bob", &bob, "member").await;

    let r = call(&app, &bob, "GET", "/v1/repos/acme/game/me", None).await;
    assert_eq!(
        r.status,
        StatusCode::NOT_FOUND,
        "the member role grants no access"
    );

    let r = call(
        &app,
        &alice,
        "PUT",
        "/v1/repos/acme/game/members/carol",
        Some(json!({"role": "reader"})),
    )
    .await;
    assert_eq!(code(&r), (409, "user_not_org_member".into()));
    let r = call(
        &app,
        &alice,
        "POST",
        "/v1/repos/acme/game/users",
        Some(json!({"username": "dave", "password": PASSWORD, "role": "reader"})),
    )
    .await;
    assert_eq!(code(&r), (409, "user_not_org_member".into()));
    let r = call(
        &app,
        &alice,
        "POST",
        "/v1/repos/acme/game/invites",
        Some(json!({"role": "reader", "hours": 1})),
    )
    .await;
    assert_eq!(code(&r), (400, "invalid_invite".into()));

    let r = call(
        &app,
        &alice,
        "PUT",
        "/v1/repos/acme/game/members/bob",
        Some(json!({"role": "writer"})),
    )
    .await;
    assert!(r.status.is_success(), "{:?}", r.status);
    let r = call(&app, &bob, "GET", "/v1/repos/acme/game/me", None).await;
    assert_eq!(r.status, StatusCode::OK);

    let r = call(&app, &alice, "DELETE", "/v1/orgs/acme/members/bob", None).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = call(&app, &bob, "GET", "/v1/repos/acme/game/me", None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_organization_being_deleted_refuses_new_repositories_and_a_second_delete() {
    let (app, _, store) = server_with_store(OrgCreation::Anyone).await;
    create_org(&app, "alice", "acme").await;
    let now = chrono::Utc::now();
    let mark = store
        .mark_org_deleting(
            &UserId::new("acme"),
            now,
            now - chrono::Duration::seconds(60),
        )
        .await
        .unwrap();
    assert_eq!(mark, OrgDeleteMark::Set);

    let r = call(
        &app,
        "alice",
        "POST",
        "/v1/repos",
        Some(json!({"starter_policy": false, "owner": "acme", "name": "game"})),
    )
    .await;
    assert_eq!(
        (r.status, r.code().as_str()),
        (StatusCode::CONFLICT, "org_deleting")
    );
    let r = call(&app, "alice", "DELETE", "/v1/orgs/acme", None).await;
    assert_eq!(
        (r.status, r.code().as_str()),
        (StatusCode::CONFLICT, "org_deleting")
    );

    store
        .clear_org_deleting(&UserId::new("acme"))
        .await
        .unwrap();
    let r = call(
        &app,
        "alice",
        "POST",
        "/v1/repos",
        Some(json!({"starter_policy": false, "owner": "acme", "name": "game"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::CREATED);
}

async fn create_in_acme(app: &Router, who: &str, name: &str, visibility: &str) -> Reply {
    let body = json!({"owner": "acme", "name": name, "visibility": visibility});
    call(app, who, "POST", "/v1/repos", Some(body)).await
}

#[tokio::test]
async fn the_organization_read_only_default_is_owner_only_and_reaches_its_repositories() {
    let app = server(OrgCreation::Anyone).await;
    let (alice, bob) = (token_for(&app, "alice").await, token_for(&app, "bob").await);
    create_org(&app, &alice, "acme").await;
    join(&app, &alice, "acme", "bob", &bob, "member").await;
    let settings = "/v1/orgs/acme/settings";
    let repo_info = |name: &'static str| {
        let (app, alice) = (app.clone(), alice.clone());
        async move {
            call(&app, &alice, "GET", &format!("/v1/repos/acme/{name}"), None)
                .await
                .json::<api::RepoInfo>()
        }
    };

    let r = call(&app, &alice, "GET", settings, None).await;
    assert_eq!(r.json::<api::OrgSettingsInfo>().exclusive_read_only, None);
    for method in ["GET", "PUT"] {
        let r = call(&app, &bob, method, settings, Some(json!({}))).await;
        assert_eq!(code(&r), (403, "not_org_owner".into()), "{method}");
    }
    let r = call(&app, &alice, "GET", "/v1/orgs/nope/settings", None).await;
    assert_eq!(code(&r), (404, "org_not_found".into()));

    assert_eq!(
        create_in_acme(&app, &alice, "game", "private").await.status,
        StatusCode::CREATED
    );
    let info = repo_info("game").await;
    assert_eq!(
        (info.exclusive_read_only, info.exclusive_read_only_source),
        (true, api::ReadOnlySource::Default)
    );

    let r = call(
        &app,
        &alice,
        "PUT",
        settings,
        Some(json!({"exclusive_read_only": false})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(
        r.json::<api::OrgSettingsInfo>().exclusive_read_only,
        Some(false)
    );
    let info = repo_info("game").await;
    assert_eq!(
        (info.exclusive_read_only, info.exclusive_read_only_source),
        (false, api::ReadOnlySource::Organization),
        "an existing repository follows the organization's setting"
    );

    let r = call(&app, &alice, "PUT", settings, Some(json!({}))).await;
    assert_eq!(r.json::<api::OrgSettingsInfo>().exclusive_read_only, None);
    assert!(repo_info("game").await.exclusive_read_only, "cleared");
}

#[tokio::test]
async fn a_base_role_reaches_every_member_and_the_organization_default_seeds_new_repositories() {
    let app = server(OrgCreation::Anyone).await;
    let (alice, bob, carol) = (
        token_for(&app, "alice").await,
        token_for(&app, "bob").await,
        token_for(&app, "carol").await,
    );
    create_org(&app, &alice, "acme").await;
    join(&app, &alice, "acme", "bob", &bob, "member").await;
    assert_eq!(
        create_in_acme(&app, &alice, "game", "private").await.status,
        StatusCode::CREATED
    );
    let base = "/v1/repos/acme/game/base-role";
    let role_of = |who: &str, repo: &'static str| {
        let (app, who) = (app.clone(), who.to_string());
        async move {
            let r = call(&app, &who, "GET", &format!("/v1/repos/acme/{repo}"), None).await;
            (r.status == StatusCode::OK).then(|| r.json::<api::RepoInfo>().role)
        }
    };

    let r = call(&app, &alice, "GET", base, None).await;
    assert_eq!(r.json::<api::RepoBaseRole>().role, None);
    assert_eq!(role_of(&bob, "game").await, None, "no base role, no access");

    let r = call(&app, &alice, "PUT", base, Some(json!({"role": "writer"}))).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(
        r.json::<api::RepoBaseRole>().role.as_deref(),
        Some("writer")
    );
    assert_eq!(
        role_of(&bob, "game").await,
        Some(Some("writer".into())),
        "a member holds the base role"
    );
    assert_eq!(role_of(&carol, "game").await, None, "an outsider does not");
    let r = call(&app, &alice, "GET", "/v1/repos/acme/game/members", None).await;
    let rows: Vec<_> = r
        .json::<api::MemberPage>()
        .members
        .into_iter()
        .map(|m| (m.user, m.role, m.source))
        .collect();
    assert_eq!(
        rows,
        [
            ("alice".into(), "admin".into(), "org_owner".into()),
            ("bob".into(), "writer".into(), "base".into()),
        ]
    );
    let r = call(&app, &bob, "PUT", base, Some(json!({"role": null}))).await;
    assert_eq!(
        code(&r),
        (403, "forbidden".into()),
        "a writer cannot manage access"
    );
    let r = call(&app, &alice, "PUT", base, Some(json!({"role": "owner"}))).await;
    assert_eq!(code(&r), (400, "invalid_request".into()));
    let r = call(
        &app,
        &alice,
        "POST",
        "/v1/repos",
        Some(json!({"owner": "alice", "name": "solo"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::CREATED);
    let r = call(
        &app,
        &alice,
        "PUT",
        "/v1/repos/alice/solo/base-role",
        Some(json!({"role": "reader"})),
    )
    .await;
    assert_eq!(code(&r), (400, "not_org_repo".into()));

    let settings = "/v1/orgs/acme/settings";
    let r = call(
        &app,
        &alice,
        "PUT",
        settings,
        Some(json!({"base_role": "reader"})),
    )
    .await;
    assert_eq!(
        r.json::<api::OrgSettingsInfo>().base_role.as_deref(),
        Some("reader")
    );
    let r = call(
        &app,
        &alice,
        "PUT",
        settings,
        Some(json!({"base_role": "boss"})),
    )
    .await;
    assert_eq!(code(&r), (400, "invalid_request".into()));
    create_in_acme(&app, &alice, "tools", "private").await;
    assert_eq!(role_of(&bob, "tools").await, Some(Some("reader".into())));
    assert_eq!(
        role_of(&bob, "game").await,
        Some(Some("writer".into())),
        "an existing repository keeps its own"
    );

    let r = call(&app, &alice, "PUT", base, Some(json!({}))).await;
    assert_eq!(r.json::<api::RepoBaseRole>().role, None);
    assert_eq!(role_of(&bob, "game").await, None, "removed");
    let r = call(&app, &bob, "GET", "/v1/repos", None).await;
    let names: Vec<_> = r
        .json::<api::RepoPage>()
        .repos
        .into_iter()
        .map(|i| i.name)
        .collect();
    assert_eq!(names, ["tools"], "the list follows the base role");
}

#[tokio::test]
async fn the_repository_creation_policy_is_read_changed_and_applied_through_the_api() {
    let app = server(OrgCreation::Anyone).await;
    let (alice, bob, carol) = (
        token_for(&app, "alice").await,
        token_for(&app, "bob").await,
        token_for(&app, "carol").await,
    );
    create_org(&app, &alice, "acme").await;
    for (user, token) in [("bob", &bob), ("carol", &carol)] {
        join(&app, &alice, "acme", user, token, "member").await;
    }
    let policy = "/v1/orgs/acme/repo-policy";
    let rule = |tail: &str| format!("{policy}/rules/{tail}");

    let r = call(&app, &alice, "GET", policy, None).await;
    let info = r.json::<api::RepoPolicyInfo>();
    assert_eq!(
        (info.member_creation.as_str(), info.rules.len()),
        ("none", 0)
    );
    let r = call(&app, &bob, "GET", policy, None).await;
    assert_eq!(code(&r), (403, "not_org_owner".into()));
    let r = call(
        &app,
        &bob,
        "PUT",
        policy,
        Some(json!({"member_creation": "both"})),
    )
    .await;
    assert_eq!(code(&r), (403, "not_org_owner".into()));
    let r = call(
        &app,
        &alice,
        "PUT",
        policy,
        Some(json!({"member_creation": "all"})),
    )
    .await;
    assert_eq!(code(&r), (400, "invalid_request".into()));

    let r = create_in_acme(&app, &bob, "one", "private").await;
    assert_eq!(code(&r), (403, "repo_create_forbidden".into()));
    assert!(r.json::<api::ErrorBody>().message.contains("private"));

    let r = call(
        &app,
        &alice,
        "PUT",
        policy,
        Some(json!({"member_creation": "private"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json::<api::RepoPolicyInfo>().member_creation, "private");
    assert_eq!(
        create_in_acme(&app, &bob, "one", "private").await.status,
        StatusCode::CREATED
    );
    let r = create_in_acme(&app, &bob, "two", "public").await;
    assert_eq!(code(&r), (403, "repo_create_forbidden".into()));
    let r = call(&app, &bob, "GET", "/v1/repos/acme/one", None).await;
    assert_eq!(r.json::<api::RepoInfo>().role.as_deref(), Some("admin"));

    let r = call(
        &app,
        &alice,
        "PUT",
        &rule("allow/user/carol"),
        Some(json!({"scope": "both"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    let info = r.json::<api::CreationRuleInfo>();
    assert_eq!(
        (
            info.effect.as_str(),
            info.kind.as_str(),
            info.subject.as_str(),
            info.scope.as_str()
        ),
        ("allow", "user", "carol", "both")
    );
    assert_eq!(
        create_in_acme(&app, &carol, "three", "public").await.status,
        StatusCode::CREATED
    );
    let r = call(
        &app,
        &alice,
        "PUT",
        &rule("deny/role/member"),
        Some(json!({"scope": "public"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(
        code(&create_in_acme(&app, &carol, "four", "public").await),
        (403, "repo_create_forbidden".into())
    );
    assert_eq!(
        create_in_acme(&app, &carol, "four", "private").await.status,
        StatusCode::CREATED
    );

    let r = call(
        &app,
        &alice,
        "PUT",
        &rule("deny/role/owner"),
        Some(json!({"scope": "both"})),
    )
    .await;
    assert_eq!(code(&r), (400, "invalid_request".into()));
    let r = call(
        &app,
        &alice,
        "PUT",
        &rule("allow/team/nope"),
        Some(json!({"scope": "both"})),
    )
    .await;
    assert_eq!(code(&r), (404, "team_not_found".into()));
    let r = call(
        &app,
        &alice,
        "PUT",
        &rule("allow/user/zed"),
        Some(json!({"scope": "both"})),
    )
    .await;
    assert_eq!(code(&r), (409, "user_not_org_member".into()));
    let r = call(
        &app,
        &alice,
        "PUT",
        &rule("allow/group/x"),
        Some(json!({"scope": "both"})),
    )
    .await;
    assert_eq!(code(&r), (400, "invalid_request".into()));
    let r = call(
        &app,
        &alice,
        "PUT",
        &rule("permit/user/carol"),
        Some(json!({"scope": "both"})),
    )
    .await;
    assert_eq!(code(&r), (400, "invalid_request".into()));
    let r = call(
        &app,
        &alice,
        "PUT",
        &rule("allow/user/carol"),
        Some(json!({"scope": "some"})),
    )
    .await;
    assert_eq!(code(&r), (400, "invalid_request".into()));
    let r = call(
        &app,
        &bob,
        "PUT",
        &rule("allow/user/bob"),
        Some(json!({"scope": "both"})),
    )
    .await;
    assert_eq!(code(&r), (403, "not_org_owner".into()));

    let r = call(&app, &alice, "GET", policy, None).await;
    let info = r.json::<api::RepoPolicyInfo>();
    let listed: Vec<_> = info
        .rules
        .iter()
        .map(|r| format!("{} {} {} {}", r.effect, r.kind, r.subject, r.scope))
        .collect();
    assert_eq!(listed, ["deny role member public", "allow user carol both"]);

    let r = call(&app, &alice, "DELETE", &rule("allow/user/carol"), None).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = call(&app, &alice, "DELETE", &rule("allow/user/carol"), None).await;
    assert_eq!(code(&r), (404, "creation_rule_not_found".into()));
    let r = call(&app, &bob, "DELETE", &rule("deny/role/member"), None).await;
    assert_eq!(code(&r), (403, "not_org_owner".into()));

    let r = call(&app, &alice, "GET", "/v1/orgs/acme/audit", None).await;
    let actions: Vec<_> = r
        .json::<api::AuditPage>()
        .entries
        .into_iter()
        .map(|e| e.action)
        .take(5)
        .collect();
    assert_eq!(
        actions,
        [
            "repo_creation_rule_removed",
            "repo_creation_rule_set",
            "repo_creation_rule_set",
            "repo_creation_policy_changed",
            "org_invitation_accepted"
        ]
    );
}

#[tokio::test]
async fn invitations_are_listed_declined_and_cancelled() {
    let app = server(OrgCreation::Anyone).await;
    let (alice, bob, carol) = (
        token_for(&app, "alice").await,
        token_for(&app, "bob").await,
        token_for(&app, "carol").await,
    );
    create_org(&app, &alice, "acme").await;
    create_org(&app, &alice, "beta").await;
    for org in ["beta", "acme"] {
        let url = format!("/v1/orgs/{org}/members");
        let r = call(&app, &alice, "POST", &url, Some(json!({"user": "bob"}))).await;
        assert_eq!(r.status, StatusCode::ACCEPTED);
    }
    call(
        &app,
        &alice,
        "POST",
        "/v1/orgs/acme/members",
        Some(json!({"user": "carol", "role": "owner"})),
    )
    .await;

    let r = call(&app, &bob, "GET", "/v1/me/invitations", None).await;
    let mine = r.json::<Vec<api::OrgInvitation>>();
    let names: Vec<_> = mine
        .iter()
        .map(|i| (i.org.as_str(), i.role.as_str()))
        .collect();
    assert_eq!(names, [("acme", "member"), ("beta", "member")]);
    assert_eq!(mine[0].invited_by, "alice");
    assert!(mine[0].expires_at > mine[0].created_at);

    let url = "/v1/orgs/acme/invitations";
    let r = call(&app, &bob, "GET", url, None).await;
    assert_eq!(code(&r), (403, "not_org_owner".into()));
    let r = call(&app, &alice, "GET", url, None).await;
    let users: Vec<_> = r
        .json::<Vec<api::OrgInvitation>>()
        .into_iter()
        .map(|i| i.user)
        .collect();
    assert_eq!(users, ["bob", "carol"]);

    let r = call(&app, &bob, "POST", "/v1/me/invitations/beta/decline", None).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = call(&app, &bob, "POST", "/v1/me/invitations/beta/decline", None).await;
    assert_eq!(code(&r), (404, "org_invitation_not_found".into()));
    let r = call(&app, &bob, "POST", "/v1/me/invitations/beta/accept", None).await;
    assert_eq!(code(&r), (404, "org_invitation_not_found".into()));
    let r = call(&app, &bob, "POST", "/v1/me/invitations/nope/accept", None).await;
    assert_eq!(code(&r), (404, "org_not_found".into()));

    let r = call(&app, &bob, "DELETE", &format!("{url}/carol"), None).await;
    assert_eq!(code(&r), (403, "not_org_owner".into()));
    let r = call(&app, &alice, "DELETE", &format!("{url}/carol"), None).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = call(&app, &alice, "DELETE", &format!("{url}/carol"), None).await;
    assert_eq!(code(&r), (404, "org_invitation_not_found".into()));
    let r = call(&app, &carol, "POST", "/v1/me/invitations/acme/accept", None).await;
    assert_eq!(code(&r), (404, "org_invitation_not_found".into()));

    let r = call(&app, &alice, "GET", "/v1/orgs/acme/audit", None).await;
    let actions: Vec<_> = r
        .json::<api::AuditPage>()
        .entries
        .into_iter()
        .map(|e| e.action)
        .collect();
    assert_eq!(
        actions,
        [
            "org_invitation_cancelled",
            "org_member_invited",
            "org_member_invited",
            "org_created"
        ]
    );
    let r = call(&app, &alice, "GET", "/v1/orgs/beta/audit", None).await;
    let actions: Vec<_> = r
        .json::<api::AuditPage>()
        .entries
        .into_iter()
        .map(|e| e.action)
        .collect();
    assert_eq!(
        actions,
        [
            "org_invitation_declined",
            "org_member_invited",
            "org_created"
        ]
    );
}

#[tokio::test]
async fn direct_add_is_open_to_administrators_only_in_direct_mode() {
    let (app, _, _) = server_with_mode(OrgCreation::Anyone, pyn_core::OrgMemberAdd::Direct).await;
    let (alice, _bob) = (token_for(&app, "alice").await, token_for(&app, "bob").await);
    create_org(&app, &alice, "acme").await;
    create_org(&app, "root", "ops").await;

    let r = call(
        &app,
        &alice,
        "POST",
        "/v1/orgs/acme/members",
        Some(json!({"user": "bob"})),
    )
    .await;
    assert_eq!(
        r.status,
        StatusCode::ACCEPTED,
        "an owner who is no administrator still invites"
    );

    let r = call(
        &app,
        "root",
        "POST",
        "/v1/orgs/ops/members",
        Some(json!({"user": "bob"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::CREATED);
    let added = r.json::<api::OrgMember>();
    assert_eq!(
        (added.user.as_str(), added.role.as_str()),
        ("bob", "member")
    );
    assert_eq!(members(&app, "root", "ops").await.len(), 2);
}

#[tokio::test]
async fn owner_names_are_url_forms_in_bodies_and_paths() {
    let app = server(OrgCreation::Anyone).await;
    let r = create_org(&app, "alice", "Test Studio").await;
    assert_eq!(r.status, StatusCode::CREATED);
    assert_eq!(r.json::<api::OrgInfo>().name, "test-studio");

    for typed in ["test-studio", "TeSt-StuDiO", "Test%20Studio", "TEST-STUDIO"] {
        let r = call(&app, "alice", "GET", &format!("/v1/orgs/{typed}"), None).await;
        assert_eq!(r.status, StatusCode::OK, "{typed}");
        assert_eq!(r.json::<api::OrgInfo>().name, "test-studio", "{typed}");
    }
    let r = call(&app, "alice", "GET", "/v1/orgs/Test%20Studio/profile", None).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(
        r.json::<api::OrgProfile>().display_name.as_deref(),
        Some("Test Studio")
    );

    for typed in ["test studio", "TeSt-StuDiO", "alice ", "ALICE"] {
        let r = create_org(&app, "bob", typed).await;
        assert_eq!(
            (r.status, r.code().as_str()),
            (StatusCode::CONFLICT, "user_exists"),
            "{typed}"
        );
    }
    let r = create_org(&app, "bob", " Admin ").await;
    assert_eq!(
        (r.status, r.code().as_str()),
        (StatusCode::BAD_REQUEST, "reserved_name")
    );

    let r = call(
        &app,
        "root",
        "POST",
        "/v1/register",
        Some(json!({"username": "Test Studio", "password": PASSWORD})),
    )
    .await;
    assert_eq!(
        (r.status, r.code().as_str()),
        (StatusCode::CONFLICT, "user_exists")
    );
    let r = call(
        &app,
        "root",
        "POST",
        "/v1/register",
        Some(json!({"username": "Carol Jones", "password": PASSWORD})),
    )
    .await;
    assert_eq!(r.status, StatusCode::CREATED);
    assert_eq!(r.json::<api::Registered>().user, "carol-jones");
}

/// `owner/name role` of each entry (`-` for a null role) and the next cursor.
async fn listing(app: &Router, who: &str, query: &str) -> (Vec<String>, Option<String>) {
    let r = call(app, who, "GET", &format!("/v1/repos?{query}"), None).await;
    assert_eq!(r.status, StatusCode::OK, "{query}: {}", r.code());
    let page = r.json::<api::RepoPage>();
    let entries = page
        .repos
        .into_iter()
        .map(|r| {
            let role = r.role.unwrap_or_else(|| "-".into());
            format!("{}/{} {role}", r.owner, r.name)
        })
        .collect();
    (entries, page.next_after)
}

/// acme owns public `a-open` and `c-open` and private `b-closed` and `d-closed`; alice is its owner, bob a member
/// without a role in any of them, carol has nothing to do with it.
async fn acme_world() -> (Router, String, String, String) {
    let app = server(OrgCreation::Anyone).await;
    let (alice, bob, carol) = (
        token_for(&app, "alice").await,
        token_for(&app, "bob").await,
        token_for(&app, "carol").await,
    );
    assert_eq!(
        create_org(&app, &alice, "acme").await.status,
        StatusCode::CREATED
    );
    join(&app, &alice, "acme", "bob", &bob, "member").await;
    for (name, visibility) in [
        ("a-open", "public"),
        ("b-closed", "private"),
        ("c-open", "public"),
        ("d-closed", "private"),
    ] {
        let req = json!({"owner": "acme", "name": name, "visibility": visibility});
        let r = call(&app, &alice, "POST", "/v1/repos", Some(req)).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.code());
    }
    (app, alice, bob, carol)
}

#[tokio::test]
async fn an_owners_listing_can_include_the_public_repositories_the_caller_has_no_role_in() {
    let (app, alice, bob, carol) = acme_world().await;
    let public = ["acme/a-open -", "acme/c-open -"];
    for who in [&bob, &carol] {
        assert!(listing(&app, who, "owner=acme").await.0.is_empty());
        assert_eq!(
            listing(&app, who, "owner=acme&include=public").await.0,
            public
        );
        assert_eq!(
            listing(&app, who, "owner=ACME&include=public").await.0,
            public
        );
    }
    let all = [
        "acme/a-open admin",
        "acme/b-closed admin",
        "acme/c-open admin",
        "acme/d-closed admin",
    ];
    assert_eq!(listing(&app, &alice, "owner=acme").await.0, all);
    assert_eq!(
        listing(&app, &alice, "owner=acme&include=public").await.0,
        all
    );

    let grant = json!({"role": "reader"});
    let r = call(
        &app,
        &alice,
        "PUT",
        "/v1/repos/acme/d-closed/members/bob",
        Some(grant),
    )
    .await;
    assert!(r.status.is_success(), "{}", r.code());
    let mixed = ["acme/a-open -", "acme/c-open -", "acme/d-closed reader"];
    assert_eq!(
        listing(&app, &bob, "owner=acme&include=public").await.0,
        mixed
    );
    assert_eq!(
        listing(&app, &bob, "owner=acme").await.0,
        ["acme/d-closed reader"]
    );

    let (first, next) = listing(&app, &bob, "owner=acme&include=public&limit=2").await;
    assert_eq!(first, ["acme/a-open -", "acme/c-open -"]);
    assert_eq!(next.as_deref(), Some("acme/c-open"));
    let (rest, next) = listing(
        &app,
        &bob,
        "owner=acme&include=public&limit=2&after=acme/c-open",
    )
    .await;
    assert_eq!(
        (rest, next),
        (vec!["acme/d-closed reader".to_string()], None)
    );
    let (_, next) = listing(&app, &carol, "owner=acme&include=public&limit=2").await;
    assert_eq!(next, None, "hidden repositories do not leave an empty page");

    assert!(
        listing(&app, &carol, "owner=nobody&include=public")
            .await
            .0
            .is_empty()
    );
}

#[tokio::test]
async fn an_owners_listing_with_public_repositories_gives_a_token_no_more_than_it_reaches() {
    let (app, alice, _, _) = acme_world().await;
    let mine = json!({"name": "mine"});
    let r = call(&app, &alice, "POST", "/v1/repos", Some(mine)).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.code());
    let token = |owner: &str, access: serde_json::Value, permissions: serde_json::Value| {
        let (app, alice) = (app.clone(), alice.clone());
        let req = json!({"name": "t", "owner": owner, "repository_access": access, "permissions": permissions});
        async move {
            let r = call(&app, &alice, "POST", "/v1/tokens", Some(req)).await;
            assert!(r.status.is_success(), "{}", r.code());
            r.json::<api::CreatedToken>().token
        }
    };
    let read = json!([{"resource": "contents", "level": "read"}]);

    let selected = token(
        "acme",
        json!({"mode": "selected", "repos": ["acme/b-closed"]}),
        read.clone(),
    )
    .await;
    let found = listing(&app, &selected, "owner=acme&include=public")
        .await
        .0;
    assert_eq!(
        found,
        ["acme/a-open -", "acme/b-closed admin", "acme/c-open -"]
    );

    let public_only = token("alice", json!({"mode": "public"}), json!([])).await;
    let own = token("alice", json!({"mode": "all"}), read).await;
    for who in [&public_only, &own] {
        let found = listing(&app, who, "owner=acme&include=public").await.0;
        assert_eq!(found, ["acme/a-open -", "acme/c-open -"]);
    }
}

#[tokio::test]
async fn including_public_repositories_needs_an_owner_a_known_value_and_a_credential() {
    let (app, alice, _, _) = acme_world().await;
    for query in [
        "include=public",
        "owner=acme&include=private",
        "owner=acme&include=",
    ] {
        let r = call(&app, &alice, "GET", &format!("/v1/repos?{query}"), None).await;
        assert_eq!(code(&r), (400, "invalid_request".to_string()), "{query}");
    }
    let r = call(
        &app,
        &alice,
        "GET",
        "/v1/repos?owner=acme&include=public&after=junk",
        None,
    )
    .await;
    assert_eq!(code(&r), (400, "invalid_request".to_string()));
    let r = call(&app, "", "GET", "/v1/repos?owner=acme&include=public", None).await;
    assert_eq!(code(&r), (401, "unauthenticated".to_string()));
}

#[tokio::test]
async fn a_disabled_owners_public_repositories_stay_listed_and_private_ones_stay_hidden() {
    let app = server(OrgCreation::Anyone).await;
    let (alice, bob) = (token_for(&app, "alice").await, token_for(&app, "bob").await);
    for (name, visibility) in [("open", "public"), ("closed", "private")] {
        let req = json!({"name": name, "visibility": visibility});
        let r = call(&app, &alice, "POST", "/v1/repos", Some(req)).await;
        assert_eq!(r.status, StatusCode::CREATED, "{}", r.code());
    }
    let uri = "/v1/admin/users/alice/disable";
    let r = call(&app, "root", "POST", uri, Some(json!({}))).await;
    assert!(r.status.is_success(), "{}", r.code());
    assert_eq!(
        listing(&app, &bob, "owner=alice&include=public").await.0,
        ["alice/open -"]
    );
}
