//! Which paths name one file (decision #1827): the fold key and the narrower same-path key.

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
