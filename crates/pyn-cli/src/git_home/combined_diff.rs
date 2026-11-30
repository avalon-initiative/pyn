//! Combined diffs of a merge (`-c`, `--cc`): the result against every parent at once, laid out as git's
//! `combine-diff.c` does so the hunks, columns and omissions come out the same.

use std::collections::BTreeMap;
use std::fmt::Write;

use anyhow::{Result, bail};
use pyn_gitwork::{Abbreviations, Pathspec};

use super::GitHome;
use super::commands::{add_changes, add_unchanged};
use crate::backend::Backend;
use crate::diff::{self, Blob, Tree};
use crate::diff_opts::Opts;
use crate::diff_raw;
use crate::rename;

/// One path every parent differs from the result at: what each parent had (after renames) and the result's blob.
pub(super) struct Element {
    pub path: String,
    pub result: Option<Blob>,
    pub parents: Vec<(Option<Blob>, char)>,
}

/// The paths that differ from every parent, in path order.
pub(super) fn elements(
    git: &GitHome,
    result_tree: &pyn_object::ObjectId,
    parent_trees: &[pyn_object::ObjectId],
    (spec, only): (&Pathspec, &[String]),
    renames: rename::Request,
) -> Result<Vec<Element>> {
    let mut out: Vec<Element> = Vec::new();
    for (n, parent) in parent_trees.iter().enumerate() {
        let (mut old, mut new) = (Tree::new(), Tree::new());
        let changes = git.repo.diff_trees(Some(parent), Some(result_tree), spec)?;
        add_changes(git, &mut old, &mut new, &changes)?;
        if renames.is_harder(git.rename_defaults()) {
            add_unchanged(
                git,
                (&mut old, &mut new),
                (Some(parent), Some(result_tree)),
                spec,
            )?;
        }
        let mut found: BTreeMap<String, diff::Origin> =
            diff::origins(git, &old, &new, only, renames)?
                .into_iter()
                .map(|o| (o.path.clone(), o))
                .collect();
        if n == 0 {
            out = found
                .into_values()
                .map(|o| Element {
                    path: o.path,
                    result: o.to,
                    parents: vec![(o.from, o.status)],
                })
                .collect();
        } else {
            out.retain_mut(|e| match found.remove(&e.path) {
                Some(o) => {
                    e.parents.push((o.from, o.status));
                    true
                }
                None => false,
            });
        }
    }
    Ok(out)
}

/// The `--name-only` line of a path, or its `--name-status` line with a status letter per parent.
pub(super) fn name_line(git: &GitHome, e: &Element, status: bool) -> String {
    let path = git.quote_diff_path(e.path.as_bytes());
    if status {
        let letters: String = e.parents.iter().map(|(_, s)| *s).collect();
        format!("{letters}\t{path}\n")
    } else {
        format!("{path}\n")
    }
}

/// The combined `--raw` record of a path: a colon per parent, every mode, every id, then a status letter per parent.
pub(super) fn raw(git: &GitHome, e: &Element, opts: &Opts) -> String {
    let len = e
        .parents
        .iter()
        .find_map(|(b, _)| b.as_ref())
        .map_or(40, |b| b.hash.len());
    let id = |b: Option<&Blob>| match b.filter(|b| diff_raw::id_known(b)) {
        Some(b) => opts.raw_id(&b.hash),
        None => opts.raw_id(&"0".repeat(len)),
    };
    let mode = |b: Option<&Blob>| b.map_or("000000", |b| b.mode()).to_string();
    let blobs: Vec<Option<&Blob>> = e
        .parents
        .iter()
        .map(|(b, _)| b.as_ref())
        .chain([e.result.as_ref()])
        .collect();
    let modes: Vec<String> = blobs.iter().map(|b| mode(*b)).collect();
    let ids: Vec<String> = blobs.iter().map(|b| id(*b)).collect();
    let letters: String = e.parents.iter().map(|(_, s)| *s).collect();
    let colons = ":".repeat(e.parents.len());
    let head = format!("{colons}{} {} {letters}", modes.join(" "), ids.join(" "));
    if opts.nul {
        format!("{head}\0{}\0", e.path)
    } else {
        format!("{head}\t{}\n", git.quote_diff_path(e.path.as_bytes()))
    }
}

struct LLine {
    text: Vec<u8>,
    map: u64,
}

#[derive(Default)]
struct SLine {
    lost: Vec<LLine>,
    plost: Vec<Vec<u8>>,
    flag: u64,
    p_lno: Vec<usize>,
}

impl SLine {
    fn lno(&self, n: usize) -> usize {
        self.p_lno.get(n).copied().unwrap_or(0)
    }

    fn set_lno(&mut self, n: usize, v: usize) {
        if let Some(p) = self.p_lno.get_mut(n) {
            *p = v;
        }
    }
}

fn flag(s: &[SLine], i: usize) -> u64 {
    s.get(i).map_or(0, |l| l.flag)
}

fn or_flag(s: &mut [SLine], i: usize, bits: u64) {
    if let Some(l) = s.get_mut(i) {
        l.flag |= bits;
    }
}

/// The most parents whose bits, with the two mark bits above them, fit a `u64` flag word.
const MAX_PARENTS: usize = 62;

fn lines(data: &[u8]) -> Vec<&[u8]> {
    data.split_inclusive(|b| *b == b'\n').collect()
}

fn chomp(line: &[u8]) -> &[u8] {
    line.strip_suffix(b"\n").unwrap_or(line)
}

/// Merges the parent's lost lines into those gathered from earlier parents by their longest common subsequence.
fn coalesce(base: &mut Vec<LLine>, new: Vec<Vec<u8>>, parent: usize) {
    if new.is_empty() {
        return;
    }
    let bit = 1u64 << parent;
    if base.is_empty() {
        *base = new
            .into_iter()
            .map(|text| LLine { text, map: bit })
            .collect();
        return;
    }
    // lcs[i][j]: the longest common subsequence of base[..i] and new[..j].
    let mut lcs: Vec<Vec<usize>> = vec![vec![0; new.len() + 1]];
    for b in base.iter() {
        let prev = lcs.last().map(Vec::as_slice).unwrap_or_default();
        let mut row = vec![0];
        for (j, n) in new.iter().enumerate() {
            let at = |k: usize| prev.get(k).copied().unwrap_or(0);
            let left = row.last().copied().unwrap_or(0);
            row.push(if b.text == *n {
                at(j) + 1
            } else {
                left.max(at(j + 1))
            });
        }
        lcs.push(row);
    }
    let at = |i: usize, j: usize| lcs.get(i).and_then(|r| r.get(j)).copied().unwrap_or(0);
    let (mut old, mut news) = (std::mem::take(base), new);
    let mut rev: Vec<LLine> = Vec::new();
    loop {
        let (i, j) = (old.len(), news.len());
        if let (Some(o), Some(n)) = (old.last_mut(), news.last())
            && o.text == *n
        {
            o.map |= bit;
            news.pop();
        } else if j > 0 && (i == 0 || at(i, j - 1) >= at(i - 1, j)) {
            if let Some(text) = news.pop() {
                rev.push(LLine { text, map: bit });
            }
            continue;
        }
        match old.pop() {
            Some(l) => rev.push(l),
            None => break,
        }
    }
    rev.reverse();
    *base = rev;
}

/// Marks the result lines the parent lacks and hangs the lines it lost on the line that follows them.
fn combine_one(parent: &[u8], result: &[u8], sline: &mut [SLine], n: usize, cnt: usize) {
    let nmask = 1u64 << n;
    let plines = lines(parent);
    for h in crate::xdiff::hunks(parent, result, false, true) {
        let lost = plines.iter().skip(h.a_start).take(h.a_count);
        if let Some(s) = sline.get_mut(h.b_start) {
            s.plost.extend(lost.map(|l| chomp(l).to_vec()));
        }
        for s in sline.iter_mut().skip(h.b_start).take(h.b_count) {
            s.flag |= nmask;
        }
    }
    let mut p_lno = 1;
    for (lno, line) in sline.iter_mut().enumerate().take(cnt + 1) {
        line.set_lno(n, p_lno);
        let plost = std::mem::take(&mut line.plost);
        coalesce(&mut line.lost, plost, n);
        p_lno += line.lost.iter().filter(|l| l.map & nmask != 0).count();
        if lno < cnt && line.flag & nmask == 0 {
            p_lno += 1;
        }
    }
    if let Some(last) = sline.get_mut(cnt + 1) {
        last.set_lno(n, p_lno);
    }
}

/// Parent `i` has the same content as the already examined parent `j`: copy its result.
fn reuse(sline: &mut [SLine], cnt: usize, i: usize, j: usize) {
    let (imask, jmask) = (1u64 << i, 1u64 << j);
    for s in sline.iter_mut().take(cnt + 2) {
        s.set_lno(i, s.lno(j));
        for l in &mut s.lost {
            if l.map & jmask != 0 {
                l.map |= imask;
            }
        }
        if s.flag & jmask != 0 {
            s.flag |= imask;
        }
    }
}

fn find_next(s: &[SLine], mark: u64, i: usize, cnt: usize, uninteresting: bool) -> usize {
    (i..=cnt)
        .find(|&k| (flag(s, k) & mark == 0) == uninteresting)
        .unwrap_or(i.max(cnt + 1))
}

fn adjust_hunk_tail(s: &[SLine], all_mask: u64, hunk_begin: usize, i: usize) -> usize {
    if hunk_begin < i && flag(s, i - 1) & all_mask == 0 {
        i - 1
    } else {
        i
    }
}

fn give_context(s: &mut [SLine], cnt: usize, np: usize, context: usize) -> bool {
    let all_mask = (1u64 << np) - 1;
    let (mark, no_pre_delete) = (1u64 << np, 2u64 << np);
    let mut i = find_next(s, mark, 0, cnt, false);
    if cnt < i {
        return false;
    }
    'outer: while i <= cnt {
        let mut j = i.saturating_sub(context);
        while j < i {
            if flag(s, j) & mark == 0 {
                or_flag(s, j, no_pre_delete);
            }
            or_flag(s, j, mark);
            j += 1;
        }
        loop {
            j = find_next(s, mark, i, cnt, true);
            if cnt < j {
                break 'outer;
            }
            let mut k = find_next(s, mark, j, cnt, false);
            j = adjust_hunk_tail(s, all_mask, i, j);
            if k < j + context {
                while j < k {
                    or_flag(s, j, mark);
                    j += 1;
                }
                i = k;
                continue;
            }
            i = k;
            k = if j + context < cnt + 1 {
                j + context
            } else {
                cnt + 1
            };
            while j < k {
                or_flag(s, j, mark);
                j += 1;
            }
            break;
        }
    }
    true
}

fn make_hunks(s: &mut [SLine], cnt: usize, np: usize, (dense, context): (bool, usize)) -> bool {
    let all_mask = (1u64 << np) - 1;
    let mark = 1u64 << np;
    for l in s.iter_mut().take(cnt + 1) {
        if l.flag & all_mask != 0 || !l.lost.is_empty() {
            l.flag |= mark;
        } else {
            l.flag &= !mark;
        }
    }
    if !dense {
        return give_context(s, cnt, np, context);
    }
    let mut i = 0;
    while i <= cnt {
        while i <= cnt && flag(s, i) & mark == 0 {
            i += 1;
        }
        if cnt < i {
            break;
        }
        let hunk_begin = i;
        let mut j = i + 1;
        while j <= cnt {
            if flag(s, j) & mark == 0 {
                let mut contin = false;
                let mut la = adjust_hunk_tail(s, all_mask, hunk_begin, j);
                la = if la + context < cnt + 1 {
                    la + context
                } else {
                    cnt + 1
                };
                while la != 0 {
                    la -= 1;
                    if j > la {
                        break;
                    }
                    if flag(s, la) & mark != 0 {
                        contin = true;
                        break;
                    }
                }
                if !contin {
                    break;
                }
                j = la;
            }
            j += 1;
        }
        let hunk_end = j;
        let mut same_diff = 0u64;
        let mut has_interesting = false;
        'scan: for l in s.iter().take(hunk_end).skip(i) {
            let this_diff = l.flag & all_mask;
            if this_diff != 0 {
                if same_diff == 0 {
                    same_diff = this_diff;
                } else if same_diff != this_diff {
                    has_interesting = true;
                    break 'scan;
                }
            }
            for ll in &l.lost {
                if same_diff == 0 {
                    same_diff = ll.map;
                } else if same_diff != ll.map {
                    has_interesting = true;
                    break 'scan;
                }
            }
        }
        if !has_interesting && same_diff != all_mask {
            for l in s.iter_mut().take(hunk_end).skip(hunk_begin) {
                l.flag &= !mark;
            }
        }
        i = hunk_end;
    }
    give_context(s, cnt, np, context)
}

fn is_c_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

fn comment_line(line: &[u8]) -> bool {
    line.first()
        .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_' || *b == b'$')
}

fn dump(out: &mut Vec<u8>, s: &[SLine], text: &[&[u8]], np: usize, context: usize) {
    let cnt = text.len();
    let mark = 1u64 << np;
    let no_pre_delete = 2u64 << np;
    let mut lno = 0;
    loop {
        let mut comment: Option<&[u8]> = None;
        while lno <= cnt && flag(s, lno) & mark == 0 {
            if let Some(line) = text.get(lno).map(|l| chomp(l))
                && comment_line(line)
            {
                comment = Some(line);
            }
            lno += 1;
        }
        if cnt < lno {
            break;
        }
        let mut hunk_end = lno + 1;
        while hunk_end <= cnt && flag(s, hunk_end) & mark != 0 {
            hunk_end += 1;
        }
        // rlines is unsigned in git and wraps for a deleted file at -U0
        let mut rlines = (hunk_end - lno) as u64;
        if cnt < hunk_end {
            rlines -= 1;
        }
        let mut null_context = 0;
        if context == 0 {
            null_context = s
                .iter()
                .take(hunk_end)
                .skip(lno)
                .filter(|l| l.flag & (mark - 1) == 0)
                .count();
            rlines = rlines.wrapping_sub(null_context as u64);
        }
        out.extend(std::iter::repeat_n(b'@', np + 1));
        for n in 0..np {
            let lno_at = |i: usize| s.get(i).map_or(0, |l| l.lno(n));
            let (l0, l1) = (lno_at(lno), lno_at(hunk_end));
            let count = (l1 as u64)
                .wrapping_sub(l0 as u64)
                .wrapping_sub(null_context as u64);
            out.extend_from_slice(format!(" -{l0},{count}").as_bytes());
        }
        out.extend_from_slice(format!(" +{},{} ", lno + 1, rlines).as_bytes());
        out.extend(std::iter::repeat_n(b'@', np + 1));
        if let Some(c) = comment {
            let mut end = 0;
            for (i, ch) in c.iter().take(40).enumerate() {
                if !is_c_space(*ch) {
                    end = i;
                }
            }
            if end != 0 {
                out.push(b' ');
            }
            out.extend_from_slice(c.get(..end).unwrap_or_default());
        }
        out.push(b'\n');
        while lno < hunk_end {
            let Some(sl) = s.get(lno) else { break };
            lno += 1;
            if sl.flag & no_pre_delete == 0 {
                for ll in &sl.lost {
                    for j in 0..np {
                        out.push(if ll.map & (1 << j) != 0 { b'-' } else { b' ' });
                    }
                    out.extend_from_slice(&ll.text);
                    out.push(b'\n');
                }
            }
            if cnt < lno {
                break;
            }
            if sl.flag & (mark - 1) == 0 && context == 0 {
                continue;
            }
            for j in 0..np {
                out.push(if sl.flag & (1 << j) != 0 { b'+' } else { b' ' });
            }
            out.extend_from_slice(text.get(lno - 1).map_or(&[][..], |l| chomp(l)));
            out.push(b'\n');
        }
    }
}

fn mode_of(b: Option<&Blob>) -> &str {
    b.map_or("000000", |b| b.mode())
}

fn abbrev(abbreviations: &Abbreviations, full: Option<usize>, b: Option<&Blob>) -> String {
    match (b, full) {
        (Some(b), Some(_)) => b.hash.clone(),
        (None, Some(width)) => "0".repeat(width),
        (Some(b), None) => abbreviations.short_hex(&b.hash),
        (None, None) => abbreviations.short_null(),
    }
}

fn header(
    git: &GitHome,
    (abbreviations, full_index): (&Abbreviations, bool),
    e: &Element,
    dense: bool,
    file_header: bool,
) -> String {
    let full = full_index.then(|| git.repo.algorithm().digest_len() * 2);
    let mut out = String::new();
    let word = if dense {
        "diff --cc "
    } else {
        "diff --combined "
    };
    let _ = writeln!(out, "{word}{}", git.quote_diff_path(e.path.as_bytes()));
    let idx: Vec<String> = (e.parents.iter())
        .map(|(b, _)| abbrev(abbreviations, full, b.as_ref()))
        .collect();
    let _ = writeln!(
        out,
        "index {}..{}",
        idx.join(","),
        abbrev(abbreviations, full, e.result.as_ref())
    );
    let result_mode = mode_of(e.result.as_ref());
    let mode_differs = e
        .parents
        .iter()
        .any(|(b, _)| mode_of(b.as_ref()) != result_mode);
    let deleted = e.result.is_none();
    let mut added = false;
    if mode_differs {
        added = !deleted && e.parents.iter().all(|(_, s)| *s == 'A');
        if added {
            let _ = writeln!(out, "new file mode {result_mode}");
        } else {
            if deleted {
                out.push_str("deleted file ");
            }
            let modes: Vec<&str> = e.parents.iter().map(|(b, _)| mode_of(b.as_ref())).collect();
            let _ = write!(out, "mode {}", modes.join(","));
            if !deleted {
                let _ = write!(out, "..{result_mode}");
            }
            out.push('\n');
        }
    }
    if file_header {
        if added {
            out.push_str("--- /dev/null\n");
        } else {
            let _ = writeln!(
                out,
                "--- {}",
                git.quote_diff_path(format!("a/{}", e.path).as_bytes())
            );
        }
        if deleted {
            out.push_str("+++ /dev/null\n");
        } else {
            let _ = writeln!(
                out,
                "+++ {}",
                git.quote_diff_path(format!("b/{}", e.path).as_bytes())
            );
        }
    }
    out
}

/// The combined patch of one element; `None` when `--cc` leaves nothing of it to show. A work tree file keeps its header.
pub(super) fn patch(
    git: &GitHome,
    e: &Element,
    (dense, context): (bool, usize),
    (full_index, working_tree): (bool, bool),
) -> Result<Option<String>> {
    let np = e.parents.len();
    check_parents(np)?;
    let abbreviations = git.repo.abbreviations(None)?;
    if working_tree && e.result.is_none() {
        return Ok(Some(header(
            git,
            (&abbreviations, full_index),
            e,
            dense,
            true,
        )));
    }
    let bytes = |b: Option<&Blob>| -> Result<Vec<u8>> {
        b.map_or(Ok(Vec::new()), |b| diff::blob_bytes(git, &e.path, b))
    };
    let result = bytes(e.result.as_ref())?;
    let mut parents = Vec::with_capacity(np);
    for (b, _) in &e.parents {
        parents.push(bytes(b.as_ref())?);
    }
    let result_mode = mode_of(e.result.as_ref());
    let mode_differs = e
        .parents
        .iter()
        .any(|(b, _)| mode_of(b.as_ref()) != result_mode);
    if pyn_diff::is_binary(&result) || parents.iter().any(|p| pyn_diff::is_binary(p)) {
        return Ok(Some(format!(
            "{}Binary files differ\n",
            header(git, (&abbreviations, full_index), e, dense, false)
        )));
    }
    let text = lines(&result);
    let cnt = text.len();
    let mut sline: Vec<SLine> = (0..cnt + 2)
        .map(|_| SLine {
            p_lno: vec![0; np],
            ..SLine::default()
        })
        .collect();
    let hashes: Vec<Option<&String>> = (e.parents.iter())
        .map(|(b, _)| b.as_ref().map(|b| &b.hash))
        .collect();
    for (i, parent) in parents.iter().enumerate() {
        let same = (0..i).find(|&j| hashes.get(j) == hashes.get(i));
        match same {
            Some(j) => reuse(&mut sline, cnt, i, j),
            None => combine_one(parent, &result, &mut sline, i, cnt),
        }
    }
    let show_hunks = make_hunks(&mut sline, cnt, np, (dense, context));
    if !show_hunks && !mode_differs && !working_tree {
        return Ok(None);
    }
    let mut out = header(git, (&abbreviations, full_index), e, dense, true).into_bytes();
    dump(&mut out, &sline, &text, np, context);
    Ok(Some(String::from_utf8_lossy(&out).into_owned()))
}

fn check_parents(np: usize) -> Result<()> {
    if np > MAX_PARENTS {
        bail!("a combined diff shows at most {MAX_PARENTS} parents, this merge has {np}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_merge_with_more_parents_than_the_flag_bits_is_refused() {
        assert!(check_parents(MAX_PARENTS).is_ok());
        assert!(check_parents(MAX_PARENTS + 1).is_err());
        assert!(check_parents(64).is_err());
    }

    #[test]
    fn lost_lines_coalesce_by_their_common_subsequence() {
        let mut base = Vec::new();
        coalesce(&mut base, vec![b"a".to_vec(), b"b".to_vec()], 0);
        coalesce(&mut base, vec![b"b".to_vec(), b"c".to_vec()], 1);
        let got: Vec<(&[u8], u64)> = base.iter().map(|l| (l.text.as_slice(), l.map)).collect();
        assert_eq!(got, vec![(&b"a"[..], 1), (&b"b"[..], 3), (&b"c"[..], 2)]);
    }
}
