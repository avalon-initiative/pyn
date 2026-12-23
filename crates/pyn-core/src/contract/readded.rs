//! A file added again after a deletion on a side branch was written without a lock, so putting it over the default
//! branch's file needs the writer's (pyn#2189).

use super::push::{Files, build_merge, set};
use super::push_merge::push;
use super::{Harness, Store, blob, harness, path, user, who};
use crate::{
    ChangeEntry, Deletion, FastForward, FileMode, MergeRequest, ObjectId, PynError, Resolution,
    RevisionId,
};

const MAP: &str = "Content/a.umap";

async fn head(h: &Harness, branch: &str) -> ObjectId {
    h.svc.head_of(branch).await.unwrap().unwrap()
}

async fn checkin(h: &Harness, branch: &str, who_: &str, p: &str, text: &str) {
    checkin_on(h, branch, who_, p, text, None).await;
}

async fn checkin_on(
    h: &Harness,
    branch: &str,
    who_: &str,
    p: &str,
    text: &str,
    base: Option<RevisionId>,
) {
    let content = blob(h, text).await;
    let (p, person) = (path(p), who(who_));
    h.svc
        .checkin_on(
            branch,
            &person,
            &p,
            content,
            FileMode::Regular,
            base,
            text.into(),
        )
        .await
        .unwrap();
}

async fn delete(h: &Harness, branch: &str, base: RevisionId) {
    let deletion = Deletion {
        path: path(MAP),
        base: Some(base),
    };
    h.svc
        .checkin_changes_on(
            branch,
            &who("alice"),
            Vec::<ChangeEntry>::new(),
            vec![deletion],
            "delete".into(),
        )
        .await
        .unwrap();
}

/// Deletes `MAP` on a branch cut from `main` under alice's lock, then adds `added` on a branch cut from that one.
async fn readded(h: &Harness, added: &str, text: &str) {
    checkin(h, "main", "alice", "Source/a.cpp", "a").await;
    checkin(h, "main", "alice", MAP, "base").await;
    let base = h
        .svc
        .revision_on("main", &path(MAP))
        .await
        .unwrap()
        .unwrap();
    h.svc
        .create_branch(&who("alice"), "gone", Some("main"))
        .await
        .unwrap();
    h.svc
        .checkout_on("gone", &path(MAP), &user("alice"), Some(base.id))
        .await
        .unwrap();
    delete(h, "gone", base.id).await;
    h.svc
        .create_branch(&who("alice"), "again", Some("gone"))
        .await
        .unwrap();
    h.svc
        .checkout_on("again", &path(added), &user("carol"), None)
        .await
        .unwrap();
    checkin(h, "again", "carol", added, text).await;
}

fn merge_of(target: &str, fast_forward: FastForward) -> MergeRequest {
    MergeRequest {
        source: "again".into(),
        target: Some(target.into()),
        fast_forward,
        message: None,
        expect_target: None,
        resolutions: Vec::new(),
    }
}

fn needs_lock(err: PynError, p: &str) {
    assert!(
        matches!(&err, PynError::LockRequired(at) if at == &path(p)),
        "{err}"
    );
}

async fn lock_main_file(h: &Harness) {
    let base: RevisionId = h
        .svc
        .revision_on("main", &path(MAP))
        .await
        .unwrap()
        .unwrap()
        .id;
    h.svc
        .checkout(&path(MAP), &user("carol"), Some(base))
        .await
        .unwrap();
}

pub async fn a_file_added_again_needs_the_lock_to_replace_the_default_branches(store: Store) {
    let h = harness(store);
    readded(&h, MAP, "other").await;
    let before = head(&h, "main").await;
    for fast_forward in [FastForward::Allow, FastForward::Never] {
        let request = merge_of("main", fast_forward);
        let err = h.svc.merge(&who("carol"), request).await.unwrap_err();
        needs_lock(err, MAP);
        assert_eq!(head(&h, "main").await, before);
    }

    // The same through a pushed merge that takes the added file.
    let mut files = Files::new();
    set(&mut files, "Source/a.cpp", blob(&h, "a").await);
    set(&mut files, MAP, blob(&h, "other").await);
    let again = head(&h, "again").await;
    let merge = build_merge(&files, vec![before, again], "merge", 9);
    needs_lock(push(&h, "carol", &[&merge]).await.unwrap_err(), MAP);
    assert_eq!(head(&h, "main").await, before);

    lock_main_file(&h).await;
    let request = merge_of("main", FastForward::Allow);
    h.svc.merge(&who("carol"), request).await.unwrap();
    assert_eq!(head(&h, "main").await, again);
}

/// The old content again, or any other branch, needs no lock.
pub async fn a_file_added_again_unchanged_or_off_the_default_branch_needs_no_lock(store: Store) {
    let h = harness(store);
    readded(&h, MAP, "base").await;
    let again = head(&h, "again").await;
    let request = merge_of("main", FastForward::Allow);
    h.svc.merge(&who("carol"), request).await.unwrap();
    assert_eq!(head(&h, "main").await, again);
}

pub async fn a_file_added_again_may_replace_another_branches_without_a_lock(store: Store) {
    let h = harness(store);
    readded(&h, MAP, "other").await;
    checkin(&h, "main", "alice", "Source/b.cpp", "b").await;
    h.svc
        .create_branch(&who("alice"), "release", Some("main"))
        .await
        .unwrap();
    let request = merge_of("release", FastForward::Allow);
    h.svc.merge(&who("carol"), request).await.unwrap();
}

/// `early` is cut before `MAP` exists.
async fn early(h: &Harness) {
    checkin(h, "main", "alice", "Source/a.cpp", "a").await;
    h.svc
        .create_branch(&who("alice"), "early", Some("main"))
        .await
        .unwrap();
    checkin(h, "main", "alice", MAP, "base").await;
}

fn from_early(source: &str, target: &str, fast_forward: FastForward) -> MergeRequest {
    MergeRequest {
        source: source.into(),
        ..merge_of(target, fast_forward)
    }
}

async fn refused_from_early(h: &Harness) {
    let before = head(h, "main").await;
    for fast_forward in [FastForward::Allow, FastForward::Never] {
        let request = from_early("early", "main", fast_forward);
        let err = h.svc.merge(&who("carol"), request).await.unwrap_err();
        needs_lock(err, MAP);
        assert_eq!(head(h, "main").await, before);
    }
}

/// The branch never had a pointer for the file, so the revision it adds has no base.
pub async fn a_file_added_where_the_deletion_left_no_pointer_needs_the_lock(store: Store) {
    let h = harness(store);
    early(&h).await;
    let base = h
        .svc
        .revision_on("main", &path(MAP))
        .await
        .unwrap()
        .unwrap();
    h.svc
        .create_branch(&who("alice"), "gone", Some("main"))
        .await
        .unwrap();
    h.svc
        .checkout_on("gone", &path(MAP), &user("alice"), Some(base.id))
        .await
        .unwrap();
    delete(&h, "gone", base.id).await;
    checkin(&h, "early", "carol", "Source/b.cpp", "b").await;
    let request = from_early("gone", "early", FastForward::Allow);
    h.svc.merge(&who("carol"), request).await.unwrap();
    checkin(&h, "early", "carol", MAP, "other").await;
    refused_from_early(&h).await;
}

/// The addition is older than the locked edit it would replace.
pub async fn a_file_added_before_a_locked_edit_needs_the_lock_to_replace_it(store: Store) {
    let h = harness(store);
    early(&h).await;
    checkin(&h, "early", "carol", MAP, "other").await;
    let base = h
        .svc
        .revision_on("main", &path(MAP))
        .await
        .unwrap()
        .unwrap();
    h.svc
        .checkout(&path(MAP), &user("alice"), Some(base.id))
        .await
        .unwrap();
    checkin_on(&h, "main", "alice", MAP, "edited", Some(base.id)).await;

    // `early` settles the add/add for its own side, then gives the lock up.
    let held = h
        .svc
        .revision_on("early", &path(MAP))
        .await
        .unwrap()
        .unwrap();
    h.svc
        .checkout_on("early", &path(MAP), &user("carol"), Some(held.id))
        .await
        .unwrap();
    let mut request = from_early("main", "early", FastForward::Allow);
    request.resolutions = vec![Resolution {
        path: path(MAP),
        content: blob(&h, "other").await,
        file_mode: FileMode::Regular,
    }];
    h.svc.merge(&who("carol"), request).await.unwrap();
    h.svc.release(&path(MAP), &user("carol")).await.ok();
    refused_from_early(&h).await;
}

/// Edits whose history reaches the file they replace need no lock to merge.
pub async fn an_edited_file_merges_into_the_default_branch_without_a_lock(store: Store) {
    let h = harness(store);
    checkin(&h, "main", "alice", MAP, "base").await;
    h.svc
        .create_branch(&who("alice"), "early", Some("main"))
        .await
        .unwrap();
    for (n, text) in ["one", "two"].into_iter().enumerate() {
        let held = h
            .svc
            .revision_on("early", &path(MAP))
            .await
            .unwrap()
            .unwrap();
        h.svc
            .checkout_on("early", &path(MAP), &user("alice"), Some(held.id))
            .await
            .unwrap();
        checkin_on(&h, "early", "alice", MAP, text, Some(held.id)).await;
        assert_eq!(h.svc.locks().await.unwrap().len(), 0, "{n}");
    }
    let request = from_early("early", "main", FastForward::Allow);
    h.svc.merge(&who("carol"), request).await.unwrap();
}

pub async fn a_file_added_again_in_another_spelling_needs_the_lock(store: Store) {
    let h = harness(store);
    readded(&h, "Content/A.umap", "other").await;
    let before = head(&h, "main").await;
    let request = merge_of("main", FastForward::Allow);
    let err = h.svc.merge(&who("carol"), request).await.unwrap_err();
    needs_lock(err, "Content/A.umap");
    assert_eq!(head(&h, "main").await, before);
}

/// The arriving branch never had the file, so adding it there took no lock (decision #2666).
pub async fn a_merge_brings_no_file_back_to_a_branch_that_deleted_it_without_the_lock(
    store: Store,
) {
    let h = harness(store);
    early(&h).await;
    h.svc
        .create_branch(&who("alice"), "release", Some("main"))
        .await
        .unwrap();
    for branch in ["main", "release"] {
        let base = h.svc.revision_on(branch, &path(MAP)).await.unwrap();
        let base = base.unwrap().id;
        h.svc
            .checkout_on(branch, &path(MAP), &user("alice"), Some(base))
            .await
            .unwrap();
        delete(&h, branch, base).await;
        // The same deletion at the same second would be one commit.
        h.clock.advance(chrono::Duration::seconds(1));
    }
    checkin(&h, "early", "carol", "Content/A.umap", "other").await;

    for target in ["main", "release"] {
        let before = head(&h, target).await;
        for fast_forward in [FastForward::Allow, FastForward::Never] {
            let request = from_early("early", target, fast_forward);
            let err = h.svc.merge(&who("carol"), request).await.unwrap_err();
            needs_lock(err, "Content/A.umap");
            assert_eq!(head(&h, target).await, before);
        }
    }
    h.svc
        .checkout(&path("Content/A.umap"), &user("carol"), None)
        .await
        .unwrap();
    let request = from_early("early", "release", FastForward::Allow);
    h.svc.merge(&who("carol"), request).await.unwrap();
}
