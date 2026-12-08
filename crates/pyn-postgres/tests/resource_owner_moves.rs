//! A write reads its owner's resource owner and the members inside its own transaction, so a stale view of
//! the membership cannot change what is counted.

use std::sync::Arc;

use chrono::{TimeZone, Utc};
use pyn_core::contract::Store;
use pyn_core::memory::{MemoryAuditStore, MemoryObjectStore};
use pyn_core::{
    AccessStore, GroupCap, ManualClock, MemoryLimitEvents, Principal, PynError, RepoId, RepoPath,
    RepoRecord, RepoService, RepoServiceContext, RepoSettings, ResourceOwner, Rules, ServiceConfig,
    StorageCaps, UserId, Visibility,
};
use pyn_postgres::PgMetadataStore;

struct StaleView;

#[async_trait::async_trait]
impl StorageCaps for StaleView {
    async fn storage_cap(&self, _owner: &UserId) -> pyn_core::Result<Option<u64>> {
        Ok(None)
    }

    async fn group_cap(&self, _owner: &UserId) -> pyn_core::Result<Option<GroupCap>> {
        Ok(Some(GroupCap {
            id: "rstudio".into(),
            name: "studio".into(),
            max_bytes: 12,
            owners: vec![UserId::new("alice"), UserId::new("bob")],
        }))
    }
}

fn record(id: &str, owner: &str) -> RepoRecord {
    RepoRecord {
        id: RepoId::new(id),
        owner: UserId::new(owner),
        name: "game".into(),
        visibility: Visibility::Private,
        settings: RepoSettings::default(),
        storage_cap: None,
        object_format: Default::default(),
        initial_policy: None,
        import_policy: None,
        created_at: Utc.with_ymd_and_hms(2030, 1, 1, 12, 0, 0).unwrap(),
        about: Default::default(),
        fork_of: None,
        restriction: None,
    }
}

async fn put(svc: &RepoService, who: &str, path: &str, body: &str) -> Result<(), PynError> {
    let content = svc.upload_blob(body.as_bytes().to_vec()).await.unwrap();
    let principal = Principal::unrestricted(UserId::new(who));
    svc.checkin(
        &principal,
        &RepoPath::new(path).unwrap(),
        content,
        None,
        "m".into(),
    )
    .await
    .map(|_| ())
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn a_stale_membership_view_neither_counts_a_departed_member_nor_binds_an_ungrouped_owner() {
    let url = std::env::var("PYN_DATABASE_URL").expect("PYN_DATABASE_URL must be set");
    let pg = Arc::new(
        PgMetadataStore::connect_in_scratch_schema(&url)
            .await
            .unwrap(),
    );
    let meta: Store = pg.clone();
    let objects = Arc::new(MemoryObjectStore::new());
    let audit = Arc::new(MemoryAuditStore::new());
    let clock = Arc::new(ManualClock::new(
        Utc.with_ymd_and_hms(2030, 1, 1, 12, 0, 0).unwrap(),
    ));
    let (alice, bob) = (UserId::new("alice"), UserId::new("bob"));
    for who in [&alice, &bob] {
        pg.create_user(who, clock_now()).await.unwrap();
    }
    for (id, owner) in [("agame", "alice"), ("bgame", "bob")] {
        meta.create_repo(record(id, owner)).await.unwrap();
    }
    let service = |id: &str, owner: &UserId| {
        RepoService::new(
            RepoId::new(id),
            Rules::from_toml("[meta]\ndefault = \"shared\"\n").unwrap(),
            meta.clone(),
            objects.clone(),
            audit.clone(),
            RepoServiceContext {
                owner: UserId::new("owner"),
                owner_id: pyn_core::AccountId::new("uowner"),
                clock: clock.clone(),
                limit_events: Arc::new(MemoryLimitEvents::new()),
            },
            ServiceConfig::default(),
        )
        .with_storage_caps(owner.clone(), Arc::new(StaleView))
    };
    let (a, b) = (service("agame", &alice), service("bgame", &bob));

    let group = ResourceOwner {
        id: "rstudio".into(),
        name: "studio".into(),
        storage_bytes: Some(12),
        created_at: clock_now(),
    };
    assert!(pg.create_resource_owner(&group).await.unwrap());
    pg.move_into_resource_owner(&alice, "rstudio")
        .await
        .unwrap();
    pg.move_into_resource_owner(&bob, "rstudio").await.unwrap();
    put(&a, "alice", "a", "123456").await.unwrap();
    put(&b, "bob", "b", "123456").await.unwrap();
    let err = put(&b, "bob", "c", "1").await.unwrap_err();
    assert!(
        matches!(&err, PynError::StorageLimitReached { owner, .. } if owner == "resource owner studio"),
        "{err}"
    );

    pg.leave_resource_owner(&alice, "rstudio").await.unwrap();
    put(&b, "bob", "c", "1234")
        .await
        .expect("alice left, so only bob's 6 bytes count even though the caller still lists her");

    pg.leave_resource_owner(&bob, "rstudio").await.unwrap();
    put(&b, "bob", "d", &"x".repeat(100))
        .await
        .expect("bob is in no group now, so the stale group does not bind him");
}

fn clock_now() -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2030, 1, 1, 12, 0, 0).unwrap()
}
