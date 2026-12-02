#![no_main]

use libfuzzer_sys::fuzz_target;
use pyn_git::{Bundle, ConfigFile, Index, Refspec};
use pyn_object::Algorithm;

// A `.gitmodules` file is git config, so ConfigFile covers it.
fuzz_target!(|data: &[u8]| {
    let _ = Bundle::read(data);
    let _ = Index::parse(data, Algorithm::Sha1);
    let _ = Index::parse(data, Algorithm::Sha256);
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = ConfigFile::parse(text);
        let _ = Refspec::parse(text);
    }
});
