//! Submodule entries (pyn#2559): kept in the tree, listed as links, never files.

use super::push::{Files, build, objects, set};
use super::{Harness, Store, blob, harness, who};
use crate::service::{MergePull, OpenPull};
use crate::{
    DiffOptions, FetchQuery, FileMode, LinkChange, MergeOutcome, ObjectId, PynError, RepoPath,
};

const SUB: &str = "Source/vendor/lib";

/// A SHA-1 commit id of another repository, padded as a SHA-256 tree holds it (pyn#2926).
fn other(n: u8) -> ObjectId {
    let mut bytes = [0; 32];
    bytes[..20].fill(n);
    ObjectId::from_bytes(crate::REPO_ALGORITHM, &bytes).unwrap()
}

fn link(files: &mut Files, n: u8) {
    files.insert(SUB.into(), (FileMode::Gitlink, other(n)));
}

fn moved(old: Option<u8>, new: Option<u8>, conflict: bool) -> LinkChange {
    LinkChange {
        path: RepoPath::new(SUB).unwrap(),
        old: old.map(other),
        new: new.map(other),
        conflict,
    }
}

async fn push(
    h: &Harness,
    branch: &str,
    files: &Files,
    parent: Option<ObjectId>,
    n: i64,
) -> ObjectId {
    let built = build(files, parent, "c", n);
    h.svc
        .push_commits(&who("alice"), branch, objects(&[&built]))
        .await
        .unwrap();
    built.id
}

async fn links_of(h: &Harness, at: &str, dir: &str) -> Vec<ObjectId> {
    let at = h.svc.read_at(None, Some(at)).await.unwrap();
    let dir = RepoPath::new(dir).unwrap();
    let found = h.svc.tree_links(&at, Some(&dir)).await.unwrap();
    found.into_iter().map(|l| l.commit).collect()
}

async fn sound(h: &Harness) {
    let report = h.svc.verify(None, true).await.unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
}

pub async fn a_submodule_is_kept_and_is_no_file(store: Store) {
    let h = harness(store);
    let a = blob(&h, "a").await;
    let mut files = Files::new();
    set(&mut files, "Source/a.cpp", a);
    let base = push(&h, "main", &files, None, 1).await;
    link(&mut files, 1);
    let built = build(&files, Some(base), "add", 2);
    let pushed = h
        .svc
        .push_commits_recorded(&who("alice"), "main", objects(&[&built]))
        .await
        .unwrap();
    assert!(pushed.revisions.is_empty());
    let added = built.id;
    link(&mut files, 2);
    let after = push(&h, "main", &files, Some(added), 3).await;

    assert_eq!(links_of(&h, "main", "Source/vendor").await, [other(2)]);
    assert_eq!(h.svc.summary(10).await.unwrap().files, 1);
    let at = h.svc.read_at(None, None).await.unwrap();
    let listed = h.svc.files_at(&at, None, 100).await.unwrap();
    assert_eq!(listed.len(), 1);
    let folder = RepoPath::new("Source").unwrap();
    let children = h.svc.tree_at(&at, Some(&folder)).await.unwrap();
    let names: Vec<&str> = children.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["vendor", "a.cpp"]);
    let vendor = RepoPath::new("Source/vendor").unwrap();
    assert!(h.svc.tree_at(&at, Some(&vendor)).await.unwrap().is_empty());

    let log = h.svc.commits(None, None).await.unwrap().commits;
    assert_eq!(log.len(), 3);
    let versions = h.svc.commit_versions(&log).await.unwrap();
    assert_eq!(versions.iter().map(Vec::len).sum::<usize>(), 1);
    let diff = h.svc.commit_diff(&after, 3).await.unwrap();
    assert!(diff.files.is_empty());
    assert_eq!(diff.submodules, [moved(Some(1), Some(2), false)]);
    let compared = h.svc.compare(Some(&base.to_hex()), "main").await.unwrap();
    assert!(compared.changes.is_empty());
    assert_eq!(compared.submodules, [moved(None, Some(2), false)]);

    let page = h.svc.fetch(&FetchQuery::default()).await.unwrap();
    let sent: Vec<_> = page.commits.iter().flat_map(|c| c.trees.clone()).collect();
    for tree in &built.trees {
        assert!(
            sent.contains(tree),
            "a tree with the link is sent as pushed"
        );
    }
    assert!(
        h.svc
            .blobs_between(&after, Some(&base))
            .await
            .unwrap()
            .is_empty()
    );

    let path = RepoPath::new(SUB).unwrap();
    let alice = who("alice");
    let refused = h.svc.checkin_on(
        "main",
        &alice,
        &path,
        a,
        FileMode::Regular,
        None,
        "over".into(),
    );
    assert!(matches!(refused.await, Err(PynError::InvalidRequest(_))));

    files.remove(SUB);
    push(&h, "main", &files, Some(after), 4).await;
    assert!(links_of(&h, "main", "Source").await.is_empty());
    sound(&h).await;
}

pub async fn an_import_keeps_the_submodules_of_its_history(store: Store) {
    let h = harness(store);
    let a = blob(&h, "a").await;
    let mut files = Files::new();
    set(&mut files, "Source/a.cpp", a);
    link(&mut files, 1);
    let first = build(&files, None, "with", 1);
    files.remove(SUB);
    let second = build(&files, Some(first.id), "dropped", 2);
    h.svc
        .push_commits(&who("alice"), "main", objects(&[&first, &second]))
        .await
        .unwrap();
    assert_eq!(
        links_of(&h, &first.id.to_hex(), "Source/vendor").await,
        [other(1)]
    );
    let diff = h.svc.commit_diff(&second.id, 3).await.unwrap();
    assert_eq!(diff.submodules, [moved(Some(1), None, false)]);
    sound(&h).await;
}

/// `main` and `side` from a base holding the submodule at 1, each with its own next commit.
async fn diverged(h: &Harness, ours: u8, theirs: u8) {
    let (a, b) = (blob(h, "a").await, blob(h, "b").await);
    let mut files = Files::new();
    set(&mut files, "Source/a.cpp", a);
    link(&mut files, 1);
    let base = push(h, "main", &files, None, 1).await;
    h.svc
        .create_branch(&who("alice"), "side", Some("main"))
        .await
        .unwrap();
    let mut side = files.clone();
    link(&mut side, theirs);
    push(h, "side", &side, Some(base), 2).await;
    set(&mut files, "Source/b.cpp", b);
    link(&mut files, ours);
    push(h, "main", &files, Some(base), 3).await;
    let open = OpenPull {
        base: Some("main".into()),
        head: "side".into(),
        title: "move".into(),
        body: String::new(),
        draft: false,
    };
    h.svc.open_pull(&who("alice"), open).await.unwrap();
}

pub async fn a_merge_takes_the_side_that_moved_a_submodule(store: Store) {
    let h = harness(store);
    diverged(&h, 1, 2).await;
    let diff = h
        .svc
        .pull_diff(1, DiffOptions::default().context)
        .await
        .unwrap();
    assert!(diff.files.is_empty());
    assert_eq!(diff.submodules, [moved(Some(1), Some(2), false)]);
    let detail = h.svc.pull_detail(1).await.unwrap();
    assert_eq!(detail.mergeability.unwrap().outcome, MergeOutcome::Merge);
    h.svc
        .merge_pull(&who("alice"), 1, MergePull::default())
        .await
        .unwrap();
    assert_eq!(links_of(&h, "main", "Source/vendor").await, [other(2)]);
    let at = h.svc.read_at(None, None).await.unwrap();
    assert_eq!(h.svc.files_at(&at, None, 100).await.unwrap().len(), 2);
    sound(&h).await;
}

pub async fn a_submodule_both_sides_moved_is_not_merged(store: Store) {
    let h = harness(store);
    diverged(&h, 3, 2).await;
    let detail = h.svc.pull_detail(1).await.unwrap();
    assert_eq!(
        detail.mergeability.unwrap().outcome,
        MergeOutcome::Conflicted
    );
    let refused = h
        .svc
        .merge_pull(&who("alice"), 1, MergePull::default())
        .await;
    let path = RepoPath::new(SUB).unwrap();
    assert!(matches!(refused, Err(PynError::MergeConflict(p)) if p == [path]));
    assert_eq!(links_of(&h, "main", "Source/vendor").await, [other(3)]);
}
