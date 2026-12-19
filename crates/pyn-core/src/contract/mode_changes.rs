//! A path that changes mode again and again keeps one complete history (pyn#2564, decisions #2414 and #2415). A seeded
//! random walk drives policy changes, edits, deletions, renames, locks and a branch that never picks the policy up, and
//! checks each step against a simple model kept here. The checks read what a person sees (content, authors, commits,
//! the number of exclusive versions, locks), never the revision rows of shared files.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use super::{Harness, Store, blob, harness_on, path, user, who};
use crate::memory::MemoryObjectStore;
use crate::merge::{ConflictKind, FastForward, MergeOutcome, MergeRequest};
use crate::service::{ChangeEntry, Deletion};
use crate::{CommitFilter, FileMode, Mode, ObjectId, PynError, RepoId, RepoPath, RevisionId};

const HEAD: &str = "[meta]\ndefault = \"shared\"\n[shared]\npaths = [\".pyn/pyn.toml\"]\n";
const POLICY: &str = ".pyn/pyn.toml";
const POOL: [&str; 7] = [
    "Solo/s.bin",
    "Group/f0.bin",
    "Group/f1.bin",
    "Group/f2.bin",
    "Group/f3.bin",
    "Group/f4.bin",
    "Group/f5.bin",
];
const FIXED_SEEDS: [u64; 2] = [0x2564, 0xC0FFEE];
const STEPS: usize = 48;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

/// Which paths are exclusive: the `Group/` folder, and single paths.
#[derive(Clone, Default, PartialEq, Eq)]
struct Policy {
    folder: bool,
    only: BTreeSet<String>,
}

impl Policy {
    fn mode(&self, p: &str) -> Mode {
        if self.only.contains(p) || (self.folder && p.starts_with("Group/")) {
            Mode::Exclusive
        } else {
            Mode::Shared
        }
    }

    fn text(&self) -> String {
        let mut paths: Vec<String> = self.only.iter().map(|p| format!("\"{p}\"")).collect();
        if self.folder {
            paths.push("\"Group/\"".into());
        }
        if paths.is_empty() {
            return format!("{HEAD}");
        }
        format!("{HEAD}[exclusive]\npaths = [{}]\n", paths.join(", "))
    }
}

#[derive(Clone)]
struct File {
    text: String,
    id: ObjectId,
}

/// The one edit a branch that never picks up the policy holds.
struct Side {
    policy: Policy,
    path: String,
    file: File,
    author: String,
    commit: ObjectId,
    main_changed: bool,
}

struct Walk {
    h: Harness,
    seed: u64,
    rng: Rng,
    steps: Vec<String>,
    counter: usize,
    policy: Policy,
    previous: Policy,
    policy_commits: usize,
    live: BTreeMap<String, File>,
    locks: BTreeMap<String, String>,
    exclusive: BTreeMap<String, usize>,
    log: BTreeMap<String, Vec<ObjectId>>,
    authors: HashMap<ObjectId, String>,
    states: Vec<(ObjectId, BTreeMap<String, File>, Policy)>,
    known: HashSet<ObjectId>,
    side: Option<Side>,
    /// Merge commits a path's log may list beside the commits they bring in; git lists only the latter.
    merges: HashSet<ObjectId>,
}

impl Walk {
    fn ctx(&self) -> String {
        format!(
            "seed {:#x} after {} steps:\n  {}",
            self.seed,
            self.steps.len(),
            self.steps.join("\n  ")
        )
    }

    fn user(&mut self) -> String {
        self.rng.pick(&["alice", "bob", "carol"]).to_string()
    }

    async fn file(&mut self, p: &str, author: &str) -> File {
        self.counter += 1;
        let text = format!("{p} v{} by {author}", self.counter);
        let id = blob(&self.h, &text).await;
        File { text, id }
    }

    async fn base(&self, branch: &str, p: &str) -> Option<RevisionId> {
        self.h
            .svc
            .revision_on(branch, &path(p))
            .await
            .unwrap()
            .map(|r| r.id)
    }

    async fn take(&mut self, p: &str, who_: &str) {
        let base = self.base("main", p).await;
        let got = self
            .h
            .svc
            .checkout_on("main", &path(p), &user(who_), base)
            .await;
        assert!(got.is_ok(), "lock {p}: {got:?}\n{}", self.ctx());
        self.locks.insert(p.to_string(), who_.to_string());
    }

    fn wrote(&mut self, p: &str, commit: ObjectId, author: &str) {
        self.log.entry(p.to_string()).or_default().push(commit);
        self.authors.insert(commit, author.to_string());
        if self.policy.mode(p) == Mode::Exclusive {
            *self.exclusive.entry(p.to_string()).or_default() += 1;
        }
        if let Some(side) = &mut self.side {
            if side.path == p {
                side.main_changed = true;
            }
        }
    }

    async fn edit(&mut self, p: &str) {
        let exclusive = self.policy.mode(p) == Mode::Exclusive;
        let existing = self.live.contains_key(p);
        let author = match self.locks.get(p) {
            Some(holder) => holder.clone(),
            None => self.user(),
        };
        self.steps.push(format!(
            "{author} writes {p} ({} {})",
            if exclusive { "exclusive" } else { "shared" },
            if existing { "edit" } else { "new" }
        ));
        let base = self.base("main", p).await;
        if exclusive && existing && !self.locks.contains_key(p) {
            self.take(p, &author).await;
        }
        let file = self.file(p, &author).await;
        let done = self
            .h
            .svc
            .checkin_on(
                "main",
                &who(&author),
                &path(p),
                file.id,
                FileMode::Regular,
                base,
                file.text.clone(),
            )
            .await;
        let rev = done.unwrap_or_else(|e| panic!("write {p}: {e}\n{}", self.ctx()));
        self.wrote(p, rev.commit, &author);
        self.live.insert(p.to_string(), file);
        self.locks.remove(p);
        self.sync().await;
    }

    async fn remove(&mut self, p: &str, to: Option<&str>) {
        let exclusive = self.policy.mode(p) == Mode::Exclusive;
        let author = match self.locks.get(p) {
            Some(holder) => holder.clone(),
            None => self.user(),
        };
        self.steps.push(match to {
            Some(to) => format!("{author} renames {p} to {to}"),
            None => format!("{author} deletes {p}"),
        });
        if exclusive && !self.locks.contains_key(p) {
            self.take(p, &author).await;
        }
        let base = self.base("main", p).await;
        let moved = self.live.remove(p).unwrap();
        let entries: Vec<ChangeEntry> = to
            .map(|to| ChangeEntry {
                path: path(to),
                content: moved.id,
                file_mode: FileMode::Regular,
                base: None,
            })
            .into_iter()
            .collect();
        let message = format!("{} {p}", if to.is_some() { "rename" } else { "delete" });
        let done = self
            .h
            .svc
            .checkin_changes_on(
                "main",
                &who(&author),
                entries,
                vec![Deletion {
                    path: path(p),
                    base,
                }],
                message,
            )
            .await;
        let revs = done.unwrap_or_else(|e| panic!("remove {p}: {e}\n{}", self.ctx()));
        let commit = revs[0].commit;
        self.wrote(p, commit, &author);
        self.locks.remove(p);
        if let Some(to) = to {
            self.wrote(to, commit, &author);
            self.live.insert(to.to_string(), moved);
        }
        self.sync().await;
    }

    async fn change_policy(&mut self, next: Policy, what: &str) {
        self.steps.push(format!("alice changes the policy: {what}"));
        let rp = path(POLICY);
        let base = self.base("main", POLICY).await;
        let content = blob(&self.h, &next.text()).await;
        self.policy_commits += 1;
        let done = self
            .h
            .svc
            .checkin_on(
                "main",
                &who("alice"),
                &rp,
                content,
                FileMode::Regular,
                base,
                format!("policy {}", self.policy_commits),
            )
            .await;
        done.unwrap_or_else(|e| panic!("policy: {e}\n{}", self.ctx()));
        for p in POOL {
            let (was, now) = (self.policy.mode(p), next.mode(p));
            if was == now {
                continue;
            }
            if now == Mode::Shared {
                self.locks.remove(p);
            } else if self.live.contains_key(p) {
                *self.exclusive.entry(p.to_string()).or_default() += 1;
            }
        }
        self.previous = std::mem::replace(&mut self.policy, next);
        self.sync().await;
    }

    fn next_policy(&mut self) -> (Policy, &'static str) {
        let group: Vec<String> = POOL[1..].iter().map(|s| s.to_string()).collect();
        loop {
            let mut next = self.policy.clone();
            let what = match self.rng.below(6) {
                0 => {
                    if !next.only.remove(POOL[0]) {
                        next.only.insert(POOL[0].to_string());
                    }
                    "the single file flips"
                }
                1 => {
                    next.folder = !next.folder;
                    "the folder flips"
                }
                2 => {
                    next.folder = false;
                    next.only = group
                        .iter()
                        .filter(|_| self.rng.below(2) == 0)
                        .cloned()
                        .collect();
                    "part of the folder is exclusive"
                }
                3 => {
                    next = Policy::default();
                    "everything shared"
                }
                4 => {
                    next.folder = true;
                    next.only.insert(POOL[0].to_string());
                    "everything exclusive"
                }
                _ => {
                    next = self.previous.clone();
                    "the last change is undone"
                }
            };
            if next != self.policy {
                return (next, what);
            }
        }
    }

    /// Records the first-parent commits main gained since the last look, each with the state after the step.
    async fn sync(&mut self) {
        let mut head = self.h.svc.head_of("main").await.unwrap();
        let mut fresh = Vec::new();
        while let Some(id) = head {
            if !self.known.insert(id) {
                break;
            }
            fresh.push(id);
            head = self
                .h
                .svc
                .get_commit(&id)
                .await
                .unwrap()
                .parents
                .first()
                .copied();
        }
        for id in fresh.into_iter().rev() {
            self.states
                .push((id, self.live.clone(), self.policy.clone()));
        }
    }

    async fn probe(&mut self) {
        let exclusive: Vec<String> = self
            .live
            .keys()
            .filter(|p| self.policy.mode(p) == Mode::Exclusive)
            .cloned()
            .collect();
        if exclusive.is_empty() {
            return;
        }
        let p = self.rng.pick(&exclusive).clone();
        let intruder = ["dave", "erin"][self.rng.below(2)];
        let base = self.base("main", &p).await;
        let id = blob(&self.h, "refused").await;
        let err = self
            .h
            .svc
            .checkin_on(
                "main",
                &who(intruder),
                &path(&p),
                id,
                FileMode::Regular,
                base,
                "no lock".into(),
            )
            .await
            .expect_err(&format!(
                "{intruder} wrote exclusive {p} without a lock\n{}",
                self.ctx()
            ));
        assert!(
            matches!(
                err,
                PynError::LockRequired(_) | PynError::LockHeld { .. } | PynError::NotLocked(_)
            ),
            "{err}\n{}",
            self.ctx()
        );
    }

    async fn side_step(&mut self) -> Option<String> {
        let Some(side) = self.side.take() else {
            let editable: Vec<String> = self
                .live
                .keys()
                .filter(|p| self.policy.mode(p) == Mode::Shared)
                .cloned()
                .collect();
            if editable.is_empty() {
                return None;
            }
            self.steps.push("a branch is created".into());
            self.h
                .svc
                .create_branch(&who("alice"), "side", Some("main"))
                .await
                .unwrap();
            let p = self.rng.pick(&editable).clone();
            let author = self.user();
            let file = self.file(&p, &author).await;
            self.steps.push(format!("{author} edits {p} on the branch"));
            let base = self.base("side", &p).await;
            let rev = self
                .h
                .svc
                .checkin_on(
                    "side",
                    &who(&author),
                    &path(&p),
                    file.id,
                    FileMode::Regular,
                    base,
                    file.text.clone(),
                )
                .await
                .unwrap_or_else(|e| panic!("branch edit {p}: {e}\n{}", self.ctx()));
            self.side = Some(Side {
                policy: self.policy.clone(),
                path: p,
                file,
                author,
                commit: rev.commit,
                main_changed: false,
            });
            return None;
        };
        let p = side.path.clone();
        let exclusive_now = self.policy.mode(&p) == Mode::Exclusive;
        let request = MergeRequest {
            source: "side".into(),
            target: Some("main".into()),
            fast_forward: FastForward::Allow,
            message: None,
            expect_target: None,
            resolutions: Vec::new(),
        };
        let preview = self.h.svc.merge_preview(&request).await.unwrap();
        // A conflict over a path the branch never changed is a known fault, kept in its own ignored test below.
        self.steps.push(format!(
            "the branch with {} is merged ({:?})",
            p, preview.outcome
        ));
        let unrelated = preview.conflicts.iter().any(|c| c.path.as_str() != p);
        if !side.main_changed
            && !exclusive_now
            && !unrelated
            && side.policy.mode(&p) == Mode::Shared
        {
            let merged = self.h.svc.merge(&who("alice"), request).await;
            let report = merged
                .unwrap_or_else(|e| panic!("merge: {e}\n{:?}\n{}", preview.conflicts, self.ctx()));
            assert!(
                matches!(
                    report.outcome,
                    MergeOutcome::FastForward | MergeOutcome::Merge
                ),
                "{:?}\n{}",
                report.outcome,
                self.ctx()
            );
            if let Some(head) = report.commit.filter(|c| *c != side.commit) {
                self.merges.insert(head);
            }
            self.log.entry(p.clone()).or_default().push(side.commit);
            self.authors.insert(side.commit, side.author.clone());
            self.live.insert(p.clone(), side.file.clone());
            self.sync().await;
        } else if exclusive_now && !side.main_changed {
            let kinds: Vec<_> = preview
                .conflicts
                .iter()
                .map(|c| (c.path.to_string(), c.kind))
                .collect();
            assert!(
                preview.outcome == MergeOutcome::Conflicted
                    && kinds.contains(&(p.clone(), ConflictKind::ExclusiveConversion)),
                "a branch edit of a path that went exclusive meets the conversion: {kinds:?}\n{}",
                self.ctx()
            );
        }
        self.authors.insert(side.commit, side.author.clone());
        self.h
            .svc
            .delete_branch(&who("alice"), "side", true)
            .await
            .unwrap();
        Some(p)
    }

    async fn path_log(&self, p: &str) -> Vec<ObjectId> {
        let filter = CommitFilter {
            path: Some(path(p)),
            ..Default::default()
        };
        let page = self
            .h
            .svc
            .commits_filtered("main", None, &filter, None, Some(200))
            .await
            .unwrap();
        assert!(page.next.is_none(), "{}", self.ctx());
        let mut ids = Vec::new();
        for c in page.commits.iter().rev() {
            let policy = c.message.starts_with("policy ");
            if !policy
                && !c.message.starts_with("Convert to exclusive")
                && !self.merges.contains(&c.id)
            {
                ids.push(c.id);
            }
        }
        ids
    }

    async fn check_path(&self, p: &str) {
        let ctx = || self.ctx();
        let seen = self.path_log(p).await;
        let unique: HashSet<_> = seen.iter().collect();
        assert_eq!(unique.len(), seen.len(), "{p}: a commit twice\n{}", ctx());
        let want = self.log.get(p).cloned().unwrap_or_default();
        let short = |v: &[ObjectId]| {
            v.iter()
                .map(|c| c.to_hex()[..6].to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(short(&seen), short(&want), "{p}: the log\n{}", ctx());
        let revs = self.h.svc.history(&path(p)).await.unwrap();
        let numbers: Vec<u64> = revs
            .iter()
            .filter(|r| r.mode == Some(Mode::Exclusive))
            .map(|r| r.id.0)
            .collect();
        assert!(
            numbers.windows(2).all(|w| w[0] < w[1]),
            "{p}: numbers {numbers:?}\n{}",
            ctx()
        );
        let want = self.exclusive.get(p).copied().unwrap_or(0);
        assert_eq!(
            numbers.len(),
            want,
            "{p}: exclusive versions {numbers:?}\n{}",
            ctx()
        );
    }

    async fn check_head(&self) {
        let ctx = || self.ctx();
        let snap = self.h.svc.snapshot_on("main").await.unwrap();
        let mut seen = BTreeMap::new();
        for e in snap.entries.iter().filter(|e| !e.revision.deleted) {
            seen.insert(e.path.to_string(), (e.mode, e.revision.content));
        }
        seen.remove(POLICY);
        let want: BTreeMap<_, _> = self
            .live
            .iter()
            .map(|(p, f)| (p.clone(), (self.policy.mode(p), f.id)))
            .collect();
        assert_eq!(seen, want, "head of main\n{}", ctx());
        let locks: BTreeMap<String, String> = self
            .h
            .svc
            .locks()
            .await
            .unwrap()
            .into_iter()
            .map(|l| (l.path.to_string(), l.holder.account().to_string()))
            .collect();
        assert_eq!(locks, self.locks, "locks\n{}", ctx());
        if let Some(side) = &self.side {
            let snap = self.h.svc.snapshot_on("side").await.unwrap();
            let entry = snap
                .entries
                .iter()
                .find(|e| e.path.as_str() == side.path)
                .unwrap();
            assert_eq!(
                entry.mode,
                side.policy.mode(&side.path),
                "a branch keeps the policy it started with\n{}",
                ctx()
            );
            assert_eq!(entry.revision.content, side.file.id, "{}", ctx());
        }
    }

    /// Every commit ever made still reads as it did: its files, their content, their modes and its author.
    async fn check_history(&self) {
        let ctx = || self.ctx();
        let mut read = HashSet::new();
        for (commit, files, policy) in &self.states {
            let snap = self.h.svc.snapshot(Some(commit)).await.unwrap();
            let mut seen = BTreeMap::new();
            for e in snap.entries.iter().filter(|e| !e.revision.deleted) {
                seen.insert(e.path.to_string(), (e.mode, e.revision.content));
            }
            seen.remove(POLICY);
            let want: BTreeMap<_, _> = files
                .iter()
                .map(|(p, f)| (p.clone(), (policy.mode(p), f.id)))
                .collect();
            assert_eq!(seen, want, "the files at commit {commit}\n{}", ctx());
            let at = self.h.svc.resolve_read(&commit.to_hex()).await.unwrap();
            for (p, f) in files {
                if !read.insert((p.clone(), f.id)) {
                    continue;
                }
                let (_, mut stream) = self
                    .h
                    .svc
                    .read_stream_at(&at, &path(p), None, None)
                    .await
                    .unwrap();
                let mut bytes = Vec::new();
                tokio::io::AsyncReadExt::read_to_end(&mut stream.reader, &mut bytes)
                    .await
                    .unwrap();
                assert_eq!(
                    bytes,
                    f.text.as_bytes(),
                    "{p} at commit {commit}\n{}",
                    ctx()
                );
            }
        }
        for (commit, author) in &self.authors {
            let c = self.h.svc.get_commit(commit).await.unwrap();
            assert_eq!(&*c.author.name, author, "author of {commit}\n{}", ctx());
        }
        for p in POOL {
            self.check_path(p).await;
        }
        let report = self.h.svc.verify(None, true).await.unwrap();
        assert!(
            report.problems.is_empty(),
            "{:?}\n{}",
            report.problems,
            ctx()
        );
    }
}

async fn walk(store: &Store, seed: u64, steps: usize) -> usize {
    let h = harness_on(
        store.clone(),
        Arc::new(MemoryObjectStore::new()),
        RepoId::new(&format!("walk-{seed:x}")),
        "[meta]\ndefault = \"shared\"\n",
    );
    let mut w = Walk {
        h,
        seed,
        rng: Rng(seed),
        steps: Vec::new(),
        counter: 0,
        policy: Policy::default(),
        previous: Policy::default(),
        policy_commits: 0,
        live: BTreeMap::new(),
        locks: BTreeMap::new(),
        exclusive: BTreeMap::new(),
        log: BTreeMap::new(),
        authors: HashMap::new(),
        states: Vec::new(),
        known: HashSet::new(),
        side: None,
        merges: HashSet::new(),
    };
    w.change_policy(Policy::default(), "everything shared")
        .await;
    for p in &POOL[..4] {
        w.edit(p).await;
    }
    let first = Policy {
        folder: true,
        only: BTreeSet::new(),
    };
    w.change_policy(first, "the folder is exclusive").await;
    w.sync().await;
    for step in 0..steps {
        w.h.clock.advance(chrono::Duration::seconds(1));
        let paths: Vec<&str> = POOL.to_vec();
        let mut touched: Vec<String> = Vec::new();
        match w.rng.below(20) {
            0..=11 => {
                let (next, what) = w.next_policy();
                for p in POOL {
                    if w.policy.mode(p) != next.mode(p) && w.live.contains_key(p) {
                        touched.push(p.to_string());
                    }
                }
                w.change_policy(next, what).await;
            }
            12..=14 => {
                let p = w.rng.pick(&paths).to_string();
                w.edit(&p).await;
                if w.rng.below(3) == 0 {
                    w.edit(&p).await;
                }
                touched.push(p);
            }
            15 => {
                let live: Vec<String> = w.live.keys().cloned().collect();
                if let Some(p) = (!live.is_empty()).then(|| w.rng.pick(&live).clone()) {
                    w.remove(&p, None).await;
                    touched.push(p);
                }
            }
            16 | 17 => {
                let live: Vec<String> = w.live.keys().cloned().collect();
                let free: Vec<String> = POOL
                    .iter()
                    .filter(|p| !w.live.contains_key(**p))
                    .map(|p| p.to_string())
                    .collect();
                if !live.is_empty() && !free.is_empty() {
                    let (from, to) = (w.rng.pick(&live).clone(), w.rng.pick(&free).clone());
                    w.remove(&from, Some(&to)).await;
                    touched.extend([from, to]);
                }
            }
            18 => {
                let held: Vec<String> = w
                    .live
                    .keys()
                    .filter(|p| w.policy.mode(p) == Mode::Exclusive && !w.locks.contains_key(*p))
                    .cloned()
                    .collect();
                if !held.is_empty() {
                    let p = w.rng.pick(&held).clone();
                    let by = w.user();
                    w.steps.push(format!("{by} locks {p} and keeps it"));
                    w.take(&p, &by).await;
                }
            }
            _ => touched.extend(w.side_step().await),
        }
        if step % 3 == 0 {
            w.probe().await;
        }
        w.sync().await;
        w.check_head().await;
        for p in &touched {
            w.check_path(p).await;
        }
    }
    w.check_history().await;
    w.policy_commits
}

fn seeds() -> Vec<u64> {
    if let Ok(one) = std::env::var("PYN_MODE_WALK_SEED") {
        let one = one.trim_start_matches("0x");
        return vec![u64::from_str_radix(one, 16).expect("a hexadecimal seed")];
    }
    let more: u64 = std::env::var("PYN_MODE_WALK_SEEDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    FIXED_SEEDS.into_iter().chain(1..=more).collect()
}

pub async fn a_random_walk_over_changes_of_mode_keeps_every_version_and_lock(store: Store) {
    let steps = std::env::var("PYN_MODE_WALK_STEPS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(STEPS);
    let mut changes = 0;
    for seed in seeds() {
        changes += walk(&store, seed, steps).await;
    }
    assert!(
        steps != STEPS || changes >= 50,
        "{changes} changes of policy"
    );
}

/// A branch that never touched a path meets no conflict over it, whatever main did to its mode and its file.
pub async fn a_branch_that_left_a_path_alone_meets_no_conflict_when_main_removed_it_as_exclusive(
    store: Store,
) {
    let h = harness_on(
        store,
        Arc::new(MemoryObjectStore::new()),
        RepoId::new("untouched"),
        HEAD,
    );
    let (a, b) = (path("Group/a.bin"), path("Group/b.bin"));
    let put = |p: &RepoPath, text: &'static str, base: Option<RevisionId>, branch: &'static str| {
        let (h, p) = (&h, p.clone());
        async move {
            let c = blob(h, text).await;
            h.svc
                .checkin_on(
                    branch,
                    &who("alice"),
                    &p,
                    c,
                    FileMode::Regular,
                    base,
                    text.into(),
                )
                .await
                .unwrap()
        }
    };
    let policy = |text: String, base: Option<RevisionId>| {
        let h = &h;
        async move {
            let c = blob(h, &text).await;
            h.svc
                .checkin_on(
                    "main",
                    &who("alice"),
                    &path(POLICY),
                    c,
                    FileMode::Regular,
                    base,
                    "policy".into(),
                )
                .await
                .unwrap()
        }
    };
    let exclusive = format!("{HEAD}[exclusive]\npaths = [\"Group/a.bin\"]\n");
    let p1 = policy(exclusive.clone(), None).await;
    let a1 = put(&a, "a", None, "main").await;
    let b1 = put(&b, "b", None, "main").await;
    h.svc
        .create_branch(&who("alice"), "side", Some("main"))
        .await
        .unwrap();
    let side = put(&b, "b on side", Some(b1.id), "side").await;
    let p2 = policy(HEAD.into(), Some(p1.id)).await;
    let head = h.svc.head(&a).await.unwrap().unwrap();
    assert!(head.id >= a1.id);
    h.svc
        .checkin_changes_on(
            "main",
            &who("alice"),
            Vec::new(),
            vec![Deletion {
                path: a.clone(),
                base: Some(head.id),
            }],
            "remove a".into(),
        )
        .await
        .unwrap();
    policy(exclusive, Some(p2.id)).await;
    let request = MergeRequest {
        source: "side".into(),
        target: Some("main".into()),
        fast_forward: FastForward::Allow,
        message: None,
        expect_target: None,
        resolutions: Vec::new(),
    };
    let preview = h.svc.merge_preview(&request).await.unwrap();
    assert!(
        preview.conflicts.is_empty(),
        "side {side:?} changed only b: {:?}",
        preview.conflicts
    );
}

const FILES: usize = 9;

fn folder_policy(exclusive: &[usize]) -> String {
    if exclusive.is_empty() {
        return HEAD.to_string();
    }
    let paths: Vec<String> = exclusive
        .iter()
        .map(|i| format!("\"Big/f{i:02}.bin\""))
        .collect();
    format!("{HEAD}[exclusive]\npaths = [{}]\n", paths.join(", "))
}

async fn set_policy(h: &Harness, exclusive: &[usize]) -> crate::Result<crate::Revision> {
    let base = h
        .svc
        .revision_on("main", &path(POLICY))
        .await
        .unwrap()
        .map(|r| r.id);
    let c = blob(h, &folder_policy(exclusive)).await;
    h.svc
        .checkin_on(
            "main",
            &who("alice"),
            &path(POLICY),
            c,
            FileMode::Regular,
            base,
            "policy".into(),
        )
        .await
}

/// A server stopped inside a conversion, the mode changed again before another server resumed: every file ends in the
/// mode of the last policy, with its content and its log intact and at most one conversion per stretch.
pub async fn a_conversion_cut_short_and_overtaken_by_another_change_settles_in_the_last_mode(
    store: Store,
) {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (mut cut, mut overtaken) = (0, 0);
    for skip in (0..40).step_by(2) {
        let hooked = super::HookedMeta::over(store.clone());
        let objects = Arc::new(MemoryObjectStore::new());
        let repo = RepoId::new(&format!("cut-{skip}"));
        let h = harness_on(hooked.clone() as Store, objects.clone(), repo.clone(), HEAD);
        set_policy(&h, &[]).await.unwrap();
        let entries: Vec<ChangeEntry> = {
            let mut v = Vec::new();
            for i in 0..FILES {
                let id = blob(&h, &format!("file {i}")).await;
                v.push(ChangeEntry {
                    path: path(&format!("Big/f{i:02}.bin")),
                    content: id,
                    file_mode: FileMode::Regular,
                    base: None,
                });
            }
            v
        };
        let first = h
            .svc
            .checkin_changes_on(
                "main",
                &who("bob"),
                entries,
                Vec::new(),
                "the folder".into(),
            )
            .await
            .unwrap();
        let commit = first[0].commit;
        let all: Vec<usize> = (0..FILES).collect();
        let write = {
            let (svc, base) = (
                h.svc.clone(),
                h.svc
                    .revision_on("main", &path(POLICY))
                    .await
                    .unwrap()
                    .map(|r| r.id),
            );
            let c = blob(&h, &folder_policy(&all)).await;
            async move {
                svc.checkin_on(
                    "main",
                    &who("alice"),
                    &path(POLICY),
                    c,
                    FileMode::Regular,
                    base,
                    "policy".into(),
                )
                .await
            }
        };
        let fired = Arc::new(AtomicBool::new(false));
        let seen = fired.clone();
        hooked.after_branch_read(
            skip,
            Box::new(move || {
                Box::pin(async move {
                    seen.store(true, Ordering::SeqCst);
                    std::future::pending::<()>().await;
                })
            }),
        );
        let task = tokio::spawn(write);
        while !fired.load(Ordering::SeqCst) && !task.is_finished() {
            tokio::task::yield_now().await;
        }
        if !fired.load(Ordering::SeqCst) {
            task.await.unwrap().unwrap();
            break;
        }
        task.abort();
        let _ = task.await;
        hooked.after_branch_read(usize::MAX, Box::new(|| Box::pin(async {})));
        if store.pending_policies(100).await.unwrap().is_empty() {
            continue;
        }
        cut += 1;
        // Another server, with nothing cached, takes over after a second change of mode.
        let other = harness_on(hooked.clone() as Store, objects.clone(), repo, HEAD);
        let last: Vec<usize> = if skip % 4 == 0 {
            Vec::new()
        } else {
            (0..FILES).step_by(3).collect()
        };
        other.clock.advance(chrono::Duration::seconds(5));
        set_policy(&other, &last).await.unwrap();
        overtaken += 1;
        let unrestricted = crate::access::Principal::unrestricted(user("@policy-upgrade"));
        other.svc.apply_pending_policy(&unrestricted).await.unwrap();
        assert!(
            store.pending_policies(100).await.unwrap().is_empty(),
            "skip {skip}"
        );
        assert!(other.svc.locks().await.unwrap().is_empty(), "skip {skip}");

        let snap = other.svc.snapshot_on("main").await.unwrap();
        for i in 0..FILES {
            let p = path(&format!("Big/f{i:02}.bin"));
            let want = if last.contains(&i) {
                Mode::Exclusive
            } else {
                Mode::Shared
            };
            let entry = snap.entries.iter().find(|e| e.path == p).unwrap();
            assert_eq!(
                (entry.mode, entry.revision.deleted),
                (want, false),
                "skip {skip} {p}"
            );
            let (_, bytes) = other.svc.read(&p, None).await.unwrap();
            assert_eq!(bytes, format!("file {i}").into_bytes(), "skip {skip} {p}");
            let exclusive = other
                .svc
                .history(&p)
                .await
                .unwrap()
                .iter()
                .filter(|r| r.mode == Some(Mode::Exclusive))
                .count();
            let most = if want == Mode::Shared { 1 } else { 2 };
            assert!(
                exclusive <= most,
                "skip {skip} {p}: converted {exclusive} times"
            );
            assert!(
                want == Mode::Shared || exclusive >= 1,
                "skip {skip} {p}: not converted"
            );
            let filter = CommitFilter {
                path: Some(p.clone()),
                ..Default::default()
            };
            let page = other
                .svc
                .commits_filtered("main", None, &filter, None, Some(50))
                .await
                .unwrap();
            let user_commits: Vec<_> = page
                .commits
                .iter()
                .filter(|c| {
                    !c.message.starts_with("Convert to exclusive")
                        && !c.message.starts_with("policy")
                })
                .map(|c| c.id)
                .collect();
            assert_eq!(user_commits, [commit], "skip {skip} {p}: the log");
        }
        // Turned exclusive once more, each file that was shared gets exactly one more numbered version.
        let count = async |i: usize| {
            let p = path(&format!("Big/f{i:02}.bin"));
            let revs = other.svc.history(&p).await.unwrap();
            revs.iter()
                .filter(|r| r.mode == Some(Mode::Exclusive))
                .count()
        };
        let mut before = Vec::new();
        for i in 0..FILES {
            before.push(count(i).await);
        }
        set_policy(&other, &all).await.unwrap();
        for i in 0..FILES {
            let p = path(&format!("Big/f{i:02}.bin"));
            let more = usize::from(!last.contains(&i));
            assert_eq!(count(i).await, before[i] + more, "skip {skip} f{i}");
            let numbers: Vec<u64> = other
                .svc
                .history(&p)
                .await
                .unwrap()
                .iter()
                .filter(|r| r.mode == Some(Mode::Exclusive))
                .map(|r| r.id.0)
                .collect();
            assert!(
                numbers.windows(2).all(|w| w[0] < w[1]) && !numbers.is_empty(),
                "skip {skip} f{i}: {numbers:?}"
            );
        }
        let report = other.svc.verify(None, true).await.unwrap();
        assert!(
            report.problems.is_empty(),
            "skip {skip}: {:?}",
            report.problems
        );
    }
    assert!(
        cut > 0 && overtaken > 0,
        "no run stopped inside a conversion"
    );
}

/// The 50th change of mode of a folder costs about what the first did, counted in calls to the store.
pub async fn the_fiftieth_change_of_mode_costs_what_the_first_did(store: Store) {
    const FOLDER: usize = 8;
    let counting = super::CountingStore::new(store);
    let h = harness_on(
        counting.clone() as Store,
        Arc::new(MemoryObjectStore::new()),
        RepoId::new("cost"),
        HEAD,
    );
    let policy = |exclusive: bool| {
        format!(
            "{HEAD}{}",
            if exclusive {
                "[exclusive]\npaths = [\"Big/\"]\n"
            } else {
                ""
            }
        )
    };
    let change = async |exclusive: bool| {
        let base = h
            .svc
            .revision_on("main", &path(POLICY))
            .await
            .unwrap()
            .map(|r| r.id);
        let c = blob(&h, &policy(exclusive)).await;
        counting.take();
        h.svc
            .checkin_on(
                "main",
                &who("alice"),
                &path(POLICY),
                c,
                FileMode::Regular,
                base,
                "policy".into(),
            )
            .await
            .unwrap();
        counting.take()
    };
    change(false).await;
    let mut entries = Vec::new();
    for i in 0..FOLDER {
        let id = blob(&h, &format!("file {i}")).await;
        entries.push(ChangeEntry {
            path: path(&format!("Big/f{i:03}.bin")),
            content: id,
            file_mode: FileMode::Regular,
            base: None,
        });
    }
    h.svc
        .checkin_changes_on(
            "main",
            &who("bob"),
            entries,
            Vec::new(),
            "the folder".into(),
        )
        .await
        .unwrap();
    let mut costs = Vec::new();
    for n in 1..=50 {
        h.clock.advance(chrono::Duration::seconds(1));
        costs.push(change(n % 2 == 1).await);
    }
    let (first, second) = (costs[0], costs[1]);
    let (late, late_second) = (costs[48], costs[49]);
    let slack = |early: usize| early + early / 4 + 10;
    assert!(
        late <= slack(first),
        "to exclusive: first {first}, 49th {late} calls; all {costs:?}"
    );
    assert!(
        late_second <= slack(second),
        "to shared: second {second}, 50th {late_second} calls; all {costs:?}"
    );
    let revisions = h.svc.history(&path("Big/f000.bin")).await.unwrap();
    assert_eq!(
        revisions
            .iter()
            .filter(|r| r.mode == Some(Mode::Exclusive))
            .count(),
        25
    );
}
