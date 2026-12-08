//! Nested `.gitignore` files rewritten into one root file ignore what git ignores with the originals.

#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "integration tests are outside the runtime panic lints (docs/ci.md)"
)]

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use pyn_gitwork::{Ignore, Level, parse_rules, rebase_rules};
use pyn_testkit::gitsrv;

/// Folders that get an ignore file, parents first; the odd names must be escaped when rewritten.
const SOURCES: [&str; 6] = ["", "d", "d/d", "e", "[x]", "s*r"];

const FILES: [&str; 18] = [
    "a",
    "b.c",
    "x.c",
    "d/a",
    "d/b.c",
    "d/d/a",
    "d/d/x.c",
    "d/e/a",
    "d/d/d/a",
    "e/a",
    "e/d/a",
    "e/d/b.c",
    "[x]/a",
    "[x]/d/b.c",
    "x/a",
    "s*r/a",
    "s*r/d/x.c",
    "sir/a",
];

const PATTERNS: [&str; 28] = [
    "a", "!a", "/a", "!/a", "*.c", "!*.c", "x.c", "!x.c", "d", "!d", "d/", "!d/", "d/a", "!d/a",
    "d/*", "d/**", "**/a", "**/d/a", "d/**/a", "*", "!*", "!*/", "**", "?.c", "[ab]", "a*", "*/a",
    "/d/",
];

fn untracked_by_git(root: &Path) -> BTreeSet<String> {
    let out = Command::new(gitsrv::program("git"))
        .arg("-C")
        .arg(root)
        .args(["ls-files", "--others", "--exclude-standard", "-z"])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .env("XDG_CONFIG_HOME", root.join(".git"))
        .output()
        .unwrap();
    assert!(out.status.success());
    out.stdout
        .split(|b| *b == 0)
        .map(|p| String::from_utf8(p.to_vec()).unwrap())
        .filter(|p| !p.is_empty() && !p.ends_with(".gitignore"))
        .collect()
}

fn walk(root: &Path, dir: &str, levels: &[Level], out: &mut BTreeSet<String>) {
    for entry in std::fs::read_dir(root.join(dir)).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        if name == ".git" || name == ".gitignore" {
            continue;
        }
        let path = if dir.is_empty() {
            name
        } else {
            format!("{dir}/{name}")
        };
        let is_dir = entry.file_type().unwrap().is_dir();
        if Ignore::default().is_ignored(levels, path.as_bytes(), is_dir) {
            continue;
        }
        if is_dir {
            walk(root, &path, levels, out);
        } else {
            out.insert(path);
        }
    }
}

#[test]
fn rewritten_nested_rules_ignore_the_same_files_as_git() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    pyn_git::init(
        &root.join(".git"),
        false,
        pyn_object::Algorithm::Sha1,
        "main",
    )
    .unwrap();
    for file in FILES {
        std::fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
        std::fs::write(root.join(file), "x").unwrap();
    }
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = move |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        usize::try_from(seed % below as u64).unwrap()
    };
    let mut differing = 0;
    for round in 0..400 {
        let mut combined = Vec::new();
        let mut written = Vec::new();
        for dir in SOURCES {
            let file = root.join(dir).join(".gitignore");
            let lines = next(4);
            let text: String = (0..lines)
                .map(|_| format!("{}\n", PATTERNS[next(PATTERNS.len())]))
                .collect();
            std::fs::write(&file, &text).unwrap();
            if dir.is_empty() {
                combined.extend_from_slice(text.as_bytes());
            } else {
                let base = format!("{dir}/");
                combined.extend(rebase_rules(text.as_bytes(), base.as_bytes()));
            }
            written.push((dir, text));
        }
        let mut ours = BTreeSet::new();
        let levels = [Level::new(b"", parse_rules(&combined))];
        walk(root, "", &levels, &mut ours);
        let theirs = untracked_by_git(root);
        differing += usize::from(theirs.len() != FILES.len());
        assert_eq!(ours, theirs, "round {round}: {written:?}");
    }
    assert!(differing > 100, "the rules rarely ignored anything");
}
