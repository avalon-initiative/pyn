//! A lock request names the commit its copy is based on, and the server takes the path's revision there as the base
//! (decision #1518): the rollback cases of `docs/concepts/shared-and-exclusive.md`.

use super::push::{build, build_merge, objects, set};
use super::push_merge::{push, seeded, server_moved};
use super::{Harness, Store, blob, harness, path, user, who};
use crate::{Lock, ObjectId, PynError, RevisionId};

const E: &str = "Content/e.umap";

async fn lock_from(h: &Harness, branch: &str, by: &str, commit: &ObjectId) -> crate::Result<Lock> {
    h.svc
        .checkout_from(branch, &path(E), &user(by), commit)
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
        .checkout_from("main", &path("Content/new.umap"), &user("carol"), &base.id)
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

pub async fn a_lock_from_a_commit_the_branch_does_not_have_is_refused(store: Store) {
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

    // Another branch's commit is not a version of this branch, even with the same revision of the path.
    let err = lock_from(&h, "main", "carol", &f1.id).await.unwrap_err();
    assert!(
        matches!(err, PynError::BaseNotOnBranch { ref commit, ref branch }
            if *commit == f1.id.to_hex() && branch == "main"),
        "{err}"
    );
    assert_eq!(err.code(), "base_not_on_branch");
    assert!(h.svc.locks().await.unwrap().is_empty());

    // The branch the commit is on takes it.
    granted_and_released(&h, "feature", &f1.id).await;
    granted_and_released(&h, "feature", &base.id).await;
}
