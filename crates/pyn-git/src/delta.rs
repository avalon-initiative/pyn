use std::collections::HashMap;

use crate::error::{Error, Result, corrupt};
use crate::util::low_byte;

fn varint(data: &[u8], pos: &mut usize) -> Result<u64> {
    let mut value = 0u64;
    let mut shift = 0;
    loop {
        let b = *data
            .get(*pos)
            .ok_or_else(|| corrupt("delta", "truncated header"))?;
        *pos += 1;
        if shift > 63 {
            return Err(corrupt("delta", "size overflow"));
        }
        value |= u64::from(b & 0x7f) << shift;
        shift += 7;
        if b & 0x80 == 0 {
            return Ok(value);
        }
    }
}

/// The base and result sizes a delta declares.
pub(crate) fn sizes(delta: &[u8]) -> Result<(u64, u64)> {
    let mut pos = 0;
    let src = varint(delta, &mut pos)?;
    Ok((src, varint(delta, &mut pos)?))
}

/// Applies a git delta (copy and insert instructions) to `base`.
pub(crate) fn apply(base: &[u8], delta: &[u8]) -> Result<Vec<u8>> {
    apply_capped(base, delta, u64::MAX)
}

/// Like [`apply`], but rejects a declared result size above `max_out` before allocating.
pub(crate) fn apply_capped(base: &[u8], delta: &[u8], max_out: u64) -> Result<Vec<u8>> {
    let mut pos = 0;
    let src = varint(delta, &mut pos)?;
    let dst = varint(delta, &mut pos)?;
    if dst > max_out {
        return Err(Error::Limit {
            what: "delta result size",
            limit: max_out,
        });
    }
    if src != base.len() as u64 {
        return Err(corrupt("delta", "base size does not match"));
    }
    let mut out = Vec::with_capacity(usize::try_from(dst.min(64 << 20)).unwrap_or(0));
    while let Some(&op) = delta.get(pos) {
        pos += 1;
        if op & 0x80 != 0 {
            let mut offset = 0u64;
            let mut size = 0u64;
            for i in 0..4 {
                if op & (1 << i) != 0 {
                    let b = *delta
                        .get(pos)
                        .ok_or_else(|| corrupt("delta", "truncated copy"))?;
                    pos += 1;
                    offset |= u64::from(b) << (8 * i);
                }
            }
            for i in 0..3 {
                if op & (0x10 << i) != 0 {
                    let b = *delta
                        .get(pos)
                        .ok_or_else(|| corrupt("delta", "truncated copy"))?;
                    pos += 1;
                    size |= u64::from(b) << (8 * i);
                }
            }
            if size == 0 {
                size = 0x10000;
            }
            let copy = usize::try_from(offset)
                .ok()
                .zip(usize::try_from(size).ok())
                .and_then(|(offset, size)| base.get(offset..offset.checked_add(size)?))
                .ok_or_else(|| corrupt("delta", "copy outside the base"))?;
            out.extend_from_slice(copy);
        } else if op != 0 {
            let n = usize::from(op);
            let chunk = delta
                .get(pos..pos.saturating_add(n))
                .ok_or_else(|| corrupt("delta", "truncated insert"))?;
            out.extend_from_slice(chunk);
            pos += n;
        } else {
            return Err(corrupt("delta", "reserved opcode 0"));
        }
        if out.len() as u64 > dst {
            return Err(corrupt("delta", "result larger than declared"));
        }
    }
    if out.len() as u64 != dst {
        return Err(corrupt("delta", "result size does not match"));
    }
    Ok(out)
}

const BLOCK: usize = 16;
const BUCKET: usize = 4;
const MAX_COPY: usize = 0x10000;
const RADIX: u32 = 0x0100_0193;

fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push(low_byte(v & 0x7f) | 0x80);
        v >>= 7;
    }
    out.push(low_byte(v));
}

fn block_hash(block: &[u8]) -> u32 {
    block.iter().fold(0u32, |h, b| {
        h.wrapping_mul(RADIX).wrapping_add(u32::from(*b))
    })
}

fn put_insert(out: &mut Vec<u8>, data: &[u8]) {
    for chunk in data.chunks(127) {
        out.push(low_byte(chunk.len() as u64));
        out.extend_from_slice(chunk);
    }
}

fn put_copy(out: &mut Vec<u8>, mut offset: usize, mut len: usize) {
    while len > 0 {
        let n = len.min(MAX_COPY);
        let (mut op, mut args) = (0x80u8, Vec::with_capacity(7));
        for i in 0..4 {
            let b = low_byte((offset >> (8 * i)) as u64);
            if b != 0 {
                op |= 1 << i;
                args.push(b);
            }
        }
        if n != MAX_COPY {
            for i in 0..3 {
                let b = low_byte((n >> (8 * i)) as u64);
                if b != 0 {
                    op |= 0x10 << i;
                    args.push(b);
                }
            }
        }
        out.push(op);
        out.extend_from_slice(&args);
        offset += n;
        len -= n;
    }
}

/// A git delta turning `base` into `target`, or `None` when it would not be shorter than `max` bytes.
pub fn create(base: &[u8], target: &[u8], max: usize) -> Option<Vec<u8>> {
    if base.len() < BLOCK || target.len() < BLOCK || u32::try_from(base.len()).is_err() {
        return None;
    }
    let mut index: HashMap<u32, Vec<u32>> = HashMap::new();
    for (off, block) in base.as_chunks::<BLOCK>().0.iter().enumerate() {
        let bucket = index.entry(block_hash(block)).or_default();
        if bucket.len() < BUCKET {
            bucket.push(u32::try_from(off * BLOCK).ok()?);
        }
    }
    let mut out = Vec::new();
    put_varint(&mut out, base.len() as u64);
    put_varint(&mut out, target.len() as u64);
    let top = (0..BLOCK - 1).fold(1u32, |p, _| p.wrapping_mul(RADIX));
    let mut i = 0;
    let mut pending = 0;
    let mut hash = block_hash(target.get(..BLOCK)?);
    while i + BLOCK <= target.len() {
        let mut best = (0, 0);
        for &off in index.get(&hash).into_iter().flatten() {
            let off = off as usize;
            let len = base
                .get(off..)?
                .iter()
                .zip(target.get(i..)?)
                .take_while(|(a, b)| a == b)
                .count();
            if len >= BLOCK && len > best.1 {
                best = (off, len);
            }
        }
        if best.1 >= BLOCK {
            let (mut off, mut len) = best;
            while i > pending
                && off > 0
                && base
                    .get(off - 1)
                    .is_some_and(|b| target.get(i - 1) == Some(b))
            {
                i -= 1;
                off -= 1;
                len += 1;
            }
            put_insert(&mut out, target.get(pending..i)?);
            put_copy(&mut out, off, len);
            i += len;
            pending = i;
            if let Some(block) = target.get(i..i + BLOCK) {
                hash = block_hash(block);
            }
        } else {
            if let (Some(&out_byte), Some(&in_byte)) = (target.get(i), target.get(i + BLOCK)) {
                hash = hash
                    .wrapping_sub(u32::from(out_byte).wrapping_mul(top))
                    .wrapping_mul(RADIX)
                    .wrapping_add(u32::from(in_byte));
            }
            i += 1;
        }
        if out.len() >= max {
            return None;
        }
    }
    put_insert(&mut out, target.get(pending..)?);
    (out.len() < max).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_and_insert() {
        let base = b"hello world";
        // src 11, dst 9: copy offset 6 size 5 ("world"), insert "!!!!"
        let delta = [11, 9, 0x91, 6, 5, 4, b'!', b'!', b'!', b'!'];
        assert_eq!(apply(base, &delta).unwrap(), b"world!!!!");
    }

    #[test]
    fn rejects_bad_deltas() {
        let base = b"abc";
        assert!(apply(base, &[4, 1, 1, b'x']).is_err());
        assert!(apply(base, &[3, 1, 0x91, 5, 9]).is_err());
        assert!(apply(base, &[3, 2, 1, b'x']).is_err());
        assert!(apply(base, &[3, 1, 0]).is_err());
        assert!(apply(base, &[3, 3, 3, b'x']).is_err());
    }

    #[test]
    fn declared_size_above_cap_is_rejected_before_allocation() {
        // dst = u64::MAX as a varint
        let mut d = vec![3];
        d.extend([0xff; 9]);
        d.push(0x01);
        assert!(matches!(
            apply_capped(b"abc", &d, 1 << 20),
            Err(Error::Limit { .. })
        ));
        assert!(apply(b"abc", &d).is_err());
    }

    #[test]
    fn created_deltas_apply_back() {
        let base: Vec<u8> = (0..5000u32).flat_map(|n| n.to_le_bytes()).collect();
        let mut target = base.clone();
        target.splice(1000..1000, b"inserted text here".iter().copied());
        target.truncate(target.len() - 700);
        target.extend_from_slice(b"tail that is new");
        let d = create(&base, &target, target.len()).unwrap();
        assert!(d.len() < target.len() / 10);
        assert_eq!(apply(&base, &d).unwrap(), target);
        assert!(create(&base, &[7u8; 4000], 100).is_none());
        let long: Vec<u8> = vec![5; 300_000];
        let d = create(&long, &long, long.len()).unwrap();
        assert_eq!(apply(&long, &d).unwrap(), long);
    }

    #[test]
    fn every_truncated_delta_fails_cleanly() {
        let base: Vec<u8> = (0..2000u32).flat_map(|n| n.to_le_bytes()).collect();
        let mut target = base.clone();
        target.splice(100..100, *b"new bytes");
        let d = create(&base, &target, target.len()).unwrap();
        for n in 0..d.len() {
            assert!(apply(&base, &d[..n]).is_err(), "cut at {n}");
        }
        assert_eq!(apply(&base, &d).unwrap(), target);
    }

    #[test]
    fn a_copy_past_the_base_is_an_error() {
        // src 3, dst 4: copy offset 2 size 2 runs one byte past "abc"
        assert!(apply(b"abc", &[3, 4, 0x91, 2, 2]).is_err());
        assert!(apply(b"abc", &[3, 1, 0x91, 0xff, 1]).is_err());
    }
}
