//! The `pyn-restored-from` commit header: a client's record that a commit restores a path to an older revision. The
//! value is `<revision> <path>`, the path percent-encoded so that any path fits on the header's line.

use crate::{Error, split_once};

pub const RESTORED_FROM: &[u8] = b"pyn-restored-from";

const MALFORMED: Error = Error::Malformed("commit", "bad pyn-restored-from header");

fn plain(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte)
}

/// The header saying `path` is revision `revision` again.
pub fn restored_header(path: &str, revision: u64) -> (Vec<u8>, Vec<u8>) {
    let mut value = format!("{revision} ").into_bytes();
    for byte in path.bytes() {
        if plain(byte) {
            value.push(byte);
        } else {
            value.extend(format!("%{byte:02X}").bytes());
        }
    }
    (RESTORED_FROM.to_vec(), value)
}

/// The path and revision a `pyn-restored-from` value names.
pub fn parse_restored(value: &[u8]) -> Result<(String, u64), Error> {
    let (revision, escaped) = split_once(value, b' ').ok_or(MALFORMED)?;
    let revision = std::str::from_utf8(revision)
        .ok()
        .and_then(|r| r.parse().ok())
        .ok_or(MALFORMED)?;
    let mut path = Vec::with_capacity(escaped.len());
    let mut bytes = escaped.iter().copied();
    while let Some(byte) = bytes.next() {
        match byte {
            b'%' => {
                let digit = |b: Option<u8>| b.and_then(|b| char::from(b).to_digit(16));
                let (hi, lo) = (digit(bytes.next()), digit(bytes.next()));
                let (Some(hi), Some(lo)) = (hi, lo) else {
                    return Err(MALFORMED);
                };
                path.push(u8::try_from(hi * 16 + lo).map_err(|_| MALFORMED)?);
            }
            b if plain(b) => path.push(b),
            _ => return Err(MALFORMED),
        }
    }
    Ok((String::from_utf8(path).map_err(|_| MALFORMED)?, revision))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_path_round_trips_on_one_line() {
        for path in ["a/b.txt", "a b/%41.txt", "new\nline\r\t", "ü/日本", " lead"] {
            let (_, value) = restored_header(path, 7);
            assert!(!value.contains(&b'\n'));
            assert_eq!(parse_restored(&value).unwrap(), (path.to_string(), 7));
        }
    }

    #[test]
    fn malformed_values_are_refused() {
        for bad in ["", "7", "x a", "7 a b", "7 %4", "7 %zz", "7 %FF"] {
            assert!(parse_restored(bad.as_bytes()).is_err(), "{bad}");
        }
    }
}
