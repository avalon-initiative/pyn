//! Random histories through `pyn convert --home pyn` against an in-process server: each is either on the server as it
//! was, commit by commit and tree by tree, or refused with nothing sent. `PYN_CONVERT_HISTORIES` sets how many,
//! `PYN_CONVERT_SEED` the first one and `PYN_CONVERT_THREADS` the threads, for a run longer than the suite's.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use pyn_object::{Algorithm, Commit, FileMode, Kind, hash_object, parse_tree};
use pyn_proto as api;

use crate::common::{self, Env};
use crate::convert_to_pyn::{fast_import, git};

const POLICY: &str = ".pyn/pyn.toml";
const FILES: [&str; 12] = [
    "art/x", "art/y", "Art/x", "b/z", "b/art/x", "hero.png", "Hero.png", "hero.PNG", "d/h.png",
    "s.txt", "d/t.txt", "s",
];

const POLICIES: [&str; 6] = [
    "[meta]\ndefault = \"shared\"\n[exclusive]\npaths = [\"art/\", \"Art/\"]\n",
    "[meta]\ndefault = \"shared\"\n[exclusive]\npaths = [\"art/\", \"b/\", \"**/*.png\"]\n[shared]\npaths = [\".pyn/pyn.toml\"]\n",
    "[meta]\ndefault = \"shared\"\n",
    "[meta]\ndefault = \"exclusive\"\n[shared]\npaths = [\"s.txt\", \"d/\"]\n",
    "[meta]\ndefault = \"shared\"\n[exclusive]\npaths = [\"**/*.png\"]\n",
    "[meta]\ndefault = \"shared\"\n[exclusive]\npaths = [\"s.txt\"]\n[shared]\npaths = [\".pyn/pyn.toml\"]\n",
];

struct Rng(u64);

impl Rng {
    fn below(&mut self, bound: usize) -> usize {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) % bound as u64) as usize
    }

    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }

    fn pick<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.below(of.len())]
    }
}

/// Each path's mode and content.
type Tree = BTreeMap<String, (&'static str, String)>;

#[derive(Clone, Default)]
struct Made {
    parents: Vec<usize>,
    tree: Tree,
}

#[derive(Default)]
struct Story {
    commits: Vec<Made>,
    branches: BTreeMap<String, usize>,
    tags: Vec<usize>,
    log: Vec<String>,
}

impl Story {
    fn ancestors(&self, of: usize) -> BTreeSet<usize> {
        let (mut seen, mut stack) = (BTreeSet::new(), vec![of]);
        while let Some(c) = stack.pop() {
            if seen.insert(c) {
                stack.extend(&self.commits[c].parents);
            }
        }
        seen
    }

    fn add(&mut self, branch: &str, parents: Vec<usize>, tree: Tree, what: &str) {
        self.log
            .push(format!("c{} {branch}: {what}", self.commits.len()));
        self.branches.insert(branch.to_string(), self.commits.len());
        self.commits.push(Made { parents, tree });
    }

    /// Puts `entry` at `path`, taking away what cannot be beside it and, mostly, its other spellings.
    fn put(r: &mut Rng, tree: &mut Tree, path: &str, entry: (&'static str, String)) {
        let both = r.one_in(25);
        let key = path.to_lowercase();
        tree.retain(|p, _| {
            let twin = p != path && p.to_lowercase() == key && !both;
            let inside = p.starts_with(&format!("{path}/")) || path.starts_with(&format!("{p}/"));
            !twin && !inside
        });
        tree.insert(path.to_string(), entry);
    }

    fn edit(r: &mut Rng, tree: &mut Tree, next: usize, own_policy: bool) -> String {
        let path = *r.pick(&FILES);
        let held: Vec<String> = tree.keys().filter(|p| *p != POLICY).cloned().collect();
        match r.below(12) {
            0 | 1 if held.len() > 1 => {
                let gone = r.pick(&held);
                tree.remove(gone);
                format!("delete {gone}")
            }
            2 | 3 if !held.is_empty() => {
                let from = r.pick(&held);
                let moved = tree.remove(from).unwrap();
                Self::put(r, tree, path, moved);
                format!("rename {from} to {path}")
            }
            4 if !held.is_empty() => {
                let at = r.pick(&held);
                let entry = tree.get_mut(at).unwrap();
                entry.0 = if entry.0 == "100644" {
                    "100755"
                } else {
                    "100644"
                };
                format!("mode of {at}")
            }
            5 if own_policy && r.one_in(2) => {
                if r.one_in(12) {
                    tree.remove(POLICY);
                    return "remove policy".to_string();
                }
                let (number, text) = match r.one_in(30) {
                    true => (99, "not [a policy"),
                    false => {
                        let number = r.below(POLICIES.len());
                        (number, POLICIES[number])
                    }
                };
                tree.insert(POLICY.to_string(), ("100644", text.to_string()));
                format!("policy {number}")
            }
            _ => {
                // a small set of contents, so that two sides come to the same one
                let body = match r.one_in(3) {
                    true => format!("{}", r.below(4)),
                    false => format!("v{next}"),
                };
                Self::put(r, tree, path, ("100644", body.clone()));
                format!("write {path} {body}")
            }
        }
    }

    /// A three-way merge by file; a conflict goes either way, to both or to neither.
    fn merged(&self, r: &mut Rng, ours: usize, theirs: usize) -> Tree {
        let common = self.ancestors(ours);
        let base = self.ancestors(theirs).intersection(&common).max().copied();
        let (a, b) = (&self.commits[ours].tree, &self.commits[theirs].tree);
        let base = &self.commits[base.unwrap_or(0)].tree;
        let mut out = Tree::new();
        let paths: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
        for path in paths {
            let (o, t, was) = (a.get(path), b.get(path), base.get(path));
            let taken = match (o == t || t == was, o == was) {
                (true, _) => o.cloned(),
                (_, true) => t.cloned(),
                _ => match r.below(6) {
                    0 | 1 => o.cloned(),
                    2 | 3 => t.cloned(),
                    4 if path != POLICY => Some(("100644", format!("m{}", self.commits.len()))),
                    _ => o.or(t).cloned(),
                },
            };
            if let Some(entry) = taken {
                Self::put(r, &mut out, path, entry);
            }
        }
        out
    }

    fn random(r: &mut Rng, own_policy: bool) -> Self {
        let mut s = Self::default();
        let mut tree = Tree::from([("a.txt".to_string(), ("100644", "a".to_string()))]);
        if r.one_in(3) {
            Self::edit(r, &mut tree, 0, own_policy);
        }
        s.add("main", Vec::new(), tree, "root");
        for _ in 0..4 + r.below(18) {
            let names: Vec<String> = s.branches.keys().cloned().collect();
            let branch = r.pick(&names).clone();
            let tip = s.branches[&branch];
            let next = s.commits.len();
            match r.below(10) {
                0 | 1 if names.len() < 5 => {
                    let from = if r.one_in(3) { r.below(next) } else { tip };
                    let name = format!("b{}", next * 10 + names.len());
                    s.log.push(format!("{name} from c{from}"));
                    s.branches.insert(name, from);
                }
                2..=4 => {
                    // any commit may be merged, so merges cross
                    let other = match r.one_in(3) {
                        true => r.below(next),
                        false => s.branches[r.pick(&names)],
                    };
                    if s.ancestors(tip).contains(&other) {
                        continue;
                    }
                    let mut tree = s.merged(r, tip, other);
                    let mut what = format!("merge c{other}");
                    if r.one_in(8) {
                        what += &format!(", {}", Self::edit(r, &mut tree, next, own_policy));
                    }
                    if !tree.is_empty() {
                        s.add(&branch, vec![tip, other], tree, &what);
                    }
                }
                5 if r.one_in(3) => s.tags.push(r.below(next)),
                _ => {
                    let mut tree = s.commits[tip].tree.clone();
                    let mut what = Self::edit(r, &mut tree, next, own_policy);
                    while r.one_in(4) {
                        what += &format!(", {}", Self::edit(r, &mut tree, next, own_policy));
                    }
                    if tree != s.commits[tip].tree && !tree.is_empty() {
                        s.add(&branch, vec![tip], tree, &what);
                    }
                }
            }
        }
        for name in s.branches.keys().cloned().collect::<Vec<_>>() {
            if name != "main" && r.one_in(2) {
                s.branches.remove(&name);
                s.log.push(format!("drop {name}"));
            }
        }
        s
    }

    fn write(&self, dir: &Path, format: &str) {
        git(
            dir,
            &[
                "init",
                "-q",
                "-b",
                "main",
                &format!("--object-format={format}"),
            ],
        );
        let mut stream = String::new();
        for (at, c) in self.commits.iter().enumerate() {
            let message = format!("c{at}\n");
            stream.push_str(&format!(
                "commit refs/import/all\nmark :{}\ncommitter C <c@x> {} +0000\ndata {}\n{message}",
                at + 1,
                1_700_000_000 + at,
                message.len()
            ));
            match c.parents.as_slice() {
                [] => {}
                [first, rest @ ..] => {
                    stream.push_str(&format!("from :{}\n", first + 1));
                    for other in rest {
                        stream.push_str(&format!("merge :{}\n", other + 1));
                    }
                }
            }
            stream.push_str("deleteall\n");
            for (path, (mode, body)) in &c.tree {
                stream.push_str(&format!(
                    "M {mode} inline {path}\ndata {}\n{body}\n",
                    body.len()
                ));
            }
            stream.push('\n');
        }
        for (name, at) in &self.branches {
            stream.push_str(&format!("reset refs/heads/{name}\nfrom :{}\n\n", at + 1));
        }
        for (n, at) in self.tags.iter().enumerate() {
            stream.push_str(&format!("reset refs/tags/t{n}\nfrom :{}\n\n", at + 1));
        }
        fast_import(dir, &stream);
        git(dir, &["update-ref", "-d", "refs/import/all"]);
    }
}

fn get(env: &Env, route: &str) -> reqwest::blocking::Response {
    reqwest::blocking::Client::new()
        .get(format!("{}{route}", env.url))
        .header("x-pyn-user", "alice")
        .send()
        .unwrap()
}

/// What the server holds of a repository: its branches, and each commit with the files in its tree.
struct Held {
    heads: BTreeMap<String, String>,
    commits: HashMap<String, (Commit, Vec<(String, FileMode, String)>)>,
}

fn held(env: &Env, repo: &str) -> Held {
    let client = reqwest::blocking::Client::new();
    let (mut raw, mut trees, mut heads) = (HashMap::new(), HashMap::new(), BTreeMap::new());
    let mut cursor = None;
    loop {
        let page: api::FetchResponse = client
            .post(format!("{}/v1/repos/{repo}/fetch", env.url))
            .header("x-pyn-user", "alice")
            .json(&api::FetchRequest {
                cursor: cursor.take(),
                ..Default::default()
            })
            .send()
            .unwrap()
            .json()
            .unwrap();
        heads.extend(
            page.refs
                .into_iter()
                .filter_map(|r| Some((r.branch, r.head?))),
        );
        for c in page.commits {
            raw.insert(c.id, STANDARD.decode(c.data).unwrap());
            trees.extend(
                c.trees
                    .into_iter()
                    .map(|t| (t.id, STANDARD.decode(t.data).unwrap())),
            );
        }
        match page.next {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    let commits = raw.into_iter().map(|(id, body)| {
        let commit = Commit::parse(Algorithm::Sha256, &body).unwrap();
        let (mut files, mut stack) = (Vec::new(), vec![(String::new(), commit.tree)]);
        while let Some((dir, tree)) = stack.pop() {
            for e in parse_tree(Algorithm::Sha256, &trees[&tree.to_hex()]).unwrap() {
                let path = format!("{dir}{}", String::from_utf8(e.name).unwrap());
                match e.mode {
                    FileMode::Tree => stack.push((format!("{path}/"), e.id)),
                    mode => files.push((path, mode, e.id.to_hex())),
                }
            }
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));
        (id, (commit, files))
    });
    Held {
        heads,
        commits: commits.collect(),
    }
}

/// Why the server's copy is not the story's, if it is not.
fn differs(story: &Story, held: &Held) -> Option<String> {
    let names: BTreeSet<&String> = held.heads.keys().collect();
    if names != story.branches.keys().collect() {
        return Some(format!("the branches are {names:?}"));
    }
    let message = |id: &String| String::from_utf8(held.commits[id].0.message.clone()).unwrap();
    let mut stack = Vec::new();
    for (name, want) in &story.branches {
        let mut at = held.heads[name].clone();
        // the default branch may go on with the server's mode change and the starter policy
        let mut steps = 0;
        while message(&at) != format!("c{want}\n") {
            let parent = held.commits[&at].0.parents.first();
            let (Some(parent), true, true) = (parent, name == "main", steps < 4) else {
                return Some(format!("{name} does not end at c{want}"));
            };
            at = parent.to_hex();
            steps += 1;
        }
        stack.push((*want, at));
    }
    let mut seen = HashSet::new();
    while let Some((want, id)) = stack.pop() {
        if !seen.insert(want) {
            continue;
        }
        let (commit, files) = &held.commits[&id];
        let made = &story.commits[want];
        let expected: Vec<(String, FileMode, String)> = made
            .tree
            .iter()
            .map(|(path, (mode, body))| {
                let id = hash_object(Algorithm::Sha256, Kind::Blob, body.as_bytes()).unwrap();
                let mode = match *mode {
                    "100755" => FileMode::Executable,
                    _ => FileMode::Regular,
                };
                (path.clone(), mode, id.to_hex())
            })
            .collect();
        if message(&id) != format!("c{want}\n") || *files != expected {
            return Some(format!("c{want} holds {files:?}"));
        }
        if commit.parents.len() != made.parents.len() {
            return Some(format!("c{want} has other parents"));
        }
        let parents = commit.parents.iter().map(|p| p.to_hex());
        stack.extend(made.parents.iter().copied().zip(parents));
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Outcome {
    Completed,
    Refused,
    /// The server took the pushes the move was refused for.
    WronglyRefused,
    /// The server stopped the refused pushes elsewhere than foreseen.
    Misjudged,
    StoppedPartWay,
    Differs,
}

/// Converts `story` into `repo`, and when that is refused makes the pushes anyway to see what the server says.
fn outcome(env: &Env, dir: &Path, repo: &str, story: &Story, setting: &str) -> (Outcome, String) {
    let args = [
        "--repo",
        repo,
        "convert",
        "--home",
        "pyn",
        "--yes",
        "--default-branch",
        "main",
    ];
    let run = |setting: &str| {
        let vars = [("PYN_TEST_CONVERT", setting)];
        let out = env.run_with_vars(dir, "alice", &args, "UTC", &vars);
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let (moved, said) = run(setting);
    if moved {
        return match differs(story, &held(env, repo)) {
            Some(why) => (Outcome::Differs, why),
            None => (Outcome::Completed, String::new()),
        };
    }
    let branches = get(env, &format!("/v1/repos/{repo}/branches"));
    let sent = branches.status().as_u16() != 404
        && branches
            .json::<api::BranchPage>()
            .unwrap()
            .branches
            .iter()
            .any(|b| b.commit.is_some());
    if sent || !said.contains("nothing was changed") || dir.join(".pyn").exists() {
        return (Outcome::StoppedPartWay, said);
    }
    let (moved, forced) = run(&format!("{setting} force"));
    if moved {
        return (Outcome::WronglyRefused, said);
    }
    let foreseen = forced.lines().find_map(|l| {
        let (at, planned) = l
            .strip_prefix("forced: stopped at step ")?
            .split_once(", planned ")?;
        Some(format!("Some({at})") == planned)
    });
    match foreseen {
        Some(true) => (Outcome::Refused, said),
        _ => (Outcome::Misjudged, format!("{said}\n{forced}")),
    }
}

/// Where the histories go: servers with and without side commits, to new repositories and to ones with a policy.
fn one(seed: u64, env: &Env, old: bool) -> (Outcome, String) {
    let mut r = Rng(seed.wrapping_mul(0x2545_F491_4F6C_DD1D));
    let (existing, own_policy) = match r.below(5) {
        0 | 1 => (true, false),
        2 => (true, true),
        _ => (false, true),
    };
    let story = Story::random(&mut r, own_policy);
    let dir = env.dir(&format!("h{seed}"));
    let format = if r.one_in(2) { "sha1" } else { "sha256" };
    story.write(&dir, format);
    let repo = format!("alice/h{seed}");
    if existing {
        let home = env.dir("home");
        env.ok(&home, "alice", &["repo", "create", &repo, "--no-policy"]);
    }
    let setting = match r.below(3) {
        0 => format!("commits={}", 1 + r.below(5)),
        _ => String::new(),
    };
    let (outcome, said) = outcome(env, &dir, &repo, &story, &setting);
    let case = format!(
        "{outcome:?} seed {seed} existing={existing} old={old} {setting}\n  {}\n{said}",
        story.log.join("; ")
    );
    std::fs::remove_dir_all(&dir).unwrap();
    (outcome, case)
}

fn setting(name: &str, usual: u64) -> u64 {
    let set = std::env::var(name).ok();
    set.and_then(|v| v.parse().ok()).unwrap_or(usual)
}

#[test]
fn random_histories_complete_or_are_refused_with_nothing_sent() {
    let from = setting("PYN_CONVERT_SEED", 1);
    let count = setting("PYN_CONVERT_HISTORIES", 48);
    let threads = setting("PYN_CONVERT_THREADS", 4);
    const PER_SERVER: u64 = 12;
    let next = AtomicU64::new(0);
    let tally: Mutex<BTreeMap<Outcome, usize>> = Mutex::default();
    let wrong: Mutex<Vec<String>> = Mutex::default();
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(PER_SERVER, Ordering::SeqCst);
                    if at >= count {
                        return;
                    }
                    // a server's memory store copies itself on every push, so each takes a few repositories only
                    let old = (at / PER_SERVER) % 4 == 3;
                    let env = match old {
                        true => common::start_without_packed(),
                        false => common::start_default_server(),
                    };
                    for seed in at..(at + PER_SERVER).min(count) {
                        let (outcome, case) = one(from + seed, &env, old);
                        *tally.lock().unwrap().entry(outcome).or_default() += 1;
                        if !matches!(outcome, Outcome::Completed | Outcome::Refused) {
                            wrong.lock().unwrap().push(case);
                        } else if std::env::var_os("PYN_CONVERT_SHOW").is_some() {
                            eprintln!("{case}");
                        }
                    }
                }
            });
        }
    });
    let (tally, wrong) = (tally.into_inner().unwrap(), wrong.into_inner().unwrap());
    eprintln!("{count} histories from seed {from}: {tally:?}");
    let shown: Vec<&String> = wrong.iter().take(20).collect();
    for case in &shown {
        eprintln!("{case}\n");
    }
    assert!(wrong.is_empty(), "{} of {count} went wrong", wrong.len());
}
