//! Which branch `pyn convert --home pyn` makes the repository's default: named by a flag or asked for, never guessed.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Write};

use anyhow::Result;
use pyn_git::{check_ref_name, remote_names, tracking};
use pyn_object::ObjectId;

use super::{GitHome, remote_query};
use crate::branch::DEFAULT_BRANCH;

const SHOWN: usize = 20;
const NEW: &str = "+";

/// The remote whose branches are offered: as the last fetch left it, and as it answered when it was asked.
#[derive(Debug, Default)]
pub(super) struct Upstream {
    pub name: String,
    pub fetched: BTreeMap<String, ObjectId>,
    pub live: Option<BTreeMap<String, ObjectId>>,
    pub head: Option<String>,
}

impl Upstream {
    /// `origin`, else the remote of the checked-out branch, else the only one. A remote that does not answer is
    /// reported on `out`.
    pub fn read(
        git: &GitHome,
        current: &str,
        ask: bool,
        out: &mut impl Write,
    ) -> Result<Option<Self>> {
        let names = remote_names(git.config());
        let known = |n: &String| names.contains(n);
        let name = Some("origin".to_string())
            .filter(known)
            .or_else(|| tracking(git.config(), current).remote.filter(known))
            .or_else(|| match names.as_slice() {
                [only] => Some(only.clone()),
                _ => None,
            });
        let Some(name) = name else {
            return Ok(None);
        };
        let (fetched, mut head) = remote_query::fetched_branches(git, &name)?;
        let mut live = None;
        if ask {
            match remote_query::live_branches(git, &name) {
                Ok((branches, now)) => {
                    live = Some(branches);
                    head = now.or(head);
                }
                Err(e) => writeln!(
                    out,
                    "{name} could not be asked for its branches ({e:#}); listing what the last fetch saw"
                )?,
            }
        }
        Ok(Some(Self {
            name,
            fetched,
            live,
            head,
        }))
    }

    fn branches(&self) -> &BTreeMap<String, ObjectId> {
        self.live.as_ref().unwrap_or(&self.fetched)
    }

    /// The commit the remote has `branch` at, as far as is known.
    pub fn at(&self, branch: &str) -> Option<ObjectId> {
        self.branches().get(branch).copied()
    }
}

/// What the choice is made from.
pub(super) struct Candidates<'a> {
    pub heads: &'a BTreeMap<String, ObjectId>,
    pub current: &'a str,
    pub upstream: Option<&'a Upstream>,
    pub repo: &'a str,
    /// The default branch an existing (empty) repository has now.
    pub repo_default: Option<&'a str>,
}

/// The default branch's name, and the local branch renamed to it when it is a new one.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Choice {
    pub name: String,
    pub from: Option<String>,
}

impl Candidates<'_> {
    fn on_remote(&self, name: &str) -> bool {
        self.upstream
            .is_some_and(|u| u.branches().contains_key(name))
    }

    fn exists(&self, name: &str) -> bool {
        self.heads.contains_key(name) || self.on_remote(name)
    }

    /// The choice `name` and `from` make, or why they make none.
    pub fn resolve(&self, name: &str, from: Option<&str>) -> Result<Choice, String> {
        if name.starts_with('-') || check_ref_name(&format!("refs/heads/{name}")).is_err() {
            return Err(format!("'{name}' is not a branch name"));
        }
        let choice = |from: Option<&str>| Choice {
            name: name.to_string(),
            from: from.map(str::to_string),
        };
        if let Some(from) = from {
            if !self.heads.contains_key(from) {
                return Err(format!("there is no local branch '{from}'"));
            }
            if self.exists(name) {
                return Err(format!(
                    "'{name}' is already a branch, so '{from}' cannot be renamed to it"
                ));
            }
            return Ok(choice(Some(from)));
        }
        let fetched = |u: &Upstream| u.fetched.contains_key(name);
        if self.heads.contains_key(name) || self.upstream.is_some_and(fetched) {
            return Ok(choice(None));
        }
        Err(match self.upstream {
            Some(u) if self.on_remote(name) => format!(
                "'{name}' is on {} but has not been fetched; run `pyn fetch {}` first",
                u.name, u.name
            ),
            _ => format!("there is no branch '{name}'"),
        })
    }

    /// The remote's `HEAD`, else the existing repository's default, else `main`, if it is a branch.
    fn preselected(&self) -> Option<&str> {
        let head = self.upstream.and_then(|u| u.head.as_deref());
        [head, self.repo_default, Some(DEFAULT_BRANCH)]
            .into_iter()
            .flatten()
            .find(|n| self.exists(n))
    }

    /// Every branch, the preselected and the checked-out one first.
    fn listed(&self) -> Vec<String> {
        let mut all: BTreeSet<&str> = self.heads.keys().map(String::as_str).collect();
        if let Some(u) = self.upstream {
            all.extend(u.branches().keys().map(String::as_str));
        }
        let first = self.preselected();
        let mut list: Vec<&str> = all.into_iter().collect();
        list.sort_by_key(|n| (Some(*n) != first, *n != self.current));
        list.into_iter().map(str::to_string).collect()
    }

    fn note(&self, name: &str) -> String {
        let mut notes = Vec::new();
        if name == self.current {
            notes.push("checked out".to_string());
        }
        if let Some(u) = self.upstream {
            let remote = &u.name;
            match (self.heads.get(name), u.at(name)) {
                (None, Some(_)) if u.fetched.contains_key(name) => {
                    notes.push(format!("only on {remote}"));
                }
                (None, Some(_)) => notes.push(format!("only on {remote}, not fetched")),
                (Some(here), Some(there)) if *here != there => {
                    notes.push(format!("differs from {remote}"));
                }
                (Some(_), None) => notes.push(format!("not on {remote}")),
                _ => {}
            }
            if u.head.as_deref() == Some(name) {
                notes.push(format!("{remote}'s HEAD"));
            }
        }
        if self.repo_default == Some(name) {
            notes.push(format!("default of {} now", self.repo));
        }
        notes.join(", ")
    }

    fn menu(&self, names: &[String], selected: Option<&str>, out: &mut impl Write) -> Result<()> {
        let shown = names.iter().take(SHOWN);
        let width = shown.clone().map(|n| n.chars().count()).max().unwrap_or(0);
        for (number, name) in shown.enumerate() {
            let line = format!("{:>4}) {name:<width$}  {}", number + 1, self.note(name));
            writeln!(out, "{}", line.trim_end())?;
        }
        if names.len() > SHOWN {
            writeln!(
                out,
                "      and {} more; type part of a name to search",
                names.len() - SHOWN
            )?;
        }
        writeln!(out, "   {NEW}) a new branch: '{}' renamed", self.current)?;
        let default = selected.map(|s| format!(" [{s}]")).unwrap_or_default();
        write!(
            out,
            "Number, name, part of a name to search, or {NEW}{default}: "
        )?;
        out.flush()?;
        Ok(())
    }

    fn rename_current(
        &self,
        input: &mut impl BufRead,
        out: &mut impl Write,
    ) -> Result<Option<Choice>> {
        let suggested = [self.repo_default, Some(DEFAULT_BRANCH)]
            .into_iter()
            .flatten()
            .find(|n| !self.exists(n));
        let default = suggested.map(|s| format!(" [{s}]")).unwrap_or_default();
        loop {
            write!(out, "New name for '{}'{default}: ", self.current)?;
            out.flush()?;
            let Some(typed) = answer(input)? else {
                return Ok(None);
            };
            let name = match (typed.as_str(), suggested) {
                ("", Some(s)) => s,
                ("", None) => return Ok(None),
                (typed, _) => typed,
            };
            match self.resolve(name, Some(self.current)) {
                Ok(choice) => return Ok(Some(choice)),
                Err(why) => writeln!(out, "{why}")?,
            }
        }
    }

    /// Asks until there is an answer; `None` when the input ends without one.
    pub fn ask(&self, input: &mut impl BufRead, out: &mut impl Write) -> Result<Option<Choice>> {
        writeln!(
            out,
            "Which branch is the default of {}? Its policy applies to the repository, and clones start on it.",
            self.repo
        )?;
        let all = self.listed();
        let (mut names, mut selected) = (all.clone(), self.preselected().map(str::to_string));
        loop {
            self.menu(&names, selected.as_deref(), out)?;
            let Some(typed) = answer(input)? else {
                return Ok(None);
            };
            let numbered = || {
                let at = typed.parse::<usize>().ok()?.checked_sub(1)?;
                names.iter().take(SHOWN).nth(at).cloned()
            };
            let picked = if typed.is_empty() {
                selected.clone()
            } else if all.contains(&typed) {
                Some(typed.clone())
            } else if typed == NEW {
                return self.rename_current(input, out);
            } else {
                numbered()
            };
            if let Some(name) = picked {
                match self.resolve(&name, None) {
                    Ok(choice) => return Ok(Some(choice)),
                    Err(why) => writeln!(out, "{why}")?,
                }
                continue;
            }
            if typed.is_empty() {
                continue;
            }
            let wanted = typed.to_lowercase();
            let found: Vec<String> = all
                .iter()
                .filter(|n| n.to_lowercase().contains(&wanted))
                .cloned()
                .collect();
            if !found.is_empty() {
                selected = match found.as_slice() {
                    [one] => Some(one.clone()),
                    _ => None,
                };
                names = found;
                continue;
            }
            match self.resolve(&typed, Some(self.current)) {
                Ok(choice) => {
                    write!(
                        out,
                        "No branch matches '{typed}'. Rename '{}' to it and make it the default? [y/N] ",
                        self.current
                    )?;
                    out.flush()?;
                    match answer(input)? {
                        None => return Ok(None),
                        Some(yes) if matches!(yes.as_str(), "y" | "Y" | "yes" | "Yes") => {
                            return Ok(Some(choice));
                        }
                        Some(_) => {}
                    }
                }
                Err(why) => writeln!(out, "{why}")?,
            }
            names = all.clone();
            selected = self.preselected().map(str::to_string);
        }
    }
}

/// One trimmed line, or `None` at the end of the input.
fn answer(input: &mut impl BufRead) -> Result<Option<String>> {
    let mut line = String::new();
    let read = input.read_line(&mut line)?;
    Ok((read > 0).then(|| line.trim().to_string()))
}

#[cfg(test)]
mod tests {
    use pyn_object::Algorithm;

    use super::*;

    fn id(hex: char) -> ObjectId {
        ObjectId::from_hex(Algorithm::Sha1, &hex.to_string().repeat(40)).unwrap()
    }

    fn map(names: &[&str]) -> BTreeMap<String, ObjectId> {
        names.iter().map(|n| (n.to_string(), id('a'))).collect()
    }

    fn origin(fetched: &[&str], live: &[&str], head: Option<&str>) -> Upstream {
        Upstream {
            name: "origin".into(),
            fetched: map(fetched),
            live: Some(map(live)),
            head: head.map(str::to_string),
        }
    }

    fn asked(heads: &[&str], upstream: Option<&Upstream>, typed: &str) -> (Option<Choice>, String) {
        let heads = map(heads);
        let candidates = Candidates {
            heads: &heads,
            current: "acv-12-testing-pyn",
            upstream,
            repo: "alice/moved",
            repo_default: None,
        };
        let mut out = Vec::new();
        let choice = candidates.ask(&mut typed.as_bytes(), &mut out).unwrap();
        (choice, String::from_utf8(out).unwrap())
    }

    fn choice(name: &str, from: Option<&str>) -> Option<Choice> {
        Some(Choice {
            name: name.into(),
            from: from.map(str::to_string),
        })
    }

    const WORK: &str = "acv-12-testing-pyn";

    #[test]
    fn enter_takes_the_remotes_head() {
        let up = origin(&["develop", "main"], &["develop", "main"], Some("develop"));
        let (got, shown) = asked(&[WORK], Some(&up), "\n");
        assert_eq!(got, choice("develop", None));
        assert!(
            shown.contains("1) develop             only on origin, origin's HEAD\n"),
            "{shown}"
        );
        assert!(shown.contains("[develop]: "), "{shown}");
    }

    #[test]
    fn the_checked_out_branch_is_never_preselected_for_itself() {
        let (got, shown) = asked(&[WORK], None, "\n\n");
        assert_eq!(got, None);
        assert!(!shown.contains('['), "{shown}");
        assert_eq!(asked(&[WORK], None, "1\n").0, choice(WORK, None));
    }

    #[test]
    fn part_of_a_name_narrows_the_list() {
        let heads = [WORK, "main", "release/1", "release/2"];
        let (got, shown) = asked(&heads, None, "releas\n2\n");
        assert_eq!(got, choice("release/2", None));
        assert!(shown.contains("1) release/1"), "{shown}");
        assert_eq!(asked(&heads, None, "/2\n\n").0, choice("release/2", None));
    }

    #[test]
    fn the_checked_out_branch_can_be_renamed() {
        assert_eq!(asked(&[WORK], None, "+\n\n").0, choice("main", Some(WORK)));
        assert_eq!(
            asked(&[WORK, "main"], None, "+\nmain\ntrunk\n").0,
            choice("trunk", Some(WORK))
        );
        assert_eq!(
            asked(&[WORK], None, "trunk\ny\n").0,
            choice("trunk", Some(WORK))
        );
        assert_eq!(asked(&[WORK], None, "trunk\nn\n").0, None);
    }

    #[test]
    fn a_branch_not_fetched_cannot_be_taken() {
        let up = origin(&[], &["main"], Some("main"));
        let (got, shown) = asked(&[WORK], Some(&up), "\n");
        assert_eq!(got, None);
        assert!(shown.contains("run `pyn fetch origin` first"), "{shown}");
    }

    #[test]
    fn a_new_name_may_not_be_a_branch_already() {
        let heads = map(&[WORK]);
        let up = origin(&["main"], &["main"], None);
        let candidates = Candidates {
            heads: &heads,
            current: WORK,
            upstream: Some(&up),
            repo: "alice/moved",
            repo_default: None,
        };
        assert!(candidates.resolve("main", Some(WORK)).is_err());
        assert!(candidates.resolve("trunk", None).is_err());
        assert!(candidates.resolve("bad name", Some(WORK)).is_err());
        assert!(candidates.resolve("trunk", Some("gone")).is_err());
        assert_eq!(candidates.resolve("main", None).ok(), choice("main", None));
    }
}
