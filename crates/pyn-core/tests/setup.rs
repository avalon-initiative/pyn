//! First-run setup: the token, the one-time administrator and the settings it records.

use std::sync::Arc;

use chrono::{TimeZone, Utc};
use pyn_core::memory::{MemoryAccessStore, MemoryAuditStore};
use pyn_core::{
    AccessConfig, AccessMode, AccessService, AccessStore, AccountId, AccountKind, AuditAction,
    AuditQuery, AuditScope, AuditStore, Credential, Identity, ManualClock, NewAccount, PynError,
    Registration, RegistrationMode, ServerSettings, SetupRequest, SignupStage, UserId,
};

const TOKEN: &str = "0123456789abcdef0123456789abcdef";
const PASSWORD: &str = "correct horse battery";

struct World {
    svc: AccessService,
    store: Arc<MemoryAccessStore>,
    audit: Arc<MemoryAuditStore>,
}

fn world() -> World {
    let store = Arc::new(MemoryAccessStore::new());
    let audit = Arc::new(MemoryAuditStore::new());
    let clock = Arc::new(ManualClock::new(
        Utc.with_ymd_and_hms(2026, 10, 8, 9, 0, 0).unwrap(),
    ));
    let svc = AccessService::new(
        store.clone(),
        clock,
        Arc::new(pyn_core::MemoryLimitEvents::new()),
    )
    .with_config(AccessConfig {
        registration: RegistrationMode::Closed,
        ..AccessConfig::default()
    })
    .with_audit(audit.clone())
    .with_setup_token(TOKEN)
    .unwrap();
    World { svc, store, audit }
}

fn request<'a>(token: &'a str, username: &'a str) -> SetupRequest<'a> {
    SetupRequest {
        token,
        username,
        password: PASSWORD,
        email: None,
        server_name: None,
        public_url: None,
        registration: RegistrationMode::Open,
        access_mode: None,
        client: Some("10.0.0.1"),
    }
}

#[tokio::test]
async fn a_fresh_server_is_uninitialised_and_reports_its_defaults() {
    let w = world();
    assert!(!w.svc.is_initialised().await.unwrap());
    let status = w.svc.setup_status().await.unwrap();
    assert!(!status.initialised && status.server_name.is_none());
    assert_eq!(status.registration, RegistrationMode::Closed);
}

#[tokio::test]
async fn without_a_setup_token_the_server_counts_as_initialised() {
    let svc = AccessService::new(
        Arc::new(MemoryAccessStore::new()),
        Arc::new(ManualClock::new(Utc::now())),
        Arc::new(pyn_core::MemoryLimitEvents::new()),
    );
    assert!(svc.is_initialised().await.unwrap());
    let err = svc
        .complete_setup(request(TOKEN, "root"))
        .await
        .unwrap_err();
    assert!(matches!(err, PynError::AlreadyInitialised));
}

#[tokio::test]
async fn setup_creates_the_administrator_and_applies_the_settings() {
    let w = world();
    let mut req = request(TOKEN, "root");
    req.email = Some("Root@Example.org");
    req.server_name = Some("  Studio  ");
    req.public_url = Some("https://pyn.example/");
    let user = w.svc.complete_setup(req).await.unwrap();
    assert_eq!(user, UserId::new("root"));

    assert!(w.svc.is_initialised().await.unwrap());
    assert!(!w.svc.setup_token_pending());
    let status = w.svc.setup_status().await.unwrap();
    assert_eq!(status.server_name.as_deref(), Some("Studio"));
    assert_eq!(status.public_url, "https://pyn.example");
    assert_eq!(status.registration, RegistrationMode::Open);
    assert_eq!(w.svc.registration_mode(), RegistrationMode::Open);

    let account = w.store.account(&user).await.unwrap().unwrap();
    assert!(account.is_admin);
    assert_eq!(account.email.as_deref(), Some("root@example.org"));
    let admin = Identity {
        user: user.clone(),
        credential: Credential::Unrestricted,
    };
    assert!(w.svc.is_server_admin(&admin).await.unwrap());
    let signed_in = w.svc.login("root", PASSWORD, None).await;
    assert!(
        signed_in.is_ok(),
        "the administrator signs in with the password"
    );
}

#[tokio::test]
async fn setup_can_never_run_again() {
    let w = world();
    w.svc.complete_setup(request(TOKEN, "root")).await.unwrap();
    let err = w
        .svc
        .complete_setup(request(TOKEN, "another"))
        .await
        .unwrap_err();
    assert!(matches!(err, PynError::AlreadyInitialised));
    assert!(
        w.store
            .account(&UserId::new("another"))
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn a_wrong_token_is_refused_and_creates_nothing() {
    let w = world();
    let err = w
        .svc
        .complete_setup(request("ffffffffffffffffffffffffffffffff", "root"))
        .await
        .unwrap_err();
    assert!(matches!(err, PynError::InvalidSetupToken));
    assert!(!w.svc.is_initialised().await.unwrap());
    assert!(
        w.store
            .account(&UserId::new("root"))
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn repeated_wrong_tokens_lock_the_client_out_even_with_the_right_one() {
    let w = world();
    for _ in 0..10 {
        let err = w
            .svc
            .complete_setup(request("nope", "root"))
            .await
            .unwrap_err();
        assert!(matches!(err, PynError::InvalidSetupToken));
    }
    let err = w
        .svc
        .complete_setup(request(TOKEN, "root"))
        .await
        .unwrap_err();
    assert!(matches!(err, PynError::TooManyAttempts { .. }));
    let mut elsewhere = request(TOKEN, "root");
    elsewhere.client = Some("10.0.0.2");
    w.svc.complete_setup(elsewhere).await.unwrap();
}

#[tokio::test]
async fn invalid_essentials_are_refused_without_spending_the_token() {
    let w = world();
    let mut weak = request(TOKEN, "root");
    weak.password = "short";
    assert!(matches!(
        w.svc.complete_setup(weak).await.unwrap_err(),
        PynError::InvalidRequest(_)
    ));
    let mut url = request(TOKEN, "root");
    url.public_url = Some("ftp://pyn.example");
    assert!(matches!(
        w.svc.complete_setup(url).await.unwrap_err(),
        PynError::InvalidRequest(_)
    ));
    let mut name = request(TOKEN, "root");
    let long = "x".repeat(101);
    name.server_name = Some(&long);
    assert!(matches!(
        w.svc.complete_setup(name).await.unwrap_err(),
        PynError::InvalidRequest(_)
    ));
    assert!(matches!(
        w.svc
            .complete_setup(request(TOKEN, "Not.Valid"))
            .await
            .unwrap_err(),
        PynError::InvalidRequest(_)
    ));
    assert!(!w.svc.is_initialised().await.unwrap());
    w.svc.complete_setup(request(TOKEN, "root")).await.unwrap();
}

#[tokio::test]
async fn the_chosen_registration_mode_replaces_the_configured_one() {
    let w = world();
    assert_eq!(w.svc.registration_mode(), RegistrationMode::Closed);
    let err = w
        .svc
        .register(Registration::new("carol", PASSWORD))
        .await
        .unwrap_err();
    assert!(matches!(err, PynError::RegistrationClosed));
    let mut open = request(TOKEN, "root");
    open.registration = RegistrationMode::Open;
    w.svc.complete_setup(open).await.unwrap();
    let up = w
        .svc
        .register(Registration::new("carol", PASSWORD).email("carol@example.org"))
        .await
        .unwrap();
    assert_eq!(up.user, UserId::new("carol"));
}

#[tokio::test]
async fn setup_is_recorded_in_the_server_audit_log() {
    let w = world();
    w.svc.complete_setup(request(TOKEN, "root")).await.unwrap();
    let events = w
        .audit
        .list(
            &AuditScope::Server,
            &AuditQuery {
                limit: 10,
                ..AuditQuery::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].action, AuditAction::ServerSetupCompleted);
    assert_eq!(events[0].actor, UserId::new("root"));
    assert!(!events[0].detail.contains(PASSWORD) && !events[0].detail.contains(TOKEN));
}

#[tokio::test]
async fn a_restarted_server_reads_setup_from_the_store() {
    let w = world();
    w.svc.complete_setup(request(TOKEN, "root")).await.unwrap();
    let restarted = AccessService::new(
        w.store.clone(),
        Arc::new(ManualClock::new(Utc::now())),
        Arc::new(pyn_core::MemoryLimitEvents::new()),
    )
    .with_setup_token("another-token-of-enough-length")
    .unwrap();
    assert!(restarted.load_setup().await.unwrap());
    assert_eq!(restarted.registration_mode(), RegistrationMode::Open);
    let err = restarted
        .complete_setup(request("another-token-of-enough-length", "second"))
        .await
        .unwrap_err();
    assert!(matches!(err, PynError::AlreadyInitialised));
}

#[test]
fn a_supplied_token_must_be_long_enough() {
    let svc = AccessService::new(
        Arc::new(MemoryAccessStore::new()),
        Arc::new(ManualClock::new(Utc::now())),
        Arc::new(pyn_core::MemoryLimitEvents::new()),
    );
    assert!(svc.with_setup_token("short").is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn parallel_wrong_tokens_stop_at_the_client_limit() {
    let w = Arc::new(world());
    let tasks: Vec<_> = (0..30)
        .map(|_| {
            let w = w.clone();
            tokio::spawn(async move { w.svc.complete_setup(request("nope", "root")).await })
        })
        .collect();
    let mut wrong = 0;
    for t in tasks {
        if matches!(t.await.unwrap(), Err(PynError::InvalidSetupToken)) {
            wrong += 1;
        }
    }
    assert_eq!(wrong, 10);
}

#[tokio::test]
async fn a_right_token_gives_its_attempt_back() {
    let w = world();
    for _ in 0..9 {
        w.svc
            .complete_setup(request("nope", "root"))
            .await
            .unwrap_err();
    }
    let mut bad = request(TOKEN, "Not.Valid");
    bad.client = Some("10.0.0.1");
    w.svc.complete_setup(bad).await.unwrap_err();
    w.svc.complete_setup(request(TOKEN, "root")).await.unwrap();
}

#[tokio::test]
async fn several_clients_cannot_exhaust_setup_for_everyone() {
    let w = world();
    for client in 0..20 {
        let address = format!("10.1.0.{client}");
        for _ in 0..10 {
            let mut bad = request("nope", "root");
            bad.client = Some(&address);
            let err = w.svc.complete_setup(bad).await.unwrap_err();
            assert!(matches!(err, PynError::InvalidSetupToken));
        }
    }
    let mut real = request(TOKEN, "root");
    real.client = Some("192.0.2.7");
    w.svc.complete_setup(real).await.unwrap();
}

#[tokio::test]
async fn a_locked_out_client_does_not_spend_the_server_budget() {
    let w = world();
    for _ in 0..10 {
        w.svc
            .complete_setup(request("nope", "root"))
            .await
            .unwrap_err();
    }
    for _ in 0..2000 {
        let err = w
            .svc
            .complete_setup(request("nope", "root"))
            .await
            .unwrap_err();
        assert!(matches!(err, PynError::TooManyAttempts { .. }));
    }
    let mut real = request(TOKEN, "root");
    real.client = Some("192.0.2.7");
    w.svc.complete_setup(real).await.unwrap();
}

fn admin(user: &UserId) -> Identity {
    Identity {
        user: user.clone(),
        credential: Credential::Session,
    }
}

#[tokio::test]
async fn setup_stores_the_access_mode_and_the_stored_value_wins_over_the_configured_one() {
    let w = world();
    assert_eq!(w.svc.access_mode(), AccessMode::Private);
    let mut req = request(TOKEN, "root");
    req.access_mode = Some(AccessMode::Public);
    w.svc.complete_setup(req).await.unwrap();
    assert_eq!(w.svc.access_mode(), AccessMode::Public);
    assert_eq!(
        w.svc.setup_status().await.unwrap().access_mode,
        AccessMode::Public
    );
}

#[tokio::test]
async fn setup_without_a_mode_takes_the_configured_default() {
    let store = Arc::new(MemoryAccessStore::new());
    let svc = AccessService::new(
        store,
        Arc::new(ManualClock::new(Utc::now())),
        Arc::new(pyn_core::MemoryLimitEvents::new()),
    )
    .with_config(AccessConfig {
        access_mode: AccessMode::Public,
        ..AccessConfig::default()
    })
    .with_setup_token(TOKEN)
    .unwrap();
    svc.complete_setup(request(TOKEN, "root")).await.unwrap();
    assert_eq!(svc.access_mode(), AccessMode::Public);
}

#[tokio::test]
async fn an_administrator_changes_the_mode_at_once_and_it_is_audited() {
    let w = world();
    let root = w.svc.complete_setup(request(TOKEN, "root")).await.unwrap();
    assert_eq!(w.svc.access_mode(), AccessMode::Private);
    w.svc
        .set_access_mode(&admin(&root), AccessMode::Public)
        .await
        .unwrap();
    assert_eq!(w.svc.access_mode(), AccessMode::Public);
    let events = w
        .audit
        .list(
            &AuditScope::Server,
            &AuditQuery {
                limit: 10,
                ..AuditQuery::default()
            },
        )
        .await
        .unwrap();
    assert!(events.iter().any(|e| {
        e.action == AuditAction::ServerAccessModeChanged
            && e.actor == root
            && e.detail == "access mode changed from private to public"
    }));
}

#[tokio::test]
async fn only_an_administrator_changes_the_mode() {
    let w = world();
    w.svc.complete_setup(request(TOKEN, "root")).await.unwrap();
    let nobody = admin(&UserId::new("nobody"));
    let err = w
        .svc
        .set_access_mode(&nobody, AccessMode::Public)
        .await
        .unwrap_err();
    assert!(matches!(err, PynError::ServerAdminRequired));
    assert_eq!(w.svc.access_mode(), AccessMode::Private);
}

#[tokio::test]
async fn an_access_change_made_through_another_copy_is_not_mistaken_for_no_change() {
    let w = world();
    let root = w.svc.complete_setup(request(TOKEN, "root")).await.unwrap();
    // Another copy's write: this one still holds `private`.
    w.store.set_access_mode(AccessMode::Public).await.unwrap();
    w.svc
        .set_access_mode(&admin(&root), AccessMode::Private)
        .await
        .unwrap();
    let stored = w.store.server_settings().await.unwrap().unwrap();
    assert_eq!(stored.access_mode, AccessMode::Private);
    let query = AuditQuery {
        limit: 20,
        ..AuditQuery::default()
    };
    let events = w.audit.list(&AuditScope::Server, &query).await.unwrap();
    let changes: Vec<&str> = events
        .iter()
        .filter(|e| e.action == AuditAction::ServerAccessModeChanged)
        .map(|e| e.detail.as_str())
        .collect();
    assert_eq!(changes, ["access mode changed from public to private"]);
}

async fn server_events(w: &World) -> Vec<String> {
    let query = AuditQuery {
        limit: 20,
        ..AuditQuery::default()
    };
    let events = w.audit.list(&AuditScope::Server, &query).await.unwrap();
    events
        .into_iter()
        .filter(|e| e.action == AuditAction::ServerRegistrationModeChanged)
        .map(|e| format!("{}: {}", e.actor, e.detail))
        .collect()
}

#[tokio::test]
async fn an_administrator_changes_registration_at_once_and_it_is_audited() {
    let w = world();
    let root = w.svc.complete_setup(request(TOKEN, "root")).await.unwrap();
    for _ in 0..2 {
        w.svc
            .set_registration_mode(&admin(&root), RegistrationMode::Closed)
            .await
            .unwrap();
    }
    assert_eq!(w.svc.registration_mode(), RegistrationMode::Closed);
    let err = w
        .svc
        .register(Registration::new("alice", PASSWORD))
        .await
        .unwrap_err();
    assert!(matches!(err, PynError::RegistrationClosed));
    assert_eq!(
        server_events(&w).await,
        ["root: registration mode changed from open to closed"]
    );
}

#[tokio::test]
async fn only_an_administrator_changes_registration() {
    let w = world();
    w.svc.complete_setup(request(TOKEN, "root")).await.unwrap();
    let err = w
        .svc
        .set_registration_mode(&admin(&UserId::new("nobody")), RegistrationMode::Closed)
        .await
        .unwrap_err();
    assert!(matches!(err, PynError::ServerAdminRequired));
    assert_eq!(w.svc.registration_mode(), RegistrationMode::Open);
    assert!(server_events(&w).await.is_empty());
}

#[tokio::test]
async fn a_change_made_through_another_copy_is_not_mistaken_for_no_change() {
    let w = world();
    let root = w.svc.complete_setup(request(TOKEN, "root")).await.unwrap();
    // Another copy's write: this one still holds `open`.
    w.store
        .set_registration_mode(RegistrationMode::Closed)
        .await
        .unwrap();
    w.svc
        .set_registration_mode(&admin(&root), RegistrationMode::Open)
        .await
        .unwrap();
    let stored = w.store.server_settings().await.unwrap().unwrap();
    assert_eq!(stored.registration, Some(RegistrationMode::Open));
    assert_eq!(
        server_events(&w).await,
        ["root: registration mode changed from closed to open"]
    );
}

#[tokio::test]
async fn a_stored_choice_replaces_the_configured_default_of_an_older_server() {
    let w = world();
    let root = UserId::new("root");
    let settings = ServerSettings {
        initialised_at: Utc::now(),
        server_name: None,
        public_url: None,
        registration: None,
        access_mode: AccessMode::Private,
        two_factor: None,
    };
    let account = NewAccount {
        id: AccountId::generate(AccountKind::User).unwrap(),
        user: root.clone(),
        email: None,
        password_hash: String::new(),
        signup: SignupStage::Complete,
        created_at: Utc::now(),
    };
    assert!(w.store.complete_setup(account, settings).await.unwrap());
    assert!(w.svc.load_setup().await.unwrap());
    // `world` configures `closed`: what `PYN_REGISTRATION` is to a real server.
    assert_eq!(w.svc.registration_mode(), RegistrationMode::Closed);
    w.svc
        .set_registration_mode(&admin(&root), RegistrationMode::Closed)
        .await
        .unwrap();
    let stored = w.store.server_settings().await.unwrap().unwrap();
    assert_eq!(stored.registration, Some(RegistrationMode::Closed));
    assert_eq!(
        server_events(&w).await,
        ["root: registration mode stored as closed, until now the configured default"]
    );
}
