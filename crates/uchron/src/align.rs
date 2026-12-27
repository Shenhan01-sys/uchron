//! Finds what changed between two pages, word by word, in a time that depends on the pages and on nothing else.
//!
//! The shortest way from one long page to another takes a time that grows with their length times all that changed, and a
//! clock that cuts it short finds more changes on a busy server than on an idle one. So only a stretch of at most
//! [`SHORT`] words is compared like that, and [`WORK`] says how much of it there may be. Any other one is cut at what both
//! sides have, in the same order: first at lines, then at tags, then at the parts of a list, then at words. What stands
//! once on either side is what a cut is best made at. Where everything stands there often, as in a table of like rows,
//! the lines are what is compared the exact way, or each is held against the one that comes as often before it.

use std::{
    collections::{HashMap, VecDeque},
    ops::Range,
};

/// So many words on both sides together are compared the exact way, which takes some milliseconds at most.
const SHORT: usize = 4000;
/// How much of that there is for two pages at most: the square of the words in each stretch, for that is how long it takes
/// where nothing is the same.
const WORK: usize = 300_000_000;
/// So many words that are the same on either side of a change are looked at with it. A row may be said to begin with its
/// first word or with the last one of the row before, and this way it is always the same one.
const AROUND: usize = 50;
/// How often a stretch is cut again at what stands once on both sides only since the last cut. A page could be made to need
/// that for every line.
const AGAIN: usize = 16;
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
    pages.between((0..a.len(), 0..b.len()), 0, 0);
    pages.changes
}

struct Pages<'a> {
    a: &'a [&'a [u8]],
    b: &'a [&'a [u8]],
    work: usize,
    changes: Vec<Change>,
}

impl Pages<'_> {
    /// Finds what changed in a stretch that may be cut at these, and was `again` and again already.
    fn between(&mut self, all: Change, cut: usize, again: usize) {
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
        if x.is_empty() && y.is_empty() {
            return;
        }
        if cut == CUTS.len() || x.is_empty() || y.is_empty() {
            return self.changes.push((x, y));
        }
        let (old, new) = (parts(self.a, &x, CUTS[cut]), parts(self.b, &y, CUTS[cut]));
        let mut same = if again < AGAIN { self.once(&old, &new) } else { Vec::new() };
        let next = if same.is_empty() { (cut + 1, 0) } else { (cut, again + 1) };
        if same.is_empty() {
            same = self.often(&old, &new);
        }
        let (mut from, mut to) = (x.start, y.start);
        for (p, q) in same.into_iter().chain([(x.end..x.end, y.end..y.end)]) {
            if (from, to) != (p.start, q.start) {
                self.between((from..p.start, to..q.start), next.0, next.1);
            }
            (from, to) = (p.end, q.end);
        }
    }

    /// The parts that stand exactly once on both sides, as many as stand in the same order on both. One of nothing but
    /// blanks says nothing.
    fn once(&self, old: &[Range<usize>], new: &[Range<usize>]) -> Vec<Change> {
        /// Where a part stands on either side, and whether it stands there once.
        type Stands = [Option<(Range<usize>, bool)>; 2];
        let mut all: HashMap<&[&[u8]], Stands> = HashMap::new();
        for (side, (words, parts)) in [(self.a, old), (self.b, new)].into_iter().enumerate() {
            for part in parts {
                let stands = &mut all.entry(&words[part.clone()]).or_default()[side];
                *stands = Some((part.clone(), stands.is_none()));
            }
        }
        let once = |stands: Stands| match stands {
            [Some((p, true)), Some((q, true))] => Some((p, q)),
            _ => None,
        };
        let told = |part: &&[&[u8]]| part.iter().any(|word| !word.iter().all(u8::is_ascii_whitespace));
        in_order(all.into_iter().filter(|(part, _)| told(part)).filter_map(|(_, stands)| once(stands)).collect())
    }

    /// The parts that both sides have, however often: the exact way when there is time for that, or else the first of its
    /// kind for the first, the second for the second, as many as stand in the same order.
    fn often(&mut self, old: &[Range<usize>], new: &[Range<usize>]) -> Vec<Change> {
        let words = |words: &'_ [&'_ [u8]], parts: &[Range<usize>]| -> Vec<Vec<u8>> {
            parts.iter().map(|part| words[part.clone()].concat()).collect()
        };
        let (a, b, all) = (words(self.a, old), words(self.b, new), old.len() + new.len());
        if all * all <= self.work / 4 {
            self.work -= all * all;
            let ops = similar::capture_diff_slices(similar::Algorithm::Myers, &a, &b);
            let same = ops.iter().map(|op| op.as_tag_tuple()).filter(|(tag, ..)| *tag == similar::DiffTag::Equal);
            return same.flat_map(|(_, x, y)| old[x].iter().cloned().zip(new[y].iter().cloned())).collect();
        }
        let (mut there, mut both): (HashMap<&[u8], VecDeque<usize>>, _) = (HashMap::new(), Vec::new());
        a.iter().enumerate().for_each(|(i, part)| there.entry(part).or_default().push_back(i));
        for (part, stands) in b.iter().zip(new) {
            let first = there.get_mut(part.as_slice()).and_then(VecDeque::pop_front);
            both.extend(first.map(|i| (old[i].clone(), stands.clone())));
        }
        in_order(both)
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

/// A stretch in parts, of which each ends with one of these.
fn parts(words: &[&[u8]], range: &Range<usize>, cut: &[u8]) -> Vec<Range<usize>> {
    let ends = |i: &usize| cut.is_empty() || matches!(words[*i], [one] if cut.contains(one));
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut from = range.start;
    for end in range.clone().filter(ends) {
        out.push(from..end + 1);
        from = end + 1;
    }
    out.extend((from < range.end).then_some(from..range.end));
    out
}

/// The most of these that stand in the same order on both sides.
fn in_order(mut both: Vec<Change>) -> Vec<Change> {
    both.sort_unstable_by_key(|(p, _)| p.start);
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

    /// So much smaller are the largest pages in a build for tests, which takes twenty times as long.
    const SMALLER: usize = if cfg!(debug_assertions) { 10 } else { 1 };
    const SOON: Duration = Duration::from_secs(if cfg!(debug_assertions) { 30 } else { 5 });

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
    fn a_table_of_like_rows_is_cut_at_its_rows_however_many_there_are() {
        let table = |rows: usize, odd: &[usize]| -> String {
            let row =
                |i| format!("<tr><td>free</td><td>{}</td></tr>\n", if odd.contains(&i) { "taken" } else { "free" });
            format!("<h1>Seats</h1>\n{}<p>end</p>\n", (0..rows).map(row).collect::<String>())
        };
        for rows in [100, 1000, 3000, 30_000] {
            let (one, other) = (table(rows, &[]), table(rows + 1, &[10, rows - 10]));
            let (a, b, began) = (words(one.as_bytes()), words(other.as_bytes()), Instant::now());
            let changes = changes(&a, &b);
            assert!(began.elapsed() < SOON, "{:?}", began.elapsed());
            assert_eq!(made(&a, &b, &changes), b);
            assert!(changes.len() <= 4, "{rows}: {}", changes.len());
            let row = words(table(1, &[]).as_bytes()).len();
            assert!(changes.iter().all(|(x, y)| x.len().max(y.len()) <= row), "{rows}: {changes:?}");
        }
    }

    #[test]
    fn a_page_made_to_be_cut_for_every_line_does_not_go_as_deep_as_it_would_like() {
        // Every line but one stands twice, and which one stands once is known only when the one before is cut out.
        let nested = |odd: &str| -> String {
            (0..20_000).rev().map(|i| format!("{odd}\nu{}\nu{i}\n", i + 1)).chain(["u0\n".into()]).collect()
        };
        let (one, other) = (nested("p"), nested("q"));
        let small = std::thread::Builder::new().stack_size(2 << 20); // as the gate's own threads have
        let took = small.spawn(move || {
            let (a, b, began) = (words(one.as_bytes()), words(other.as_bytes()), Instant::now());
            assert_eq!(made(&a, &b, &changes(&a, &b)), b);
            began.elapsed()
        });
        let took = took.unwrap().join().unwrap();
        assert!(took < SOON, "{took:?}");
    }

    #[test]
    fn whatever_is_cut_can_be_put_together_again() {
        let mut lot = 1u32;
        let mut draw = |most: u32| {
            lot = lot.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (lot >> 16) % most
        };
        let mut cut = 0;
        for _ in 0..4000 {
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
        assert!(cut > 1000, "{cut}");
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
            (board(0..5000 / SMALLER, "ann"), "<html>\nInternal Error: no database\n</html>".to_string()),
            (noise(200_000 / SMALLER), noise(190_000 / SMALLER)),
            (board(0..5000 / SMALLER, "ann"), noise(200_000 / SMALLER)),
            ("x ".repeat(100_000 / SMALLER), "y x ".repeat(50_000 / SMALLER)),
        ] {
            let (a, b, began) = (words(one.as_bytes()), words(other.as_bytes()), Instant::now());
            let first = changes(&a, &b);
            assert!(began.elapsed() < SOON, "{:?}", began.elapsed());
            assert_eq!(made(&a, &b, &first), b);
            assert_eq!(changes(&a, &b), first);
        }
    }
}
