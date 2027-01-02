//! Tenant isolation and forged claims (#687), each case on the in-memory and the PostgreSQL stores.

use crate::cred;
use crate::reach::{QuickPasswords, body_for, fill, headers_for, is_lfs, keyed, raw_session};
use cred::{Cred, WithCred};
use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use http_body_util::BodyExt;
use pyn_core::memory::{
    MemoryAccessStore, MemoryAuditStore, MemoryMetadataStore, MemoryObjectStore, MemoryWebhookStore,
};
use pyn_core::{
    AccessConfig, AccessService, AccessStore, AuditStore, AuthProvider, ManualClock, MetadataStore,
    RegistrationMode, Repositories, Rules, UserId, WebhookStore,
};
use pyn_postgres::{PgMetadataStore, TimeSource};
use pyn_server::auth::{BearerAuth, DevHeaderAuth};
use pyn_server::{AppState, Reach, declarations, openapi, router};
use serde_json::{Value, json};
use tower::ServiceExt;

mod direct;
mod forged;
mod limits;
mod orgs;
mod unauthorized;

/// `memory` and (ignored without a database) `postgres` tests of an async case taking a `Backend`.
macro_rules! on_both_stores {
    ($name:ident) => {
        mod $name {
            use crate::isolation::Backend;

            #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
            async fn memory() {
                super::$name(Backend::Memory).await;
            }

            #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
            #[ignore = "needs PYN_DATABASE_URL"]
            async fn postgres() {
                super::$name(Backend::Postgres).await;
            }
        }
    };
}
use on_both_stores;

const PASSWORD: &str = "correct horse battery";

#[derive(Clone, Copy)]
pub(crate) enum Backend {
    Memory,
    Postgres,
}

pub(crate) struct Env {
    pub(crate) app: Router,
    pub(crate) access: Arc<AccessService>,
    pub(crate) clock: Arc<ManualClock>,
}

struct Stores {
    meta: Arc<dyn MetadataStore>,
    access: Arc<dyn AccessStore>,
    audit: Arc<dyn AuditStore>,
    webhooks: Arc<dyn WebhookStore>,
}

async fn stores(backend: Backend) -> Stores {
    match backend {
        Backend::Memory => Stores {
            meta: Arc::new(MemoryMetadataStore::new()),
            access: Arc::new(MemoryAccessStore::new()),
            audit: Arc::new(MemoryAuditStore::new()),
            webhooks: Arc::new(MemoryWebhookStore::new()),
        },
        Backend::Postgres => {
            let url = std::env::var("PYN_DATABASE_URL").expect("PYN_DATABASE_URL must be set");
            let store = Arc::new(
                PgMetadataStore::connect_in_scratch_schema(&url)
                    .await
                    .unwrap()
                    .with_time_source(TimeSource::Caller),
            );
            Stores {
                meta: store.clone(),
                access: store.clone(),
                audit: store.clone(),
                webhooks: store,
            }
        }
    }
}

/// A private server with open registration; `dev_auth` turns the development identity on.
pub(crate) async fn env(backend: Backend, dev_auth: bool) -> Env {
    let s = stores(backend).await;
    let clock = Arc::new(ManualClock::new(chrono::Utc::now()));
    let objects = Arc::new(pyn_core::ChunkedBackend::new(Arc::new(
        MemoryObjectStore::new(),
    )));
    let access = Arc::new(
        AccessService::new(
            s.access,
            clock.clone(),
            Arc::new(pyn_core::MemoryLimitEvents::new()),
        )
        .with_webhooks(s.webhooks, keyed())
        .with_config(AccessConfig {
            registration: RegistrationMode::Open,
            require_email_verification: false,
            ..AccessConfig::default()
        })
        .with_passwords(Arc::new(QuickPasswords))
        .with_registry(s.meta.clone())
        .with_objects(objects.clone())
        .with_account_audit(s.audit.clone())
        .with_audit(s.audit.clone()),
    );
    let repos = Arc::new(Repositories::new(
        s.meta,
        objects.clone(),
        s.audit,
        access.clone(),
        clock.clone(),
        Rules::from_toml("[meta]\ndefault = \"shared\"\n[exclusive]\npaths = [\"Content/\"]\n")
            .unwrap(),
    ));
    let app = router(AppState {
        repos,
        objects,
        access: access.clone(),
        auth: Arc::new(BearerAuth {
            access: access.clone(),
        }),
        dev_auth: dev_auth.then(|| Arc::new(DevHeaderAuth) as Arc<dyn AuthProvider>),
        trusted_proxies: Default::default(),
        updates: None,
        storage: Default::default(),
        certificate: Default::default(),
        ready: Default::default(),
    });
    Env { app, access, clock }
}

pub(crate) struct Reply {
    pub(crate) status: StatusCode,
    pub(crate) body: Vec<u8>,
}

impl Reply {
    pub(crate) fn code(&self) -> String {
        self.value()["code"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }

    pub(crate) fn value(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_default()
    }

    pub(crate) fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub(crate) fn describe(&self) -> String {
        format!("{} {}", self.status, self.text())
    }
}

pub(crate) async fn call(
    app: &Router,
    cred: &Cred,
    method: &Method,
    uri: &str,
    body: Option<String>,
    extra: &[(&str, &str)],
) -> Reply {
    let mut b = Request::builder()
        .method(method.clone())
        .uri(uri)
        // Error bodies echo the request id; a fixed one keeps two answers comparable.
        .header("x-request-id", "same")
        .cred(cred);
    if !extra
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("content-type"))
    {
        b = b.header("content-type", "application/json");
    }
    for (k, v) in extra {
        b = b.header(*k, *v);
    }
    let r = app
        .clone()
        .oneshot(b.body(Body::from(body.unwrap_or_default())).unwrap())
        .await
        .unwrap();
    let (parts, body) = r.into_parts();
    Reply {
        status: parts.status,
        body: body.collect().await.unwrap().to_bytes().to_vec(),
    }
}

pub(crate) async fn get(app: &Router, cred: &Cred, uri: &str) -> Reply {
    call(app, cred, &Method::GET, uri, None, &[]).await
}

/// A JSON request that must answer 2xx.
pub(crate) async fn ok(app: &Router, cred: &Cred, method: Method, uri: &str, body: Value) -> Value {
    let body = (!body.is_null()).then(|| body.to_string());
    let r = call(app, cred, &method, uri, body, &[]).await;
    assert!(r.status.is_success(), "{method} {uri}: {}", r.describe());
    r.value()
}

pub(crate) struct Person {
    pub(crate) token: Cred,
    pub(crate) session: Cred,
}

pub(crate) async fn person(env: &Env, name: &str) -> Person {
    let body = json!({"username": name, "password": PASSWORD});
    ok(
        &env.app,
        &Cred::SignedOut,
        Method::POST,
        "/v1/register",
        body.clone(),
    )
    .await;
    let login = ok(
        &env.app,
        &Cred::SignedOut,
        Method::POST,
        "/v1/login",
        body.clone(),
    )
    .await;
    Person {
        token: Cred::token(login["token"].as_str().unwrap()),
        session: raw_session(&env.app, body.to_string()).await,
    }
}

/// The server administrator `root`.
pub(crate) async fn root(env: &Env) -> Person {
    let user = UserId::new("root");
    let token = env.access.admin_for_tests(&user).await.unwrap();
    let (cookie, csrf) = env.access.session_for_tests(&user).await.unwrap();
    Person {
        token: Cred::token(&token),
        session: Cred::session(&cookie, &csrf),
    }
}

pub(crate) async fn repo(env: &Env, who: &Cred, owner: &str, name: &str) {
    let body = json!({"owner": owner, "name": name, "starter_policy": false});
    ok(&env.app, who, Method::POST, "/v1/repos", body).await;
}

#[derive(Clone, Debug)]
pub(crate) struct Route {
    pub(crate) method: Method,
    pub(crate) path: &'static str,
    pub(crate) reach: Reach,
}

impl Route {
    pub(crate) fn label(&self) -> String {
        format!("{} {} ({})", self.method, self.path, self.reach.label())
    }

    /// Calls the route with `alice`, `game` and `acme` in its path and a body its handler parses.
    pub(crate) async fn call(&self, app: &Router, cred: &Cred) -> Reply {
        let mut uri = fill(self.path, "game");
        if self.path.ends_with("/verify") && self.method == Method::GET {
            uri.push_str("?path=a");
        }
        call(
            app,
            cred,
            &self.method,
            &uri,
            body_for(&self.method, self.path),
            &headers_for(self.path),
        )
        .await
    }
}

/// Every operation of the OpenAPI document, then the LFS routes it leaves out.
pub(crate) fn routes() -> Vec<Route> {
    let mut table: BTreeMap<(String, String), Route> = declarations()
        .into_iter()
        .map(|d| {
            let path = pyn_server::routes::openapi_path(d.path);
            let route = Route {
                method: d.method.clone(),
                path: d.path,
                reach: d.reach,
            };
            ((d.method.to_string(), path), route)
        })
        .collect();
    let spec = serde_json::to_value(openapi()).unwrap();
    let mut routes = Vec::new();
    for (path, item) in spec["paths"].as_object().unwrap() {
        for method in item.as_object().unwrap().keys() {
            let method = method.to_uppercase();
            routes.push(
                table
                    .remove(&(method.clone(), path.clone()))
                    .unwrap_or_else(|| panic!("{method} {path} has no declaration")),
            );
        }
    }
    routes.extend(table.into_values().filter(|r| is_lfs(r.path)));
    routes
}

pub(crate) fn assert_none(failures: &[String]) {
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
