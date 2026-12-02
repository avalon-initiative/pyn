#![no_main]

use libfuzzer_sys::fuzz_target;
use pyn_git::{IngestLimits, ObjectDb, index_pack};
use pyn_object::Algorithm;

// index_pack covers the pack stream, the delta chains and the thin-pack completion.
fuzz_target!(|data: &[u8]| {
    let Some((first, pack)) = data.split_first() else {
        return;
    };
    let algorithm = if first & 1 == 0 { Algorithm::Sha1 } else { Algorithm::Sha256 };
    let Ok(dir) = tempfile::tempdir() else {
        return;
    };
    let Ok(db) = ObjectDb::open(dir.path(), algorithm) else {
        return;
    };
    let limits = IngestLimits::default()
        .with_max_objects(1_000)
        .with_max_object_size(1 << 20)
        .with_max_pack_size(1 << 22)
        .with_max_total_inflated(1 << 24);
    let _ = index_pack(&db, pack, &limits);
});
