#![no_main]

use libfuzzer_sys::fuzz_target;
use pyn_gitwork::{parse_rules, wildmatch};
use pyn_object::safepath::check_path;

fuzz_target!(|data: &[u8]| {
    let (pattern, text) = match data.iter().position(|b| *b == 0) {
        Some(i) => (data.get(..i).unwrap_or_default(), data.get(i + 1..).unwrap_or_default()),
        None => (data, data),
    };
    // Patterns and paths are short in practice; matching is quadratic in the text per star.
    let short = |s: &[u8]| s.len() <= 512;
    if short(pattern) && short(text) {
        let _ = wildmatch(pattern, text, true);
        let _ = wildmatch(pattern, text, false);
    }
    let _ = parse_rules(data);
    let _ = check_path(data);
});
