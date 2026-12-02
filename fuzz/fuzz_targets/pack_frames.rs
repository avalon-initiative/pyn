#![no_main]

use libfuzzer_sys::fuzz_target;
use pyn_pack::PackReader;

fuzz_target!(|data: &[u8]| {
    let Ok(mut reader) = PackReader::new(data, 1 << 20) else {
        return;
    };
    while let Ok(Some(_)) = reader.next_frame() {}
});
