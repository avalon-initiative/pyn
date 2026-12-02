#![no_main]

use libfuzzer_sys::fuzz_target;
use pyn_diff::{diff, split_lines};
use pyn_merge::merge_text;

// The first two bytes cut the rest into base, ours and theirs.
fuzz_target!(|data: &[u8]| {
    let Some(([a, b], rest)) = data.split_first_chunk::<2>() else {
        return;
    };
    let i = usize::from(*a) % (rest.len() + 1);
    let j = i + usize::from(*b) % (rest.len() - i + 1);
    let (Some(base), Some(ours), Some(theirs)) = (rest.get(..i), rest.get(i..j), rest.get(j..)) else {
        return;
    };
    let _ = diff(&split_lines(base), &split_lines(ours));
    let _ = merge_text(base, ours, theirs);
});
