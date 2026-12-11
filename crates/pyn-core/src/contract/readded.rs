//! A file added again after a deletion on a side branch was written without a lock, so putting it over the default
//! branch's file needs the writer's (pyn#2189).

use super::push::{Files, build_merge, set};
use super::push_merge::push;
use super::{Harness, Store, blob, harness, path, user, who};
use crate::{
    ChangeEntry, Deletion, FastForward, FileMode, MergeRequest, ObjectId, PynError, RevisionId,
};

const MAP: &str = "Content/a.umap";

async fn head(h: &Harness, branch: &str) -> ObjectId {
    h.svc.head_of(branch).await.unwrap().unwrap()
}

async fn checkin(h: &Harness, branch: &str, who_: &str, p: &str, text: &str) {
    let content = blob(h, text).await;
    let (p, person) = (path(p), who(who_));
    h.svc
        .checkin_on(
            branch,
            &person,
            &p,
            content,
            FileMode::Regular,
            None,
            text.into(),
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
    let deletion = Deletion {
        path: path(MAP),
        base: Some(base.id),
    };
    h.svc
        .checkin_changes_on(
            "gone",
            &who("alice"),
            Vec::<ChangeEntry>::new(),
            vec![deletion],
            "delete".into(),
        )
        .await
        .unwrap();
    h.svc
        .create_branch(&who("alice"), "again", Some("gone"))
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

pub async fn a_file_added_again_in_another_spelling_needs_the_lock(store: Store) {
    let h = harness(store);
    readded(&h, "Content/A.umap", "other").await;
    let before = head(&h, "main").await;
    let request = merge_of("main", FastForward::Allow);
    let err = h.svc.merge(&who("carol"), request).await.unwrap_err();
    needs_lock(err, "Content/A.umap");
    assert_eq!(head(&h, "main").await, before);
}
