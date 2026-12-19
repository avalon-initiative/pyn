use std::sync::Arc;
use std::time::Instant;

use chrono::Utc;
use pyn_core::{
    ChangesetItem, FileMode, LfsObject, MetadataStore, Mode, NewRevision, ObjectId, Person, RepoId,
    RepoPath, RepoRecord, RepoSettings, RevisionId, UploadReservation, UserId, Visibility,
};
use pyn_postgres::PgMetadataStore;

const MIB: u64 = 1 << 20;

async fn store() -> Arc<PgMetadataStore> {
    let url = std::env::var("PYN_DATABASE_URL").expect("PYN_DATABASE_URL must be set");
    Arc::new(
        PgMetadataStore::connect_in_scratch_schema(&url)
            .await
            .unwrap(),
    )
}

fn id(n: u64) -> ObjectId {
    ObjectId::from_hex(pyn_object::Algorithm::Sha256, &format!("{n:064x}")).unwrap()
}

async fn repo(store: &PgMetadataStore, name: &str) -> RepoId {
    store
        .create_repo(RepoRecord {
            id: RepoId::new(name),
            owner: UserId::new("alice"),
            name: name.into(),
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
        })
        .await
        .unwrap();
    RepoId::new(name)
}

fn item(
    path: &str,
    content: ObjectId,
    size: u64,
    from_client: bool,
    base: Option<u64>,
) -> ChangesetItem {
    ChangesetItem {
        revision: NewRevision {
            path: RepoPath::new(path).unwrap(),
            content,
            file_mode: FileMode::Regular,
            author: UserId::new("alice"),
            person: Person::for_user(&UserId::new("alice"), None),
            message: "m".into(),
            created_at: Utc::now(),
            restored_from: None,
            mode: Mode::Shared,
            deleted: false,
            size,
            changeset: None,
            from_client,
            pieces: Vec::new(),
        },
        expected_head: base.map(RevisionId),
        lock_holder: None,
    }
}

async fn commit(
    store: &PgMetadataStore,
    repo: &RepoId,
    items: Vec<ChangesetItem>,
) -> pyn_core::Result<()> {
    store
        .commit_changeset_on(repo, "main", items, Utc::now(), None)
        .await
        .map(|_| ())
}

/// The totals as a full sum over the stored rows.
async fn full_sum(store: &PgMetadataStore, repo: &str) -> (i64, i64, i64, i64) {
    sqlx::query_as(
        "SELECT
           COALESCE((SELECT SUM(size) FROM repo_objects WHERE repo = $1 AND chunks IS NULL AND first_path IS NOT NULL), 0)::bigint,
           COALESCE((SELECT SUM(size) FROM repo_objects WHERE repo = $1 AND chunks IS NULL AND first_path IS NULL), 0)::bigint,
           (COALESCE((SELECT SUM(size) FROM lfs_objects WHERE repo = $1 AND chunks IS NULL), 0)
            + COALESCE((SELECT SUM(size) FROM lfs_chunks WHERE repo = $1), 0))::bigint,
           COALESCE((SELECT SUM(bytes) FROM failed_uploads WHERE repo = $1), 0)::bigint",
    )
    .bind(repo)
    .fetch_one(store.pool())
    .await
    .unwrap()
}

async fn recorded(store: &PgMetadataStore, repo: &str) -> (i64, i64, i64, i64) {
    let t = store.repo_storage(&RepoId::new(repo)).await.unwrap();
    (
        t.named as i64,
        t.unnamed as i64,
        t.lfs as i64,
        t.leftover as i64,
    )
}

async fn agree(store: &PgMetadataStore, repo: &str) {
    assert_eq!(
        recorded(store, repo).await,
        full_sum(store, repo).await,
        "{repo}"
    );
}

/// A small deterministic generator.
struct Rng(u64);

impl Rng {
    fn next(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn totals_equal_a_full_sum_after_a_random_mix_of_operations() {
    let store = store().await;
    let repos: Vec<RepoId> = vec![repo(&store, "r0").await, repo(&store, "r1").await];
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut next = 1_000u64;
    let mut heads: std::collections::HashMap<(usize, String), u64> = Default::default();
    for step in 0..400 {
        let r = rng.next(2) as usize;
        let repo = &repos[r];
        match rng.next(7) {
            0 | 1 => {
                let n = rng.next(6);
                let pieces: Vec<(ObjectId, u64)> = (0..n)
                    .map(|_| (id(rng.next(40) + 1), (rng.next(4) + 1) * MIB))
                    .collect();
                next += 1;
                let total: u64 = pieces.iter().map(|(_, l)| l).sum::<u64>().max(1);
                store
                    .record_upload_pieces(
                        repo,
                        &id(next),
                        total,
                        &pieces,
                        u64::MAX,
                        UploadReservation(0),
                    )
                    .await
                    .unwrap();
                let path = format!("f{}", rng.next(8));
                let base = heads.get(&(r, path.clone())).copied();
                if commit(&store, repo, vec![item(&path, id(next), total, true, base)])
                    .await
                    .is_ok()
                {
                    *heads.entry((r, path)).or_default() += 1;
                }
            }
            2 => {
                next += 1;
                let path = format!("g{}", rng.next(8));
                let base = heads.get(&(r, path.clone())).copied();
                if commit(
                    &store,
                    repo,
                    vec![item(&path, id(next), rng.next(900) + 1, false, base)],
                )
                .await
                .is_ok()
                {
                    *heads.entry((r, path)).or_default() += 1;
                }
            }
            3 => {
                next += 1;
                let object = LfsObject {
                    oid: format!("{next:064x}"),
                    size: 2 * MIB,
                    object: id(next),
                    created_at: Utc::now(),
                    created_by: UserId::new("alice"),
                };
                let pieces = [(id(rng.next(30) + 100), MIB), (id(rng.next(30) + 100), MIB)];
                let pieces = if pieces[0].0 == pieces[1].0 {
                    &pieces[..1]
                } else {
                    &pieces[..]
                };
                store
                    .record_lfs_object_pieces(repo, &object, pieces, None)
                    .await
                    .unwrap();
            }
            4 => store
                .record_failed_upload(repo, rng.next(500) + 1)
                .await
                .unwrap(),
            5 => {
                store
                    .reclaim_failed_uploads(Some(repo), chrono::Duration::zero())
                    .await
                    .unwrap();
            }
            _ => {
                let _ = store.unreferenced_bytes(repo).await.unwrap();
            }
        }
        if step % 25 == 0 {
            for name in ["r0", "r1"] {
                agree(&store, name).await;
            }
        }
    }
    let mut fork = RepoRecord {
        id: RepoId::new("fork"),
        owner: UserId::new("bob"),
        name: "r0".into(),
        visibility: Visibility::Private,
        settings: RepoSettings::default(),
        storage_cap: None,
        object_format: Default::default(),
        initial_policy: None,
        import_policy: None,
        created_at: Utc::now(),
        about: Default::default(),
        fork_of: Some(repos[0].clone()),
        restriction: None,
    };
    fork.fork_of = Some(repos[0].clone());
    store
        .fork_repo_with_events(
            fork,
            &pyn_core::ForkCopy::All,
            pyn_core::ForkLimits::default(),
            &[],
        )
        .await
        .unwrap();
    for name in ["r0", "r1", "fork"] {
        agree(&store, name).await;
    }
    let (fork_named, fork_unnamed, fork_lfs, fork_leftover) = recorded(&store, "fork").await;
    let (named, unnamed, lfs, _) = recorded(&store, "r0").await;
    assert_eq!(
        (fork_named, fork_unnamed, fork_lfs, fork_leftover),
        (named, unnamed, lfs, 0)
    );
    assert!(store.delete_repo(&repos[0]).await.unwrap());
    assert_eq!(full_sum(&store, "r0").await, (0, 0, 0, 0));
    assert_eq!(recorded(&store, "r0").await, (0, 0, 0, 0));
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM repo_storage WHERE repo = 'r0'")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(rows, 0);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn a_push_naming_an_unknown_id_is_refused_and_inserts_nothing() {
    let store = store().await;
    let repo = repo(&store, "refuse").await;
    let before = recorded(&store, "refuse").await;
    let err = commit(&store, &repo, vec![item("a", id(5), 4, true, None)])
        .await
        .unwrap_err();
    assert!(matches!(err, pyn_core::PynError::ObjectMissing(_)), "{err}");
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM repo_objects WHERE repo = 'refuse'")
        .fetch_one(store.pool())
        .await
        .unwrap();
    let revisions: i64 = sqlx::query_scalar("SELECT count(*) FROM revisions WHERE repo = 'refuse'")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!((rows, revisions), (0, 0));
    assert_eq!(recorded(&store, "refuse").await, before);
}

/// Puts the repository back to what it was before the record: revisions only.
async fn forget(store: &PgMetadataStore, repo: &str) {
    sqlx::query("DELETE FROM repo_objects WHERE repo = $1")
        .bind(repo)
        .execute(store.pool())
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn the_backfill_names_what_the_revisions_name_and_runs_again_without_change() {
    let store = store().await;
    let repo = repo(&store, "old").await;
    for n in 0..30u64 {
        let content = id(n + 1);
        let path = format!("p{}", n % 7);
        let base = (n >= 7).then_some((n / 7) + 0);
        let _ = base;
        commit(
            &store,
            &repo,
            vec![item(
                &path,
                content,
                n + 1,
                false,
                (n >= 7).then_some(n / 7),
            )],
        )
        .await
        .unwrap();
    }
    let expected = recorded(&store, "old").await;
    assert_eq!(expected.0, (1..=30).sum::<i64>());
    forget(&store, "old").await;
    assert_eq!(recorded(&store, "old").await, (0, 0, 0, 0));
    let pool = store.pool().clone();
    let again = PgMetadataStore::from_pool(pool.clone()).await.unwrap();
    assert_eq!(recorded(&again, "old").await, expected);
    agree(&again, "old").await;
    let first: (Option<String>, bool) = sqlx::query_as(
        "SELECT first_path, named_at IS NOT NULL FROM repo_objects WHERE repo = 'old' AND id = $1",
    )
    .bind(id(1).to_hex())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(first, (Some("p0".into()), true));
    let again = PgMetadataStore::from_pool(pool).await.unwrap();
    assert_eq!(recorded(&again, "old").await, expected);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn a_push_an_lfs_upload_and_the_backfill_together_neither_deadlock_nor_drift() {
    let store = store().await;
    let repos = [repo(&store, "c0").await, repo(&store, "c1").await];
    let mut tasks = Vec::new();
    for (w, repo) in repos
        .iter()
        .enumerate()
        .flat_map(|(i, r)| (0..3).map(move |w| (i * 3 + w, r.clone())))
    {
        let store = store.clone();
        tasks.push(tokio::spawn(async move {
            for n in 0..25u64 {
                let key = 10_000 * (w as u64 + 1) + n;
                let shared = [(id(1), MIB), (id(2 + n % 5), MIB)];
                store
                    .record_upload_pieces(
                        &repo,
                        &id(key),
                        2 * MIB,
                        &shared,
                        u64::MAX,
                        UploadReservation(0),
                    )
                    .await
                    .unwrap();
                commit(
                    &store,
                    &repo,
                    vec![item(&format!("w{w}/f{n}"), id(key), 2 * MIB, true, None)],
                )
                .await
                .unwrap();
                let object = LfsObject {
                    oid: format!("{key:064x}"),
                    size: 2 * MIB,
                    object: id(key + 500_000),
                    created_at: Utc::now(),
                    created_by: UserId::new("alice"),
                };
                store
                    .record_lfs_object_pieces(
                        &repo,
                        &object,
                        &[(id(900 + n % 4), MIB), (id(950), MIB)],
                        None,
                    )
                    .await
                    .unwrap();
                store.record_failed_upload(&repo, 7).await.unwrap();
            }
        }));
    }
    let background = {
        let store = store.clone();
        tokio::spawn(async move {
            for _ in 0..12 {
                sqlx::query("UPDATE repo_objects SET named_at = NULL WHERE first_path IS NOT NULL AND chunks IS NOT NULL")
                    .execute(store.pool())
                    .await
                    .unwrap();
                PgMetadataStore::from_pool(store.pool().clone())
                    .await
                    .unwrap();
            }
        })
    };
    for task in tasks {
        tokio::time::timeout(std::time::Duration::from_secs(300), task)
            .await
            .expect("a writer is stuck")
            .unwrap();
    }
    tokio::time::timeout(std::time::Duration::from_secs(300), background)
        .await
        .expect("the backfill is stuck")
        .unwrap();
    for name in ["c0", "c1"] {
        agree(&store, name).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn a_backfill_stopped_part_way_resumes_to_the_same_totals() {
    let store = store().await;
    let repo = repo(&store, "killed").await;
    for n in 0..30u64 {
        commit(
            &store,
            &repo,
            vec![item(&format!("p{n}"), id(n + 1), n + 1, false, None)],
        )
        .await
        .unwrap();
    }
    let expected = recorded(&store, "killed").await;
    forget(&store, "killed").await;
    assert_eq!(store.backfill_objects_in(7, 2).await.unwrap(), 14);
    let part = recorded(&store, "killed").await;
    assert!(part.0 > 0 && part.0 < expected.0);
    agree(&store, "killed").await;
    assert_eq!(store.backfill_objects_in(7, usize::MAX).await.unwrap(), 16);
    assert_eq!(recorded(&store, "killed").await, expected);
    agree(&store, "killed").await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "measurement: needs PYN_DATABASE_URL"]
async fn measure_a_thousand_versions_of_a_one_gigabyte_file() {
    let store = store().await;
    let repo = repo(&store, "big").await;
    let started = Instant::now();
    let mut next = 1_000_000u64;
    let mut pieces: Vec<(ObjectId, u64)> = (0..1024).map(|i| (id(i + 1), MIB)).collect();
    let mut worst = std::time::Duration::ZERO;
    for version in 0..1000u64 {
        for k in 0..10 {
            next += 1;
            let at = ((version * 37 + k * 101) % 1024) as usize;
            pieces[at] = (id(next), MIB);
        }
        next += 1;
        let one = Instant::now();
        store
            .record_upload_pieces(
                &repo,
                &id(next),
                1024 * MIB,
                &pieces,
                u64::MAX,
                UploadReservation(0),
            )
            .await
            .unwrap();
        commit(
            &store,
            &repo,
            vec![item(
                "big.bin",
                id(next),
                1024 * MIB,
                true,
                (version > 0).then_some(version),
            )],
        )
        .await
        .unwrap();
        worst = worst.max(one.elapsed());
    }
    let took = started.elapsed();
    let t = store.repo_storage(&repo).await.unwrap();
    agree(&store, "big").await;
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM repo_objects WHERE repo = 'big'")
        .fetch_one(store.pool())
        .await
        .unwrap();
    println!(
        "MEASURE versions: {took:?} total, {worst:?} slowest version, named {} MiB, {rows} rows",
        t.named / MIB
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "measurement: needs PYN_DATABASE_URL"]
async fn measure_an_import_with_a_million_pieces() {
    let store = store().await;
    let repo = repo(&store, "million").await;
    let pieces: Vec<(ObjectId, u64)> = (0..1_000_000u64).map(|i| (id(i + 1), 4096)).collect();
    let started = Instant::now();
    store
        .record_upload_pieces(
            &repo,
            &id(5_000_000),
            1_000_000 * 4096,
            &pieces,
            u64::MAX,
            UploadReservation(0),
        )
        .await
        .unwrap();
    let recorded_in = started.elapsed();
    let named = Instant::now();
    commit(
        &store,
        &repo,
        vec![item(
            "huge.bin",
            id(5_000_000),
            1_000_000 * 4096,
            true,
            None,
        )],
    )
    .await
    .unwrap();
    let named_in = named.elapsed();
    agree(&store, "million").await;
    println!(
        "MEASURE import: record {recorded_in:?}, naming {named_in:?}, named {}",
        recorded(&store, "million").await.0
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "measurement: needs PYN_DATABASE_URL"]
async fn measure_ten_million_rows() {
    let store = store().await;
    let repo = repo(&store, "ten").await;
    let pool = store.pool();
    let t = Instant::now();
    sqlx::query(
        "INSERT INTO repo_objects (repo, id, size, named_at, first_path)
         SELECT 'ten', lpad(to_hex(g), 64, '0'), 1000 + g % 5000, now(), 'p' || (g % 1000)
         FROM generate_series(1, 10000000) g",
    )
    .execute(pool)
    .await
    .unwrap();
    println!(
        "MEASURE ten million: insert with triggers {:?}",
        t.elapsed()
    );
    let t = Instant::now();
    let totals = recorded(&store, "ten").await;
    println!("MEASURE ten million: read the totals {:?}", t.elapsed());
    let t = Instant::now();
    let sum = full_sum(&store, "ten").await;
    println!("MEASURE ten million: a full sum {:?}", t.elapsed());
    assert_eq!(totals, sum);
    let t = Instant::now();
    store
        .record_upload_pieces(
            &repo,
            &id(20_000_000),
            3,
            &[],
            u64::MAX,
            UploadReservation(0),
        )
        .await
        .unwrap();
    commit(
        &store,
        &repo,
        vec![item("one.txt", id(20_000_000), 3, true, None)],
    )
    .await
    .unwrap();
    println!(
        "MEASURE ten million: one upload and commit {:?}",
        t.elapsed()
    );
    let t = Instant::now();
    sqlx::query("DELETE FROM repo_objects WHERE repo = 'ten' AND size < 1100")
        .execute(pool)
        .await
        .unwrap();
    println!(
        "MEASURE ten million: delete about 2% with triggers {:?}",
        t.elapsed()
    );
    agree(&store, "ten").await;
}
