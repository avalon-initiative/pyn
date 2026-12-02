#![no_main]

use libfuzzer_sys::fuzz_target;
use pyn_object::{Algorithm, Commit, Tag, parse_tree};

fuzz_target!(|data: &[u8]| {
    for algorithm in [Algorithm::Sha1, Algorithm::Sha256] {
        let _ = parse_tree(algorithm, data);
        let _ = Commit::parse(algorithm, data);
        let _ = Commit::parse_lenient(algorithm, data);
        let _ = Tag::parse(algorithm, data);
        let _ = Tag::parse_lenient(algorithm, data);
    }
});
