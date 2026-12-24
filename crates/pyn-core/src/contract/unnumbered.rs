//! Branch reads and writes of shared files that have no revision rows.

use std::collections::BTreeMap;

use super::push::{build, build_merge, set};
use super::push_merge::{push, seeded, server_moved};
use super::{Harness, Store, blob, harness, path, put_on, user, who};
use crate::{
    ArchiveLimits, Base, DiffOptions, FastForward, FileMode, MergeRequest, Mode, ObjectId,
    PynError, RepoId, RepoPath, RevisionId,
};

/// The shared paths the history writes; a caller takes their revisions away.
const SHARED: [&str; 4] = [
    "Source/a.cpp",
    "Source/gone.cpp",
    "Source/sub/b.cpp",
    "top.txt",
];
const MAP: &str = "Content/m.umap";

/// Reads branches before and after `forget` drops the revisions of the shared files: only their numbers may go.
pub async fn shared_files_read_the_same_without_revisions<F, Fut>(store: Store, forget: F)
where
    F: FnOnce(RepoId, Vec<RepoPath>) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let h = harness(store.clone());
    let map = path(MAP);
    for name in SHARED {
        put_on(&h, "main", "alice", &path(name), name, None).await;
    }
    h.svc.checkout(&map, &user("alice"), None).await.unwrap();
    put_on(&h, "main", "alice", &map, "m1", None).await;
    h.svc
        .create_branch(&who("alice"), "f", Some("main"))
        .await
        .unwrap();
    put_on(&h, "f", "alice", &path("Source/a.cpp"), "changed", Some(1)).await;
    put_on(&h, "f", "alice", &path("Source/sub/new.txt"), "new", None).await;
    h.svc
        .checkin_changes_on(
            "f",
            &who("alice"),
            Vec::new(),
            vec![crate::Deletion {
                path: path("Source/gone.cpp"),
                base: Some(RevisionId(1)),
            }],
            "remove".into(),
        )
        .await
        .unwrap();

    let read = || {
        let h = &h;
        let map = map.clone();
        async move {
            let at = h.svc.read_at(Some("f"), None).await.unwrap();
            let head = at.commit.unwrap();
            let snapshot = h.svc.snapshot(Some(&head)).await.unwrap();
            let files = h.svc.files_at(&at, None, 100).await.unwrap();
            let compare = h.svc.compare(None, "f").await.unwrap();
            let diff = h.svc.diff(None, "f", DiffOptions::default()).await.unwrap();
            let one = h.svc.commit_diff(&head, 3).await.unwrap();
            let tree = h.svc.tree_at(&at, Some(&path("Source"))).await.unwrap();
            let summary = h.svc.summary_at(&at, 0).await.unwrap();
            let size = h
                .svc
                .archive_size(&at, ArchiveLimits::default())
                .await
                .unwrap();
            let (_, bytes) = h
                .svc
                .read_on("f", &path("Source/a.cpp"), None)
                .await
                .unwrap();
            let lines = h
                .svc
                .file_lines("f", &path("Source/a.cpp"), 1, None)
                .await
                .unwrap();
            let numbers: Vec<_> = snapshot
                .entries
                .iter()
                .map(|e| (e.path.to_string(), e.revision.as_ref().map(|r| r.id.0)))
                .collect();
            let content: Vec<_> = snapshot
                .entries
                .iter()
                .map(|e| (e.path.clone(), e.mode, e.content, e.file_mode))
                .collect();
            assert!(
                files
                    .iter()
                    .any(|f| f.path == map && f.mode == Mode::Exclusive)
            );
            (
                numbers,
                lines.revision,
                (
                    content,
                    files
                        .into_iter()
                        .map(|f| (f.path, f.content, f.file_mode))
                        .collect::<Vec<_>>(),
                    compare.changes,
                    (diff.files, one.files),
                    tree.into_iter()
                        .map(|e| (e.path, e.mode))
                        .collect::<Vec<_>>(),
                    (summary.files, summary.exclusive_files, size),
                    (bytes, lines.lines),
                ),
            )
        }
    };
    let (numbers, lines, same) = read().await;
    assert!(numbers.iter().all(|(_, n)| n.is_some()));
    assert_eq!(lines, Some(2));

    let shared: Vec<RepoPath> = SHARED
        .iter()
        .chain(&["Source/sub/new.txt"])
        .map(|p| path(p))
        .collect();
    forget(h.svc.repo().clone(), shared).await;

    let (numbers, lines, after) = read().await;
    assert_eq!(after, same);
    assert_eq!(lines, None);
    for (name, number) in numbers {
        assert_eq!(number, (name == MAP).then_some(1), "{name}");
    }

    // A read ahead stops at its byte cap, after the first tree.
    let head = h
        .svc
        .read_at(Some("f"), None)
        .await
        .unwrap()
        .commit
        .unwrap();
    let repo = h.svc.repo();
    let root = store.get_commit(repo, &head).await.unwrap().unwrap().tree;
    for (cap, count) in [(0, 1), (usize::MAX, 2)] {
        let found = store.get_trees(repo, &[root, root], cap).await.unwrap();
        assert_eq!(found.len(), count, "cap {cap}");
    }

    let report = h.svc.verify(None, false).await.unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    let one = h.svc.verify(Some(&path("top.txt")), false).await.unwrap();
    assert_eq!((one.paths, one.revisions), (1, 0));
    assert!(matches!(
        h.svc.verify(Some(&path("never.txt")), false).await,
        Err(PynError::PathNotFound(_))
    ));

    // The pointers a fetch carries are the revisions that exist.
    let page = h.svc.fetch(&crate::FetchQuery::default()).await.unwrap();
    let pointed: Vec<_> = page.commits.iter().flat_map(|c| &c.pointers).collect();
    assert!(!pointed.is_empty() && pointed.iter().all(|r| r.path == map));
}

/// The shared paths `shared_files_write_without_revisions` writes.
const WRITTEN: [&str; 5] = ["a.txt", "b.txt", "gone.txt", "new.txt", "removed.txt"];

async fn head(h: &Harness, branch: &str) -> ObjectId {
    h.svc.head_of(branch).await.unwrap().unwrap()
}

async fn files(h: &Harness, branch: &str) -> Vec<(String, Vec<u8>)> {
    let at = h.svc.read_at(Some(branch), None).await.unwrap();
    let mut out = Vec::new();
    for file in h.svc.files_at(&at, None, 100).await.unwrap() {
        let (_, bytes) = h.svc.read_on(branch, &file.path, None).await.unwrap();
        out.push((file.path.to_string(), bytes.to_vec()));
    }
    out
}

fn expected(list: &[(&str, &str)]) -> Vec<(String, Vec<u8>)> {
    list.iter()
        .map(|(p, text)| (p.to_string(), text.as_bytes().to_vec()))
        .collect()
}

fn merge(source: &str, target: &str) -> MergeRequest {
    MergeRequest {
        source: source.to_string(),
        target: Some(target.to_string()),
        fast_forward: FastForward::Allow,
        message: None,
        expect_target: None,
        resolutions: Vec::new(),
    }
}

async fn write_from(h: &Harness, p: &str, text: &str, commit: &ObjectId) -> crate::Result<()> {
    let content = blob(h, text).await;
    let base = Base::Commit(commit.to_hex());
    h.svc
        .checkin_based(
            "main",
            &who("alice"),
            &path(p),
            content,
            FileMode::Regular,
            &base,
            text.into(),
        )
        .await
        .map(drop)
}

/// Merges, fast-forwards, unmerged changes and stale detection once `forget` has dropped the revisions of the shared
/// files: trees alone answer them.
pub async fn shared_files_write_without_revisions<F, Fut>(store: Store, forget: F)
where
    F: FnOnce(RepoId, Vec<RepoPath>) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let h = harness(store.clone());
    let map = path(MAP);
    for name in ["a.txt", "b.txt", "gone.txt", "removed.txt"] {
        put_on(&h, "main", "alice", &path(name), name, None).await;
    }
    h.svc.checkout(&map, &user("alice"), None).await.unwrap();
    put_on(&h, "main", "alice", &map, "m1", None).await;
    h.svc
        .create_branch(&who("alice"), "f", Some("main"))
        .await
        .unwrap();
    put_on(&h, "f", "alice", &path("a.txt"), "changed", Some(1)).await;
    put_on(&h, "f", "alice", &path("new.txt"), "new", None).await;
    let deletion = crate::Deletion {
        path: path("gone.txt"),
        base: Some(RevisionId(1)),
    };
    h.svc
        .checkin_changes_on("f", &who("alice"), Vec::new(), vec![deletion], "rm".into())
        .await
        .unwrap();
    h.svc
        .create_branch(&who("alice"), "g", Some("f"))
        .await
        .unwrap();
    put_on(&h, "g", "alice", &path("new.txt"), "newer", Some(1)).await;
    let before = head(&h, "main").await;
    put_on(&h, "main", "alice", &path("b.txt"), "main", Some(1)).await;

    let shared = WRITTEN.iter().map(|p| path(p)).collect();
    forget(h.svc.repo().clone(), shared).await;

    let unmerged = h
        .svc
        .unmerged_changes("main", &path("a.txt"))
        .await
        .unwrap();
    let found: Vec<_> = unmerged
        .iter()
        .map(|c| (c.branch.as_str(), c.revision))
        .collect();
    assert_eq!(found, [("f", None), ("g", None)]);

    let ahead = h.svc.merge(&who("alice"), merge("g", "f")).await.unwrap();
    assert_eq!(ahead.commit, Some(head(&h, "g").await));
    assert_eq!(files(&h, "f").await, files(&h, "g").await);

    let done = h
        .svc
        .merge(&who("alice"), merge("f", "main"))
        .await
        .unwrap();
    assert!(done.conflicts.is_empty(), "{:?}", done.conflicts);
    let merged = expected(&[
        (MAP, "m1"),
        ("a.txt", "changed"),
        ("b.txt", "main"),
        ("new.txt", "newer"),
        ("removed.txt", "removed.txt"),
    ]);
    assert_eq!(files(&h, "main").await, merged);
    let counts = store
        .head_counts(h.svc.repo(), &head(&h, "main").await)
        .await
        .unwrap();
    assert_eq!((counts.files, counts.exclusive_files), (5, 1));
    let unmerged = h
        .svc
        .unmerged_changes("main", &path("a.txt"))
        .await
        .unwrap();
    assert!(unmerged.is_empty(), "{unmerged:?}");

    let err = write_from(&h, "b.txt", "late", &before).await.unwrap_err();
    assert!(matches!(err, PynError::StaleBase { .. }), "{err}");
    let now = head(&h, "main").await;
    write_from(&h, "b.txt", "on time", &now).await.unwrap();

    let commits = BTreeMap::from([(path("removed.txt"), now.to_hex())]);
    let deletion = crate::Deletion {
        path: path("removed.txt"),
        base: None,
    };
    h.svc
        .checkin_changes_from(
            "main",
            &who("alice"),
            Vec::new(),
            vec![deletion],
            &commits,
            "rm".into(),
        )
        .await
        .unwrap();
    let left = files(&h, "main").await;
    assert!(left.iter().all(|(p, _)| p != "removed.txt"), "{left:?}");

    // Another spelling of a file only the trees hold is still refused.
    let content = blob(&h, "clash").await;
    let err = h
        .svc
        .checkin_on(
            "main",
            &who("alice"),
            &path("a.TXT"),
            content,
            FileMode::Regular,
            None,
            "clash".into(),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, PynError::PathCollision { .. }), "{err}");

    let report = h.svc.verify(None, false).await.unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
}

/// A pushed merge commit takes the other side's shared file from its tree once `forget` has dropped its revisions.
pub async fn a_pushed_merge_takes_shared_files_without_revisions<F, Fut>(store: Store, forget: F)
where
    F: FnOnce(RepoId, Vec<RepoPath>) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let h = harness(store.clone());
    let (files, base) = seeded(&h).await;
    let (theirs, server) = server_moved(&h, &files, &base).await;
    let shared = vec![path("Source/a.cpp"), path("Source/b.cpp")];
    forget(h.svc.repo().clone(), shared).await;

    let changed = blob(&h, "a changed\n").await;
    let mut ours = files.clone();
    set(&mut ours, "Source/a.cpp", changed);
    let local = build(&ours, Some(base.id), "local", 3);
    let mut merged = theirs.clone();
    set(&mut merged, "Source/a.cpp", changed);
    let merge = build_merge(&merged, vec![local.id, server.id], "Merge", 4);
    let pushed = push(&h, "alice", &[&local, &merge]).await.unwrap();

    let made: Vec<&str> = pushed.revisions.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(made, ["Source/a.cpp"], "only the local commit made one");
    assert_eq!(head(&h, "main").await, merge.id);
    let counts = store.head_counts(h.svc.repo(), &merge.id).await.unwrap();
    assert_eq!((counts.files, counts.exclusive_files), (3, 1));
    let report = h.svc.verify(None, true).await.unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
}
