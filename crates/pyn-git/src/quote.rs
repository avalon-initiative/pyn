//! Shell quoting as git's `sq_quote_buf` writes it, for commands git hands to `sh`.

/// `text` in single quotes; a `'` or `!` inside leaves the quotes as `'\''` or `'\!'`.
pub fn sq_quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('\'');
    for c in text.chars() {
        if matches!(c, '\'' | '!') {
            out.push_str("'\\");
            out.push(c);
            out.push('\'');
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_like_git() {
        assert_eq!(sq_quote("/srv/r.git"), "'/srv/r.git'");
        assert_eq!(sq_quote("a b"), "'a b'");
        assert_eq!(sq_quote(""), "''");
        assert_eq!(sq_quote("it's"), "'it'\\''s'");
        assert_eq!(sq_quote("a!b"), "'a'\\!'b'");
    }
}
