//! The pushes `pyn convert --home pyn` makes. A plan is cut once, judged as the server will judge it and then sent as it
//! is; when the server would refuse one way to cut the history, the others are tried before the move is refused.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::rc::Rc;

use pyn_object::ObjectId;

use super::convert_history::History;
use super::convert_model::{Reason, Refusal, Server};
use crate::policy::{POLICY_PATH, Policy};

const MAX_REPORTED: usize = 8;
/// Most plans judged before the move is refused, and most commits judged over all of them.
const MAX_PLANS: usize = 400;
const MAX_JUDGED: usize = 2_000_000;
/// Most times one way to cut the history is corrected.
const MAX_REPAIRS: usize = 6;

/// What one push may hold.
#[derive(Debug, Clone, Copy)]
pub(super) struct Limits {
    pub commits: usize,
    pub merges: usize,
    pub changes: usize,
    pub bytes: usize,
}

impl Limits {
    /// Small enough for a push to take a moment and for a proxy to let it through.
    pub const USUAL: Self = Self {
        commits: 2_000,
        merges: 50,
        changes: 20_000,
        bytes: 16 << 20,
    };
    /// The server's own.
    pub const MOST: Self = Self {
        commits: 10_000,
        merges: 50,
        changes: super::convert_model::MAX_PUSH_CHANGES,
        bytes: 44 << 20,
    };
}

/// One request of the move.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// Commits oldest first, with those a merge brings in before it, and the folders the server lacks.
    Push {
        branch: String,
        commits: Vec<usize>,
        trees: Vec<ObjectId>,
    },
    Create {
        branch: String,
        at: usize,
    },
    /// Removes a branch made only to carry merged-in commits.
    Drop {
        branch: String,
    },
}

/// One way to cut the history.
#[derive(Debug, Clone)]
struct Cut {
    limits: Limits,
    /// Merged-in commits go along with the merge, where it has room for them.
    inline: bool,
    /// Commits that do not hold the default branch's first policy file go before it.
    unfiled_first: bool,
    /// The commit whose first-parent line goes first.
    first: Option<usize>,
    /// Commits that begin a push.
    breaks: BTreeSet<usize>,
}

struct Planner<'a> {
    history: &'a History,
    branches: &'a [(String, usize)],
    /// The commits on the default branch's first-parent line that change the policy file.
    policy: &'a HashSet<usize>,
    /// The commits off that line that change it.
    beside_policy: &'a HashSet<usize>,
    cut: &'a Cut,
    sent: HashSet<usize>,
    sent_trees: HashSet<ObjectId>,
    default_at: Option<usize>,
    done: HashSet<&'a str>,
    temps: Vec<String>,
    steps: Vec<Step>,
}

#[derive(Default)]
struct Open {
    commits: Vec<usize>,
    trees: Vec<ObjectId>,
    merges: usize,
    changes: usize,
    bytes: usize,
}

impl<'a> Planner<'a> {
    fn default(&self) -> &'a str {
        self.branches.first().map_or("", |(name, _)| name)
    }

    /// A branch of the repository that ends at `tip` and is not sent yet, or a temporary one.
    fn name_for(&mut self, tip: usize) -> String {
        let own = self.branches.iter().skip(1);
        let mut own = own.filter(|(name, at)| *at == tip && !self.done.contains(name.as_str()));
        if let Some((name, _)) = own.next() {
            self.done.insert(name);
            return name.clone();
        }
        let taken = |name: &str| {
            let inside = |a: &str, b: &str| a.strip_prefix(b).is_some_and(|r| r.starts_with('/'));
            let clashes = |(b, _): &(String, usize)| b == name || inside(b, name);
            self.branches.iter().any(clashes)
        };
        let mut number = self.temps.len() + 1;
        while taken(&format!("pyn-convert-{number}"))
            || self.temps.contains(&format!("pyn-convert-{number}"))
        {
            number += 1;
        }
        let name = format!("pyn-convert-{number}");
        self.temps.push(name.clone());
        name
    }

    /// The commits `branch` lacks on the first-parent line of `tip`, oldest first.
    fn chain(&self, on_default: bool, tip: usize) -> Vec<usize> {
        let held = |c: &usize| match on_default {
            true => self.default_at.is_some_and(|d| self.history.on_line(*c, d)),
            false => self.sent.contains(c),
        };
        let mut chain: Vec<usize> = self.history.line(tip).take_while(|c| !held(c)).collect();
        chain.reverse();
        chain
    }

    /// The commits `second` brings that are neither sent nor in `have`, parents first.
    fn side(&self, second: usize, have: &HashSet<usize>) -> Vec<usize> {
        let (mut seen, mut stack) = (BTreeSet::new(), vec![second]);
        while let Some(c) = stack.pop() {
            if !self.sent.contains(&c) && !have.contains(&c) && seen.insert(c) {
                stack.extend(self.history.parents(c));
            }
        }
        seen.into_iter().collect()
    }

    fn weigh(&self, commits: &[usize], known_trees: &HashSet<ObjectId>) -> Open {
        let mut out = Open::default();
        let mut seen = HashSet::new();
        for node in commits.iter().filter_map(|c| self.history.node(*c)) {
            out.merges += usize::from(node.parents.len() > 1);
            out.changes += node.changes.len();
            out.bytes += node.bytes;
            for tree in &node.trees {
                if !self.sent_trees.contains(tree)
                    && !known_trees.contains(tree)
                    && seen.insert(*tree)
                {
                    out.bytes += self.history.tree_bytes(tree);
                    out.trees.push(*tree);
                }
            }
        }
        out.commits = commits.to_vec();
        out
    }

    fn fits(&self, open: &Open, more: &Open) -> bool {
        let limits = self.cut.limits;
        open.commits.len() + more.commits.len() <= limits.commits
            && open.merges + more.merges <= limits.merges
            && open.changes + more.changes <= limits.changes
            && open.bytes + more.bytes <= limits.bytes
    }

    /// Sends what `branch` needs to end at `tip`, after whatever has to be there before.
    fn push(&mut self, branch: &str, tip: usize) {
        let h = self.history;
        let on_default = branch == self.default();
        let groups = loop {
            let chain = self.chain(on_default, tip);
            let mut have: HashSet<usize> = HashSet::new();
            let mut groups: Vec<Vec<usize>> = Vec::new();
            let mut before = None;
            for &c in &chain {
                // the server takes a policy change only in the default branch's own push of a commit it does not hold
                if !on_default && self.policy.contains(&c) && !self.sent.contains(&c) {
                    before = Some((true, c));
                }
                let second = h.second(c).filter(|_| !self.sent.contains(&c));
                let mut group = second.map_or_else(Vec::new, |s| self.side(s, &have));
                if let Some(at) = group.iter().rev().find(|c| self.policy.contains(c)) {
                    before = Some((true, *at));
                } else if let Some(second) = second.filter(|_| !group.is_empty()) {
                    let alone = self.weigh(&group, &HashSet::new());
                    let room = self.weigh(&[c], &HashSet::new());
                    if !self.cut.inline
                        || !self.fits(&alone, &room)
                        || group.iter().any(|c| self.beside_policy.contains(c))
                    {
                        before = Some((false, second));
                    }
                }
                if before.is_some() {
                    break;
                }
                group.push(c);
                have.extend(group.iter().copied());
                groups.push(group);
            }
            match before {
                Some((true, at)) => {
                    let default = self.default();
                    self.push(default, at);
                }
                Some((false, second)) => {
                    let name = self.name_for(second);
                    self.push(&name, second);
                }
                None => break groups,
            }
        };
        if groups.is_empty() && !on_default {
            self.steps.push(Step::Create {
                branch: branch.to_string(),
                at: tip,
            });
        }
        let mut open = Open::default();
        let mut open_trees = HashSet::new();
        for group in groups {
            let Some(&own) = group.last() else { continue };
            let mut more = self.weigh(&group, &open_trees);
            let rooted = open.commits.first().is_some_and(|c| h.first(*c).is_none());
            let inside = h.second(own).is_some_and(|s| open.commits.contains(&s));
            // the server accounts a merge against the commit before the push, so a push holding the root has none
            let alone =
                rooted && h.second(own).is_some() || inside || self.cut.breaks.contains(&own);
            if !open.commits.is_empty() && (alone || !self.fits(&open, &more)) {
                self.close(branch, &mut open);
                open_trees.clear();
                more = self.weigh(&group, &open_trees);
            }
            open.commits.extend(more.commits);
            open_trees.extend(more.trees.iter().copied());
            open.trees.extend(more.trees);
            open.merges += more.merges;
            open.changes += more.changes;
            open.bytes += more.bytes;
        }
        self.close(branch, &mut open);
        if on_default {
            self.default_at = Some(tip);
        }
    }

    fn close(&mut self, branch: &str, open: &mut Open) {
        let Open { commits, trees, .. } = std::mem::take(open);
        if commits.is_empty() {
            return;
        }
        self.sent.extend(commits.iter().copied());
        self.sent_trees.extend(trees.iter().copied());
        self.steps.push(Step::Push {
            branch: branch.to_string(),
            commits,
            trees,
        });
    }

    /// Sends the commits that do not hold the commit adding the policy file, under what applies before it.
    fn push_unfiled(&mut self) {
        let h = self.history;
        let Some((_, tip)) = self.branches.first() else {
            return;
        };
        let Some(added) = h.line(*tip).filter(|c| self.policy.contains(c)).min() else {
            return;
        };
        let mut holding = HashSet::from([added]);
        for c in added..h.len() {
            if h.parents(c).iter().any(|p| holding.contains(p)) {
                holding.insert(c);
            }
        }
        let before = h.first(added);
        let held = before.map_or_else(HashSet::new, |c| h.ancestors(c));
        let (mut early, mut seen) = (Vec::new(), HashSet::new());
        let mut stack: Vec<usize> = self.branches.iter().rev().map(|(_, tip)| *tip).collect();
        while let Some(c) = stack.pop() {
            if !seen.insert(c) {
                continue;
            }
            if holding.contains(&c) {
                stack.extend(h.parents(c).iter().rev());
            } else if !held.contains(&c) {
                early.push(c);
            }
        }
        if early.is_empty() {
            return;
        }
        if let Some(before) = before {
            self.push(self.default(), before);
        }
        for tip in early {
            if !self.sent.contains(&tip) {
                let name = self.name_for(tip);
                self.push(&name, tip);
            }
        }
    }

    fn run(mut self) -> Vec<Step> {
        if let Some(first) = self.cut.first {
            let on_default = self
                .branches
                .first()
                .is_some_and(|(_, tip)| self.history.on_line(first, *tip));
            let name = match on_default {
                true => self.default().to_string(),
                false => self.name_for(first),
            };
            self.push(&name, first);
        }
        if self.cut.unfiled_first {
            self.push_unfiled();
        }
        for (name, tip) in self.branches {
            if !self.done.contains(name.as_str()) {
                self.push(name, *tip);
            }
        }
        let temps = std::mem::take(&mut self.temps);
        let drops = temps.into_iter().map(|branch| Step::Drop { branch });
        self.steps.extend(drops);
        self.steps
    }
}

/// What the move is planned from: `branches` (name on the server and tip, the default first) go to an empty repository.
pub(super) struct Job<'a> {
    pub history: &'a History,
    pub branches: &'a [(String, usize)],
    /// The policy of the repository when it exists; a new one takes everything as shared until the history has a policy.
    pub target: Option<Rc<Policy>>,
    pub read_policy: &'a dyn Fn(&ObjectId) -> Result<Policy, String>,
    /// Whether the server takes merged-in commits along with their merge.
    pub takes_sides: bool,
    pub limits: Limits,
}

/// A plan and what the server would refuse of it, by the step that is refused.
pub(super) struct Judged {
    pub steps: Vec<Step>,
    pub refused: BTreeMap<usize, Vec<Refusal>>,
    /// Whether the server puts a commit of its own on the default branch.
    pub converts: bool,
}

impl Judged {
    fn refusals(&self) -> BTreeSet<&Refusal> {
        self.refused.values().flatten().collect()
    }
}

impl Job<'_> {
    fn default(&self) -> &str {
        self.branches.first().map_or("", |(name, _)| name)
    }

    fn judge(&self, steps: Vec<Step>) -> Judged {
        let shared = || Rc::new(Policy::shared());
        let policies = match &self.target {
            // a policy that locks nothing may be an import policy, which hides the one that follows it
            Some(target) if target.locks_something() => (Rc::clone(target), Rc::clone(target)),
            Some(target) => (Rc::clone(target), Rc::new(Policy::none())),
            None => (shared(), Rc::new(Policy::none())),
        };
        let mut server = Server::new(self.history, self.read_policy, self.default(), policies);
        let mut refused = BTreeMap::new();
        for (at, step) in steps.iter().enumerate() {
            let found = match step {
                Step::Push {
                    branch, commits, ..
                } => {
                    let mut found = server.push(branch, commits);
                    found.extend(self.oversized(step));
                    found
                }
                Step::Create { branch, at } => server.create_branch(branch, *at),
                Step::Drop { .. } => Vec::new(),
            };
            if !found.is_empty() {
                refused.insert(at, found);
            }
        }
        Judged {
            steps,
            refused,
            converts: server.converted(),
        }
    }

    fn oversized(&self, step: &Step) -> Option<Refusal> {
        let Step::Push { commits, trees, .. } = step else {
            return None;
        };
        let nodes = commits.iter().filter_map(|c| self.history.node(*c));
        let bytes = nodes.map(|n| n.bytes).sum::<usize>()
            + trees
                .iter()
                .map(|t| self.history.tree_bytes(t))
                .sum::<usize>();
        (bytes > Limits::MOST.bytes).then_some(Refusal {
            commit: *commits.last()?,
            reason: Reason::TooLarge,
        })
    }

    /// The first plan found that the server takes whole, else the one it refuses the fewest commits of.
    pub fn choose(&self) -> Judged {
        let h = self.history;
        let policy_path = h.find(POLICY_PATH);
        let (mut policy, mut beside_policy) = (HashSet::new(), HashSet::new());
        for c in 0..h.len() {
            if h.changes(c).iter().any(|c| Some(c.path) == policy_path) {
                let on_default = self
                    .branches
                    .first()
                    .is_some_and(|(_, tip)| h.on_line(c, *tip));
                if on_default {
                    policy.insert(c);
                } else {
                    beside_policy.insert(c);
                }
            }
        }
        let plan = |cut: &Cut| {
            let planner = Planner {
                history: h,
                branches: self.branches,
                policy: &policy,
                beside_policy: &beside_policy,
                cut,
                sent: HashSet::new(),
                sent_trees: HashSet::new(),
                default_at: None,
                done: HashSet::new(),
                temps: Vec::new(),
                steps: Vec::new(),
            };
            self.judge(planner.run())
        };
        let mut cuts = std::collections::VecDeque::new();
        let mut wide = vec![self.limits];
        if self.limits.commits == Limits::USUAL.commits {
            wide.push(Limits::MOST);
        }
        let sides: &[bool] = if self.takes_sides {
            &[true, false]
        } else {
            &[false]
        };
        let ways = |first: Option<usize>, limits: Limits| {
            sides.iter().flat_map(move |&inline| {
                [true, false].map(|unfiled_first| Cut {
                    limits,
                    inline,
                    unfiled_first,
                    first,
                    breaks: BTreeSet::new(),
                })
            })
        };
        for limits in &wide {
            cuts.extend(ways(None, *limits));
        }
        let mut best: Option<Judged> = None;
        let mut firsts = HashSet::new();
        let (mut plans, mut judged) = (0, 0);
        while let Some(mut cut) = cuts.pop_front() {
            for _ in 0..MAX_REPAIRS {
                let found = plan(&cut);
                plans += 1;
                judged += h.len();
                if found.refused.is_empty() {
                    return found;
                }
                let before = cut.breaks.len();
                for refusal in found.refusals() {
                    if firsts.insert(refusal.commit) {
                        cuts.extend(ways(Some(refusal.commit), self.limits));
                    }
                    if let Reason::Locked { path, .. } = refusal.reason {
                        cut.breaks.extend(self.added(refusal.commit, path));
                    }
                }
                let heavy = |r: &&Refusal| r.reason == Reason::TooLarge;
                if found.refusals().iter().any(heavy) && cut.limits.changes > 1_000 {
                    let mut smaller = cut.clone();
                    smaller.limits.changes /= 4;
                    smaller.limits.bytes /= 4;
                    cuts.push_front(smaller);
                }
                if best
                    .as_ref()
                    .is_none_or(|b| found.refusals().len() < b.refusals().len())
                {
                    best = Some(found);
                }
                if cut.breaks.len() == before || plans >= MAX_PLANS || judged >= MAX_JUDGED {
                    break;
                }
            }
            if plans >= MAX_PLANS || judged >= MAX_JUDGED {
                break;
            }
        }
        best.unwrap_or_else(|| self.judge(Vec::new()))
    }

    /// The commit on the line before `commit` that added the file it changes: in one push, the file is new in both.
    fn added(&self, commit: usize, path: usize) -> Option<usize> {
        let h = self.history;
        let adds = |c: usize| {
            let mut changes = h.changes(c).iter();
            changes.any(|c| c.old.is_none() && h.same_file(path).contains(&c.path))
        };
        h.line(commit).skip(1).find(|c| adds(*c))
    }
}

/// How a refusal names a commit to the person: by branch, for the commits of the default branch and for the others.
pub(super) struct Report<'a> {
    pub history: &'a History,
    /// Local branch names and tips, and the local name of the default branch.
    pub heads: &'a BTreeMap<String, usize>,
    pub local_default: &'a str,
    pub default: &'a str,
}

impl Report<'_> {
    fn short(&self, commit: usize) -> String {
        let hex = self
            .history
            .node(commit)
            .map_or_else(String::new, |n| n.id.to_hex());
        hex.get(..12).unwrap_or(&hex).to_string()
    }

    /// What is wrong with each refused commit, one entry per commit and kind.
    fn lines(&self, found: &Judged) -> Vec<(usize, String)> {
        let h = self.history;
        let mut files: BTreeMap<(usize, &str), Vec<&str>> = BTreeMap::new();
        let mut out = Vec::new();
        for Refusal { commit, reason } in found.refusals() {
            let said = match reason {
                Reason::Locked { path, .. } if h.text(*path) == POLICY_PATH => {
                    let mut changes = h.changes(*commit).iter().filter(|c| c.path == *path);
                    let verb = match changes.next() {
                        Some(c) if c.new.is_none() => "removes",
                        Some(c) if c.old.is_none() => "adds",
                        _ => "changes",
                    };
                    format!("{verb} {POLICY_PATH}")
                }
                Reason::Locked { path, merge } => {
                    let verb = if *merge {
                        "merges a change to"
                    } else {
                        "changes"
                    };
                    files
                        .entry((*commit, verb))
                        .or_default()
                        .push(h.text(*path));
                    continue;
                }
                Reason::Unsettled { path } => {
                    let key = (*commit, "merges a change to");
                    files.entry(key).or_default().push(h.text(*path));
                    continue;
                }
                Reason::RemovesPolicy => format!("removes {POLICY_PATH}"),
                Reason::BadPolicy(why) => format!(
                    "has a {POLICY_PATH} the server does not take: {}",
                    why.lines().next().unwrap_or_default()
                ),
                Reason::LatePolicy => format!("changes {POLICY_PATH} on another branch first"),
                Reason::Converted { by, path } => format!(
                    "follows commit {}, which makes {} exclusive, and the server adds a commit of its own there",
                    self.short(*by),
                    h.text(*path)
                ),
                Reason::Spelling { path, existing } => format!(
                    "adds {} where {} is, or was with other content",
                    h.text(*path),
                    h.text(*existing)
                ),
                Reason::Restore { path } => format!(
                    "says it restores an older {}, which the server will not have by that number",
                    h.text(*path)
                ),
                Reason::TooLarge => "is too large for one push".to_string(),
                Reason::Misplaced => {
                    format!("cannot be sent in an order the server takes, with its {POLICY_PATH}")
                }
            };
            out.push((*commit, said));
        }
        for ((commit, verb), mut paths) in files {
            paths.sort_unstable();
            paths.dedup();
            let more = match paths.len() {
                0 | 1 => String::new(),
                n => format!(" and {} more", n - 1),
            };
            let first = paths.first().copied().unwrap_or_default();
            out.push((commit, format!("{verb} {first}{more}")));
        }
        out.sort();
        out.dedup();
        out
    }

    /// The refusal: each commit with its branches, then what can be done. `fits_new` is whether a repository that does
    /// not exist yet would take the history.
    pub fn refusal(&self, found: &Judged, fits_new: bool) -> String {
        let h = self.history;
        let lines = self.lines(found);
        let reach = |name: &str| {
            let tip = self.heads.get(name);
            tip.map_or_else(HashSet::new, |t| h.ancestors(*t))
        };
        let in_default = reach(self.local_default);
        let mut listed = Vec::new();
        for (commit, what) in lines.iter().filter(|(c, _)| in_default.contains(c)) {
            let at = self.short(*commit);
            listed.push(format!(
                "default branch '{}': commit {at} {what}",
                self.default
            ));
        }
        let history = !listed.is_empty();
        for name in self.heads.keys().filter(|n| *n != self.local_default) {
            let reached = reach(name);
            let own = |c: &usize| reached.contains(c) && !in_default.contains(c);
            for (commit, what) in lines.iter().filter(|(c, _)| own(c)) {
                let at = self.short(*commit);
                listed.push(format!("branch '{name}': commit {at} {what}"));
            }
        }
        let branches = listed.iter().any(|l| l.starts_with("branch "));
        let reasons = found.refusals();
        let any = |test: fn(&Reason) -> bool| reasons.iter().any(|r| test(&r.reason));
        let mut text = "the server would refuse part of this history".to_string();
        if any(|r| matches!(r, Reason::Locked { .. } | Reason::Unsettled { .. })) {
            text.push_str(
                ": a change to a file that is exclusive needs a lock unless the push that makes it also adds the file, and \
                 a history move takes no locks",
            );
        }
        for l in listed.iter().take(MAX_REPORTED) {
            text.push_str(&format!("\n  {l}"));
        }
        if listed.len() > MAX_REPORTED {
            text.push_str(&format!("\n  and {} more", listed.len() - MAX_REPORTED));
        }
        if fits_new {
            text.push_str(
                "\nThe existing repository's policy makes the files exclusive. Convert into a repository that does not \
                 exist yet, which takes the whole history.",
            );
            return text;
        }
        if branches {
            text.push_str(
                "\nLeave each listed branch out of the move: keep its commits under a tag (`pyn tag --no-sign \
                 keep/<branch> <branch>`; tags stay in .git), switch off it, delete it (`pyn branch -D <branch>`), and \
                 make its changes on the server afterwards.",
            );
        }
        let by_policy = any(|r| {
            !matches!(
                r,
                Reason::Spelling { .. } | Reason::Restore { .. } | Reason::TooLarge
            )
        });
        if history {
            text.push_str("\nLeaving a branch out does not help with the default branch's history: rewrite it ");
            text.push_str(&if by_policy && h.find(POLICY_PATH).is_some() {
                format!(
                    "so that no commit touches {POLICY_PATH}, and keep the file in the folder untracked; it is sent after \
                     the history."
                )
            } else {
                "without what is listed.".to_string()
            });
        }
        if any(|r| matches!(r, Reason::Spelling { .. })) {
            text.push_str(
                "\nA path has one spelling on the server: a commit may change it only where the content stays the same.",
            );
        }
        text
    }
}
