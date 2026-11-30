//! The collaboration policy (`.pyn/pyn.toml`) as a client reads it from a commit in the local store, to give unpublished
//! content the mode the server will give it. The server stays the authority; this mirrors its matching rules.

use std::collections::HashMap;

use globset::{GlobBuilder, GlobMatcher};
use pyn_proto as api;
use serde::Deserialize;

pub const POLICY_PATH: &str = ".pyn/pyn.toml";

#[derive(Debug, Default, Deserialize)]
struct File {
    #[serde(default)]
    meta: Meta,
    #[serde(default)]
    exclusive: Section,
    #[serde(default)]
    shared: Section,
}

#[derive(Debug, Default, Deserialize)]
struct Meta {
    default: Option<api::Mode>,
    exclusive_read_only: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
struct Section {
    #[serde(default)]
    paths: Vec<String>,
}

/// Most specific first: exact file, glob (`exclusive` wins), deepest folder, then `meta.default`.
pub struct Policy {
    default: api::Mode,
    exclusive_read_only: Option<bool>,
    exact: HashMap<String, api::Mode>,
    dirs: Vec<(String, api::Mode)>,
    globs: Vec<(GlobMatcher, api::Mode)>,
}

impl Policy {
    /// The policy of a repository that has no policy file: everything exclusive.
    pub fn none() -> Self {
        Self {
            default: api::Mode::Exclusive,
            exclusive_read_only: None,
            exact: HashMap::new(),
            dirs: Vec::new(),
            globs: Vec::new(),
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::check(text).ok()
    }

    /// Like `parse`, with why the file is not a policy. The server checks more (unknown keys, path forms).
    pub fn check(text: &str) -> Result<Self, String> {
        let file = toml::from_str(text).map_err(|e| e.to_string())?;
        Self::build(file)
    }

    fn build(file: File) -> Result<Self, String> {
        let mut policy = Self {
            default: file.meta.default.unwrap_or(api::Mode::Exclusive),
            exclusive_read_only: file.meta.exclusive_read_only,
            exact: HashMap::new(),
            dirs: Vec::new(),
            globs: Vec::new(),
        };
        for (mode, section) in [
            (api::Mode::Exclusive, &file.exclusive),
            (api::Mode::Shared, &file.shared),
        ] {
            for raw in &section.paths {
                if raw.contains('*') || raw.contains('?') || raw.contains('[') || raw.contains('{')
                {
                    let glob = GlobBuilder::new(raw)
                        .literal_separator(true)
                        .build()
                        .map_err(|e| format!("{raw:?}: {e}"))?;
                    policy.globs.push((glob.compile_matcher(), mode));
                } else if raw.ends_with('/') {
                    policy.dirs.push((raw.clone(), mode));
                } else {
                    policy.exact.insert(raw.clone(), mode);
                }
            }
        }
        policy.dirs.sort_by_key(|(d, _)| std::cmp::Reverse(d.len()));
        Ok(policy)
    }

    /// `meta.exclusive_read_only`, when the file sets it.
    pub fn exclusive_read_only(&self) -> Option<bool> {
        self.exclusive_read_only
    }

    pub fn mode_for(&self, path: &str) -> api::Mode {
        if let Some(mode) = self.exact.get(path) {
            return *mode;
        }
        let mut hit = None;
        for (matcher, mode) in &self.globs {
            if matcher.is_match(path) {
                if *mode == api::Mode::Exclusive {
                    return *mode;
                }
                hit = Some(*mode);
            }
        }
        if let Some(mode) = hit {
            return mode;
        }
        if let Some((_, mode)) = self.dirs.iter().find(|(d, _)| path.starts_with(d.as_str())) {
            return *mode;
        }
        if path == POLICY_PATH {
            return api::Mode::Exclusive;
        }
        self.default
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use api::Mode::{Exclusive, Shared};

    #[test]
    fn a_missing_policy_makes_everything_exclusive() {
        assert_eq!(Policy::none().mode_for("a/b.txt"), Exclusive);
    }

    #[test]
    fn the_default_and_the_listed_paths_decide() {
        let p = Policy::parse(
            "[meta]\ndefault = \"shared\"\n[exclusive]\npaths = [\"Content/\", \"x.bin\", \"**/*.uasset\"]\n[shared]\npaths = [\"Content/notes/\"]\n",
        )
        .unwrap();
        assert_eq!(p.mode_for("Source/a.cpp"), Shared);
        assert_eq!(p.mode_for("Content/m.umap"), Exclusive);
        assert_eq!(p.mode_for("Content/notes/a.txt"), Shared);
        assert_eq!(p.mode_for("x.bin"), Exclusive);
        assert_eq!(p.mode_for("deep/er/a.uasset"), Exclusive);
        assert_eq!(p.mode_for(".pyn/pyn.toml"), Exclusive);
    }

    #[test]
    fn a_broken_file_is_not_a_policy() {
        assert!(Policy::parse("[meta\n").is_none());
        assert!(Policy::check("[meta\n").is_err());
        assert!(Policy::check("[exclusive]\npaths = [\"a/[b\"]\n").is_err());
        assert!(Policy::check("[meta]\ndefault = \"sometimes\"\n").is_err());
        assert!(Policy::check("[meta]\nmax_locks_per_user = 3\n").is_ok());
    }
}
