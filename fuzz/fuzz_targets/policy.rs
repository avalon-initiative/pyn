#![no_main]

use libfuzzer_sys::fuzz_target;
use pyn_core::{PathFilter, Rules};

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let _ = Rules::from_toml(text);
    let _ = PathFilter::new(text);
});
