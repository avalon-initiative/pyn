//! Which paths name one file (decision #1827): the fold key and the narrower same-path key.

use std::collections::{BTreeMap, BTreeSet};

use unicode_normalization::UnicodeNormalization as _;

fn nfc(s: &str) -> String {
    s.nfc().collect()
}

/// One file on a case-insensitive disk: NFC, then Unicode case folding.
pub fn fold_key(path: &str) -> String {
    if path.is_ascii() {
        return path.to_ascii_lowercase();
    }
    nfc(&caseless::default_case_fold_str(&nfc(path)))
}

/// One repository path: NFC, with the last component's extension case folded and the rest as written.
pub fn path_key(path: &str) -> String {
    let path = nfc(path);
    let name = path.rfind('/').map_or(0, |at| at + 1);
    match path.rfind('.') {
        Some(dot) if dot > name => {
            let (stem, ext) = path.split_at(dot);
            format!("{stem}{}", fold_key(ext))
        }
        _ => path,
    }
}

/// Paths that share a fold key: one inner list per path, holding its spellings (equal `path_key`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoldGroup {
    pub key: String,
    pub names: Vec<Vec<String>>,
}

/// The fold keys shared by more than one of `paths`, ordered by key.
pub fn fold_groups<'a>(paths: impl IntoIterator<Item = &'a str>) -> Vec<FoldGroup> {
    let mut folded: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for path in paths {
        folded.entry(fold_key(path)).or_default().insert(path);
    }
    folded.retain(|_, spellings| spellings.len() > 1);
    folded
        .into_iter()
        .map(|(key, spellings)| {
            let mut names: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for path in spellings {
                names.entry(path_key(path)).or_default().push(path.into());
            }
            let mut names: Vec<_> = names.into_values().collect();
            names.sort();
            FoldGroup { key, names }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fold_key_ignores_case_and_normalization() {
        for (a, b) in [
            ("Content/Arena.umap", "content/ARENA.UMAP"),
            ("Ar\u{e8}ne", "ARE\u{300}NE"),
            ("stra\u{df}e", "STRASSE"),
            ("\u{3a3}\u{3c2}", "\u{3c3}\u{3c3}"),
        ] {
            assert_eq!(fold_key(a), fold_key(b), "{a} {b}");
        }
        assert_ne!(fold_key("a.png"), fold_key("a.jpg"));
    }

    #[test]
    fn fold_groups_separate_spellings_from_names() {
        let groups = fold_groups([
            "b/x",
            "Art/arena.png",
            "Art/Arena.PNG",
            "Art/Arena.png",
            "B/X",
            "c",
        ]);
        let keys: Vec<_> = groups.iter().map(|g| g.key.as_str()).collect();
        assert_eq!(keys, ["art/arena.png", "b/x"]);
        assert_eq!(
            groups[0].names,
            [
                vec!["Art/Arena.PNG", "Art/Arena.png"],
                vec!["Art/arena.png"]
            ]
        );
        assert_eq!(groups[1].names, [["B/X"], ["b/x"]]);
        assert!(fold_groups(["a", "a", "b"]).is_empty());
    }

    #[test]
    fn the_path_key_folds_only_the_extension() {
        assert_eq!(path_key("Art/Hero.PNG"), "Art/Hero.png");
        assert_eq!(path_key("a.tar.GZ"), "a.tar.gz");
        assert_eq!(path_key("Are\u{300}ne.png"), path_key("Ar\u{e8}ne.PNG"));
        for kept in ["Art/Hero", "Art/.Hidden", ".Hidden", "Dir.D/File", "A.B/C"] {
            assert_eq!(path_key(kept), kept);
        }
        assert_ne!(path_key("Arena.png"), path_key("arena.png"));
        assert_ne!(path_key("Art/a.png"), path_key("art/a.png"));
    }
}
