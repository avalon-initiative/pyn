//! A lock request names the commit its copy is based on, and the server takes the path's revision there as the base
//! (decision #1518): the rollback cases of `docs/concepts/shared-and-exclusive.md`.

use super::push::{build, build_merge, objects, set};
use super::push_merge::{push, seeded, server_moved};
use super::{Harness, Store, blob, harness, path, user, who};
use crate::{Lock, ObjectId, PynError, RevisionId};

const E: &str = "Content/e.umap";

async fn lock_from(h: &Harness, branch: &str, by: &str, commit: &ObjectId) -> crate::Result<Lock> {
    h.svc
        .checkout_from(branch, &path(E), &user(by), &commit.to_hex())
        .await
}

async fn stale(h: &Harness, branch: &str, commit: &ObjectId, expected: u64, actual: u64) {
    let err = lock_from(h, branch, "carol", commit).await.unwrap_err();
    assert!(
        matches!(err, PynError::StaleBase { expected: e, actual: a, .. }
            if e == Some(RevisionId(expected)) && a == Some(RevisionId(actual))),
        "{err}"
    );
    assert!(
        h.svc.locks().await.unwrap().is_empty(),
        "a refusal takes no lock"
    );
}

async fn granted_and_released(h: &Harness, branch: &str, commit: &ObjectId) {
    lock_from(h, branch, "carol", commit).await.unwrap();
    h.svc.release(&path(E), &user("carol")).await.unwrap();
}

pub async fn a_lock_from_an_older_commit_passes_only_if_the_path_is_unchanged_since(store: Store) {
    let h = harness(store);
    let (files, base) = seeded(&h).await;
    let (mut theirs, s1) = server_moved(&h, &files, &base).await;
    set(&mut theirs, "Source/a.cpp", blob(&h, "shared only\n").await);
    let s2 = build(&theirs, Some(s1.id), "shared only", 3);
    push(&h, "bob", &[&s2]).await.unwrap();

    granted_and_released(&h, "main", &s2.id).await;
    // A reset to s1 keeps the path's current revision; a reset to base does not.
    granted_and_released(&h, "main", &s1.id).await;
    stale(&h, "main", &base.id, 1, 2).await;

    // A path no commit has, absent on both sides, has the same base.
    h.svc
        .checkout_from(
            "main",
            &path("Content/new.umap"),
            &user("carol"),
            &base.id.to_hex(),
        )
        .await
        .unwrap();
}

pub async fn a_restore_of_an_older_version_is_a_new_head_to_lock_from(store: Store) {
    let h = harness(store);
    let (files, base) = seeded(&h).await;
    let (_, s1) = server_moved(&h, &files, &base).await;
    lock_from(&h, "main", "alice", &s1.id).await.unwrap();
    let restored = h
        .svc
        .restore(
            &who("alice"),
            &path(E),
            RevisionId(1),
            RevisionId(2),
            &format!("{E}@r2"),
            None,
        )
        .await
        .unwrap();
    assert_eq!(restored.id, RevisionId(3));
    let tip = h.svc.head_of("main").await.unwrap().unwrap();

    granted_and_released(&h, "main", &tip).await;
    stale(&h, "main", &s1.id, 2, 3).await;
    // The restored content is r1's, but a copy at r1 has not seen r2 or the restore.
    stale(&h, "main", &base.id, 1, 3).await;
}

pub async fn a_merge_that_keeps_a_branchs_older_version_moves_the_base_to_the_merge(store: Store) {
    let h = harness(store);
    let (files, base) = seeded(&h).await;
    let mut on_feature = files.clone();
    set(&mut on_feature, "Source/a.cpp", blob(&h, "feature\n").await);
    let f1 = build(&on_feature, Some(base.id), "feature work", 2);
    h.svc
        .push_commits(&who("alice"), "feature", objects(&[&f1]))
        .await
        .unwrap();
    let (theirs, s1) = server_moved(&h, &files, &base).await;

    // Main merges feature and keeps feature's older e (r1's content) over r2, under the merger's lock.
    lock_from(&h, "main", "alice", &s1.id).await.unwrap();
    let mut kept = theirs.clone();
    set(&mut kept, "Source/a.cpp", on_feature["Source/a.cpp"].1);
    set(&mut kept, E, files[E].1);
    let merge = build_merge(&kept, vec![s1.id, f1.id], "keep feature's e", 4);
    let pushed = push(&h, "alice", &[&merge]).await.unwrap();
    let made = pushed.revisions.iter().find(|r| r.path == path(E)).unwrap();
    assert_eq!((made.id, made.base), (RevisionId(3), Some(RevisionId(2))));

    granted_and_released(&h, "main", &merge.id).await;
    stale(&h, "main", &s1.id, 2, 3).await;
    // Feature's tip is in main's history now, but its copy is r1, older than the merge's r3.
    stale(&h, "main", &f1.id, 1, 3).await;
    // On feature itself r1 is still the current revision.
    granted_and_released(&h, "feature", &f1.id).await;
}

pub async fn a_lock_from_another_branchs_commit_compares_its_revision(store: Store) {
    let h = harness(store);
    let (files, base) = seeded(&h).await;
    let mut on_feature = files.clone();
    set(&mut on_feature, "Source/a.cpp", blob(&h, "feature\n").await);
    let f1 = build(&on_feature, Some(base.id), "feature work", 2);
    h.svc
        .push_commits(&who("alice"), "feature", objects(&[&f1]))
        .await
        .unwrap();

    // Never pushed: the server cannot know which revision it holds.
    let local = build(&on_feature, Some(f1.id), "local only", 3);
    let err = lock_from(&h, "main", "carol", &local.id).await.unwrap_err();
    assert!(matches!(err, PynError::CommitNotFound(_)), "{err}");
    assert_eq!(err.code(), "commit_not_found");
    assert!(h.svc.locks().await.unwrap().is_empty());

    // A commit only feature has, with main's current revision of the path.
    granted_and_released(&h, "main", &f1.id).await;
    granted_and_released(&h, "feature", &f1.id).await;

    // Main moves on: feature's revision is older than main's.
    server_moved(&h, &files, &base).await;
    stale(&h, "main", &f1.id, 1, 2).await;
    granted_and_released(&h, "feature", &f1.id).await;
}

pub async fn a_deleted_or_not_yet_added_path_is_a_base_like_any_other(store: Store) {
    let h = harness(store);
    let (map, a) = (path(E), "Source/a.cpp");
    let mut files = super::push::Files::new();
    set(&mut files, a, blob(&h, "a\n").await);
    let c0 = build(&files, None, "before the map", 1);
    push(&h, "alice", &[&c0]).await.unwrap();

    lock_from(&h, "main", "alice", &c0.id).await.unwrap();
    set(&mut files, E, blob(&h, "e0").await);
    let c1 = build(&files, Some(c0.id), "add the map", 2);
    push(&h, "alice", &[&c1]).await.unwrap();
    // The base commit predates the path, the branch has it.
    let err = lock_from(&h, "main", "carol", &c0.id).await.unwrap_err();
    assert!(
        matches!(
            err,
            PynError::StaleBase {
                expected: None,
                actual: Some(RevisionId(1)),
                ..
            }
        ),
        "{err}"
    );

    lock_from(&h, "main", "alice", &c1.id).await.unwrap();
    files.remove(E);
    let c2 = build(&files, Some(c1.id), "delete the map", 3);
    push(&h, "alice", &[&c2]).await.unwrap();
    assert!(h.svc.revision_on("main", &map).await.unwrap().is_none());
    // Present at the base commit, deleted on the branch.
    stale(&h, "main", &c1.id, 1, 2).await;
    // No file on either side, whether never added or deleted.
    granted_and_released(&h, "main", &c0.id).await;
    granted_and_released(&h, "main", &c2.id).await;

    lock_from(&h, "main", "alice", &c2.id).await.unwrap();
    set(&mut files, E, blob(&h, "e again").await);
    let c3 = build(&files, Some(c2.id), "add it back", 4);
    push(&h, "alice", &[&c3]).await.unwrap();
    // Deleted at the base commit, present on the branch.
    stale(&h, "main", &c2.id, 2, 3).await;
    granted_and_released(&h, "main", &c3.id).await;
}

pub async fn a_base_commit_is_checked_after_the_path_branch_and_repository(store: Store) {
    let h = harness(store);
    let (files, base) = seeded(&h).await;
    let lock = |branch: &'static str, p: &'static str, spec: &'static str| {
        let svc = h.svc.clone();
        async move {
            svc.checkout_from(branch, &path(p), &user("carol"), spec)
                .await
                .unwrap_err()
                .code()
        }
    };
    assert_eq!(lock("main", "Source/a.cpp", "zz").await, "not_exclusive");
    assert_eq!(lock("nope", E, "zz").await, "branch_not_found");
    h.writes.freeze(&user("owner"), "plan lapsed");
    assert_eq!(lock("main", E, "zz").await, "owner_frozen");
    h.writes.unfreeze(&user("owner"));

    assert_eq!(lock("main", E, "").await, "invalid_request");
    assert_eq!(lock("main", E, "not hex").await, "invalid_request");
    assert_eq!(lock("main", E, "abc").await, "commit_not_found");
    let upper = base.id.to_hex().to_ascii_uppercase();
    granted_and_released(&h, "main", &base.id).await;
    h.svc
        .checkout_from("main", &path(E), &user("carol"), &upper)
        .await
        .unwrap();
    h.svc.release(&path(E), &user("carol")).await.unwrap();

    // Two pushed commits whose ids share their first `MIN_COMMIT_PREFIX` digits.
    let mut files = files;
    set(&mut files, "Source/a.cpp", blob(&h, "changed\n").await);
    let mut seen = std::collections::HashMap::new();
    let (first, second) = (0..)
        .find_map(|n| {
            let c = build(&files, Some(base.id), &format!("try {n}"), n);
            let prefix = c.id.to_hex()[..crate::service::MIN_COMMIT_PREFIX].to_string();
            seen.insert(prefix, c).map(|old| {
                let again = build(&files, Some(base.id), &format!("try {n}"), n);
                (old, again)
            })
        })
        .unwrap();
    push(&h, "alice", &[&first]).await.unwrap();
    h.svc
        .push_commits(&who("alice"), "other", objects(&[&second]))
        .await
        .unwrap();
    let prefix = &first.id.to_hex()[..crate::service::MIN_COMMIT_PREFIX];
    let err = h
        .svc
        .checkout_from("main", &path(E), &user("carol"), prefix)
        .await
        .unwrap_err();
    assert_eq!(err.code(), "ambiguous_commit", "{err}");
    assert!(h.svc.locks().await.unwrap().is_empty());
}
