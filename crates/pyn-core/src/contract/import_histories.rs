//! Histories an import takes whole (decision #2274): the shapes a review found, and random ones from fixed seeds.

use std::collections::HashSet;
use std::sync::Arc;

use super::enforcement::limited;
use super::first_push::history;
use super::push::{Built, Files, build, build_merge, objects, restoring, set};
use super::{
    Audit, Harness, MemoryObjectStore, RULES, Store, blob, harness, harness_on, path, who,
};
use crate::{FileMode, Mode, ObjectId, Permission, PushObjects, PynError, RepoId, RevisionId};

const MAP: &str = "Content/e.umap";
const POLICY: &str = ".pyn/pyn.toml";

async fn verified(h: &Harness) {
    let report = h.svc.verify(None, true).await.unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    super::counts::counts_agree_with_snapshots(h).await;
}

pub async fn a_policy_deleted_in_the_import_is_no_policy(store: Store) {
    let h = harness(store.clone());
    let (a, b) = (blob(&h, "a").await, blob(&h, "b").await);
    let policy = blob(
        &h,
        "[meta]\ndefault = \"shared\"\n[exclusive]\npaths = [\"Nothing/\"]\n",
    )
    .await;
    let mut files = Files::new();
    set(&mut files, MAP, a);
    set(&mut files, POLICY, policy);
    let first = build(&files, None, "with a policy", 1);
    files.remove(POLICY);
    set(&mut files, "Source/x.cpp", b);
    let second = build(&files, Some(first.id), "policy removed", 2);
    let writer = limited("bob", &[Permission::Read, Permission::Checkin]);
    h.svc
        .push_commits_recorded(&writer, "main", objects(&[&first, &second]))
        .await
        .unwrap();
    assert_eq!(h.svc.mode_for(&path(MAP)), Mode::Exclusive);
    assert!(!h.svc.active_policy().await.unwrap().from_file);

    let fresh = harness_on(store, h.objects.clone(), RepoId::new("game"), RULES);
    fresh.svc.load_policy().await.unwrap();
    assert_eq!(fresh.svc.mode_for(&path(MAP)), Mode::Exclusive);
    set(&mut files, MAP, b);
    let edit = build(&files, Some(second.id), "edit without a lock", 3);
    for svc in [&h.svc, &fresh.svc] {
        let err = svc
            .push_commits_recorded(&writer, "main", objects(&[&edit]))
            .await
            .unwrap_err();
        assert!(matches!(err, PynError::LockRequired(_)), "{err}");
    }
}

pub async fn side_roots_take_nothing_from_the_line(store: Store) {
    let h = harness(store);
    let v: Vec<ObjectId> = vec![
        blob(&h, "v0").await,
        blob(&h, "v1").await,
        blob(&h, "v2").await,
    ];
    let mut one = Files::new();
    set(&mut one, MAP, v[0]);
    let root = build(&one, None, "root one", 1);
    let mut two = Files::new();
    set(&mut two, MAP, v[1]);
    let other = build(&two, None, "root two", 2);
    set(&mut one, MAP, v[2]);
    let local = build(&one, Some(root.id), "edit on the line", 3);
    let merge = build_merge(&one, vec![local.id, other.id], "merge", 4);
    h.svc
        .push_commits_recorded(
            &who("alice"),
            "main",
            objects(&[&root, &other, &local, &merge]),
        )
        .await
        .unwrap();
    let history = h.svc.history(&path(MAP)).await.unwrap();
    let of = |message: &str| history.iter().find(|r| r.message == message).unwrap();
    assert_eq!(of("root two").base, None, "a root has no base");
    assert_eq!(of("edit on the line").base, Some(of("root one").id));
    verified(&h).await;
}

pub async fn a_restore_header_may_name_a_revision_of_the_import(store: Store) {
    let h = harness(store);
    let (a, b) = (blob(&h, "a").await, blob(&h, "b").await);
    let mut files = Files::new();
    set(&mut files, MAP, a);
    let root = build(&files, None, "root", 1);
    set(&mut files, MAP, b);
    let two = build(&files, Some(root.id), "two", 2);
    set(&mut files, MAP, a);
    let back = restoring(&files, two.id, MAP, 1, 3);
    let pushed = h
        .svc
        .push_commits_recorded(&who("alice"), "main", objects(&[&root, &two, &back]))
        .await
        .unwrap();
    let restored: Vec<_> = pushed.revisions.iter().map(|r| r.restored_from).collect();
    assert_eq!(restored, vec![None, None, Some(RevisionId(1))]);
    verified(&h).await;

    // A revision the import has not made, or one with other content, is refused.
    for (revision, n) in [(2, 1), (7, 2)] {
        let h = again(&h, &format!("bad{n}"));
        blob(&h, "a").await;
        blob(&h, "b").await;
        let bad = restoring(&files, two.id, MAP, revision, 3 + n);
        let err = h
            .svc
            .push_commits_recorded(&who("alice"), "main", objects(&[&root, &two, &bad]))
            .await
            .unwrap_err();
        assert!(matches!(err, PynError::PushInvalid(_)), "{err}");
    }
}

pub async fn a_merge_of_a_commit_on_the_line_is_accepted(store: Store) {
    let h = harness(store);
    let (a, b) = (blob(&h, "a").await, blob(&h, "b").await);
    let mut files = Files::new();
    set(&mut files, "Source/a.cpp", a);
    let first = build(&files, None, "first", 1);
    set(&mut files, "Source/b.cpp", b);
    let second = build(&files, Some(first.id), "second", 2);
    let merge = build_merge(&files, vec![second.id, first.id], "merge the past", 3);
    h.svc
        .push_commits_recorded(&who("alice"), "main", objects(&[&first, &second, &merge]))
        .await
        .unwrap();
    assert_eq!(h.svc.head_of("main").await.unwrap(), Some(merge.id));
    verified(&h).await;

    // On top of a repository with history it is no different.
    let h = again(&h, "second");
    blob(&h, "a").await;
    blob(&h, "b").await;
    let base = build(
        &Files::from([("Source/z.cpp".into(), (FileMode::Regular, a))]),
        None,
        "base",
        9,
    );
    h.svc
        .push_commits_recorded(&who("alice"), "main", objects(&[&base]))
        .await
        .unwrap();
    let mut files = Files::new();
    set(&mut files, "Source/z.cpp", a);
    set(&mut files, "Source/a.cpp", a);
    let first = build(&files, Some(base.id), "first", 11);
    set(&mut files, "Source/b.cpp", b);
    let second = build(&files, Some(first.id), "second", 12);
    let merge = build_merge(&files, vec![second.id, first.id], "merge the past", 13);
    h.svc
        .push_commits_recorded(&who("alice"), "main", objects(&[&first, &second, &merge]))
        .await
        .unwrap();
    assert_eq!(h.svc.head_of("main").await.unwrap(), Some(merge.id));
    verified(&h).await;
}

/// Another repository on the same store and contents.
fn again(h: &Harness, name: &str) -> Harness {
    harness_on(h.store.clone(), h.objects.clone(), RepoId::new(name), RULES)
}

struct Rng(u64);

impl Rng {
    fn below(&mut self, m: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % m as u64) as usize
    }
}

#[derive(Default)]
struct Parts {
    objects: PushObjects,
    seen: HashSet<ObjectId>,
}

impl Parts {
    fn add(&mut self, built: Built) -> ObjectId {
        self.objects.commits.push((built.id, built.raw));
        for (id, body) in built.trees {
            if self.seen.insert(id) {
                self.objects.trees.push((id, body));
            }
        }
        built.id
    }
}

/// One random history: roots, edits, merges of any two commits, and a tip that merges what is left.
async fn random_history(h: &Harness, seed: u64) -> (PushObjects, Vec<(ObjectId, Files)>) {
    let mut rng = Rng(seed * 7919 + 13);
    let mut blobs = Vec::new();
    for i in 0..6 {
        blobs.push(blob(h, &format!("v{i}")).await);
    }
    let names = [
        "Content/a",
        "Content/b",
        "Content/c",
        "src/a",
        "src/b",
        "Content/d/e",
    ];
    let edit = |files: &mut Files, rng: &mut Rng| {
        let name = names[rng.below(names.len())];
        if rng.below(4) == 0 && files.len() > 1 && files.contains_key(name) {
            files.remove(name);
        } else {
            let mode = match rng.below(8) {
                0 => FileMode::Executable,
                _ => FileMode::Regular,
            };
            files.insert(name.to_string(), (mode, blobs[rng.below(6)]));
        }
    };
    let mut parts = Parts::default();
    let mut nodes: Vec<(ObjectId, Files, HashSet<usize>)> = Vec::new();
    let mut files = Files::new();
    set(&mut files, names[0], blobs[0]);
    set(&mut files, names[3], blobs[0]);
    nodes.push((
        parts.add(build(&files, None, "root", 0)),
        files,
        HashSet::from([0]),
    ));
    for i in 1..4 + rng.below(14) {
        let n = nodes.len();
        let kind = rng.below(10);
        if kind == 0 {
            let mut files = Files::new();
            edit(&mut files, &mut rng);
            if files.is_empty() {
                continue;
            }
            let id = parts.add(build(&files, None, &format!("root {i}"), i as i64));
            nodes.push((id, files, HashSet::from([n])));
        } else if kind < 6 || n < 2 {
            let p = rng.below(n);
            let mut files = nodes[p].1.clone();
            for _ in 0..1 + rng.below(2) {
                edit(&mut files, &mut rng);
            }
            if files == nodes[p].1 {
                continue;
            }
            let id = parts.add(build(&files, Some(nodes[p].0), &format!("c{i}"), i as i64));
            let mut ancestors = nodes[p].2.clone();
            ancestors.insert(n);
            nodes.push((id, files, ancestors));
        } else {
            let (p, q) = (rng.below(n), rng.below(n));
            if p == q {
                continue;
            }
            let mut files = Files::new();
            for name in names {
                let (ours, theirs) = (nodes[p].1.get(name), nodes[q].1.get(name));
                let chosen = match rng.below(7) {
                    0 => Some((FileMode::Regular, blobs[rng.below(6)])),
                    1 => None,
                    2..=4 => theirs.copied(),
                    _ => ours.copied(),
                };
                if let Some(v) = chosen {
                    files.insert(name.to_string(), v);
                }
            }
            if files.is_empty() {
                continue;
            }
            let parents = vec![nodes[p].0, nodes[q].0];
            let id = parts.add(build_merge(&files, parents, &format!("m{i}"), i as i64));
            let mut ancestors = nodes[p].2.clone();
            ancestors.extend(&nodes[q].2);
            ancestors.insert(n);
            nodes.push((id, files, ancestors));
        }
    }
    while let Some(missed) = {
        let last = nodes.len() - 1;
        (0..last).rev().find(|i| !nodes[last].2.contains(i))
    } {
        let last = nodes.len() - 1;
        let files = nodes[last].1.clone();
        let parents = vec![nodes[last].0, nodes[missed].0];
        let id = parts.add(build_merge(
            &files,
            parents,
            &format!("join {}", nodes.len()),
            100 + nodes.len() as i64,
        ));
        let mut ancestors = nodes[last].2.clone();
        ancestors.extend(&nodes[missed].2);
        ancestors.insert(last + 1);
        nodes.push((id, files, ancestors));
    }
    (
        parts.objects,
        nodes
            .into_iter()
            .map(|(id, files, _)| (id, files))
            .collect(),
    )
}

pub async fn random_histories_import_cleanly(store: Store) {
    for seed in 1..=40u64 {
        let repo = RepoId::new(format!("random{seed}"));
        let h = harness_on(
            store.clone(),
            Arc::new(MemoryObjectStore::new()),
            repo.clone(),
            RULES,
        );
        let (pushed, nodes) = random_history(&h, seed).await;
        h.svc
            .push_commits_recorded(&who("alice"), "main", pushed)
            .await
            .unwrap_or_else(|e| panic!("seed {seed}: {e}"));
        for (id, files) in &nodes {
            let snapshot = h.store.snapshot(&repo, id).await.unwrap();
            let got: Files = snapshot
                .iter()
                .filter(|r| !r.deleted)
                .map(|r| (r.path.to_string(), (r.file_mode, r.content)))
                .collect();
            assert_eq!(&got, files, "seed {seed}: snapshot of {id}");
        }
        let report = h.svc.verify(None, true).await.unwrap();
        assert!(
            report.problems.is_empty(),
            "seed {seed}: {:?}",
            report.problems
        );
        super::counts::counts_agree_with_snapshots(&h).await;
    }
}

fn env(k: &str, d: usize) -> usize {
    std::env::var(k)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(d)
}

fn rss() -> String {
    let s = std::fs::read_to_string("/proc/self/status").unwrap();
    s.lines().filter(|l| l.starts_with("VmHWM")).collect()
}

pub async fn bench_import(store: Store) {
    let (n, p, w, m) = (env("N", 1000), env("P", 100), env("W", 0), env("M", 0));
    let h = harness(store);
    let mut blobs = Vec::new();
    for i in 0..env("DISTINCT", 50) {
        blobs.push(blob(&h, &format!("c{i}")).await);
    }
    let mut parts = Parts::default();
    let mut files = Files::new();
    if w > 0 {
        for i in 0..w {
            set(
                &mut files,
                &format!("Source/folder{}/file{i}.txt", i / 100),
                blobs[0],
            );
        }
        let mut tip = parts.add(build(&files, None, "root", 0));
        for i in 0..m {
            let mut s = files.clone();
            set(&mut s, &format!("side/s{i}"), blobs[0]);
            let side = parts.add(build(&s, Some(tip), "s", i as i64));
            set(&mut files, &format!("main/m{i}"), blobs[0]);
            let main = parts.add(build(&files, Some(tip), "m", i as i64));
            set(&mut files, &format!("side/s{i}"), blobs[0]);
            tip = parts.add(build_merge(&files, vec![main, side], "merge", i as i64));
        }
    } else {
        for i in 0..p {
            set(&mut files, &format!("Source/d{}/f{i}", i / 50), blobs[0]);
        }
        let mut tip = parts.add(build(&files, None, "root", 0));
        for i in 1..n {
            set(
                &mut files,
                &format!("Source/d{}/f{}", (i % p) / 50, i % p),
                blobs[(1 + i / p) % blobs.len()],
            );
            tip = parts.add(build(&files, Some(tip), "c", i as i64));
        }
    }
    let commits = parts.objects.commits.len();
    let t = std::time::Instant::now();
    let r = h
        .svc
        .push_commits_recorded(&who("alice"), "main", parts.objects)
        .await;
    println!(
        "BENCH n={n} p={p} w={w} m={m} commits={commits}: {:?} in {:.1?} {}",
        r.map(|p| p.revisions.len()).map_err(|e| e.to_string()),
        t.elapsed(),
        rss()
    );
}

/// The entries of `h`'s repository as (action, path, detail), oldest first.
async fn trail(svc: &crate::RepoService) -> Vec<(String, Option<String>, String)> {
    let query = crate::AuditQuery {
        limit: 1000,
        ..Default::default()
    };
    let mut events = svc.audit(&query).await.unwrap();
    events.reverse();
    events
        .into_iter()
        .map(|e| {
            (
                format!("{:?}", e.action),
                e.path.map(|p| p.to_string()),
                e.detail,
            )
        })
        .collect()
}

/// A store that keeps the audit log writes a push's entries with the push, the same ones another log gets.
pub async fn a_push_audits_in_its_own_transaction(meta: Store, audit: Audit) {
    let apart = harness(meta.clone());
    let g = history(&apart).await;
    apart
        .svc
        .push_commits_recorded(&who("alice"), "main", objects(&g.all()))
        .await
        .unwrap();

    let together = RepoId::new("together");
    let objects_store = Arc::new(MemoryObjectStore::new());
    let svc = crate::RepoService::new(
        together.clone(),
        crate::Rules::from_toml(RULES).unwrap(),
        meta,
        objects_store.clone(),
        audit,
        crate::RepoServiceContext {
            owner: crate::UserId::new("owner"),
            owner_id: crate::AccountId::new("uowner"),
            clock: apart.clock.clone(),
            limit_events: Arc::new(crate::MemoryLimitEvents::new()),
        },
        crate::ServiceConfig::default(),
    );
    let h = Harness {
        svc: Arc::new(svc),
        objects: objects_store,
        ..again(&apart, "unused")
    };
    let g = history(&h).await;
    h.svc
        .push_commits_recorded(&who("alice"), "main", objects(&g.all()))
        .await
        .unwrap();
    let (want, got) = (trail(&apart.svc).await, trail(&h.svc).await);
    assert!(want.len() > 5, "{want:?}");
    assert_eq!(got, want);
    let mut events = h
        .svc
        .audit(&crate::AuditQuery {
            limit: 1000,
            ..Default::default()
        })
        .await
        .unwrap();
    events.reverse();
    assert!(crate::integrity::verify_audit(&crate::AuditScope::Repo(together), &events).is_empty());
}

/// An import for a service whose owner has a storage cap, ready to push.
pub async fn a_capped_import(store: Store) -> (Arc<crate::RepoService>, PushObjects) {
    store
        .create_repo(super::repo_record("game", "alice", "game"))
        .await
        .unwrap();
    let h = harness(store.clone());
    let svc = Arc::new(super::capped_service(&store, &h, "game", Some(1 << 40)));
    let mut files = Files::new();
    let mut parts = Parts::default();
    let mut tip = None;
    for i in 0..30 {
        set(
            &mut files,
            &format!("Source/f{i}"),
            svc.upload_blob(format!("c{i}").into_bytes()).await.unwrap(),
        );
        tip = Some(parts.add(build(&files, tip, "c", i)));
    }
    (svc, parts.objects)
}
