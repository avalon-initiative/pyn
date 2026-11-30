//! xdiff's patience diff (`xpatience.c`): anchor on the longest run of lines unique to both sides.

use super::{Side, fall_back, mark_changed};
use std::collections::HashMap;

struct Env<'s, 'a> {
    x: &'s mut Side<'a>,
    y: &'s mut Side<'a>,
    ws: &'s pyn_diff::Ws,
}

#[derive(Default)]
struct Entry {
    count1: usize,
    count2: usize,
    line1: usize,
    line2: usize,
}

pub(super) fn diff<'a>(x: &mut Side<'a>, y: &mut Side<'a>, ws: &pyn_diff::Ws) {
    let (n1, n2) = (x.recs.len(), y.recs.len());
    let mut env = Env { x, y, ws };
    patience(&mut env, (1, n1), (1, n2));
}

fn patience(env: &mut Env, (line1, count1): (usize, usize), (line2, count2): (usize, usize)) {
    if count1 == 0 {
        mark_changed(env.y, line2, count2);
        return;
    }
    if count2 == 0 {
        mark_changed(env.x, line1, count1);
        return;
    }
    let (Some(classes1), Some(classes2)) =
        (classes(env.x, line1, count1), classes(env.y, line2, count2))
    else {
        mark_changed(env.x, line1, count1);
        mark_changed(env.y, line2, count2);
        return;
    };
    let mut order: Vec<usize> = Vec::new();
    let mut map: HashMap<usize, Entry> = HashMap::new();
    for (line, &class) in (line1..).zip(classes1) {
        let e = map.entry(class).or_insert_with(|| {
            order.push(class);
            Entry {
                line1: line,
                ..Entry::default()
            }
        });
        e.count1 += 1;
    }
    let mut has_matches = false;
    for (line, class) in (line2..).zip(classes2) {
        if let Some(e) = map.get_mut(class) {
            has_matches = true;
            e.count2 += 1;
            e.line2 = line;
        }
    }
    if !has_matches {
        mark_changed(env.x, line1, count1);
        mark_changed(env.y, line2, count2);
        return;
    }
    let chain = longest_common_sequence(&order, &map);
    if chain.is_empty() {
        fall_back(env.x, env.y, env.ws, (line1, count1), (line2, count2));
    } else {
        walk(env, &chain, (line1, count1), (line2, count2));
    }
}

/// The classes of `count` lines from 1-based `line`.
fn classes<'s>(side: &'s Side, line: usize, count: usize) -> Option<&'s [usize]> {
    let lo = line.checked_sub(1)?;
    side.class.get(lo..lo + count)
}

/// The longest increasing run of unique-in-both lines, as `(line1, line2)` pairs.
fn longest_common_sequence(order: &[usize], map: &HashMap<usize, Entry>) -> Vec<(usize, usize)> {
    let uniques: Vec<(usize, usize)> = order
        .iter()
        .filter_map(|c| map.get(c))
        .filter(|e| e.count1 == 1 && e.count2 == 1)
        .map(|e| (e.line1, e.line2))
        .collect();
    let mut sequence: Vec<usize> = Vec::new();
    let mut previous: Vec<Option<usize>> = Vec::with_capacity(uniques.len());
    for (n, entry) in uniques.iter().enumerate() {
        let slot = sequence.partition_point(|&k| uniques.get(k).is_some_and(|u| u.1 <= entry.1));
        previous.push(slot.checked_sub(1).and_then(|i| sequence.get(i)).copied());
        match sequence.get_mut(slot) {
            Some(s) => *s = n,
            None => sequence.push(n),
        }
    }
    let mut chain = Vec::new();
    let mut at = sequence.last().copied();
    while let Some(&u) = at.and_then(|n| uniques.get(n)) {
        chain.push(u);
        at = at.and_then(|n| previous.get(n).copied().flatten());
    }
    chain.reverse();
    chain
}

fn same(env: &Env, line1: usize, line2: usize) -> bool {
    env.x
        .line_class(line1)
        .is_some_and(|c| env.y.line_class(line2) == Some(c))
}

fn walk(
    env: &mut Env,
    chain: &[(usize, usize)],
    (mut line1, count1): (usize, usize),
    (mut line2, count2): (usize, usize),
) {
    let (end1, end2) = (line1 + count1, line2 + count2);
    let mut at = Some(0);
    loop {
        let (mut next1, mut next2) = at
            .and_then(|i| chain.get(i))
            .copied()
            .unwrap_or((end1, end2));
        if at.is_some() {
            while next1 > line1 && next2 > line2 && same(env, next1 - 1, next2 - 1) {
                next1 -= 1;
                next2 -= 1;
            }
        }
        while line1 < next1 && line2 < next2 && same(env, line1, line2) {
            line1 += 1;
            line2 += 1;
        }
        if next1 > line1 || next2 > line2 {
            patience(
                env,
                (line1, next1.saturating_sub(line1)),
                (line2, next2.saturating_sub(line2)),
            );
        }
        let Some(mut i) = at else { return };
        while let (Some(c), Some(n)) = (chain.get(i), chain.get(i + 1)) {
            if n.0 != c.0 + 1 || n.1 != c.1 + 1 {
                break;
            }
            i += 1;
        }
        let Some(&(last1, last2)) = chain.get(i) else {
            return;
        };
        line1 = last1 + 1;
        line2 = last2 + 1;
        at = (i + 1 < chain.len()).then_some(i + 1);
    }
}
