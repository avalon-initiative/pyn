use std::path::{Path, PathBuf};

/// `std::fs::canonicalize`, without the `\\?\` prefix Windows adds when the plain form means the same path, so the
/// result compares with the current directory and joins `/`-separated paths. The standard library re-adds the
/// prefix itself for a path too long for the plain form.
pub fn canonicalize(path: impl AsRef<Path>) -> std::io::Result<PathBuf> {
    std::fs::canonicalize(path).map(plain)
}

#[cfg(windows)]
fn plain(path: PathBuf) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path;
    };
    let (rest, unc) = match text.strip_prefix(r"\\?\UNC\") {
        Some(rest) => (rest, true),
        None => match text.strip_prefix(r"\\?\") {
            Some(rest) => (rest, false),
            None => return path,
        },
    };
    let drive = rest
        .as_bytes()
        .get(..3)
        .is_some_and(|d| matches!(d, [l, b':', b'\\'] if l.is_ascii_alphabetic()));
    // Names Windows would read differently without the prefix keep it.
    let reserved = rest.split('\\').any(|part| {
        part.ends_with(['.', ' '])
            || [
                "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
                "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8",
                "LPT9",
            ]
            .iter()
            .any(|d| {
                part.split('.')
                    .next()
                    .is_some_and(|stem| stem.eq_ignore_ascii_case(d))
            })
    });
    match (unc, drive, reserved) {
        (_, _, true) => path,
        (true, _, false) => PathBuf::from(format!(r"\\{rest}")),
        (false, true, false) => PathBuf::from(rest),
        (false, false, false) => path,
    }
}

#[cfg(not(windows))]
fn plain(path: PathBuf) -> PathBuf {
    path
}
