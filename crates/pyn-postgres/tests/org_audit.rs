//! An organization's log is keyed by its name, so one re-created under a deleted one's name starts partway into it,
//! as in databases written by v0.4.7.

use std::sync::Arc;

use pyn_core::{
    AccessService, AccessStore, AuditQuery, AuditScope, AuditStore, Credential, Identity,
    MemoryLimitEvents, SystemClock,
};

use crate::lock_order::{scratch, user};

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn a_re_created_organization_does_not_read_the_deleted_ones_log() {
    let store = scratch().await;
    let access = AccessService::new(
        store.clone(),
        Arc::new(SystemClock),
        Arc::new(MemoryLimitEvents::new()),
    )
    .with_registry(store.clone())
    .with_audit(store.clone());
    let session = |name| Identity {
        user: user(name),
        credential: Credential::Session,
    };
    let (alice, mallory, acme) = (session("alice"), session("mallory"), user("acme"));
    for who in [&alice, &mallory] {
        store
            .create_user(&who.user, chrono::Utc::now())
            .await
            .unwrap();
    }
    access.create_org(&alice, "acme").await.unwrap();
    access.delete_org(&alice, &acme).await.unwrap();
    access.create_org(&mallory, "acme").await.unwrap();

    let query = AuditQuery {
        limit: 100,
        ..Default::default()
    };
    let shown = access.org_audit(&mallory, &acme, &query).await.unwrap();
    let details: Vec<_> = shown.iter().map(|e| e.detail.as_str()).collect();
    assert_eq!(details, ["acme created, owner mallory"]);
    let report = access
        .verify_org_audit(&mallory, &acme, None, 100)
        .await
        .unwrap();
    assert_eq!((report.audit_events, report.problems), (Some(1), vec![]));
    let kept = AuditStore::list(&*store, &AuditScope::Org(acme), &query).await;
    assert_eq!(kept.unwrap().len(), 3);
}
