//! Finds what changed between two pages, word by word, in a time that depends on the pages and on nothing else.
//!
//! The shortest way from one long page to another takes a time that grows with their length times all that changed, and a
//! clock that cuts it short finds more changes on a busy server than on an idle one. So only a stretch of at most
//! [`SHORT`] words is compared like that, and [`WORK`] says how much of it there may be. Any other one is cut at what
//! stands exactly once on both sides, in the same order: first at lines, then at tags, then at the parts of a list, then
//! at words. What is left without any such thing in it has nothing in common worth telling, and is one change.

use std::{collections::HashMap, ops::Range};

/// So many words on both sides together are compared the exact way, which takes some milliseconds at most.
const SHORT: usize = 4000;
/// How much of that there is for two pages at most: the square of the words in each stretch, for that is how long it takes
/// where nothing is the same.
const WORK: usize = 300_000_000;
/// So many words that are the same on either side of a change are looked at with it. A row may be said to begin with its
/// first word or with the last one of the row before, and this way it is always the same one.
const AROUND: usize = 50;
/// Where a stretch may be cut, one after the other: behind any of these.
const CUTS: [&[u8]; 4] = [b"\n", b">}", b">},; ", b""];

/// What stands in the place of what: some words of the first page, and of the second.
pub type Change = (Range<usize>, Range<usize>);

/// Everything that changed, in the order of the pages. Between two of them the words are the same.
pub fn changes(a: &[&[u8]], b: &[&[u8]]) -> Vec<Change> {
    within(a, b, WORK)
}

fn within(a: &[&[u8]], b: &[&[u8]], work: usize) -> Vec<Change> {
    let mut pages = Pages { a, b, work, changes: Vec::new() };
    pages.between((0..a.len(), 0..b.len()), 0);
    pages.changes
}

struct Pages<'a> {
    a: &'a [&'a [u8]],
    b: &'a [&'a [u8]],
    work: usize,
    changes: Vec<Change>,
}

impl Pages<'_> {
    fn between(&mut self, all: Change, mut cut: usize) {
        if self.exactly(&all) {
            return;
        }
        let (a, b) = (&self.a[all.0.clone()], &self.b[all.1.clone()]);
        let begin = a.iter().zip(b).take_while(|(p, q)| p == q).count();
        let end = a[begin..].iter().rev().zip(b[begin..].iter().rev()).take_while(|(p, q)| p == q).count();
        let (x, y) = (all.0.start + begin..all.0.end - end, all.1.start + begin..all.1.end - end);
        let (before, behind) = (begin.min(AROUND), end.min(AROUND));
        if self.exactly(&(x.start - before..x.end + behind, y.start - before..y.end + behind)) {
            return;
        }
        while cut < CUTS.len() && !x.is_empty() && !y.is_empty() {
            let same = once_on_both_sides(self.a, self.b, &x, &y, CUTS[cut]);
            if same.is_empty() {
                cut += 1;
                continue;
            }
            let (mut from, mut to) = (x.start, y.start);
            for (p, q) in same {
                self.between((from..p.start, to..q.start), cut);
                (from, to) = (p.end, q.end);
            }
            return self.between((from..x.end, to..y.end), cut);
        }
        if !x.is_empty() || !y.is_empty() {
            self.changes.push((x, y));
        }
    }

    /// Compares a stretch the exact way, if it is short enough and there is time for it.
    fn exactly(&mut self, (x, y): &Change) -> bool {
        let words = x.len() + y.len();
        if words > SHORT || words * words > self.work {
            return false;
        }
        let (a, b) = (&self.a[x.clone()], &self.b[y.clone()]);
        if a == b {
            return true;
        }
        self.work -= words * words;
        // What changed is whatever lies between two stretches that are the same.
        let (mut from, mut to) = (x.start, y.start);
        let ops = similar::capture_diff_slices(similar::Algorithm::Myers, a, b);
        let same = ops.iter().map(|op| op.as_tag_tuple()).filter(|(tag, ..)| *tag == similar::DiffTag::Equal);
        let end = (similar::DiffTag::Equal, a.len()..a.len(), b.len()..b.len());
        for (_, old, new) in same.chain([end]) {
            let change = (from..x.start + old.start, to..y.start + new.start);
            if !change.0.is_empty() || !change.1.is_empty() {
                self.changes.push(change);
            }
            (from, to) = (x.start + old.end, y.start + new.end);
        }
        true
    }
}

/// The parts that stand exactly once on both sides, as many as stand in the same order on both. A part of nothing but
/// blanks says nothing.
fn once_on_both_sides(a: &[&[u8]], b: &[&[u8]], x: &Range<usize>, y: &Range<usize>, cut: &[u8]) -> Vec<Change> {
    /// Where a part stands on either side, and whether it stands there once.
    type Stands = [Option<(Range<usize>, bool)>; 2];
    let mut all: HashMap<&[&[u8]], Stands> = HashMap::new();
    for (side, (words, range)) in [(a, x), (b, y)].into_iter().enumerate() {
        for part in parts(words, range, cut) {
            let stands = &mut all.entry(&words[part.clone()]).or_default()[side];
            *stands = Some((part, stands.is_none()));
        }
    }
    let once = |stands: Stands| match stands {
        [Some((p, true)), Some((q, true))] => Some((p, q)),
        _ => None,
    };
    let told = |part: &&[&[u8]]| part.iter().any(|word| !word.iter().all(u8::is_ascii_whitespace));
    let mut both: Vec<Change> = all.into_iter().filter(|(part, _)| told(part)).filter_map(|(_, s)| once(s)).collect();
    both.sort_unstable_by_key(|(p, _)| p.start);
    in_order(both)
}

fn parts<'a>(words: &'a [&'a [u8]], range: &Range<usize>, cut: &'a [u8]) -> impl Iterator<Item = Range<usize>> + 'a {
    let (mut from, end) = (range.start, range.end);
    std::iter::from_fn(move || {
        let ends = |word: &&[u8]| cut.is_empty() || matches!(word, [one] if cut.contains(one));
        let to = words[from..end].iter().position(ends).map_or(end, |at| from + at + 1);
        let part = from..to;
        from = to;
        (!part.is_empty()).then_some(part)
    })
}

/// The most of these, which stand in the first page's order, that stand in the same order in the second.
fn in_order(both: Vec<Change>) -> Vec<Change> {
    // The last of the shortest row of each length, and what stood before each.
    let (mut rows, mut before): (Vec<usize>, Vec<Option<usize>>) = (Vec::new(), Vec::with_capacity(both.len()));
    for (i, (_, q)) in both.iter().enumerate() {
        let at = rows.partition_point(|last| both[*last].1.start < q.start);
        before.push(at.checked_sub(1).map(|at| rows[at]));
        match rows.get_mut(at) {
            Some(last) => *last = i,
            None => rows.push(i),
        }
    }
    let mut row: Vec<usize> = std::iter::successors(rows.last().copied(), |i| before[*i]).collect();
    row.reverse();
    row.into_iter().map(|i| both[i].clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compare::words;
    use std::time::{Duration, Instant};

    /// The second page, made of the first one and what changed.
    fn made<'a>(a: &[&'a [u8]], b: &[&'a [u8]], changes: &[Change]) -> Vec<&'a [u8]> {
        let (mut out, mut from) = (Vec::new(), 0);
        for (x, y) in changes {
            out.extend(&a[from..x.start]);
            out.extend(&b[y.clone()]);
            from = x.end;
        }
        out.extend(&a[from..]);
        out
    }

    fn board(rows: impl Iterator<Item = usize>, who: &str) -> String {
        let row = |n: usize| {
            format!(
                "<tr class=\"task\">\n  <td>#{n}</td><td><a href=\"/task/{n}?by={who}\">Pack order {}</a></td>\n</tr>\n",
                n * 7
            )
        };
        rows.map(row).collect()
    }

    #[test]
    fn a_row_more_on_a_long_page_is_that_row_and_nothing_else() {
        let without = |gone: [usize; 3]| board((0..3000).filter(move |n| !gone.contains(n)), "ann");
        let (one, other) = (without([5, 1500, 2990]), without([700, 701, 1501]));
        let (a, b) = (words(one.as_bytes()), words(other.as_bytes()));
        assert!(a.len() > 20 * SHORT);
        let changes = changes(&a, &b);
        assert_eq!(made(&a, &b, &changes), b);
        let row = words(board(5..6, "ann").as_bytes()).len();
        assert_eq!(changes.iter().map(|(x, y)| x.len() + y.len()).sum::<usize>(), 4 * row + 6, "{changes:?}");
    }

    #[test]
    fn a_word_that_changed_in_every_row_is_found_in_every_row() {
        let (one, other) = (board(0..3000, "ann"), board(0..3001, "bob"));
        let (a, b) = (words(one.as_bytes()), words(other.as_bytes()));
        let changes = changes(&a, &b);
        assert_eq!(made(&a, &b, &changes), b);
        assert_eq!(changes.len(), 3001);
        assert!(changes[..3000].iter().all(|(x, y)| a[x.clone()] == [b"ann"] && b[y.clone()] == [b"bob"]));
    }

    #[test]
    fn whatever_is_cut_can_be_put_together_again() {
        let mut lot = 1u32;
        let mut draw = |most: u32| {
            lot = lot.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (lot >> 16) % most
        };
        let mut cut = 0;
        for _ in 0..20_000 {
            let mut page = |parts: u32| -> String {
                let count = draw(parts);
                (0..count)
                    .map(|_| ["<b>", "a", " ", "\n", "7,", "}", "c d", "e;"][draw(8) as usize].to_string())
                    .collect()
            };
            let (begin, one, other, end) = (page(20), page(40), page(40), page(20));
            let (one, other) = (format!("{begin}{one}{end}"), format!("{begin}{other}{end}"));
            let (a, b) = (words(one.as_bytes()), words(other.as_bytes()));
            for work in [0, 900, WORK] {
                let changes = within(&a, &b, work);
                assert_eq!(made(&a, &b, &changes), b, "{one:?} {other:?} {work}");
                assert!(changes.iter().all(|(x, y)| !x.is_empty() || !y.is_empty()));
                cut += usize::from(work == 0 && changes.len() > 1);
            }
        }
        assert!(cut > 5000, "{cut}");
    }

    #[test]
    fn pages_without_any_likeness_take_no_time_and_are_told_the_same_every_time() {
        let mut lot = 7u32;
        let mut noise = |count: usize| -> String {
            let word = |_| {
                lot = lot.wrapping_mul(1_103_515_245).wrapping_add(12345);
                ["a ", "b ", "c ", "<", ">", "\n", "1 ", "d "][(lot >> 16) as usize % 8]
            };
            (0..count).map(word).collect()
        };
        for (one, other) in [
            (board(0..5000, "ann"), "<html>\nInternal Error: no database\n</html>".to_string()),
            (noise(200_000), noise(190_000)),
            (board(0..5000, "ann"), noise(200_000)),
            ("x ".repeat(100_000), "y x ".repeat(50_000)),
        ] {
            let (a, b, began) = (words(one.as_bytes()), words(other.as_bytes()), Instant::now());
            let first = changes(&a, &b);
            assert!(began.elapsed() < Duration::from_secs(10), "{:?}", began.elapsed());
            assert_eq!(made(&a, &b, &first), b);
            assert_eq!(changes(&a, &b), first);
        }
    }
}
