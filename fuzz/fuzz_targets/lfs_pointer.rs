#![no_main]

use libfuzzer_sys::fuzz_target;
use pyn_gitwork::lfs::Pointer;

fuzz_target!(|data: &[u8]| {
    if let Some(pointer) = Pointer::parse(data) {
        assert_eq!(Pointer::parse(&pointer.encode()), Some(pointer));
    }
});
