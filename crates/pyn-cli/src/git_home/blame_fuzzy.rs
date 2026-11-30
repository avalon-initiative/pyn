//! Guessing which parent line a changed line replaced, as `git blame --ignore-rev` does: lines are compared by their
//! lower-cased byte pairs, and the best matches that keep the line order win (a port of blame.c's fuzzy matcher).

use std::collections::HashMap;

/// The multiset of a line's byte pairs, whitespace folded to zero and padded at both ends.
pub(super) type Fingerprint = HashMap<u16, i64>;

fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r')
}

pub(super) fn fingerprint(line: &[u8]) -> Fingerprint {
    let mut map = Fingerprint::new();
    let mut previous = 0u16;
    for byte in line.iter().map(Some).chain(std::iter::once(None)) {
        let c = match byte {
            Some(&b) if !is_space(b) => u16::from(b.to_ascii_lowercase()),
            _ => 0,
        };
        let pair = previous | (c << 8);
        previous = c;
        if pair != 0 {
            *map.entry(pair).or_insert(0) += 1;
        }
    }
    map
}

pub(super) fn fingerprints(lines: &[&[u8]]) -> Vec<Fingerprint> {
    lines.iter().map(|l| fingerprint(l)).collect()
}

fn similarity(a: &Fingerprint, b: &Fingerprint) -> i64 {
    b.iter()
        .map(|(k, n)| a.get(k).map_or(0, |m| (*m).min(*n)))
        .sum()
}

fn subtract(a: &mut Fingerprint, b: &Fingerprint) {
    for (k, n) in b {
        if let Some(m) = a.get_mut(k) {
            if *m <= *n {
                a.remove(k);
            } else {
                *m -= *n;
            }
        }
    }
}

const NOTHING_MATCHES: i64 = -2;
const NOT_CALCULATED: i64 = -1;

fn index(i: i64) -> Option<usize> {
    usize::try_from(i).ok()
}

fn read(row: &[i64], i: i64) -> Option<i64> {
    row.get(index(i)?).copied()
}

fn write(row: &mut [i64], i: i64, value: i64) -> Option<()> {
    *row.get_mut(index(i)?)? = value;
    Some(())
}

/// Maps a line of the target chunk onto the parent chunk by position, centring on the middle of its span.
struct Mapping {
    destination_start: i64,
    destination_length: i64,
    source_start: i64,
    source_length: i64,
}

impl Mapping {
    fn map(&self, line: i64) -> Option<i64> {
        let scaled = ((line - self.source_start) * 2 + 1) * self.destination_length;
        Some(scaled.checked_div(self.source_length * 2)? + self.destination_start)
    }
}

struct Matcher {
    max_a: i64,
    max_b: i64,
    mapping: Mapping,
}

struct Rows<'a> {
    similarities: &'a mut [i64],
    certainties: &'a mut [i64],
    second_best: &'a mut [i64],
    result: &'a mut [i64],
}

/// A step returns `None` on an index outside its rows, so the caller falls back to the whole-file scan.
impl Matcher {
    fn slot(&self, line_a: i64, local_b: i64, closest_a: i64) -> i64 {
        line_a - closest_a + self.max_a + local_b * (self.max_a * 2 + 1)
    }

    #[allow(clippy::too_many_arguments)]
    fn best_matches(
        &self,
        start_a: i64,
        length_a: i64,
        start_b: i64,
        local_b: i64,
        fa: &[Fingerprint],
        fb: &[Fingerprint],
        rows: &mut Rows,
    ) -> Option<()> {
        if read(rows.certainties, local_b)? != NOT_CALCULATED {
            return Some(());
        }
        let closest = self.mapping.map(local_b + start_b)? - start_a;
        let search_start = (closest - self.max_a).max(0);
        let search_end = (closest + self.max_a + 1).min(length_a);
        let (mut best, mut second) = (0, 0);
        let (mut best_at, mut second_at) = (0, 0);
        let target = fb.get(index(local_b)?)?;
        for i in search_start..search_end {
            let at = self.slot(i, local_b, closest);
            if read(rows.similarities, at)? == -1 {
                let score = similarity(target, fa.get(index(i)?)?) * (1000 - (i - closest).abs());
                write(rows.similarities, at, score)?;
            }
            let s = read(rows.similarities, at)?;
            if s > best {
                second = best;
                second_at = best_at;
                best = s;
                best_at = i;
            } else if s > second {
                second = s;
                second_at = i;
            }
        }
        if best == 0 {
            write(rows.certainties, local_b, NOTHING_MATCHES)?;
            write(rows.result, local_b, -1)
        } else {
            write(rows.certainties, local_b, best * 2 - second)?;
            write(rows.result, local_b, start_a + best_at)?;
            write(rows.second_best, local_b, start_a + second_at)
        }
    }

    /// Takes the most certain line as a partition and recurses on both sides so the order is kept.
    #[allow(clippy::too_many_arguments)]
    fn recurse(
        &self,
        start_a: i64,
        start_b: i64,
        length_a: i64,
        length_b: i64,
        fa: &mut [Fingerprint],
        fb: &[Fingerprint],
        rows: &mut Rows,
    ) -> Option<()> {
        let (mut most_local_b, mut most_certainty) = (-1i64, -1i64);
        for i in 0..length_b {
            self.best_matches(start_a, length_a, start_b, i, fa, fb, rows)?;
            let certainty = read(rows.certainties, i)?;
            if certainty > most_certainty {
                most_certainty = certainty;
                most_local_b = i;
            }
        }
        if most_local_b == -1 {
            return Some(());
        }
        let most_a = read(rows.result, most_local_b)?;
        let fb_most = fb.get(index(most_local_b)?)?;
        subtract(fa.get_mut(index(most_a - start_a)?)?, fb_most);

        let invalidate_min = (most_local_b - self.max_b).max(0);
        let invalidate_max = (most_local_b + self.max_b + 1).min(length_b);
        for i in invalidate_min..invalidate_max {
            let closest = self.mapping.map(i + start_b)? - start_a;
            if (most_a - start_a - closest).abs() > self.max_a {
                continue;
            }
            let at = self.slot(most_a - start_a, i, closest);
            write(rows.similarities, at, -1)?;
        }
        for i in (invalidate_min..most_local_b).rev() {
            if read(rows.certainties, i)? >= 0
                && (read(rows.result, i)? >= most_a || read(rows.second_best, i)? >= most_a)
            {
                write(rows.certainties, i, NOT_CALCULATED)?;
            }
        }
        for i in most_local_b + 1..invalidate_max {
            if read(rows.certainties, i)? >= 0
                && (read(rows.result, i)? <= most_a || read(rows.second_best, i)? <= most_a)
            {
                write(rows.certainties, i, NOT_CALCULATED)?;
            }
        }

        if most_local_b > 0 {
            self.recurse(
                start_a,
                start_b,
                most_a + 1 - start_a,
                most_local_b,
                fa,
                fb,
                rows,
            )?;
        }
        if most_local_b + 1 < length_b {
            let offset_b = index(most_local_b + 1)?;
            let width = index(self.max_a * 2 + 1)?;
            let mut tail = Rows {
                similarities: rows.similarities.get_mut(offset_b.checked_mul(width)?..)?,
                certainties: rows.certainties.get_mut(offset_b..)?,
                second_best: rows.second_best.get_mut(offset_b..)?,
                result: rows.result.get_mut(offset_b..)?,
            };
            self.recurse(
                most_a,
                start_b + most_local_b + 1,
                length_a + start_a - most_a,
                length_b - most_local_b - 1,
                fa.get_mut(index(most_a - start_a)?..)?,
                fb.get(offset_b..)?,
                &mut tail,
            )?;
        }
        Some(())
    }
}

/// For each target line of the chunk, the parent line it most resembles in the parent's chunk, or -1.
fn fuzzy_find(
    parent: &mut [Fingerprint],
    target: &[Fingerprint],
    tlno: i64,
    parent_slno: i64,
    same: i64,
    parent_len: i64,
) -> Option<Vec<i64>> {
    let (start_a, length_a, start_b, length_b) = (parent_slno, parent_len, tlno, same - tlno);
    if length_a <= 0 || length_b < 0 {
        return None;
    }
    let max_a = 10.min(length_a - 1);
    let max_b = ((2 * max_a + 1) * length_b - 1) / length_a;
    let matcher = Matcher {
        max_a,
        max_b,
        mapping: Mapping {
            destination_start: start_a,
            destination_length: length_a,
            source_start: start_b,
            source_length: length_b,
        },
    };
    let n = index(length_b)?;
    let mut similarities = vec![-1i64; n.checked_mul(index(max_a * 2 + 1)?)?];
    let mut certainties = vec![NOT_CALCULATED; n];
    let mut second_best = vec![-1i64; n];
    let mut result = vec![-1i64; n];
    let mut rows = Rows {
        similarities: &mut similarities,
        certainties: &mut certainties,
        second_best: &mut second_best,
        result: &mut result,
    };
    matcher.recurse(
        start_a,
        start_b,
        length_a,
        length_b,
        parent.get_mut(index(start_a)?..)?,
        target.get(index(start_b)?..)?,
        &mut rows,
    )?;
    Some(result)
}

/// The parent line most similar to target line `t_idx` over the whole parent file, if one is similar enough.
fn scan_parent_range(
    parent: &[Fingerprint],
    target: &[Fingerprint],
    t_idx: usize,
) -> Option<usize> {
    let line = target.get(t_idx)?;
    let mut best_sim = 10;
    let mut best_idx: Option<usize> = None;
    for (p_idx, fp) in parent.iter().enumerate() {
        let sim = similarity(line, fp);
        if sim < best_sim {
            continue;
        }
        if sim == best_sim && best_idx.is_some_and(|b| b.abs_diff(t_idx) < p_idx.abs_diff(t_idx)) {
            continue;
        }
        best_sim = sim;
        best_idx = Some(p_idx);
    }
    best_idx
}

/// Per target line of a changed chunk: `Some(parent line)` when it is blamed on the parent, else `None`.
pub(super) fn guess_line_blames(
    parent: &mut [Fingerprint],
    target: &[Fingerprint],
    tlno: usize,
    parent_slno: usize,
    same: usize,
    parent_len: usize,
) -> Vec<Option<usize>> {
    let as_i64 = |n: usize| i64::try_from(n).ok();
    let fuzzy = (|| {
        fuzzy_find(
            parent,
            target,
            as_i64(tlno)?,
            as_i64(parent_slno)?,
            as_i64(same)?,
            as_i64(parent_len)?,
        )
    })();
    (0..same.saturating_sub(tlno))
        .map(|i| {
            let guessed = fuzzy
                .as_ref()
                .and_then(|m| m.get(i))
                .and_then(|&b| index(b));
            guessed.or_else(|| scan_parent_range(parent, target, tlno.checked_add(i)?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn similarity_counts_shared_byte_pairs() {
        let (a, b) = (fingerprint(b"cat mat"), fingerprint(b"father rather"));
        assert_eq!(similarity(&a, &b), 2);
        assert_eq!(similarity(&fingerprint(b"tim"), &fingerprint(b"mit")), 0);
    }

    #[test]
    fn ranges_past_the_lines_fall_back_instead_of_panicking() {
        let mut parent = fingerprints(&[b"alpha beta".as_slice(), b"gamma delta"]);
        let target = fingerprints(&[b"alpha beta!".as_slice()]);
        assert_eq!(
            guess_line_blames(&mut parent, &target, 0, 5, 1, 2),
            vec![Some(0)]
        );
        assert_eq!(
            guess_line_blames(&mut parent, &target, 3, 0, 5, 2),
            vec![None, None]
        );
        assert!(guess_line_blames(&mut parent, &target, 2, 0, 1, 2).is_empty());
    }
}
