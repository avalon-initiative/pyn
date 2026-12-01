//! `pyn-server backup-objects`, `restore-objects` and `check-objects` as the real binary, against the in-process S3
//! server: a backup to a directory and to a second bucket, incremental re-runs, and restores into an empty store.

use std::net::TcpListener;
use std::process::{Command, Output};
use std::sync::Arc;

use pyn_core::{ChunkedStore, MetadataStore, ObjectId, ObjectStore, RepoId, UploadReservation};
use pyn_fs::FsObjectStore;
use pyn_s3::S3ObjectStore;
use pyn_s3::testing::{ACCESS_KEY, BUCKET, SECRET_KEY, Server};

const BACKUP_BUCKET: &str = "pyn-backup";

fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

fn free_addr() -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().to_string()
}

/// `PYN_S3_*` for the live bucket under `prefix`, and `PYN_BACKUP_S3_*` for the second bucket on the same server.
fn env(s3: &Server, prefix: &str) -> Vec<(String, String)> {
    let endpoint = format!("http://{}", s3.addr);
    let mut vars = Vec::new();
    for (family, bucket, prefix) in [
        ("PYN_S3_", BUCKET, prefix),
        ("PYN_BACKUP_S3_", BACKUP_BUCKET, ""),
    ] {
        for (name, value) in [
            ("ENDPOINT", endpoint.as_str()),
            ("BUCKET", bucket),
            ("PATH_STYLE", "true"),
            ("ACCESS_KEY_ID", ACCESS_KEY),
            ("SECRET_ACCESS_KEY", SECRET_KEY),
            ("MAX_RETRIES", "0"),
            ("PREFIX", prefix),
        ] {
            vars.push((format!("{family}{name}"), value.to_string()));
        }
    }
    vars.push(("PYN_ADDR".into(), free_addr()));
    vars
}

fn run(args: &[&str], env: &[(String, String)]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pyn-server"))
        .args(args)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .output()
        .unwrap()
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn count(text: &str, label: &str) -> u64 {
    let line = text
        .lines()
        .find(|l| l.starts_with(label))
        .unwrap_or_else(|| panic!("no {label} line in {text}"));
    line[label.len()..]
        .trim_start_matches(':')
        .trim()
        .split(' ')
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

/// Small objects and a chunked file over 1 MiB in the live bucket, as the server writes them.
async fn populated(s3: &Server) -> Vec<(ObjectId, Vec<u8>)> {
    let store = ChunkedStore::new(Arc::new(S3ObjectStore::open(s3.settings()).await.unwrap()));
    let mut written = Vec::new();
    for n in 0..6 {
        let bytes = noise(300 + n * 50, n as u64 + 1);
        written.push((store.put(bytes.clone()).await.unwrap(), bytes));
    }
    let big = noise(3 << 20, 77);
    written.push((store.put(big.clone()).await.unwrap(), big));
    written
}

async fn bucket_at(s3: &Server, bucket: &str, prefix: &str) -> ChunkedStore {
    let mut settings = s3.settings();
    settings.bucket = bucket.into();
    settings.prefix = prefix.into();
    ChunkedStore::new(Arc::new(S3ObjectStore::open(settings).await.unwrap()))
}

async fn holds_all(store: &ChunkedStore, written: &[(ObjectId, Vec<u8>)]) {
    for (id, bytes) in written {
        assert_eq!(
            store.get(id).await.unwrap().as_deref(),
            Some(bytes.as_slice()),
            "{id}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_backup_to_a_directory_is_incremental_and_restores_into_an_empty_bucket() {
    let s3 = Server::start();
    let written = populated(&s3).await;
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("objects");
    let copy = copy.to_str().unwrap();
    let live = env(&s3, "");

    let first = run(&["backup-objects", "--to-dir", copy, "--verify"], &live);
    assert!(first.status.success(), "{}", err(&first));
    assert!(count(&out(&first), "copied") > written.len() as u64);
    assert_eq!(count(&out(&first), "failed"), 0);
    let copied = ChunkedStore::new(Arc::new(FsObjectStore::open_existing(copy).await.unwrap()));
    holds_all(&copied, &written).await;

    let second = run(&["backup-objects", "--to-dir", copy], &live);
    assert!(second.status.success(), "{}", err(&second));
    assert_eq!(count(&out(&second), "copied"), 0, "{}", out(&second));

    let more = ChunkedStore::new(Arc::new(S3ObjectStore::open(s3.settings()).await.unwrap()));
    let late = noise(900, 1234);
    let late_id = more.put(late.clone()).await.unwrap();
    let third = run(&["backup-objects", "--to-dir", copy], &live);
    assert_eq!(count(&out(&third), "copied"), 1, "{}", out(&third));

    let target = env(&s3, "restored");
    let restored = run(
        &["restore-objects", "--from-dir", copy, "--verify"],
        &target,
    );
    assert!(restored.status.success(), "{}", err(&restored));
    assert_eq!(count(&out(&restored), "failed"), 0);
    let back = bucket_at(&s3, BUCKET, "restored").await;
    holds_all(&back, &written).await;
    holds_all(&back, &[(late_id, late)]).await;

    let again = run(&["restore-objects", "--from-dir", copy], &target);
    assert!(!again.status.success());
    assert!(err(&again).contains("--into-non-empty"), "{}", err(&again));
    let added = run(
        &["restore-objects", "--from-dir", copy, "--into-non-empty"],
        &target,
    );
    assert!(added.status.success(), "{}", err(&added));
    assert_eq!(count(&out(&added), "copied"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_backup_to_a_second_bucket_restores_from_it() {
    let s3 = Server::start();
    std::fs::create_dir_all(s3.root.join(BACKUP_BUCKET)).unwrap();
    let written = populated(&s3).await;
    let live = env(&s3, "");

    let first = run(&["backup-objects", "--to-backup-s3"], &live);
    assert!(first.status.success(), "{}", err(&first));
    holds_all(&bucket_at(&s3, BACKUP_BUCKET, "").await, &written).await;
    let second = run(&["backup-objects", "--to-backup-s3"], &live);
    assert_eq!(count(&out(&second), "copied"), 0, "{}", out(&second));

    let target = env(&s3, "restored");
    let restored = run(&["restore-objects", "--from-backup-s3"], &target);
    assert!(restored.status.success(), "{}", err(&restored));
    holds_all(&bucket_at(&s3, BUCKET, "restored").await, &written).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_copy_must_be_another_place_than_the_live_store() {
    let s3 = Server::start();
    let mut same = env(&s3, "");
    for (name, value) in &mut same {
        if name == "PYN_BACKUP_S3_BUCKET" {
            *value = BUCKET.into();
        }
    }
    let o = run(&["backup-objects", "--to-backup-s3"], &same);
    assert!(!o.status.success());
    assert!(err(&o).contains("same bucket"), "{}", err(&o));

    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().to_str().unwrap();
    let inside = dir.path().join("copy");
    let o = run(
        &["backup-objects", "--to-dir", inside.to_str().unwrap()],
        &[("PYN_DATA_DIR".into(), data.into())],
    );
    assert!(!o.status.success());
    assert!(err(&o).contains("same store"), "{}", err(&o));
}

#[test]
fn without_a_configured_store_or_database_the_commands_refuse() {
    let o = run(
        &["backup-objects", "--to-dir", "/nonexistent/pyn-1550"],
        &[],
    );
    assert!(!o.status.success());
    assert!(
        err(&o).contains("no object store is configured"),
        "{}",
        err(&o)
    );
    let o = run(
        &["backup-objects", "--to-backup-s3"],
        &[("PYN_DATA_DIR".into(), "/tmp".into())],
    );
    assert!(!o.status.success());
    assert!(err(&o).contains("PYN_BACKUP_S3_BUCKET"), "{}", err(&o));
    let o = run(&["check-objects"], &[]);
    assert!(!o.status.success());
    assert!(err(&o).contains("PYN_DATABASE_URL"), "{}", err(&o));
    let o = run(&["restore-objects"], &[]);
    assert!(!o.status.success());
    assert!(err(&o).contains("usage:"), "{}", err(&o));
}

fn scoped(url: &str, schema: &str) -> String {
    let joiner = if url.contains('?') { '&' } else { '?' };
    format!("{url}{joiner}options=-csearch_path%3D{schema}")
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs PYN_DATABASE_URL"]
async fn check_objects_finds_what_the_database_names_and_the_store_lacks() {
    let url = std::env::var("PYN_DATABASE_URL").expect("PYN_DATABASE_URL must be set");
    let meta = pyn_postgres::PgMetadataStore::connect_in_scratch_schema(&url)
        .await
        .unwrap();
    let db = scoped(&url, meta.scratch_schema().unwrap());
    let dir = tempfile::tempdir().unwrap();
    let store = ChunkedStore::new(Arc::new(FsObjectStore::open(dir.path()).await.unwrap()));
    let held = store.put(noise(2 << 20, 5)).await.unwrap();
    let gone = store.put(b"removed later".to_vec()).await.unwrap();
    for id in [held, gone] {
        meta.record_upload(&RepoId::new("game"), &id, 1, u64::MAX, UploadReservation(0))
            .await
            .unwrap();
    }
    let vars: Vec<(String, String)> = vec![
        ("PYN_DATABASE_URL".into(), db),
        ("PYN_DATA_DIR".into(), dir.path().to_str().unwrap().into()),
    ];
    let ok = run(&["check-objects"], &vars);
    assert!(ok.status.success(), "{}", err(&ok));
    assert_eq!(count(&out(&ok), "missing"), 0);
    assert_eq!(count(&out(&ok), "checked"), 2);

    store.delete(&gone).await.unwrap();
    let bad = run(&["check-objects"], &vars);
    assert!(!bad.status.success());
    assert_eq!(count(&out(&bad), "missing"), 1);
    assert!(out(&bad).contains(&gone.to_hex()), "{}", out(&bad));
}
