#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    reason = "integration tests are outside the runtime panic lints (docs/ci.md)"
)]

use std::sync::Arc;

use pyn_core::{
    AccountId, Area, Keying, ObjectBackend, ObjectId, ObjectStore, PynError, REPO_ALGORITHM,
    RepoId, RepoScope, Space,
};
use pyn_fs::FsObjectStore;

fn space() -> Space {
    let scope = RepoScope::new(AccountId::new("u1"), RepoId::new("r1"));
    Space::repo(&scope, Area::Content)
}

async fn backend() -> (FsObjectStore, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    (
        FsObjectStore::open(dir.path().join("objects"))
            .await
            .unwrap(),
        dir,
    )
}

async fn store() -> (Arc<dyn ObjectStore>, tempfile::TempDir) {
    let (backend, dir) = backend().await;
    (backend.store(&space()), dir)
}

/// Every file under the store root whose name ends with `suffix`.
fn files_ending(dir: &std::path::Path, suffix: &str) -> Vec<std::path::PathBuf> {
    fn visit(at: &std::path::Path, suffix: &str, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(at).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                visit(&path, suffix, out);
            } else if entry.file_name().to_string_lossy().ends_with(suffix) {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    visit(&dir.join("objects"), suffix, &mut out);
    out
}

#[tokio::test]
async fn put_then_get_round_trips() {
    let (s, _dir) = store().await;
    let hash = s.put(b"hello".to_vec()).await.unwrap();
    assert_eq!(
        hash.to_hex(),
        "8aec4e4876f854f688d0ebfc8f37598f38e5fd6903cccc850ca36591175aeb60"
    );
    assert_eq!(s.get(&hash).await.unwrap().unwrap(), b"hello");
    assert!(s.exists(&hash).await.unwrap());
}

#[tokio::test]
async fn put_is_idempotent_and_survives_reopen() {
    let (s, dir) = store().await;
    let a = s.put(b"same".to_vec()).await.unwrap();
    let b = s.put(b"same".to_vec()).await.unwrap();
    assert_eq!(a, b);
    let reopened = FsObjectStore::open(dir.path().join("objects"))
        .await
        .unwrap()
        .store(&space());
    assert_eq!(reopened.get(&a).await.unwrap().unwrap(), b"same");
}

#[tokio::test]
async fn unknown_objects_are_absent() {
    let (s, _dir) = store().await;
    let missing = ObjectId::from_hex(REPO_ALGORITHM, &"ab".repeat(32)).unwrap();
    assert!(!s.exists(&missing).await.unwrap());
    assert!(s.get(&missing).await.unwrap().is_none());
}

#[tokio::test]
async fn only_sha256_ids_are_stored() {
    let (s, _dir) = store().await;
    let sha1 = ObjectId::from_hex(pyn_object::Algorithm::Sha1, &"ab".repeat(20)).unwrap();
    let err = s.exists(&sha1).await.unwrap_err();
    assert!(matches!(err, PynError::ObjectMissing(_)), "{err}");
}

#[tokio::test]
async fn a_chunk_is_keyed_by_the_raw_sha256_of_its_bytes() {
    let (s, _dir) = store().await;
    let raw = s.put_chunk(b"hello".to_vec()).await.unwrap();
    assert_eq!(
        raw.to_hex(),
        "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
    );
    assert_ne!(raw, s.put(b"hello".to_vec()).await.unwrap());
}

#[tokio::test]
async fn a_body_that_is_not_the_declared_length_is_refused() {
    let (s, dir) = store().await;
    for (len, body) in [(4u64, &b"hello"[..]), (6, &b"hello"[..])] {
        let err = s
            .put_stream(
                Box::pin(std::io::Cursor::new(body.to_vec())),
                Keying::Blob { len },
                None,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, PynError::LengthMismatch { .. }), "{err}");
    }
    let stored = std::fs::read_dir(dir.path().join("objects"))
        .unwrap()
        .count();
    assert_eq!(stored, 0, "nothing is left behind");
}

#[tokio::test]
async fn a_tampered_object_is_reported_not_returned() {
    let (s, dir) = store().await;
    let hash = s.put(b"original".to_vec()).await.unwrap();
    let hex = hash.to_hex();
    let path = dir
        .path()
        .join("objects/u1/r1/chunks")
        .join(&hex[..2])
        .join(&hex[2..]);
    std::fs::write(path, b"tampered").unwrap();
    assert!(matches!(s.get(&hash).await, Err(PynError::Storage(_))));
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_puts_of_the_same_content_all_succeed() {
    let (s, _dir) = store().await;
    let s = Arc::new(s);
    let tasks: Vec<_> = (0..16)
        .map(|_| {
            let s = s.clone();
            tokio::spawn(async move { s.put(vec![7u8; 4096]).await.unwrap() })
        })
        .collect();
    let mut hashes = Vec::new();
    for t in tasks {
        hashes.push(t.await.unwrap());
    }
    assert!(hashes.windows(2).all(|w| w[0] == w[1]));
    assert_eq!(s.get(&hashes[0]).await.unwrap().unwrap(), vec![7u8; 4096]);
}

#[tokio::test]
async fn streams_in_ranges_and_deletes() {
    let (s, dir) = store().await;
    let data: Vec<u8> = (0..200_000u32).map(|i| (i % 253) as u8).collect();
    let hash = s
        .put_stream(
            Box::pin(std::io::Cursor::new(data.clone())),
            Keying::Blob { len: 200_000 },
            None,
        )
        .await
        .unwrap();
    assert_eq!(hash, s.put(data.clone()).await.unwrap());
    assert_eq!(s.size(&hash).await.unwrap(), Some(200_000));

    let mut part = s.read(&hash, Some(100..110)).await.unwrap().unwrap();
    assert_eq!((part.total, part.range.clone()), (200_000, 100..110));
    let mut got = Vec::new();
    tokio::io::AsyncReadExt::read_to_end(&mut part.reader, &mut got)
        .await
        .unwrap();
    assert_eq!(got, &data[100..110]);

    let clamped = s
        .read(&hash, Some(199_990..999_999))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(clamped.range, 199_990..200_000);

    assert!(s.delete(&hash).await.unwrap());
    assert!(!s.delete(&hash).await.unwrap());
    assert!(s.read(&hash, None).await.unwrap().is_none());
    let leftovers: Vec<_> = std::fs::read_dir(dir.path().join("objects"))
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty());
}

#[tokio::test]
async fn an_oversized_stream_is_refused_and_leaves_nothing() {
    let (s, dir) = store().await;
    let err = s
        .put_stream(
            Box::pin(std::io::Cursor::new(vec![7u8; 1000])),
            Keying::Blob { len: 1000 },
            Some(999),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(err, PynError::ObjectTooLarge { limit: 999 }),
        "{err}"
    );
    let entries = std::fs::read_dir(dir.path().join("objects"))
        .unwrap()
        .count();
    assert_eq!(entries, 0);
}

fn files_named(dir: &std::path::Path, suffix: &str) -> usize {
    files_ending(dir, suffix).len()
}

#[tokio::test]
async fn compressible_objects_are_stored_compressed_and_read_back_whole_or_in_ranges() {
    let (s, dir) = store().await;
    let text: Vec<u8> = "the quick brown fox jumps over the lazy dog\n"
        .repeat(5000)
        .into_bytes();
    let hash = s.put(text.clone()).await.unwrap();
    assert_eq!(files_named(dir.path(), ".zst"), 1);
    let on_disk: u64 = files_ending(dir.path(), "")
        .iter()
        .map(|f| f.metadata().unwrap().len())
        .sum();
    assert!(on_disk < text.len() as u64 / 10, "{on_disk}");

    assert_eq!(s.size(&hash).await.unwrap(), Some(text.len() as u64));
    assert!(s.exists(&hash).await.unwrap());
    assert_eq!(s.get(&hash).await.unwrap().unwrap(), text);
    assert_eq!(s.put(text.clone()).await.unwrap(), hash, "idempotent");
    assert_eq!(files_named(dir.path(), ".zst"), 1);

    let mut part = s.read(&hash, Some(1000..1100)).await.unwrap().unwrap();
    assert_eq!(
        (part.total, part.range.clone()),
        (text.len() as u64, 1000..1100)
    );
    let mut got = Vec::new();
    tokio::io::AsyncReadExt::read_to_end(&mut part.reader, &mut got)
        .await
        .unwrap();
    assert_eq!(got, &text[1000..1100]);

    assert!(s.delete(&hash).await.unwrap());
    assert!(!s.exists(&hash).await.unwrap());
    assert_eq!(files_named(dir.path(), ".zst"), 0);
}

#[tokio::test]
async fn incompressible_and_tiny_objects_stay_raw() {
    let (s, dir) = store().await;
    let mut x = 0x2545F4914F6CDD1Du64;
    let noise: Vec<u8> = (0..100_000)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect();
    let a = s.put(noise.clone()).await.unwrap();
    let b = s.put(b"tiny".to_vec()).await.unwrap();
    assert_eq!(files_named(dir.path(), ".zst"), 0);
    assert_eq!(s.get(&a).await.unwrap().unwrap(), noise);
    assert_eq!(s.get(&b).await.unwrap().unwrap(), b"tiny");
}

#[tokio::test]
async fn a_damaged_compressed_object_is_an_error_not_a_short_read() {
    let (s, dir) = store().await;
    let text = "abc ".repeat(20_000).into_bytes();
    let hash = s.put(text).await.unwrap();
    let packed = files_ending(dir.path(), ".zst").pop().unwrap();
    let mut bytes = std::fs::read(&packed).unwrap();
    let keep = bytes.len() / 2;
    bytes.truncate(keep);
    std::fs::write(&packed, bytes).unwrap();
    assert!(s.get(&hash).await.is_err());
}

#[tokio::test]
async fn chunked_objects_on_disk_share_chunks_compress_and_delete() {
    let (fs, dir) = store().await;
    let s = pyn_core::ChunkedStore::new(fs);
    let text: Vec<u8> = "line of source text that repeats\n"
        .repeat(200_000)
        .into_bytes();
    let hash = s.put(text.clone()).await.unwrap();
    assert_eq!(manifest_files(dir.path()), 1);
    assert!(
        files_named(dir.path(), ".zst") >= 1,
        "chunks are compressed too"
    );
    assert_eq!(s.size(&hash).await.unwrap(), Some(text.len() as u64));
    assert_eq!(s.get(&hash).await.unwrap().unwrap(), text);
    let mut part = s
        .read(&hash, Some(1_500_000..1_500_100))
        .await
        .unwrap()
        .unwrap();
    let mut got = Vec::new();
    tokio::io::AsyncReadExt::read_to_end(&mut part.reader, &mut got)
        .await
        .unwrap();
    assert_eq!(got, &text[1_500_000..1_500_100]);
    assert!(s.delete(&hash).await.unwrap());
    assert!(!s.exists(&hash).await.unwrap());
    assert_eq!(manifest_files(dir.path()), 0);
}

fn manifest_files(dir: &std::path::Path) -> usize {
    files_ending(dir, "")
        .iter()
        .filter(|f| f.to_string_lossy().contains("/manifests/"))
        .count()
}

#[tokio::test]
async fn listing_skips_temp_files_and_foreign_names_and_lists_compressed_objects_once() {
    let (backend, dir) = backend().await;
    let root = dir.path().join("objects");
    let store = backend.store(&space());
    let packed = store.put(vec![b'a'; 100_000]).await.unwrap();
    let plain = store.put(b"plain".to_vec()).await.unwrap();
    store.put_manifest(&packed, b"m".to_vec()).await.unwrap();
    std::fs::write(root.join(".tmp-abc"), b"x").unwrap();
    std::fs::create_dir(root.join("u1/r1/zz")).unwrap();
    std::fs::write(root.join("u1/r1/zz/junk"), b"x").unwrap();
    let shard = root.join("u1/r1/chunks").join(&packed.to_hex()[..2]);
    std::fs::write(shard.join("junk"), b"x").unwrap();

    let page = store.list_keys(None, 1000).await.unwrap();
    let mut names: Vec<_> = page.keys.iter().map(|k| k.name()).collect();
    names.sort();
    let mut want = vec![
        packed.to_hex(),
        format!("{}.cm", packed.to_hex()),
        plain.to_hex(),
    ];
    want.sort();
    assert_eq!(names, want);

    let everything = backend.list_all(None, 1000).await.unwrap();
    assert_eq!(everything.keys.len(), 3);
    assert!(everything.keys.iter().all(|(s, _)| *s == space()));
}

#[tokio::test]
async fn keys_sit_under_owner_repository_and_kind_on_disk() {
    let (backend, dir) = backend().await;
    let root = dir.path().join("objects");
    let content = backend.store(&space());
    let id = content.put(b"on disk".to_vec()).await.unwrap();
    let whole = content.put(b"owner".to_vec()).await.unwrap();
    content.put_manifest(&whole, b"m".to_vec()).await.unwrap();
    let scope = RepoScope::new(AccountId::new("u1"), RepoId::new("r1"));
    let lfs = backend.store(&Space::repo(&scope, Area::Lfs));
    let big = lfs.put(b"lfs bytes".to_vec()).await.unwrap();
    let avatars = backend.store(&Space::Avatars(AccountId::new("u1")));
    let avatar = avatars.put_chunk(b"avatar".to_vec()).await.unwrap();
    let at = |rel: &str, hex: &str| root.join(rel).join(&hex[..2]).join(&hex[2..]);
    assert!(at("u1/r1/chunks", &id.to_hex()).is_file());
    assert!(at("u1/r1/manifests", &whole.to_hex()).is_file());
    assert!(at("u1/r1/lfs", &big.to_hex()).is_file());
    assert!(at("u1/avatars", &avatar.to_hex()).is_file());
    assert!(avatars.put_manifest(&whole, b"m".to_vec()).await.is_err());
    assert_eq!(
        std::fs::read_dir(&root).unwrap().count(),
        1,
        "only the owner's directory"
    );
}

#[tokio::test]
async fn a_repository_is_removed_by_its_directory_and_the_marker_is_written_once() {
    let (backend, dir) = backend().await;
    let root = dir.path().join("objects");
    let scope = RepoScope::new(AccountId::new("u1"), RepoId::new("r1"));
    backend.store(&space()).put(b"x".to_vec()).await.unwrap();
    assert!(root.join("u1/r1").is_dir());
    backend.delete_repo(&scope).await.unwrap();
    assert!(!root.join("u1/r1").exists());
    assert!(
        !root.join("u1").exists(),
        "the emptied owner directory goes too"
    );
    pyn_core::ensure_layout(&backend).await.unwrap();
    let marker = std::fs::metadata(root.join(pyn_core::LAYOUT_MARKER)).unwrap();
    pyn_core::ensure_layout(&backend).await.unwrap();
    let again = std::fs::metadata(root.join(pyn_core::LAYOUT_MARKER)).unwrap();
    assert_eq!(marker.modified().unwrap(), again.modified().unwrap());
    let flat = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(flat.path().join("ab")).unwrap();
    std::fs::write(flat.path().join("ab/cdef"), b"old").unwrap();
    let old = FsObjectStore::open(flat.path()).await.unwrap();
    let err = pyn_core::ensure_layout(&old).await.unwrap_err();
    assert!(
        err.to_string().contains(pyn_core::FLAT_LAYOUT_REFUSAL),
        "{err}"
    );
}
