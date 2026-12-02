//! Where a repository's bytes land in the object store (decision #1393): per owner and repository, so a rename moves
//! nothing, a fork copies, a transfer moves and a deletion removes the prefix.

use std::sync::Arc;

use chrono::{TimeZone, Utc};
use pyn_core::memory::{
    MemoryAccessStore, MemoryAuditStore, MemoryMetadataStore, MemoryObjectStore,
};
use pyn_core::{
    AccessConfig, AccessService, Area, ChunkedBackend, Credential, Identity, ManualClock,
    ObjectBackend, ObjectId, RepoRecord, RepoScope, RepoUpdate, Repositories, Rules, Space, UserId,
    Visibility,
};
use sha2::{Digest, Sha256};

struct World {
    repos: Repositories,
    access: Arc<AccessService>,
    backend: Arc<dyn ObjectBackend>,
}

fn world() -> World {
    let clock = Arc::new(ManualClock::new(
        Utc.with_ymd_and_hms(2026, 10, 8, 9, 0, 0).unwrap(),
    ));
    let audit = Arc::new(MemoryAuditStore::new());
    let access = Arc::new(
        AccessService::new(
            Arc::new(MemoryAccessStore::new()),
            clock.clone(),
            Arc::new(pyn_core::MemoryLimitEvents::new()),
        )
        .with_config(AccessConfig {
            registration: pyn_core::RegistrationMode::Open,
            require_email_verification: false,
            ..AccessConfig::default()
        })
        .with_audit(audit.clone()),
    );
    let backend: Arc<dyn ObjectBackend> =
        Arc::new(ChunkedBackend::new(Arc::new(MemoryObjectStore::new())));
    let repos = Repositories::new(
        Arc::new(MemoryMetadataStore::new()),
        backend.clone(),
        audit,
        access.clone(),
        clock,
        Rules::from_toml("[meta]\ndefault = \"shared\"\n").unwrap(),
    );
    World {
        repos,
        access,
        backend,
    }
}

fn session(name: &str) -> Identity {
    Identity {
        user: UserId::new(name),
        credential: Credential::Session,
    }
}

fn noise(len: usize) -> Vec<u8> {
    let mut x = 0x9e37_79b9_7f4a_7c15u64;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

impl World {
    async fn scope(&self, record: &RepoRecord) -> RepoScope {
        self.repos.scope_of(record).await.unwrap()
    }

    async fn store(&self, record: &RepoRecord, area: Area) -> Arc<dyn pyn_core::ObjectStore> {
        let scope = self.scope(record).await;
        self.backend.store(&Space::repo(&scope, area))
    }

    async fn public_repo(&self, owner: &str, name: &str) -> RepoRecord {
        let who = session(owner);
        self.repos
            .create(
                &who,
                &UserId::new(owner),
                name,
                Some(Visibility::Public),
                None,
            )
            .await
            .unwrap()
    }
}

/// Uploads a small blob, a chunked blob and an LFS object into `alice/game`, returning their ids.
async fn fill(w: &World, record: &RepoRecord) -> (ObjectId, ObjectId, ObjectId) {
    let open = w
        .repos
        .open(&record.owner.to_string(), &record.name)
        .await
        .unwrap();
    let small = open
        .service
        .upload_blob(b"small file".to_vec())
        .await
        .unwrap();
    let big = open.service.upload_blob(noise(3 << 20)).await.unwrap();
    let lfs_bytes = noise(2 << 20);
    let oid = hex::encode(Sha256::digest(&lfs_bytes));
    let (lfs, _) = open
        .service
        .lfs_upload(
            &UserId::new("alice"),
            &oid,
            Box::pin(std::io::Cursor::new(lfs_bytes.clone())),
            lfs_bytes.len() as u64,
            None,
        )
        .await
        .unwrap();
    (small, big, lfs.object)
}

#[tokio::test]
async fn uploads_land_in_the_repositorys_own_content_and_lfs_spaces() {
    let w = world();
    let game = w.public_repo("alice", "game").await;
    let other = w.public_repo("alice", "tools").await;
    let (small, big, lfs) = fill(&w, &game).await;

    let content = w.store(&game, Area::Content).await;
    assert!(content.exists(&small).await.unwrap());
    assert!(!content.chunks_of(&big).await.unwrap().is_empty());
    assert!(content.exists(&big).await.unwrap());
    assert!(
        !content.exists(&lfs).await.unwrap(),
        "LFS bytes are not content"
    );
    let lfs_store = w.store(&game, Area::Lfs).await;
    assert!(lfs_store.exists(&lfs).await.unwrap());
    assert!(!lfs_store.exists(&small).await.unwrap());

    let tools = w.store(&other, Area::Content).await;
    assert!(
        !tools.exists(&small).await.unwrap(),
        "another repository of the same owner"
    );
    let owner = w.access.account_id(&UserId::new("alice")).await.unwrap();
    let avatars = w.backend.store(&Space::Avatars(owner));
    assert!(!avatars.exists(&small).await.unwrap());
}

#[tokio::test]
async fn a_rename_moves_nothing() {
    let w = world();
    let alice = session("alice");
    let game = w.public_repo("alice", "game").await;
    let (small, _, _) = fill(&w, &game).await;
    let before = w.scope(&game).await;
    let renamed = w
        .repos
        .update(
            &alice,
            &game,
            RepoUpdate {
                name: Some("engine".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(w.scope(&renamed).await, before);
    assert!(
        w.store(&renamed, Area::Content)
            .await
            .exists(&small)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn a_fork_copies_the_objects_it_references_and_deleting_either_leaves_the_other() {
    let w = world();
    let (alice, bob) = (session("alice"), session("bob"));
    let game = w.public_repo("alice", "game").await;
    let (small, big, lfs) = fill(&w, &game).await;
    let open = w.repos.open("alice", "game").await.unwrap();
    let path = pyn_core::RepoPath::new("Source/main.txt").unwrap();
    open.service
        .checkin(
            &pyn_core::Principal::unrestricted(UserId::new("alice")),
            &path,
            small,
            None,
            "first".into(),
        )
        .await
        .unwrap();
    w.access
        .account_for_tests(&UserId::new("bob"))
        .await
        .unwrap();

    let fork = w
        .repos
        .fork(&bob, "alice", "game", &UserId::new("bob"), None, false)
        .await
        .unwrap();
    let (src_scope, fork_scope) = (w.scope(&game).await, w.scope(&fork).await);
    assert_ne!(src_scope.owner, fork_scope.owner);

    let copied = w.store(&fork, Area::Content).await;
    assert!(
        copied.exists(&small).await.unwrap(),
        "the file the history names"
    );
    assert!(
        copied.exists(&big).await.unwrap(),
        "a recorded upload, chunked"
    );
    assert_eq!(
        copied.chunks_of(&big).await.unwrap(),
        w.store(&game, Area::Content)
            .await
            .chunks_of(&big)
            .await
            .unwrap()
    );
    assert!(w.store(&fork, Area::Lfs).await.exists(&lfs).await.unwrap());
    let opened = w.repos.open("bob", "game").await.unwrap();
    let (_, bytes) = opened.service.read(&path, None).await.unwrap();
    assert_eq!(bytes, b"small file");

    w.repos.delete(&alice, &game).await.unwrap();
    assert!(
        w.backend
            .list_all(None, 1000)
            .await
            .unwrap()
            .keys
            .iter()
            .all(|(space, _)| match space {
                Space::Repo(scope, _) => scope.repo == fork.id,
                Space::Avatars(_) => true,
            }),
        "the deleted repository's prefix is gone and the fork keeps its own"
    );
    let (_, bytes) = opened.service.read(&path, None).await.unwrap();
    assert_eq!(bytes, b"small file");
    assert!(w.store(&fork, Area::Lfs).await.exists(&lfs).await.unwrap());

    w.repos.delete(&bob, &fork).await.unwrap();
    assert!(
        w.backend
            .list_all(None, 1000)
            .await
            .unwrap()
            .keys
            .is_empty()
    );
}

#[tokio::test]
async fn a_default_branch_fork_copies_only_what_its_records_name() {
    let w = world();
    let bob = session("bob");
    let game = w.public_repo("alice", "game").await;
    let open = w.repos.open("alice", "game").await.unwrap();
    let kept = open.service.upload_blob(b"on main".to_vec()).await.unwrap();
    let path = pyn_core::RepoPath::new("a.txt").unwrap();
    open.service
        .checkin(
            &pyn_core::Principal::unrestricted(UserId::new("alice")),
            &path,
            kept,
            None,
            "first".into(),
        )
        .await
        .unwrap();
    let stray = open
        .service
        .upload_blob(b"never committed".to_vec())
        .await
        .unwrap();
    w.access
        .account_for_tests(&UserId::new("bob"))
        .await
        .unwrap();
    let fork = w
        .repos
        .fork(&bob, "alice", "game", &UserId::new("bob"), None, true)
        .await
        .unwrap();
    let copied = w.store(&fork, Area::Content).await;
    assert!(copied.exists(&kept).await.unwrap());
    assert!(
        !copied.exists(&stray).await.unwrap(),
        "unreferenced uploads are not copied"
    );
    assert!(
        w.store(&game, Area::Content)
            .await
            .exists(&stray)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn a_transfer_copies_the_prefix_to_the_new_owner_then_removes_the_old_keys() {
    let w = world();
    let game = w.public_repo("alice", "game").await;
    let (small, big, lfs) = fill(&w, &game).await;
    w.access
        .account_for_tests(&UserId::new("bob"))
        .await
        .unwrap();
    let from = w.scope(&game).await;
    let to = RepoScope::new(
        w.access.account_id(&UserId::new("bob")).await.unwrap(),
        game.id.clone(),
    );
    w.backend.move_repo(&from, &to).await.unwrap();

    let moved = w.backend.store(&Space::repo(&to, Area::Content));
    assert!(moved.exists(&small).await.unwrap() && moved.exists(&big).await.unwrap());
    assert!(
        w.backend
            .store(&Space::repo(&to, Area::Lfs))
            .exists(&lfs)
            .await
            .unwrap()
    );
    let old = w.backend.store(&Space::repo(&from, Area::Content));
    assert!(!old.exists(&small).await.unwrap() && !old.exists(&big).await.unwrap());
    let rest = w.backend.list_all(None, 1000).await.unwrap();
    assert!(
        rest.keys
            .iter()
            .all(|(s, _)| matches!(s, Space::Repo(sc, _) if *sc == to))
    );
}

#[tokio::test]
async fn an_icon_lives_in_the_repositorys_space_and_goes_with_it() {
    let w = world();
    let alice = session("alice");
    let game = w.public_repo("alice", "game").await;
    let png = {
        // A one-pixel PNG: signature, IHDR, IDAT, IEND.
        let mut b = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        for (kind, data) in [
            (&b"IHDR"[..], &[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0][..]),
            (&b"IDAT"[..], &[0x78, 0x9c, 0x63, 0, 1, 0, 0, 5, 0, 1][..]),
            (&b"IEND"[..], &[][..]),
        ] {
            b.extend((data.len() as u32).to_be_bytes());
            let mut body = kind.to_vec();
            body.extend(data);
            b.extend(&body);
            b.extend(crc32(&body).to_be_bytes());
        }
        b
    };
    let updated = w
        .repos
        .set_icon(&alice, &game, Some(png.clone()))
        .await
        .unwrap();
    let icon = updated.about.icon.clone().unwrap();
    assert!(
        w.store(&game, Area::Content)
            .await
            .exists(&icon.content)
            .await
            .unwrap()
    );
    let (_, back) = w.repos.icon(&updated).await.unwrap();
    assert_eq!(back, png);
    w.repos.delete(&alice, &updated).await.unwrap();
    assert!(w.backend.list_all(None, 100).await.unwrap().keys.is_empty());
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}
