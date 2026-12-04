//! Web sessions as their owner manages them: listing, ending, and the idle limit.

use std::sync::Arc;

use chrono::{Duration, TimeZone, Utc};
use pyn_core::memory::{MemoryAccessStore, MemoryAuditStore};
use pyn_core::{
    AccessConfig, AccessService, AccessSessionEnd, AccessSessionReason, AccessSessionRecord,
    AccessStore, AccountId, AuditQuery, AuditScope, AuditStore, Clock, Credential, Identity,
    ManualClock, PynError, Registration, RegistrationMode, SessionView, TokenId, UserId,
};

const PASSWORD: &str = "correct horse battery";

struct World {
    access: AccessService,
    clock: Arc<ManualClock>,
}

async fn world() -> World {
    let clock = Arc::new(ManualClock::new(
        Utc.with_ymd_and_hms(2026, 10, 8, 9, 0, 0).unwrap(),
    ));
    let access = AccessService::new(
        Arc::new(MemoryAccessStore::new()),
        clock.clone(),
        Arc::new(pyn_core::MemoryLimitEvents::new()),
    )
    .with_config(AccessConfig {
        registration: RegistrationMode::Open,
        require_email_verification: false,
        ..AccessConfig::default()
    });
    for name in ["alice", "bob"] {
        access
            .register(Registration::new(name, PASSWORD))
            .await
            .unwrap();
    }
    World { access, clock }
}

fn web(name: &str) -> Identity {
    Identity {
        user: UserId::new(name),
        credential: Credential::Session,
    }
}

impl World {
    async fn open(&self, name: &str) -> String {
        self.access
            .start_session(name, PASSWORD, None)
            .await
            .unwrap()
            .1
    }

    async fn live(&self, cookie: &str) -> bool {
        self.access.find_session(cookie).await.unwrap().is_some()
    }

    async fn list(&self, cookie: &str) -> Vec<SessionView> {
        self.access
            .list_sessions(&web("alice"), Some(cookie))
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn sessions_are_listed_newest_first_and_ended_one_or_all() {
    let w = world().await;
    let first = w.open("alice").await;
    w.clock.advance(Duration::minutes(5));
    let second = w.open("alice").await;
    let other = w.open("bob").await;

    let seen = w.list(&second).await;
    assert_eq!(
        seen.iter().map(|s| s.current).collect::<Vec<_>>(),
        [true, false]
    );
    let (current, older) = (seen[0].id.clone(), seen[1].id.clone());

    let r = w
        .access
        .end_own_session(&web("bob"), Some(&other), &older)
        .await;
    assert!(matches!(r, Err(PynError::SessionNotFound(_))), "{r:?}");
    assert!(w.live(&first).await);

    let alice = web("alice");
    let own = w
        .access
        .end_own_session(&alice, Some(&second), &older)
        .await;
    assert!(!own.unwrap());
    assert!(!w.live(&first).await);
    let own = w
        .access
        .end_own_session(&alice, Some(&second), &current)
        .await;
    assert!(own.unwrap(), "the calling session");
    assert!(!w.live(&second).await);

    let third = w.open("alice").await;
    let fourth = w.open("alice").await;
    w.access.end_all_sessions(&alice).await.unwrap();
    assert!(!w.live(&third).await && !w.live(&fourth).await);
    assert!(w.live(&other).await, "another account's");
}

#[tokio::test]
async fn a_session_idle_for_fourteen_days_is_over_and_use_keeps_it() {
    let w = world().await;
    let used = w.open("alice").await;
    let idle = w.open("alice").await;
    w.clock.advance(Duration::days(13));
    w.access.authenticate_session(&used).await.unwrap();
    assert!(w.live(&idle).await, "looking it up is not a use");

    w.clock.advance(Duration::days(1));
    let r = w.access.authenticate_session(&idle).await;
    assert!(matches!(r, Err(PynError::Unauthenticated(_))), "{r:?}");
    let seen = w.list(&used).await;
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].last_used_at, w.clock.now() - Duration::days(1));

    // Use never moves the end of its lifetime.
    for days in [8, 7] {
        w.access.authenticate_session(&used).await.unwrap();
        w.clock.advance(Duration::days(days));
    }
    assert!(w.live(&used).await);
    w.access.authenticate_session(&used).await.unwrap();
    w.clock.advance(Duration::days(1));
    assert!(!w.live(&used).await, "30 days after sign-in");
}

#[tokio::test]
async fn revoking_everything_records_a_run_out_access_session_as_expired() {
    let clock = Arc::new(ManualClock::new(
        Utc.with_ymd_and_hms(2026, 10, 8, 9, 0, 0).unwrap(),
    ));
    let store = Arc::new(MemoryAccessStore::new());
    let audit = Arc::new(MemoryAuditStore::new());
    let access = AccessService::new(
        store.clone(),
        clock.clone(),
        Arc::new(pyn_core::MemoryLimitEvents::new()),
    )
    .with_audit(audit.clone());
    let now = clock.now();
    let session = |id: &str, expires_at| AccessSessionRecord {
        id: TokenId(id.into()),
        secret_hash: "00".repeat(32),
        admin_session: "gone".into(),
        admin_id: AccountId::new("u-root"),
        admin: UserId::new("root"),
        account_id: AccountId::new("u-alice"),
        user: UserId::new("alice"),
        reason: AccessSessionReason::AbuseReport,
        notes: None,
        started_at: now - Duration::hours(3),
        expires_at,
        ended_at: None,
        end: None,
    };
    let (over, running) = (now - Duration::hours(2), now + Duration::minutes(30));
    for record in [session("over", over), session("running", running)] {
        store.create_access_session(record).await.unwrap();
    }

    let done = access.revoke_all_sessions_from_host(false).await.unwrap();
    assert_eq!(done.access_sessions, 1);

    for (id, end, at) in [
        ("over", AccessSessionEnd::Expired, over),
        ("running", AccessSessionEnd::Ended, now),
    ] {
        let id = TokenId(id.into());
        let record = store.get_access_session(&id).await.unwrap().unwrap();
        assert_eq!((record.end, record.ended_at), (Some(end), Some(at)));
    }
    let query = AuditQuery {
        limit: 10,
        ..AuditQuery::default()
    };
    let log = audit.list(&AuditScope::Server, &query).await.unwrap();
    let detail = |of: &str| {
        let about = format!("access session {of} ");
        log.iter().find(|e| e.detail.starts_with(&about)).unwrap()
    };
    assert!(detail("over").detail.contains(" expired:"));
    assert_eq!(detail("over").at, over);
    assert!(
        detail("running")
            .detail
            .contains(" ended by @host-recovery:")
    );
}
