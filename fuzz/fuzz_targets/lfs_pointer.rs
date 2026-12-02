#![no_main]

use libfuzzer_sys::fuzz_target;
use pyn_gitwork::lfs::Pointer;

// Encoding orders extensions by priority, so the stable form is the second encoding.
fuzz_target!(|data: &[u8]| {
    if let Some(pointer) = Pointer::parse(data) {
        let encoded = pointer.encode();
        let again = Pointer::parse(&encoded).map(|p| p.encode());
        assert_eq!(again.as_deref(), Some(encoded.as_slice()));
    }
});
