//! A repository's own default branch, every `MetadataStore` and access store pair through `Repositories` (#2055).

use std::sync::Arc;

use chrono::{TimeZone, Utc};

use super::{Access, Store};
use crate::branch::Branch;
use crate::enforce::WritePath;
use crate::memory::{MemoryAuditStore, MemoryObjectStore};
use crate::merge::{FastForward, MergeRequest, Resolution};
use crate::service::OpenPull;
use crate::{
    AccessService, AuditAction, AuditQuery, AuditScope, AuditStore, Credential, FileMode, Identity,
    ManualClock, MemoryLimitEvents, Mode, Principal, PynError, RepoAbout, RepoPath, RepoRecord,
    RepoService, RepoUpdate, Repositories, Revision, RevisionId, Rules, UserId, Visibility,
};

const POLICY: &str = ".pyn/pyn.toml";
// The policy file is shared so that branches can change it without its lock.
const SHARED: &str = "[meta]\ndefault = \"shared\"\n[shared]\npaths = [\".pyn/pyn.toml\"]\n";
const LOCKED_TXT: &str = "[meta]\ndefault = \"shared\"\n[shared]\npaths = [\".pyn/pyn.toml\"]\n[exclusive]\npaths = [\"a.txt\"]\n";

struct World {
    repos: Arc<Repositories>,
    audit: Arc<MemoryAuditStore>,
}

fn alice() -> Identity {
    Identity {
        user: UserId::new("alice"),
        credential: Credential::Session,
    }
}

fn who() -> Principal {
    Principal::unrestricted(alice().user)
}

fn path(s: &str) -> RepoPath {
    RepoPath::new(s).unwrap()
}

async fn world(meta: Store, access_store: Access) -> World {
    let at = Utc.with_ymd_and_hms(2030, 1, 1, 12, 0, 0).unwrap();
    let clock = Arc::new(ManualClock::new(at));
    for name in ["alice", "bob"] {
        access_store
            .ensure_user(&UserId::new(name), at)
            .await
            .unwrap();
    }
    let access = Arc::new(
        AccessService::new(
            access_store,
            clock.clone(),
            Arc::new(MemoryLimitEvents::new()),
        )
        .with_registry(meta.clone()),
    );
    let audit = Arc::new(MemoryAuditStore::new());
    let repos = Arc::new(Repositories::new(
        meta,
        Arc::new(MemoryObjectStore::new()),
        audit.clone(),
        access,
        clock,
        Rules::empty(),
    ));
    World { repos, audit }
}

impl World {
    async fn create(
        &self,
        default: Option<&str>,
        starter: Option<Mode>,
    ) -> (RepoRecord, Arc<RepoService>) {
        let record = self
            .repos
            .create_with_starter(
                &alice(),
                &alice().user,
                "game",
                None,
                None,
                starter,
                RepoAbout::default(),
                default,
            )
            .await
            .unwrap();
        let service = self.repos.open("alice", "game").await.unwrap().service;
        (record, service)
    }

    async fn make_default(&self, record: &RepoRecord, to: &str) -> crate::Result<RepoRecord> {
        let update = RepoUpdate {
            default_branch: Some(to.to_string()),
            ..RepoUpdate::default()
        };
        self.repos.update(&alice(), record, update).await
    }
}

async fn put(
    svc: &RepoService,
    branch: &str,
    file: &str,
    text: &str,
    base: Option<u64>,
) -> crate::Result<Revision> {
    let content = svc.upload_blob(text.as_bytes().to_vec()).await?;
    svc.checkin_on(
        branch,
        &who(),
        &path(file),
        content,
        FileMode::Regular,
        base.map(RevisionId),
        "change".into(),
    )
    .await
}

async fn fork_branch(svc: &RepoService, name: &str, start: &str) -> Branch {
    svc.create_branch(&who(), name, Some(start)).await.unwrap()
}

async fn names(svc: &RepoService) -> Vec<(String, bool)> {
    let all = svc.branches().await.unwrap();
    all.into_iter().map(|b| (b.name, b.default)).collect()
}

fn merge_of(source: &str, target: &str, resolutions: Vec<Resolution>) -> MergeRequest {
    MergeRequest {
        source: source.to_string(),
        target: Some(target.to_string()),
        fast_forward: FastForward::Allow,
        message: None,
        expect_target: None,
        resolutions,
    }
}

pub async fn a_repository_takes_the_default_branch_it_is_created_with(
    meta: Store,
    access_store: Access,
) {
    let w = world(meta, access_store).await;
    let refused = w
        .repos
        .create_with_starter(
            &alice(),
            &alice().user,
            "bad",
            None,
            None,
            None,
            RepoAbout::default(),
            Some("a..b"),
        )
        .await;
    assert!(matches!(refused, Err(PynError::InvalidBranchName(_))));
    assert!(w.repos.open("alice", "bad").await.is_err());

    let (_, svc) = w.create(Some("trunk"), Some(Mode::Shared)).await;
    assert_eq!(names(&svc).await, [("trunk".to_string(), true)]);
    assert!(svc.head_of("trunk").await.unwrap().is_some());
    assert!(matches!(
        svc.head_of("main").await,
        Err(PynError::BranchNotFound(_))
    ));
    assert!(svc.active_policy().await.unwrap().from_file);
    assert_eq!(svc.summary(0).await.unwrap().default_branch, "trunk");
    assert_eq!(svc.read_at(None, None).await.unwrap().name, "trunk");

    let art = path("art/a.png");
    svc.checkout(&art, &alice().user, None).await.unwrap();
    svc.release(&art, &alice().user).await.unwrap();

    fork_branch(&svc, "feature", "trunk").await;
    put(&svc, "feature", "notes.txt", "x\n", None)
        .await
        .unwrap();
    let feature = svc.branch("feature").await.unwrap();
    let status = svc
        .branch_status(&feature, chrono::Duration::days(1))
        .await
        .unwrap();
    assert_eq!((status.ahead, status.behind), (1, 0));
    assert!(matches!(
        svc.delete_branch(&who(), "feature", false).await,
        Err(PynError::BranchNotMerged(_))
    ));
    assert!(matches!(
        svc.delete_branch(&who(), "trunk", true).await,
        Err(PynError::InvalidRequest(_))
    ));
    assert!(matches!(
        svc.rename_branch(&who(), "trunk", "other").await,
        Err(PynError::InvalidRequest(_))
    ));
    let pull = OpenPull {
        title: "Notes".into(),
        body: String::new(),
        draft: false,
        base: None,
        head: "feature".into(),
    };
    assert_eq!(svc.open_pull(&who(), pull).await.unwrap().base, "trunk");

    let open = w.repos.open("alice", "game").await.unwrap().record;
    let forkable = RepoUpdate {
        visibility: Some(Visibility::Public),
        ..RepoUpdate::default()
    };
    w.repos.update(&alice(), &open, forkable).await.unwrap();
    let fork = w
        .repos
        .fork(&alice(), "alice", "game", &alice().user, Some("copy"), true)
        .await
        .unwrap();
    let copy = w.repos.open("alice", &fork.name).await.unwrap().service;
    assert_eq!(names(&copy).await, [("trunk".to_string(), true)]);
}

pub async fn changing_the_default_branch_keeps_locks_and_moves_the_policy_source(
    meta: Store,
    access_store: Access,
) {
    let w = world(meta, access_store).await;
    let (record, svc) = w.create(None, Some(Mode::Shared)).await;
    fork_branch(&svc, "trunk", "main").await;
    let art = path("art/a.png");
    let held = svc.checkout(&art, &alice().user, None).await.unwrap();
    assert!(matches!(
        w.repos
            .update(
                &Identity {
                    user: UserId::new("bob"),
                    credential: Credential::Session,
                },
                &record,
                RepoUpdate {
                    default_branch: Some("trunk".into()),
                    ..RepoUpdate::default()
                },
            )
            .await,
        Err(PynError::NotNamespaceOwner(_))
    ));
    assert!(matches!(
        w.make_default(&record, "nowhere").await,
        Err(PynError::BranchNotFound(_))
    ));

    w.make_default(&record, "trunk").await.unwrap();
    assert_eq!(
        names(&svc).await,
        [("trunk".to_string(), true), ("main".to_string(), false)]
    );
    assert_eq!(svc.lock_of(&art).await.unwrap(), Some(held));
    let log = w
        .audit
        .list(
            &AuditScope::Repo(record.id.clone()),
            &AuditQuery {
                action: Some(AuditAction::RepoUpdated),
                limit: 5,
                ..AuditQuery::default()
            },
        )
        .await
        .unwrap();
    assert!(
        log[0].detail.contains("default branch main -> trunk"),
        "{}",
        log[0].detail
    );

    let before = svc.head_of("main").await.unwrap();
    let notes = path("a.txt");
    let content = svc.upload_blob(b"one\n".to_vec()).await.unwrap();
    svc.checkin(&who(), &notes, content, None, "unnamed branch".into())
        .await
        .unwrap();
    assert_eq!(svc.head_of("main").await.unwrap(), before);

    svc.checkout_on("trunk", &path(POLICY), &alice().user, Some(RevisionId(1)))
        .await
        .unwrap();
    put(&svc, "trunk", POLICY, LOCKED_TXT, Some(1))
        .await
        .unwrap();
    assert_eq!(svc.mode_for(&notes), Mode::Exclusive);

    svc.delete_branch(&who(), "main", false).await.unwrap();
}

pub async fn a_default_change_that_would_change_policy_is_refused(
    meta: Store,
    access_store: Access,
) {
    let w = world(meta, access_store).await;
    let (record, svc) = w.create(None, None).await;
    put(&svc, "main", POLICY, SHARED, None).await.unwrap();
    for name in ["behind", "own"] {
        fork_branch(&svc, name, "main").await;
    }
    put(&svc, "main", POLICY, LOCKED_TXT, Some(1))
        .await
        .unwrap();

    let update = RepoUpdate {
        default_branch: Some("behind".into()),
        description: Some(Some("new".into())),
        ..RepoUpdate::default()
    };
    let err = w.repos.update(&alice(), &record, update).await.unwrap_err();
    assert_eq!(err.code(), "default_branch_policy_differs", "{err}");
    let unchanged = w.repos.open("alice", "game").await.unwrap().record;
    assert_eq!(unchanged.about.description, None);
    assert_eq!(svc.default_branch_name().await.unwrap(), "main");

    put(
        &svc,
        "own",
        POLICY,
        "[meta]\ndefault = \"exclusive\"\n[shared]\npaths = [\".pyn/pyn.toml\"]\n",
        Some(1),
    )
    .await
    .unwrap();
    assert!(matches!(
        w.make_default(&record, "own").await,
        Err(PynError::DefaultBranchPolicy { stale: None, .. })
    ));

    svc.merge(&who(), merge_of("main", "behind", Vec::new()))
        .await
        .unwrap();
    w.make_default(&record, "behind").await.unwrap();
    assert_eq!(svc.mode_for(&path("a.txt")), Mode::Exclusive);
    w.make_default(&record, "main").await.unwrap();
}

pub async fn a_default_change_that_would_alter_another_branchs_policy_is_refused(
    meta: Store,
    access_store: Access,
) {
    let w = world(meta, access_store).await;
    let (record, svc) = w.create(None, None).await;
    put(&svc, "main", POLICY, SHARED, None).await.unwrap();
    fork_branch(&svc, "side", "main").await;
    put(&svc, "side", POLICY, LOCKED_TXT, Some(1))
        .await
        .unwrap();
    let kept = "[meta]\ndefault = \"shared\"\n[shared]\npaths = [\".pyn/pyn.toml\", \"b.txt\"]\n";
    put(&svc, "main", POLICY, kept, Some(1)).await.unwrap();
    fork_branch(&svc, "next", "main").await;
    let ours = Resolution {
        path: path(POLICY),
        content: svc.upload_blob(kept.as_bytes().to_vec()).await.unwrap(),
        file_mode: FileMode::Regular,
    };
    svc.merge(&who(), merge_of("side", "main", vec![ours]))
        .await
        .unwrap();

    let err = w.make_default(&record, "next").await.unwrap_err();
    assert!(
        matches!(&err, PynError::DefaultBranchPolicy { stale: Some(b), .. } if b == "side"),
        "{err}"
    );
    assert_eq!(svc.default_branch_name().await.unwrap(), "main");
}

pub async fn a_repository_with_no_commits_takes_any_default_name(
    meta: Store,
    access_store: Access,
) {
    let w = world(meta, access_store).await;
    let (record, svc) = w.create(None, None).await;
    w.make_default(&record, "trunk").await.unwrap();
    assert_eq!(names(&svc).await, [("trunk".to_string(), true)]);
    svc.checkout(&path("a.txt"), &alice().user, None)
        .await
        .unwrap();
    put(&svc, "trunk", "a.txt", "one\n", None).await.unwrap();
    assert!(svc.head_of("trunk").await.unwrap().is_some());
}

pub async fn a_write_judged_before_the_default_changed_is_refused(
    meta: Store,
    access_store: Access,
) {
    let w = world(meta, access_store).await;
    let (record, svc) = w.create(None, Some(Mode::Shared)).await;
    fork_branch(&svc, "trunk", "main").await;
    let repos = w.repos.clone();
    svc.before_next_write(WritePath::Checkin, async move {
        let update = RepoUpdate {
            default_branch: Some("trunk".into()),
            ..RepoUpdate::default()
        };
        repos.update(&alice(), &record, update).await.unwrap();
    });
    assert!(matches!(
        put(&svc, "trunk", "a.txt", "one\n", None).await,
        Err(PynError::PolicyChanged)
    ));
    put(&svc, "trunk", "a.txt", "one\n", None).await.unwrap();
}
