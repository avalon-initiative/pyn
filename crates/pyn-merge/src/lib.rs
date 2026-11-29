//! Three-way merge (diff3 over Myers diffs) of sequences and text. No I/O and no git.
//!
//! Changes from the two sides whose base ranges overlap or touch are merged only when they are
//! identical; otherwise they form a conflict, as in git.

#![warn(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap
)]

use pyn_diff::{Op, diff, is_binary, split_lines};

/// A run of the merged sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chunk<T> {
    Resolved(Vec<T>),
    Conflict(Conflict<T>),
}

/// The three versions of a region that could not be merged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict<T> {
    pub base: Vec<T>,
    pub ours: Vec<T>,
    pub theirs: Vec<T>,
    /// The lines (ours, theirs) between this conflict and the next one when only unconflicted text lies between them.
    pub gap: Option<(Vec<T>, Vec<T>)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome<'a> {
    Clean(Vec<u8>),
    Conflicted(Vec<Chunk<&'a [u8]>>),
    /// A binary file changed differently on both sides; the file is the unit of conflict.
    BinaryConflict,
}

/// A changed range: `base[b0..b1]` became `side[s0..s1]`.
#[derive(Debug, Clone, Copy)]
struct Region {
    b0: usize,
    b1: usize,
    s0: usize,
    s1: usize,
}

fn regions(ops: &[Op]) -> Vec<Region> {
    let (mut b, mut s) = (0, 0);
    let mut out: Vec<Region> = Vec::new();
    let mut open = false;
    for op in ops {
        let (db, ds) = match op {
            Op::Equal => {
                (b, s) = (b + 1, s + 1);
                open = false;
                continue;
            }
            Op::Delete => (1, 0),
            Op::Insert => (0, 1),
        };
        (b, s) = (b + db, s + ds);
        match out.last_mut() {
            Some(r) if open => (r.b1, r.s1) = (b, s),
            _ => out.push(Region {
                b0: b - db,
                b1: b,
                s0: s - ds,
                s1: s,
            }),
        }
        open = true;
    }
    out
}

/// The side's range matching base `[start, end)`, widened by the unchanged lines around the regions.
fn side_range(rs: &[Region], start: usize, end: usize) -> Option<(usize, usize)> {
    let (first, last) = (rs.first()?, rs.last()?);
    Some((first.s0 - (first.b0 - start), last.s1 + (end - last.b1)))
}

fn push_resolved<T: Clone>(out: &mut Vec<Chunk<T>>, lines: &[T]) {
    if lines.is_empty() {
        return;
    }
    match out.last_mut() {
        Some(Chunk::Resolved(v)) => v.extend_from_slice(lines),
        _ => out.push(Chunk::Resolved(lines.to_vec())),
    }
}

/// Which side wins a conflicting hunk instead of leaving a conflict (`-X ours`, `-X theirs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Favor {
    Ours,
    Theirs,
}

/// Merges `ours` and `theirs`, both derived from `base`, into resolved runs and conflicts.
pub fn merge<T: PartialEq + Clone>(base: &[T], ours: &[T], theirs: &[T]) -> Vec<Chunk<T>> {
    merge_favoring(base, ours, theirs, None)
}

/// Where the unchanged `base[b]` sits in a side; an insertion exactly at `b` lies after it.
fn locate(rs: &[Region], b: usize) -> usize {
    let (grown, shrunk) = rs
        .iter()
        .filter(|r| r.b1 < b || (r.b1 == b && r.b0 < b))
        .fold((0, 0), |(g, s), r| (g + (r.s1 - r.s0), s + (r.b1 - r.b0)));
    (b + grown).saturating_sub(shrunk)
}

/// The fallback when the edit scripts do not fit the inputs: the whole file is one conflict.
fn whole_conflict<T: Clone>(base: &[T], ours: &[T], theirs: &[T]) -> Vec<Chunk<T>> {
    vec![Chunk::Conflict(Conflict {
        base: base.to_vec(),
        ours: ours.to_vec(),
        theirs: theirs.to_vec(),
        gap: None,
    })]
}

/// As [`merge`], resolving each conflicting hunk to `favor`'s side when given. Unchanged runs come from `ours`.
pub fn merge_favoring<T: PartialEq + Clone>(
    base: &[T],
    ours: &[T],
    theirs: &[T],
    favor: Option<Favor>,
) -> Vec<Chunk<T>> {
    let (ro, rt) = (regions(&diff(base, ours)), regions(&diff(base, theirs)));
    merge_regions(base, ours, theirs, favor, ro, rt)
        .unwrap_or_else(|| whole_conflict(base, ours, theirs))
}

/// `None` when a region falls outside the inputs, which only an edit script that does not fit them causes.
fn merge_regions<T: PartialEq + Clone>(
    base: &[T],
    ours: &[T],
    theirs: &[T],
    favor: Option<Favor>,
    ro: Vec<Region>,
    rt: Vec<Region>,
) -> Option<Vec<Chunk<T>>> {
    let mut all: Vec<(bool, Region)> = ro
        .iter()
        .map(|r| (false, *r))
        .chain(rt.iter().map(|r| (true, *r)))
        .collect();
    all.sort_by_key(|(_, r)| (r.b0, r.b1));

    let mut out: Vec<Chunk<T>> = Vec::new();
    // (chunk index, ours end, theirs end) of the last conflict
    let mut last: Option<(usize, usize, usize)> = None;
    let mut ours_pos = 0;
    let mut i = 0;
    while let Some((_, first)) = all.get(i) {
        let start = first.b0;
        let mut end = first.b1;
        let mut j = i;
        while let Some((_, r)) = all.get(j)
            && r.b0 <= end
        {
            end = end.max(r.b1);
            j += 1;
        }
        let cluster = all.get(i..j)?;
        let pick = |theirs_side: bool| -> Vec<Region> {
            cluster
                .iter()
                .filter(|(t, _)| *t == theirs_side)
                .map(|(_, r)| *r)
                .collect()
        };
        let (rs_ours, rs_theirs) = (pick(false), pick(true));

        push_resolved(&mut out, ours.get(ours_pos..locate(&ro, start))?);
        ours_pos = locate(&ro, end);
        let (side_ours, side_theirs) = (
            side_range(&rs_ours, start, end),
            side_range(&rs_theirs, start, end),
        );
        if let Some((_, b)) = side_ours {
            ours_pos = b;
        }
        match (side_ours, side_theirs) {
            (Some((a, b)), None) => push_resolved(&mut out, ours.get(a..b)?),
            (None, Some((a, b))) => push_resolved(&mut out, theirs.get(a..b)?),
            (Some((oa, ob)), Some((ta, tb))) => {
                let (o, t) = (ours.get(oa..ob)?, theirs.get(ta..tb)?);
                if o == t {
                    push_resolved(&mut out, o);
                } else {
                    match favor {
                        Some(Favor::Ours) => push_resolved(&mut out, o),
                        Some(Favor::Theirs) => push_resolved(&mut out, t),
                        None => {
                            if let Some((idx, po, pt)) = last
                                && out.len() <= idx + 2
                                && let Some(Chunk::Conflict(prev)) = out.get_mut(idx)
                            {
                                prev.gap = Some((
                                    ours.get(po..oa)?.to_vec(),
                                    theirs.get(pt..ta)?.to_vec(),
                                ));
                            }
                            last = Some((out.len(), ob, tb));
                            out.push(Chunk::Conflict(Conflict {
                                base: base.get(start..end)?.to_vec(),
                                ours: o.to_vec(),
                                theirs: t.to_vec(),
                                gap: None,
                            }));
                        }
                    }
                }
            }
            (None, None) => return None,
        }
        i = j;
    }
    push_resolved(&mut out, ours.get(ours_pos..)?);
    Some(out)
}

/// Worst-case work to merge text: the lines of all three inputs times the diff edit budget. Zero when the merge needs
/// no diff (an input equals another).
pub fn merge_cost(base: &[u8], ours: &[u8], theirs: &[u8]) -> u64 {
    if ours == theirs || theirs == base || ours == base {
        return 0;
    }
    let lines = |b: &[u8]| b.iter().filter(|c| **c == b'\n').count() as u64 + 1;
    (lines(base) + lines(ours) + lines(theirs)).saturating_mul(pyn_diff::MAX_EDITS as u64)
}

/// Which whitespace differences between lines do not count (`-X ignore-*`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Space {
    pub all: bool,
    pub change: bool,
    pub at_eol: bool,
    pub cr_at_eol: bool,
}

impl Space {
    fn any(self) -> bool {
        self.all || self.change || self.at_eol || self.cr_at_eol
    }

    /// The line reduced to what still has to match.
    fn key(self, line: &[u8]) -> Vec<u8> {
        let is_space = |b: &u8| matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r');
        let mut line = line.to_vec();
        if self.cr_at_eol && line.ends_with(b"\r\n") {
            line.splice(line.len() - 2.., *b"\n");
        }
        if self.all {
            line.retain(|b| !is_space(b));
        } else if self.change || self.at_eol {
            line.truncate(line.iter().rposition(|b| !is_space(b)).map_or(0, |i| i + 1));
            if self.change {
                let mut out: Vec<u8> = Vec::with_capacity(line.len());
                for b in line {
                    if !is_space(&b) {
                        out.push(b);
                    } else if out.last() != Some(&b' ') {
                        out.push(b' ');
                    }
                }
                return out;
            }
        }
        line
    }
}

/// Line edits `(a_start, a_count, b_start, b_count)` turning the first text into the second.
pub type Differ = fn(&[u8], &[u8], Space) -> Vec<(usize, usize, usize, usize)>;

/// How to merge text: which side wins conflicts, which whitespace differences are ignored and, when set, the diff to use.
#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    pub favor: Option<Favor>,
    pub space: Space,
    pub differ: Option<Differ>,
}

fn ops_from_edits(edits: &[(usize, usize, usize, usize)], a_len: usize) -> Option<Vec<Op>> {
    let mut ops = Vec::new();
    let mut at = 0;
    for &(a, ac, _, bc) in edits {
        ops.extend(std::iter::repeat_n(Op::Equal, a.checked_sub(at)?));
        ops.extend(std::iter::repeat_n(Op::Delete, ac));
        ops.extend(std::iter::repeat_n(Op::Insert, bc));
        at = a.checked_add(ac)?;
    }
    ops.extend(std::iter::repeat_n(Op::Equal, a_len.checked_sub(at)?));
    Some(ops)
}

fn merge_by<T: PartialEq + Clone>(
    lines: [&[T]; 3],
    texts: [&[u8]; 3],
    options: Options,
) -> Vec<Chunk<T>> {
    let [base, ours, theirs] = lines;
    let Some(differ) = options.differ else {
        return merge_favoring(base, ours, theirs, options.favor);
    };
    let [base_text, ours_text, theirs_text] = texts;
    let side = |text| ops_from_edits(&differ(base_text, text, options.space), base.len());
    let merged = match (side(ours_text), side(theirs_text)) {
        (Some(o), Some(t)) => {
            merge_regions(base, ours, theirs, options.favor, regions(&o), regions(&t))
        }
        _ => None,
    };
    merged.unwrap_or_else(|| whole_conflict(base, ours, theirs))
}

/// A line that equals another when their reduced forms do, and keeps its own bytes for output.
#[derive(Clone)]
struct Keyed<'a> {
    raw: &'a [u8],
    key: Vec<u8>,
}

impl PartialEq for Keyed<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

fn keyed<'a>(bytes: &'a [u8], space: Space) -> Vec<Keyed<'a>> {
    split_lines(bytes)
        .into_iter()
        .map(|raw| Keyed {
            raw,
            key: space.key(raw),
        })
        .collect()
}

/// Merges text line by line; any NUL in an input makes the whole file the unit of conflict.
pub fn merge_text<'a>(base: &'a [u8], ours: &'a [u8], theirs: &'a [u8]) -> Outcome<'a> {
    merge_text_with(base, ours, theirs, Options::default())
}

/// As [`merge_text`], with `options` applied.
pub fn merge_text_with<'a>(
    base: &'a [u8],
    ours: &'a [u8],
    theirs: &'a [u8],
    options: Options,
) -> Outcome<'a> {
    if ours == theirs || theirs == base {
        return Outcome::Clean(ours.to_vec());
    }
    if ours == base {
        return Outcome::Clean(theirs.to_vec());
    }
    if is_binary(base) || is_binary(ours) || is_binary(theirs) {
        return Outcome::BinaryConflict;
    }
    let chunks: Vec<Chunk<&[u8]>> = if options.space.any() {
        let space = options.space;
        let (base_lines, our_lines, their_lines) =
            (keyed(base, space), keyed(ours, space), keyed(theirs, space));
        // A side that only differs in ignored whitespace changed nothing: the other side is the result.
        if base_lines == our_lines {
            return Outcome::Clean(theirs.to_vec());
        }
        if base_lines == their_lines {
            return Outcome::Clean(ours.to_vec());
        }
        let merged = merge_by(
            [&base_lines, &our_lines, &their_lines],
            [base, ours, theirs],
            options,
        );
        let raw = |lines: Vec<Keyed<'a>>| lines.into_iter().map(|l| l.raw).collect::<Vec<_>>();
        merged
            .into_iter()
            .map(|c| match c {
                Chunk::Resolved(lines) => Chunk::Resolved(raw(lines)),
                Chunk::Conflict(c) => Chunk::Conflict(Conflict {
                    base: raw(c.base),
                    ours: raw(c.ours),
                    theirs: raw(c.theirs),
                    gap: c.gap.map(|(o, t)| (raw(o), raw(t))),
                }),
            })
            .collect()
    } else {
        merge_by(
            [&split_lines(base), &split_lines(ours), &split_lines(theirs)],
            [base, ours, theirs],
            options,
        )
    };
    if chunks.iter().any(|c| matches!(c, Chunk::Conflict(_))) {
        return Outcome::Conflicted(chunks);
    }
    let mut out = Vec::new();
    for chunk in &chunks {
        if let Chunk::Resolved(lines) = chunk {
            lines.iter().for_each(|l| out.extend_from_slice(l));
        }
    }
    Outcome::Clean(out)
}

fn push_side(out: &mut Vec<u8>, lines: &[&[u8]]) {
    lines.iter().for_each(|l| out.extend_from_slice(l));
    if lines.last().is_some_and(|l| !l.ends_with(b"\n")) {
        out.push(b'\n');
    }
}

/// The width of a conflict marker: seven characters, or more inside a virtual merge base.
pub const MARKER_SIZE: usize = 7;

/// Renders chunks with git's default two-sided conflict markers, without the base.
pub fn render_two_way(chunks: &[Chunk<&[u8]>], ours: &str, theirs: &str) -> Vec<u8> {
    render_two_way_sized(chunks, MARKER_SIZE, ours, theirs)
}

/// As `render_two_way`, with markers `size` characters wide.
pub fn render_two_way_sized(
    chunks: &[Chunk<&[u8]>],
    size: usize,
    ours: &str,
    theirs: &str,
) -> Vec<u8> {
    let marker = |c: &str| c.repeat(size);
    let mut out = Vec::new();
    for chunk in chunks {
        match chunk {
            Chunk::Resolved(lines) => lines.iter().for_each(|l| out.extend_from_slice(l)),
            Chunk::Conflict(c) => {
                out.extend_from_slice(format!("{} {ours}\n", marker("<")).as_bytes());
                push_side(&mut out, &c.ours);
                out.extend_from_slice(format!("{}\n", marker("=")).as_bytes());
                push_side(&mut out, &c.theirs);
                out.extend_from_slice(format!("{} {theirs}\n", marker(">")).as_bytes());
            }
        }
    }
    out
}

/// Resolves every conflict by keeping both sides, ours then theirs, as the `union` merge driver does; only ours gets a
/// missing final newline.
pub fn render_union(chunks: &[Chunk<&[u8]>]) -> Vec<u8> {
    let mut out = Vec::new();
    for chunk in chunks {
        match chunk {
            Chunk::Resolved(lines) => lines.iter().for_each(|l| out.extend_from_slice(l)),
            Chunk::Conflict(c) => {
                push_side(&mut out, &c.ours);
                c.theirs.iter().for_each(|l| out.extend_from_slice(l));
            }
        }
    }
    out
}

/// Moves the lines both sides share at the start and end of each conflict out of it, as `zdiff3` does; the base is kept whole.
pub fn zealous_diff3<T: PartialEq + Clone>(chunks: Vec<Chunk<T>>) -> Vec<Chunk<T>> {
    fn push<T>(out: &mut Vec<Chunk<T>>, lines: Vec<T>) {
        match out.last_mut() {
            _ if lines.is_empty() => {}
            Some(Chunk::Resolved(prev)) => prev.extend(lines),
            _ => out.push(Chunk::Resolved(lines)),
        }
    }
    let mut out = Vec::new();
    for chunk in chunks {
        let mut c = match chunk {
            Chunk::Resolved(lines) => {
                push(&mut out, lines);
                continue;
            }
            Chunk::Conflict(c) => c,
        };
        let head = c
            .ours
            .iter()
            .zip(&c.theirs)
            .take_while(|(a, b)| a == b)
            .count();
        let rest = (c.ours.len() - head).min(c.theirs.len() - head);
        let (o, t) = (c.ours.iter().rev(), c.theirs.iter().rev());
        let tail = o.zip(t).take(rest).take_while(|(a, b)| a == b).count();
        push(&mut out, c.ours.drain(..head).collect());
        c.theirs.drain(..head);
        let tail_lines = c.ours.split_off(c.ours.len() - tail);
        c.theirs.truncate(c.theirs.len() - tail);
        out.push(Chunk::Conflict(c));
        push(&mut out, tail_lines);
    }
    out
}

/// Finds the edit script between two runs of lines.
pub type LineDiffer<T> = dyn Fn(&[T], &[T]) -> Vec<Op>;

/// Refines conflicts as git's default style does: each conflict splits where `differ` finds its sides equal, then conflicts at
/// most three lines apart (counted on our side) join again. The base of a split conflict is dropped.
pub fn refine_two_way<T: PartialEq + Clone>(
    chunks: Vec<Chunk<T>>,
    differ: &LineDiffer<T>,
) -> Vec<Chunk<T>> {
    /// Unconflicted lines as ours has them, as theirs has them, and as merged.
    struct Gap<T>(Vec<T>, Vec<T>, Vec<T>);
    enum Piece<T> {
        Gap(Gap<T>),
        Conflict(Vec<T>, Vec<T>),
    }
    fn add_gap<T>(pieces: &mut Vec<Piece<T>>, add: Gap<T>) {
        match pieces.last_mut() {
            Some(Piece::Gap(g)) => {
                g.0.extend(add.0);
                g.1.extend(add.1);
                g.2.extend(add.2);
            }
            _ => pieces.push(Piece::Gap(add)),
        }
    }
    fn same<T: Clone>(lines: Vec<T>) -> Gap<T> {
        Gap(lines.clone(), lines.clone(), lines)
    }
    fn flush<T>(pieces: &mut Vec<Piece<T>>, o: &mut Vec<T>, t: &mut Vec<T>) {
        if !(o.is_empty() && t.is_empty()) {
            pieces.push(Piece::Conflict(std::mem::take(o), std::mem::take(t)));
        }
    }
    let mut pieces: Vec<Piece<T>> = Vec::new();
    let mut pending: Option<(Vec<T>, Vec<T>)> = None;
    for chunk in chunks {
        match chunk {
            Chunk::Resolved(lines) => match pending.take() {
                Some((o, t)) => add_gap(&mut pieces, Gap(o, t, lines)),
                None => add_gap(&mut pieces, same(lines)),
            },
            Chunk::Conflict(c) => {
                pending = c.gap;
                let ops = differ(&c.ours, &c.theirs);
                let consumes = |side: Op| {
                    ops.iter()
                        .filter(|op| **op == Op::Equal || **op == side)
                        .count()
                };
                if consumes(Op::Delete) != c.ours.len() || consumes(Op::Insert) != c.theirs.len() {
                    pieces.push(Piece::Conflict(c.ours, c.theirs));
                    continue;
                }
                let (mut o, mut t) = (c.ours.iter(), c.theirs.iter());
                let (mut co, mut ct) = (Vec::new(), Vec::new());
                for op in ops {
                    match op {
                        Op::Equal => {
                            flush(&mut pieces, &mut co, &mut ct);
                            t.next();
                            add_gap(&mut pieces, same(o.next().cloned().into_iter().collect()));
                        }
                        Op::Delete => co.extend(o.next().cloned()),
                        Op::Insert => ct.extend(t.next().cloned()),
                    }
                }
                flush(&mut pieces, &mut co, &mut ct);
            }
        }
    }
    let mut out: Vec<Chunk<T>> = Vec::new();
    let mut it = pieces.into_iter().peekable();
    while let Some(piece) = it.next() {
        match piece {
            Piece::Gap(g) => {
                let joins = g.0.len() <= 3
                    && matches!(out.last(), Some(Chunk::Conflict(_)))
                    && matches!(it.peek(), Some(Piece::Conflict(..)));
                let Some(Piece::Conflict(po, pt)) = joins.then(|| it.next()).flatten() else {
                    push_resolved(&mut out, &g.2);
                    continue;
                };
                if let Some(Chunk::Conflict(prev)) = out.last_mut() {
                    prev.ours.extend(g.0.into_iter().chain(po));
                    prev.theirs.extend(g.1.into_iter().chain(pt));
                }
            }
            Piece::Conflict(o, t) => out.push(Chunk::Conflict(Conflict {
                base: Vec::new(),
                ours: o,
                theirs: t,
                gap: None,
            })),
        }
    }
    out
}

/// Renders chunks with diff3-style conflict markers, labelled with the given names.
pub fn render_markers(chunks: &[Chunk<&[u8]>], ours: &str, base: &str, theirs: &str) -> Vec<u8> {
    render_markers_sized(chunks, MARKER_SIZE, (ours, base, theirs))
}

/// As `render_markers`, with markers `size` characters wide.
pub fn render_markers_sized(
    chunks: &[Chunk<&[u8]>],
    size: usize,
    (ours, base, theirs): (&str, &str, &str),
) -> Vec<u8> {
    let marker = |c: &str| c.repeat(size);
    let mut out = Vec::new();
    for chunk in chunks {
        match chunk {
            Chunk::Resolved(lines) => lines.iter().for_each(|l| out.extend_from_slice(l)),
            Chunk::Conflict(c) => {
                out.extend_from_slice(format!("{} {ours}\n", marker("<")).as_bytes());
                push_side(&mut out, &c.ours);
                out.extend_from_slice(format!("{} {base}\n", marker("|")).as_bytes());
                push_side(&mut out, &c.base);
                out.extend_from_slice(format!("{}\n", marker("=")).as_bytes());
                push_side(&mut out, &c.theirs);
                out.extend_from_slice(format!("{} {theirs}\n", marker(">")).as_bytes());
            }
        }
    }
    out
}

#[cfg(test)]
mod zdiff3_tests {
    use super::*;

    fn conflict(
        base: &[&'static str],
        ours: &[&'static str],
        theirs: &[&'static str],
    ) -> Chunk<&'static str> {
        Chunk::Conflict(Conflict {
            base: base.to_vec(),
            ours: ours.to_vec(),
            theirs: theirs.to_vec(),
            gap: None,
        })
    }

    fn gapped(
        ours: &[&'static str],
        theirs: &[&'static str],
        gap: (&[&'static str], &[&'static str]),
    ) -> Chunk<&'static str> {
        Chunk::Conflict(Conflict {
            base: vec![],
            ours: ours.to_vec(),
            theirs: theirs.to_vec(),
            gap: Some((gap.0.to_vec(), gap.1.to_vec())),
        })
    }

    #[test]
    fn a_shared_middle_beyond_three_lines_splits_the_conflict() {
        let mid = ["m1", "m2", "m3", "m4"];
        let ours: Vec<_> = ["P"].into_iter().chain(mid).chain(["Q"]).collect();
        let theirs: Vec<_> = ["R"].into_iter().chain(mid).chain(["S"]).collect();
        let got = refine_two_way(vec![conflict(&["b"], &ours, &theirs)], &diff);
        let sub = |o, t| conflict(&[], o, t);
        assert_eq!(
            got,
            vec![
                sub(&["P"], &["R"]),
                Chunk::Resolved(mid.to_vec()),
                sub(&["Q"], &["S"])
            ]
        );
    }

    #[test]
    fn a_shared_middle_of_three_lines_or_fewer_stays_in_one_conflict() {
        let c = conflict(&["b"], &["P", "m", "Q"], &["R", "m", "S"]);
        let got = refine_two_way(vec![c], &diff);
        assert_eq!(got, vec![conflict(&[], &["P", "m", "Q"], &["R", "m", "S"])]);
    }

    #[test]
    fn conflicts_at_most_three_lines_apart_join_using_each_sides_own_gap() {
        let got = refine_two_way(
            vec![
                gapped(&["P"], &["R"], (&["x", "y"], &["x", "z"])),
                Chunk::Resolved(vec!["x", "w"]),
                conflict(&["b"], &["Q"], &["S"]),
            ],
            &diff,
        );
        assert_eq!(
            got,
            vec![conflict(&[], &["P", "x", "y", "Q"], &["R", "x", "z", "S"])]
        );
    }

    #[test]
    fn conflicts_more_than_three_lines_apart_stay_apart() {
        let gap: &[&str] = &["1", "2", "3", "4"];
        let got = refine_two_way(
            vec![
                gapped(&["P"], &["R"], (gap, gap)),
                Chunk::Resolved(gap.to_vec()),
                conflict(&["b"], &["Q"], &["S"]),
            ],
            &diff,
        );
        assert_eq!(got.len(), 3);
    }

    #[test]
    fn shared_head_and_tail_leave_the_conflict() {
        let got = zealous_diff3(vec![
            Chunk::Resolved(vec!["a"]),
            conflict(&["b", "c"], &["S", "x", "T"], &["S", "y", "T"]),
            Chunk::Resolved(vec!["e"]),
        ]);
        assert_eq!(
            got,
            vec![
                Chunk::Resolved(vec!["a", "S"]),
                conflict(&["b", "c"], &["x"], &["y"]),
                Chunk::Resolved(vec!["T", "e"]),
            ]
        );
    }

    #[test]
    fn a_side_that_is_all_shared_keeps_an_empty_conflict_side() {
        let got = zealous_diff3(vec![conflict(&["b"], &["S"], &["S", "T"])]);
        assert_eq!(
            got,
            vec![Chunk::Resolved(vec!["S"]), conflict(&["b"], &[], &["T"])]
        );
    }

    #[test]
    fn a_conflict_with_nothing_shared_is_unchanged() {
        let c = conflict(&["b"], &["x"], &["y"]);
        assert_eq!(zealous_diff3(vec![c.clone()]), vec![c]);
    }

    #[test]
    fn a_differ_whose_script_does_not_fit_leaves_the_conflict_whole() {
        let bad: &LineDiffer<&str> = &|_, _| vec![Op::Equal; 9];
        let c = conflict(&["b"], &["S", "x"], &["S", "y"]);
        assert_eq!(
            refine_two_way(vec![c], bad),
            vec![conflict(&[], &["S", "x"], &["S", "y"])]
        );
    }
}

#[cfg(test)]
mod cost_tests {
    use super::merge_cost;

    #[test]
    fn a_merge_that_needs_no_diff_costs_nothing() {
        assert_eq!(merge_cost(b"a\n", b"b\n", b"b\n"), 0);
        assert_eq!(merge_cost(b"a\n", b"a\n", b"b\n"), 0);
        assert_eq!(merge_cost(b"a\n", b"b\n", b"a\n"), 0);
    }

    #[test]
    fn cost_grows_with_the_lines_of_all_three_inputs() {
        let small = merge_cost(b"a\n", b"b\n", b"c\n");
        let big = merge_cost(b"a\na\na\n", b"b\nb\nb\n", b"c\nc\nc\n");
        assert!(small > 0 && big > small);
    }
}

#[cfg(test)]
mod option_tests {
    use super::*;

    fn clean(outcome: Outcome) -> String {
        match outcome {
            Outcome::Clean(bytes) => String::from_utf8(bytes).unwrap(),
            other => panic!("not clean: {other:?}"),
        }
    }

    const BASE: &[u8] = b"a\nb\nc\nd\ne\n";

    #[test]
    fn favor_settles_conflicting_hunks_and_keeps_the_rest_merged() {
        let (ours, theirs) = (
            b"a\nB1\nc\nd\ne\nours\n".as_slice(),
            b"a\nB2\nc\nd\ne\n".as_slice(),
        );
        assert!(matches!(
            merge_text(BASE, ours, theirs),
            Outcome::Conflicted(_)
        ));
        for (favor, want) in [
            (Favor::Ours, "a\nB1\nc\nd\ne\nours\n"),
            (Favor::Theirs, "a\nB2\nc\nd\ne\nours\n"),
        ] {
            let options = Options {
                favor: Some(favor),
                ..Options::default()
            };
            assert_eq!(clean(merge_text_with(BASE, ours, theirs, options)), want);
        }
    }

    #[test]
    fn a_supplied_differ_decides_the_changed_regions() {
        // Reports every line of the side as replaced, so two edits far apart now overlap.
        fn whole(a: &[u8], b: &[u8], _: Space) -> Vec<(usize, usize, usize, usize)> {
            vec![(0, split_lines(a).len(), 0, split_lines(b).len())]
        }
        let (ours, theirs) = (
            b"A
b
c
d
e
"
            .as_slice(),
            b"a
b
c
d
E
"
            .as_slice(),
        );
        assert_eq!(
            clean(merge_text(BASE, ours, theirs)),
            "A
b
c
d
E
"
        );
        let options = Options {
            differ: Some(whole),
            ..Options::default()
        };
        assert!(matches!(
            merge_text_with(BASE, ours, theirs, options),
            Outcome::Conflicted(_)
        ));
    }

    #[test]
    fn a_differ_script_out_of_range_makes_the_whole_file_one_conflict() {
        fn wild(_: &[u8], _: &[u8], _: Space) -> Vec<(usize, usize, usize, usize)> {
            vec![(3, 9, 40, 2), (1, 1, 0, 0)]
        }
        let options = Options {
            differ: Some(wild),
            ..Options::default()
        };
        let (ours, theirs) = (b"A\nb\nc\nd\ne\n".as_slice(), b"a\nb\nc\nd\nE\n".as_slice());
        let Outcome::Conflicted(chunks) = merge_text_with(BASE, ours, theirs, options) else {
            panic!("expected a conflict");
        };
        assert_eq!(chunks.len(), 1);
        assert!(
            matches!(&chunks[0], Chunk::Conflict(c) if c.ours.len() == 5 && c.theirs.len() == 5)
        );
    }

    #[test]
    fn a_side_that_changes_only_ignored_whitespace_changed_nothing() {
        let options = Options {
            space: Space {
                change: true,
                ..Space::default()
            },
            ..Options::default()
        };
        let base = b"a\nb b\nc\n";
        let (ours, theirs) = (b"A\nb  b\nc\n".as_slice(), b"a\nb b\nC\n".as_slice());
        assert_eq!(
            clean(merge_text_with(base, ours, theirs, options)),
            "A\nb  b\nC\n"
        );
        assert!(matches!(
            merge_text(base, ours, theirs),
            Outcome::Conflicted(_)
        ));
        let loose = b"a\nb   b\nc\n".as_slice();
        assert_eq!(
            clean(merge_text_with(base, ours, loose, options)),
            "A\nb  b\nc\n"
        );
        assert_eq!(
            clean(merge_text_with(base, loose, ours, options)),
            "A\nb  b\nc\n"
        );
        assert_eq!(
            clean(merge_text_with(base, loose, loose, options)),
            "a\nb   b\nc\n"
        );
    }

    #[test]
    fn whitespace_keys_follow_each_option() {
        let key = |space: Space, line: &str| String::from_utf8(space.key(line.as_bytes())).unwrap();
        let all = Space {
            all: true,
            ..Space::default()
        };
        let change = Space {
            change: true,
            ..Space::default()
        };
        let eol = Space {
            at_eol: true,
            ..Space::default()
        };
        let cr = Space {
            cr_at_eol: true,
            ..Space::default()
        };
        assert_eq!(key(all, " a \t b \n"), "ab");
        assert_eq!(key(change, " a \t b  \n"), " a b");
        assert_eq!(key(eol, " a  b \r\n"), " a  b");
        assert_eq!(key(cr, "a \r\n"), "a \n");
        assert_eq!(key(cr, "a\r"), "a\r");
    }

    #[test]
    fn unchanged_runs_are_ours_when_lines_only_match_loosely() {
        let space = Space {
            all: true,
            ..Space::default()
        };
        let (base, ours, theirs) = (
            keyed(b"x\ny\nz\n", space),
            keyed(b"x \ny\nZ\n", space),
            keyed(b"x\ny\nz\n", space),
        );
        let chunks = merge_favoring(&base, &ours, &theirs, None);
        let Chunk::Resolved(lines) = &chunks[0] else {
            panic!("resolved first")
        };
        assert_eq!(lines[0].raw, b"x \n");
    }
}
