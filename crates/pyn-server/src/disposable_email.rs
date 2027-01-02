//! The domains no new address is taken from (#2840): the shipped list or the operator's, with block and allow
//! entries. The files are reread while the server runs, so every copy picks a change up on its own.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use pyn_core::EmailDomainPolicy;

const SHIPPED: &str = include_str!("../data/disposable_email_domains.conf");
const RELOAD_EVERY: Duration = Duration::from_secs(30);
const LIST_NAME: &str = "PYN_DISPOSABLE_EMAIL_LIST_FILE";

/// The setting that names each file: the list, the block entries and the allow entries, in that order everywhere.
const NAMES: [&str; 3] = [
    LIST_NAME,
    "PYN_DISPOSABLE_EMAIL_BLOCK_FILE",
    "PYN_DISPOSABLE_EMAIL_ALLOW_FILE",
];

/// The operator's files; `list` replaces the shipped list.
#[derive(Debug, Clone, Default)]
pub struct DomainFiles {
    pub list: Option<PathBuf>,
    pub block: Option<PathBuf>,
    pub allow: Option<PathBuf>,
}

impl DomainFiles {
    fn paths(&self) -> [Option<&PathBuf>; 3] {
        [self.list.as_ref(), self.block.as_ref(), self.allow.as_ref()]
    }
}

pub struct DisposableDomains {
    files: DomainFiles,
    sets: RwLock<[HashSet<String>; 3]>,
    /// What each file held when last read, so a change is applied or reported once.
    seen: Mutex<[Option<Result<String, String>>; 3]>,
}

impl DisposableDomains {
    /// Reads every file; on a failure gives the setting that names the bad one.
    pub fn load(files: DomainFiles) -> Result<Arc<Self>, (&'static str, String)> {
        let mut sets: [HashSet<String>; 3] = Default::default();
        let mut seen: [Option<Result<String, String>>; 3] = Default::default();
        if files.list.is_none() {
            let [list, ..] = &mut sets;
            *list = parse(SHIPPED).map_err(|e| (LIST_NAME, format!("the shipped list: {e}")))?;
        }
        let slots = sets.iter_mut().zip(seen.iter_mut());
        for ((set, seen), (name, path)) in slots.zip(NAMES.into_iter().zip(files.paths())) {
            let Some(path) = path else { continue };
            let read = read(path);
            *set = read
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|text| usable(name, text))
                .map_err(|e| (name, format!("{}: {e}", path.display())))?;
            *seen = Some(read);
        }
        Ok(Arc::new(Self {
            files,
            sets: RwLock::new(sets),
            seen: Mutex::new(seen),
        }))
    }

    /// Applies the files that changed; a bad one is logged and its last good content kept.
    pub fn reload(&self) {
        let Ok(mut seen) = self.seen.lock() else {
            return;
        };
        let named = NAMES.into_iter().zip(self.files.paths());
        for (i, (seen, (name, path))) in seen.iter_mut().zip(named).enumerate() {
            let Some(path) = path else { continue };
            let now = read(path);
            if seen.as_ref() == Some(&now) {
                continue;
            }
            match now
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|text| usable(name, text))
            {
                Ok(set) => {
                    let domains = set.len();
                    if let Ok(mut sets) = self.sets.write()
                        && let Some(slot) = sets.get_mut(i)
                    {
                        *slot = set;
                    }
                    tracing::info!(setting = name, domains, "email domains were reloaded");
                }
                Err(why) => tracing::warn!(
                    setting = name, file = %path.display(), %why,
                    "the email domain file is not usable; keeping the last good one"
                ),
            }
            *seen = Some(now);
        }
    }

    /// Rereads the files until the server stops; nothing to do without any.
    pub fn watch(self: &Arc<Self>) {
        if self.files.paths().iter().all(Option::is_none) {
            return;
        }
        let this = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(RELOAD_EVERY).await;
                let next = this.clone();
                if let Err(e) = tokio::task::spawn_blocking(move || next.reload()).await {
                    tracing::warn!(error = %e, "the email domain files could not be reread");
                }
            }
        });
    }
}

impl EmailDomainPolicy for DisposableDomains {
    /// An entry covers its subdomains, and an allow entry wins over the list and the block entries.
    fn refuses(&self, domain: &str) -> bool {
        let Ok(sets) = self.sets.read() else {
            return false;
        };
        let [list, block, allow] = &*sets;
        let covered = |set: &HashSet<String>| {
            std::iter::successors(Some(domain), |d| d.split_once('.').map(|(_, rest)| rest))
                .any(|d| set.contains(d))
        };
        !covered(allow) && (covered(list) || covered(block))
    }
}

fn read(path: &PathBuf) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| e.to_string())
}

/// An empty replacement list is taken for a half-written file; empty block and allow files are normal.
fn usable(name: &str, text: &str) -> Result<HashSet<String>, String> {
    let set = parse(text)?;
    if name == LIST_NAME && set.is_empty() {
        return Err("the list holds no domain".into());
    }
    Ok(set)
}

/// One domain per line; blank lines and `#` comments are skipped.
fn parse(text: &str) -> Result<HashSet<String>, String> {
    let mut domains = HashSet::new();
    for (number, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let plain = line
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
        if !plain || !line.contains('.') || line.split('.').any(str::is_empty) {
            return Err(format!("line {} is not a domain", number + 1));
        }
        domains.insert(line.to_ascii_lowercase());
    }
    Ok(domains)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_list_loads_and_covers_subdomains() {
        let domains = DisposableDomains::load(DomainFiles::default()).unwrap();
        assert!(domains.refuses("mailinator.com"));
        assert!(domains.refuses("a.b.mailinator.com"));
        assert!(!domains.refuses("mailinator.example"));
        for kept in ["example.com", "example.org", "gmail.com", "mail.test"] {
            assert!(!domains.refuses(kept), "{kept}");
        }
    }

    #[test]
    fn block_and_allow_entries_change_without_a_restart_and_a_bad_file_keeps_the_last_good() {
        let dir = tempfile::tempdir().unwrap();
        let block = dir.path().join("block");
        let allow = dir.path().join("allow");
        std::fs::write(&block, "# ours\nBad.Example\n").unwrap();
        std::fs::write(&allow, "").unwrap();
        let domains = DisposableDomains::load(DomainFiles {
            block: Some(block.clone()),
            allow: Some(allow.clone()),
            list: None,
        })
        .unwrap();
        assert!(domains.refuses("x.bad.example"));

        std::fs::write(&allow, "mailinator.com\n").unwrap();
        std::fs::write(&block, "worse.example\n").unwrap();
        domains.reload();
        assert!(!domains.refuses("eu.mailinator.com"));
        assert!(!domains.refuses("bad.example"));
        assert!(domains.refuses("worse.example"));

        std::fs::write(&block, "not a domain\n").unwrap();
        std::fs::remove_file(&allow).unwrap();
        domains.reload();
        assert!(domains.refuses("worse.example"));
        assert!(!domains.refuses("mailinator.com"));
    }

    #[test]
    fn a_replacement_list_stands_in_for_the_shipped_one() {
        let dir = tempfile::tempdir().unwrap();
        let list = dir.path().join("list");
        let files = DomainFiles {
            list: Some(list.clone()),
            ..DomainFiles::default()
        };
        assert!(DisposableDomains::load(files.clone()).is_err());
        std::fs::write(&list, "only.example\n").unwrap();
        let domains = DisposableDomains::load(files).unwrap();
        assert!(domains.refuses("only.example"));
        assert!(!domains.refuses("mailinator.com"));

        std::fs::write(&list, "").unwrap();
        domains.reload();
        assert!(domains.refuses("only.example"));
    }
}
