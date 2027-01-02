use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use chrono::Utc;
use pyn_core::access::{Credential, Identity, OrgRole, Principal, Role};
use pyn_core::audit::{AuditAction, AuditEvent, AuditQuery, AuditScope, AuditStore, NewAuditEvent};
use pyn_core::issue::{IssueType, IssueViewer, IssueVisibility, NewIssue};
use pyn_core::memory::{MemoryAccessStore, MemoryAuditStore, MemoryMetadataStore};
use pyn_core::{
    AccessService, AccessStore, ManualClock, MemoryLimitEvents, MetadataStore, PynError, RepoId,
    RepoRecord, RepoSettings, Result, UserId, Visibility,
};

#[tokio::test]
async fn a_deleted_repository_takes_no_access_tag_or_pull_write() {
    pyn_core::contract::a_deleted_repository_takes_no_access_tag_or_pull_write(
        Arc::new(MemoryMetadataStore::new()),
        Arc::new(MemoryAccessStore::new()),
    )
    .await;
}

#[tokio::test]
async fn issue_people_follow_a_rename_and_outlive_their_account() {
    pyn_core::contract::issue_people_follow_a_rename_and_outlive_their_account(
        Arc::new(MemoryMetadataStore::new()),
        Arc::new(MemoryAccessStore::new()),
    )
    .await;
}

#[tokio::test]
async fn issue_authorship_follows_the_account() {
    pyn_core::contract::issue_authorship_follows_the_account(
        Arc::new(MemoryMetadataStore::new()),
        Arc::new(MemoryAccessStore::new()),
    )
    .await;
}

#[tokio::test]
async fn assigned_issues_are_listed_across_repositories() {
    pyn_core::contract::assigned_issues_are_listed_across_repositories(
        Arc::new(MemoryMetadataStore::new()),
        Arc::new(MemoryAccessStore::new()),
    )
    .await;
}

#[tokio::test]
async fn losing_a_role_unassigns_open_issues() {
    pyn_core::contract::losing_a_role_unassigns_open_issues(
        Arc::new(MemoryMetadataStore::new()),
        Arc::new(MemoryAccessStore::new()),
    )
    .await;
}

#[tokio::test]
async fn teams_are_assigned_to_issues() {
    pyn_core::contract::teams_are_assigned_to_issues(
        Arc::new(MemoryMetadataStore::new()),
        Arc::new(MemoryAccessStore::new()),
    )
    .await;
}

#[tokio::test]
async fn a_failed_unassign_is_retried_and_does_not_stop_the_others() {
    let meta = Arc::new(MemoryMetadataStore::new());
    let (admin, access) = game_with_issues(&meta, Arc::new(MemoryAuditStore::new())).await;
    let (game, bob) = (RepoId::new("acme/game"), UserId::new("bob"));

    // Fails twice: the third attempt takes bob off.
    assign(&meta, &access, &admin, &bob).await;
    meta.fail_unassigns(2);
    access.remove_user_role(&admin, &game, &bob).await.unwrap();
    assert_eq!(assignees(&meta, 1).await, NONE);
    assert_eq!(assignees(&meta, 2).await, NONE);

    // Every attempt on the first issue fails; the second is still done.
    assign(&meta, &access, &admin, &bob).await;
    meta.fail_unassigns(3);
    access.remove_user_role(&admin, &game, &bob).await.unwrap();
    assert_eq!(assignees(&meta, 1).await, std::slice::from_ref(&bob));
    assert_eq!(assignees(&meta, 2).await, NONE);
}

#[tokio::test]
async fn a_failed_audit_entry_still_unassigns() {
    let meta = Arc::new(MemoryMetadataStore::new());
    let audit = Arc::new(BrokenAudit::default());
    let (admin, access) = game_with_issues(&meta, audit.clone()).await;
    let (game, bob) = (RepoId::new("acme/game"), UserId::new("bob"));
    assign(&meta, &access, &admin, &bob).await;

    audit.broken.store(true, Ordering::Relaxed);
    assert!(access.remove_user_role(&admin, &game, &bob).await.is_err());
    assert_eq!(assignees(&meta, 1).await, NONE);
}

#[tokio::test]
async fn a_failed_late_role_drop_still_audits_and_unassigns_a_removed_member() {
    let meta = Arc::new(MemoryMetadataStore::new());
    let audit = Arc::new(MemoryAuditStore::new());
    let store = Arc::new(MemoryAccessStore::new());
    let (admin, access) = game_with_issues_in(store.clone(), &meta, audit.clone()).await;
    let (acme, bob) = (UserId::new("acme"), UserId::new("bob"));
    assign(&meta, &access, &admin, &bob).await;

    store.fail_role_reads_after_removal();
    let owner = owner();
    let removed = access.remove_org_member(&owner, &acme, &bob).await;
    assert!(matches!(removed, Err(PynError::Storage(_))), "{removed:?}");
    assert_eq!(assignees(&meta, 1).await, NONE);
    let query = AuditQuery {
        limit: 100,
        ..AuditQuery::default()
    };
    let events = audit.list(&AuditScope::Org(acme), &query).await.unwrap();
    let action = AuditAction::OrgMemberRemoved;
    assert!(events.iter().any(|e| e.action == action));
}

const NONE: [UserId; 0] = [];

/// An organization repository with two open issues, and `bob` a member of it.
async fn game_with_issues(
    meta: &Arc<MemoryMetadataStore>,
    audit: Arc<dyn AuditStore>,
) -> (Principal, AccessService) {
    game_with_issues_in(Arc::new(MemoryAccessStore::new()), meta, audit).await
}

fn owner() -> Identity {
    Identity {
        user: UserId::new("alice"),
        credential: Credential::Session,
    }
}

async fn game_with_issues_in(
    store: Arc<MemoryAccessStore>,
    meta: &Arc<MemoryMetadataStore>,
    audit: Arc<dyn AuditStore>,
) -> (Principal, AccessService) {
    let access = AccessService::new(
        store.clone(),
        Arc::new(ManualClock::new(Utc::now())),
        Arc::new(MemoryLimitEvents::new()),
    )
    .with_registry(meta.clone())
    .with_audit(audit);
    let (alice, bob, acme) = (
        UserId::new("alice"),
        UserId::new("bob"),
        UserId::new("acme"),
    );
    for user in [&alice, &bob] {
        store.ensure_user(user, Utc::now()).await.unwrap();
    }
    let owner = owner();
    access.create_org(&owner, "acme").await.unwrap();
    store
        .add_org_member(&acme, &bob, OrgRole::Member)
        .await
        .unwrap();
    let game = RepoId::new("acme/game");
    let record = RepoRecord {
        id: game.clone(),
        owner: acme,
        name: "game".into(),
        visibility: Visibility::Private,
        settings: RepoSettings::default(),
        storage_cap: None,
        object_format: Default::default(),
        initial_policy: None,
        import_policy: None,
        created_at: Utc::now(),
        about: Default::default(),
        fork_of: None,
        restriction: None,
    };
    meta.create_repo(record).await.unwrap();
    for title in ["one", "two"] {
        let new = NewIssue {
            title: title.into(),
            body: "body".into(),
            issue_type: IssueType::default(),
            visibility: IssueVisibility::Public,
            author: alice.clone(),
            acting_admin: None,
            now: Utc::now(),
            labels: Vec::new(),
            assignees: Vec::new(),
        };
        meta.issues().create_issue(&game, new).await.unwrap();
    }
    let admin = access.principal(&game, &alice).await.unwrap();
    (admin, access)
}

async fn assign(
    meta: &MemoryMetadataStore,
    access: &AccessService,
    admin: &Principal,
    user: &UserId,
) {
    let game = RepoId::new("acme/game");
    access
        .set_user_role(admin, &game, user, Role::Writer)
        .await
        .unwrap();
    for number in [1, 2] {
        let by = (&admin.user).into();
        meta.issues()
            .set_issue_assignee(&game, number, user, true, by, Utc::now(), IssueViewer::Team)
            .await
            .unwrap();
    }
}

async fn assignees(meta: &MemoryMetadataStore, number: u64) -> Vec<UserId> {
    let game = RepoId::new("acme/game");
    let issue = meta.issues().get_issue(&game, number, IssueViewer::Team);
    issue.await.unwrap().unwrap().assignees
}

/// Takes entries until `broken` is set.
#[derive(Default)]
struct BrokenAudit {
    inner: MemoryAuditStore,
    broken: AtomicBool,
}

#[async_trait::async_trait]
impl AuditStore for BrokenAudit {
    fn inner(&self) -> Option<&dyn AuditStore> {
        Some(&self.inner)
    }

    async fn record(&self, scope: &AuditScope, event: NewAuditEvent) -> Result<()> {
        if self.broken.load(Ordering::Relaxed) {
            return Err(PynError::Storage("audit failed".into()));
        }
        self.inner.record(scope, event).await
    }

    async fn list(&self, scope: &AuditScope, query: &AuditQuery) -> Result<Vec<AuditEvent>> {
        self.inner.list(scope, query).await
    }

    async fn list_across(
        &self,
        scopes: &[AuditScope],
        query: &AuditQuery,
    ) -> Result<Vec<(AuditScope, AuditEvent)>> {
        self.inner.list_across(scopes, query).await
    }

    async fn actor_appears(&self, actor: &UserId) -> Result<bool> {
        self.inner.actor_appears(actor).await
    }
}
