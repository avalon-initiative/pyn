//! Pieces shared by the inspection commands: object lookup by any revision form, and exits.

use std::io::Write;
use std::path::Path;

use anyhow::Result;
use pyn_git::Ref;
use pyn_object::{Kind, ObjectId, Tag};

use super::GitHome;

/// Prints `message` as git does for a bad option and exits with its usage status.
pub(super) fn usage(message: &str) -> ! {
    eprintln!("error: {message}");
    std::process::exit(129);
}

/// Writes raw bytes to standard output; a closed pipe ends the command quietly.
pub(super) fn emit_bytes(bytes: &[u8]) {
    let mut out = std::io::stdout().lock();
    if let Err(e) = out.write_all(bytes).and_then(|()| out.flush())
        && e.kind() == std::io::ErrorKind::BrokenPipe
    {
        std::process::exit(0);
    }
}

/// The folder `cwd` is in, from the work tree root, with a trailing `/` (empty at the root).
pub(super) fn prefix(git: &GitHome, cwd: &Path) -> Result<Vec<u8>> {
    let p = git.ws.repo_prefix(cwd, ".")?;
    Ok(if p.is_empty() {
        Vec::new()
    } else {
        format!("{p}/").into_bytes()
    })
}

pub(super) fn quote(git: &GitHome, path: &[u8]) -> String {
    crate::short_status::quote_diff(path, git.repo.bool_setting("core.quotePath", true))
}

pub(super) fn kind_of(git: &GitHome, id: &ObjectId) -> Result<Option<Kind>> {
    Ok(git.repo.objects().read_opt(id)?.map(|o| o.kind))
}

/// Follows tags from `id` to the first object of kind `want`, or to a non-tag object when `want` is `None`.
pub(super) fn peel(git: &GitHome, id: &ObjectId, want: Option<Kind>) -> Result<Option<ObjectId>> {
    let mut current = *id;
    loop {
        let Some(object) = git.repo.objects().read_opt(&current)? else {
            return Ok(None);
        };
        match (object.kind, want) {
            (k, Some(w)) if k == w => return Ok(Some(current)),
            (Kind::Tag, _) => {
                current = Tag::parse(git.algorithm(), &object.data)?.object;
            }
            (Kind::Commit, Some(Kind::Tree)) => {
                return Ok(Some(git.repo.commit(&current)?.tree));
            }
            (_, None) => return Ok(Some(current)),
            _ => return Ok(None),
        }
    }
}

/// The full name of the ref `name` stands for, with symbolic refs followed (`HEAD` gives the branch).
pub(super) fn dwim(git: &GitHome, name: &str) -> Result<Option<String>> {
    let Some(mut full) = git.repo.expand_ref_name(name)? else {
        return Ok(None);
    };
    for _ in 0..5 {
        match git.repo.refs().read(&full)? {
            Some(Ref::Symbolic(target)) => full = target,
            _ => break,
        }
    }
    Ok(Some(full))
}

const RULES: [(&str, &str); 6] = [
    ("", ""),
    ("refs/", ""),
    ("refs/tags/", ""),
    ("refs/heads/", ""),
    ("refs/remotes/", ""),
    ("refs/remotes/", "/HEAD"),
];

/// The shortest name for `full` that still names only it, as `--abbrev-ref` prints.
pub(super) fn shorten_ref(git: &GitHome, full: &str, strict: bool) -> String {
    let exists = |name: &str| git.repo.refs().read(name).ok().flatten().is_some();
    for (i, (head, tail)) in RULES.iter().enumerate().skip(1).rev() {
        let Some(short) = full
            .strip_prefix(head)
            .and_then(|s| s.strip_suffix(tail))
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let limit = if strict { RULES.len() } else { i };
        let clash = RULES
            .iter()
            .take(limit)
            .enumerate()
            .filter(|(j, _)| *j != i)
            .any(|(_, (h, t))| exists(&format!("{h}{short}{t}")));
        if !clash {
            return short.to_string();
        }
    }
    full.to_string()
}

/// Commits whose parents are replaced (`blame -S`).
pub(super) type Grafts = std::collections::HashMap<ObjectId, Vec<ObjectId>>;

/// Revision names of every form `rev-parse` takes, resolved to the object they name without peeling.
pub(super) struct Resolver<'a> {
    pub git: &'a GitHome,
    pub prefix: &'a [u8],
}

impl Resolver<'_> {
    /// The object `spec` names, or `None` when it names nothing.
    pub fn object(&self, spec: &str) -> Result<Option<ObjectId>> {
        self.object_with(spec, None)
    }

    /// As `object`, with the parents of the commits in `grafts` replaced when `~` and `^` step through them.
    pub fn object_with(&self, spec: &str, grafts: Option<&Grafts>) -> Result<Option<ObjectId>> {
        if let Some(rest) = spec.strip_prefix(':') {
            return self.index_entry(rest);
        }
        if let Some(at) = tree_colon(spec) {
            let (rev, path) = spec.split_at_checked(at).unwrap_or((spec, ""));
            let Some(tree) = self.rev_with(rev, grafts)? else {
                return Ok(None);
            };
            let Some(tree) = peel(self.git, &tree, Some(Kind::Tree))? else {
                return Ok(None);
            };
            let path = self.join(path.strip_prefix(':').unwrap_or(path));
            if path.is_empty() {
                return Ok(Some(tree));
            }
            return Ok(self.git.repo.entry_at(&tree, &path)?.map(|e| e.id));
        }
        self.rev_with(spec, grafts)
    }

    fn join(&self, path: &str) -> Vec<u8> {
        let Some(rest) = path
            .strip_prefix("./")
            .or_else(|| path.strip_prefix("../"))
            .map(|_| path)
        else {
            return path.trim_end_matches('/').as_bytes().to_vec();
        };
        let mut parts: Vec<&[u8]> = self
            .prefix
            .split(|b| *b == b'/')
            .filter(|p| !p.is_empty())
            .collect();
        for part in rest.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                other => parts.push(other.as_bytes()),
            }
        }
        parts.join(&b'/')
    }

    fn index_entry(&self, rest: &str) -> Result<Option<ObjectId>> {
        let (stage, path) = match rest.as_bytes() {
            [d @ b'0'..=b'3', b':', ..] => (d - b'0', rest.get(2..).unwrap_or_default()),
            _ => (0, rest),
        };
        if path.starts_with('/') || path.is_empty() {
            return Ok(None);
        }
        let path = self.join(path);
        let index = self.git.repo.read_index()?;
        Ok(index
            .entries
            .iter()
            .find(|e| e.stage == stage && e.path == path)
            .map(|e| e.id))
    }

    /// A revision expression: a base name followed by `~`, `^` and `^{...}` steps.
    pub fn rev(&self, spec: &str) -> Result<Option<ObjectId>> {
        self.rev_with(spec, None)
    }

    pub fn rev_with(&self, spec: &str, grafts: Option<&Grafts>) -> Result<Option<ObjectId>> {
        let (base, mut ops) = split_base(spec);
        if base.is_empty() {
            return Ok(None);
        }
        let Some(mut id) = self.base(base)? else {
            return Ok(None);
        };
        let mut chars = ops.chars();
        while let Some(op) = chars.next() {
            ops = chars.as_str();
            if op == '^'
                && let Some(inner) = ops.strip_prefix('{')
            {
                let Some(end) = inner.find('}') else {
                    return Ok(None);
                };
                let (name, after) = inner.split_at(end);
                let after = after.strip_prefix('}').unwrap_or(after);
                let want = match name {
                    "" => None,
                    "object" => {
                        if kind_of(self.git, &id)?.is_none() {
                            return Ok(None);
                        }
                        chars = after.chars();
                        continue;
                    }
                    name => match Kind::from_name(name.as_bytes()) {
                        Some(k) => Some(k),
                        None => return Ok(None),
                    },
                };
                chars = after.chars();
                match peel(self.git, &id, want)? {
                    Some(p) => id = p,
                    None => return Ok(None),
                }
                continue;
            }
            let digits = ops.find(|c: char| !c.is_ascii_digit()).unwrap_or(ops.len());
            let (count, after) = ops.split_at(digits);
            let n: Option<usize> = count.parse().ok();
            chars = after.chars();
            let Some(commit) = peel(self.git, &id, Some(Kind::Commit))? else {
                return Ok(None);
            };
            id = commit;
            let (nth, times) = match (op, n) {
                ('~', n) => (1, n.unwrap_or(1)),
                ('^', Some(0)) => continue,
                ('^', n) => (n.unwrap_or(1), 1),
                _ => return Ok(None),
            };
            for _ in 0..times {
                let parents = match grafts.and_then(|g| g.get(&id)) {
                    Some(parents) => parents.clone(),
                    None => self.git.repo.commit(&id)?.parents,
                };
                match parents.get(nth - 1) {
                    Some(p) => id = *p,
                    None => return Ok(None),
                }
            }
        }
        Ok(Some(id))
    }

    fn base(&self, base: &str) -> Result<Option<ObjectId>> {
        let git = self.git;
        if base.contains("@{") {
            return Ok(git.repo.resolve(base).ok());
        }
        let hex_len = git.algorithm().digest_len() * 2;
        if base.len() == hex_len
            && let Ok(id) = ObjectId::from_hex(git.algorithm(), &base.to_ascii_lowercase())
        {
            return Ok(Some(id));
        }
        if let Some(full) = git.repo.expand_ref_name(base)? {
            return Ok(git.repo.refs().resolve(&full)?);
        }
        if base.len() >= 4 && base.bytes().all(|b| b.is_ascii_hexdigit()) {
            let found = git
                .repo
                .objects()
                .ids_with_prefix(&base.to_ascii_lowercase())?;
            if let [only] = found.as_slice() {
                return Ok(Some(*only));
            }
        }
        Ok(None)
    }
}

/// The index after the `}` closing the `@{` at `at`, or the end of `spec`.
fn past_brace(spec: &str, at: usize) -> usize {
    spec.get(at..)
        .and_then(|rest| rest.find('}'))
        .map_or(spec.len(), |e| at + e + 1)
}

/// Splits a revision at its first `~` or `^` outside an `@{...}`.
fn split_base(spec: &str) -> (&str, &str) {
    let bytes = spec.as_bytes();
    let mut i = 0;
    while let Some(b) = bytes.get(i) {
        match b {
            b'@' if bytes.get(i + 1) == Some(&b'{') => {
                i = past_brace(spec, i);
                continue;
            }
            b'~' | b'^' => break,
            _ => {}
        }
        i += 1;
    }
    spec.split_at(i)
}

/// The position of the `:` that separates `<tree-ish>` from a path, outside an `@{...}`.
pub(super) fn tree_colon(spec: &str) -> Option<usize> {
    let bytes = spec.as_bytes();
    let mut i = 0;
    while let Some(b) = bytes.get(i) {
        match b {
            b'@' if bytes.get(i + 1) == Some(&b'{') => {
                i = past_brace(spec, i);
                continue;
            }
            b':' => return (i > 0).then_some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use pyn_object::{Commit, Signature, encode_tree};

    #[test]
    fn a_multibyte_character_after_a_step_names_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let dot = root.join(".git");
        std::fs::create_dir_all(dot.join("objects")).unwrap();
        std::fs::create_dir_all(dot.join("refs/heads")).unwrap();
        std::fs::write(dot.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(dot.join("config"), "[core]\n").unwrap();
        let git = GitHome::open_at(&root).unwrap();
        let alg = git.algorithm();
        let objects = git.repo.objects();
        let tree = objects
            .write(Kind::Tree, &encode_tree(alg, &[]).unwrap())
            .unwrap();
        let who = Signature {
            name: b"a".to_vec(),
            email: b"a@b".to_vec(),
            time: 0,
            offset_minutes: 0,
        };
        let commit = Commit {
            tree,
            parents: Vec::new(),
            author: who.clone(),
            committer: who,
            extra_headers: Vec::new(),
            message: b"m\n".to_vec(),
        };
        let id = objects
            .write(Kind::Commit, &commit.encode(alg).unwrap())
            .unwrap();
        let resolver = Resolver {
            git: &git,
            prefix: b"",
        };
        assert_eq!(resolver.rev(&format!("{id}^0")).unwrap(), Some(id));
        assert_eq!(resolver.rev(&format!("{id}^0\u{e9}")).unwrap(), None);
        assert_eq!(resolver.rev(&format!("{id}^{{}}\u{e9}")).unwrap(), None);
    }
}
