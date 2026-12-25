//! The ways of an application: what it tells now like this and then like that, patched or not. A page tells how long it
//! took, puts its parts in another order, draws a code anew, or shows the latest news a moment later.
//!
//! What only changed places is found by counting: between two pages that hold the same words, no word is gained or
//! lost. Everything else is known by where it stands: a value by its label, a code by its name, and a part of a page by
//! what stood in its place. A value is never known by itself: that a page tells a lucky number, which was 4 once, says
//! nothing of the 4 behind another word.

use crate::{
    compare::{self, Diff, Habit, Outcome},
    report,
};
use std::collections::{HashMap, HashSet};

/// How often one twin's own answers must differ in a value before that is not taken for work it had to finish.
pub const OFTEN: usize = 3;

pub type Pair = (String, String);

pub fn pair(d: &Diff) -> Pair {
    (d.was.clone(), d.now.clone())
}

/// The same two parts, whichever of them was first.
fn either(d: &Diff) -> Pair {
    let (was, now) = pair(d);
    if was <= now { (was, now) } else { (now, was) }
}

fn words(d: &Diff) -> impl Iterator<Item = &[u8]> {
    [&d.was, &d.now].into_iter().flat_map(|part| compare::words(part.as_bytes()))
}

fn blank(word: &[u8]) -> bool {
    word.iter().all(u8::is_ascii_whitespace)
}

/// Whether nothing of this was gained or lost, going by the words that were.
fn only_moved(d: &Diff, count: &HashSet<Vec<u8>>) -> bool {
    words(d).any(|w| !blank(w)) && !words(d).any(|w| count.contains(w))
}

/// How many more of each word one page has than the other.
fn balance(diffs: &[Diff]) -> HashMap<&[u8], i64> {
    let mut count: HashMap<&[u8], i64> = HashMap::new();
    for d in diffs {
        for (part, n) in [(&d.was, 1), (&d.now, -1)] {
            for word in compare::words(part.as_bytes()) {
                *count.entry(word).or_default() += n;
            }
        }
    }
    count.retain(|word, n| *n != 0 && !blank(word));
    count
}

/// Everything two answers differ in, the codes too.
pub fn all(own: &Outcome) -> Vec<Diff> {
    own.diffs.iter().cloned().chain(own.codes.iter().map(Diff::of_code)).collect()
}

/// What differs, told apart: parts that changed, and words that only changed places.
#[derive(Default, Clone, Debug)]
pub struct Unrest {
    pub changed: Vec<Diff>,
    pub moved: HashSet<Vec<u8>>,
}

impl Unrest {
    /// Between two whole pages.
    pub fn of(diffs: Vec<Diff>) -> Self {
        let mut out = Unrest::default();
        let count: HashSet<Vec<u8>> = balance(&diffs).into_keys().map(<[u8]>::to_vec).collect();
        for d in diffs {
            if only_moved(&d, &count) {
                out.moved.extend(words(&d).filter(|w| !blank(w)).map(<[u8]>::to_vec));
            } else {
                out.changed.push(d);
            }
        }
        out
    }

    /// What the first of two answers to one question told otherwise than the original, and the later one does not.
    fn gone(first: &[Diff], later: &[Diff]) -> Self {
        let (one, two) = (balance(first), balance(later));
        let mut out = Unrest::default();
        for d in first.iter().filter(|d| !later.contains(d)) {
            if words(d).any(|w| !blank(w)) && words(d).all(|w| one.get(w) == two.get(w)) {
                out.moved.extend(words(d).filter(|w| !blank(w)).map(<[u8]>::to_vec));
            } else {
                out.changed.push(d.clone());
            }
        }
        out
    }

    /// Within the answers one twin gave to one question, from each to the next. What changed once and for good was work
    /// it still had to finish, so only what came back counts, or went on changing.
    fn within(steps: Vec<Vec<Diff>>) -> Self {
        let mut out = Unrest::default();
        let mut often: HashMap<(Option<Habit>, Option<Vec<u8>>), usize> = HashMap::new();
        let mut there: HashSet<Pair> = HashSet::new();
        for step in steps {
            let Unrest { changed, moved } = Unrest::of(step);
            out.moved.extend(moved);
            let named: HashSet<_> = changed.iter().map(|d| (d.habit.clone(), d.code.clone())).collect();
            named.into_iter().for_each(|n| *often.entry(n).or_default() += 1);
            there.extend(changed.iter().map(pair));
            out.changed.extend(changed);
        }
        let goes_on =
            |d: &Diff| (d.habit.is_some() || d.code.is_some()) && often[&(d.habit.clone(), d.code.clone())] >= OFTEN;
        let mut told = HashSet::new();
        out.changed
            .retain(|d| (goes_on(d) || there.contains(&(d.now.clone(), d.was.clone()))) && told.insert(either(d)));
        out
    }

    pub fn is_empty(&self) -> bool {
        self.changed.is_empty() && self.moved.is_empty()
    }
}

/// What unpatched twins told a moment earlier or later than the machine: parts of a page that were there or not, and
/// values, by their labels. An application shows the same news on many kinds of page, so these are known for all.
#[derive(Default)]
pub struct Moments {
    pairs: HashSet<Pair>,
    habits: HashSet<Habit>,
}

impl Moments {
    pub fn learn(&mut self, d: &Diff) {
        match &d.habit {
            Some(habit) => drop(self.habits.insert(habit.clone())),
            None => drop(self.pairs.insert(either(d))),
        }
    }

    pub fn covers(&self, d: &Diff) -> bool {
        d.habit.as_ref().map_or_else(|| self.pairs.contains(&either(d)), |h| self.habits.contains(h))
    }
}

/// What differs between an unpatched machine's own answers to one question, asked again and again.
#[derive(Default, Clone)]
struct Sway {
    /// Words that changed places.
    moved: HashSet<Vec<u8>>,
    /// Parts that took each other's place, although not every word was still there.
    pairs: HashSet<Pair>,
    habits: HashSet<Habit>,
    codes: HashSet<Vec<u8>>,
}

impl Sway {
    fn learn(&mut self, own: &Outcome) {
        let Unrest { changed, moved } = self.unknown(Unrest::of(self.to_count(&all(own))));
        self.moved.extend(moved);
        for d in changed {
            match (d.code.clone(), d.habit.clone()) {
                (Some(label), _) => drop(self.codes.insert(label)),
                (None, Some(habit)) => drop(self.habits.insert(habit)),
                (None, None) => drop(self.pairs.insert(either(&d))),
            }
        }
    }

    /// What is left when the values and parts are gone that are known to be others every time. Only then is it counted
    /// which words were gained or lost: a value drawn anew may be a word that also changed places. Those that do so stay
    /// in the count.
    fn to_count(&self, diffs: &[Diff]) -> Vec<Diff> {
        let moves = |d: &Diff| words(d).all(|w| blank(w) || self.moved.contains(w));
        diffs.iter().filter(|d| !self.knows(d) || moves(d)).cloned().collect()
    }

    fn unknown(&self, mut unrest: Unrest) -> Unrest {
        unrest.changed.retain(|d| !self.knows(d));
        unrest.moved.retain(|w| !self.moved.contains(w));
        unrest
    }

    fn knows(&self, d: &Diff) -> bool {
        match (&d.code, &d.habit) {
            (Some(label), _) => self.codes.contains(label),
            (None, Some(habit)) => self.habits.contains(habit),
            (None, None) => self.pairs.contains(&either(d)),
        }
    }
}

/// The differences between two whole pages without those words that only changed places and are known to do so.
pub fn but_for_order(diffs: Vec<Diff>, known: impl Fn(&[u8]) -> bool) -> Vec<Diff> {
    let count: HashSet<Vec<u8>> = balance(&diffs).into_keys().map(<[u8]>::to_vec).collect();
    let its_way = |d: &Diff| only_moved(d, &count) && words(d).all(|w| blank(w) || known(w));
    diffs.into_iter().filter(|d| !its_way(d)).collect()
}

/// The same for each kind of page.
#[derive(Default, Clone)]
pub struct Sways(HashMap<String, Sway>);

impl Sways {
    pub fn learn(&mut self, target: &str, own: &Outcome) {
        self.0.entry(report::kind(target)).or_default().learn(own);
    }

    /// What of the differences between two whole pages is none of the application's ways.
    pub fn left(&self, target: &str, diffs: Vec<Diff>) -> Vec<Diff> {
        let Some(sway) = self.0.get(&report::kind(target)) else { return diffs };
        let mut left = but_for_order(sway.to_count(&diffs), |w| sway.moved.contains(w));
        left.retain(|d| !sway.knows(d));
        left
    }

    /// What of an answer that was gone later is none of its ways.
    pub fn left_of_gone(&self, target: &str, first: &[Diff], later: &[Diff]) -> Unrest {
        let nothing = Sway::default();
        let sway = self.0.get(&report::kind(target)).unwrap_or(&nothing);
        sway.unknown(Unrest::gone(&sway.to_count(first), &sway.to_count(later)))
    }

    /// The same of what differed from each of a twin's answers to the next.
    pub fn left_within(&self, target: &str, steps: &[Vec<Diff>]) -> Unrest {
        let nothing = Sway::default();
        let sway = self.0.get(&report::kind(target)).unwrap_or(&nothing);
        sway.unknown(Unrest::within(steps.iter().map(|step| sway.to_count(step)).collect()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compare::Window;

    fn between(a: &str, b: &str) -> Outcome {
        compare::bytes(a.as_bytes(), b.as_bytes(), &Window::default())
    }

    /// People in some order, one number that is drawn anew for every answer, and who is to do it.
    fn page(order: [&str; 3], lucky: u32, open: u8, who: &str) -> String {
        let list: String = order.iter().map(|name| format!("<li>{name} smith</li>")).collect();
        format!("<ul>{list}</ul><p>Lucky number: <b>{lucky}</b></p><p>Open: {open} tasks</p><p>For {who}</p>")
    }

    #[test]
    fn what_an_unpatched_machine_shows_is_its_way_and_nothing_else_is() {
        let mut sways = Sways::default();
        let orders = [["ana", "bob", "eve"], ["bob", "ana", "eve"], ["eve", "ana", "bob"], ["ana", "eve", "bob"]];
        for (i, two) in orders.windows(2).enumerate() {
            let own = between(&page(two[0], 3 + i as u32, 3, "ana"), &page(two[1], 4 + i as u32, 3, "ana"));
            sways.learn("/a/1", &own);
        }
        let was = page(orders[0], 3, 3, "ana");
        let left = |now: String| sways.left("/a/2", between(&was, &now).diffs);
        assert!(
            left(page(["eve", "bob", "ana"], 4, 3, "ana")).is_empty(),
            "an order nobody saw yet, of the same people"
        );
        let wrong = left(page(["bob", "ana", "eve"], 9, 4, "ana"));
        assert_eq!(wrong.iter().map(|d| d.now.as_str()).collect::<Vec<_>>(), ["4"], "the lucky number was 4 once");
        assert!(!left(page(["bob", "ana", "eve"], 9, 3, "bob")).is_empty(), "bob is one of those who change places");
        assert_eq!(
            sways.left("/b", between(&was, &page(orders[1], 3, 3, "ana")).diffs).len(),
            2,
            "another kind of page"
        );
    }

    #[test]
    fn what_changes_once_and_for_good_is_no_unrest() {
        let told = |pages: &[&str]| Unrest::within(pages.windows(2).map(|two| all(&between(two[0], two[1]))).collect());
        assert!(told(&["<p>none</p>", "<p>none</p>", "<p>done now</p>", "<p>done now</p>"]).is_empty());
        assert_eq!(told(&["<p>up</p>", "<p>down</p>", "<p>up</p>"]).changed.len(), 1);
        assert_eq!(told(&["Sum: 3", "Sum: 9", "Sum: 7", "Sum: 1"]).changed.len(), 3, "it never comes to rest");
        assert_eq!(told(&["<b>x y</b>", "<b>y x</b>"]).moved.len(), 2);
    }

    #[test]
    fn what_was_gone_later_is_told_from_what_changed_places() {
        let (was, first) = ("<i>a</i><i>b</i> 2 new", "<i>b</i><i>a</i> 1 new");
        let gone = Unrest::gone(&between(was, first).diffs, &between(was, was).diffs);
        assert_eq!((gone.changed.len(), gone.changed[0].now.as_str(), gone.moved.len()), (1, "1", 2));
    }

    #[test]
    fn news_that_come_a_moment_later_are_known_on_every_page_but_not_another_number() {
        let diffs = |a: &str, b: &str| between(a, b).diffs;
        let mut moments = Moments::default();
        diffs("<b class=\"dot tw-hidden\">x</b>", "<b class=\"dot\">x</b>").iter().for_each(|d| moments.learn(d));
        diffs("<p>Inbox 3 new</p>", "<p>Inbox 4 new</p>").iter().for_each(|d| moments.learn(d));
        let covers = |a: &str, b: &str| diffs(a, b).iter().all(|d| moments.covers(d));
        assert!(covers("<i class=\"dot\">y</i>", "<i class=\"dot tw-hidden\">y</i>"), "the other way round");
        assert!(covers("<p>Inbox 7 new</p>", "<p>Inbox 9 new</p>"));
        assert!(
            !covers("<p>Inbox 3 old</p>", "<p>Inbox 4 old</p>") && !covers("<p>Sold 3 new</p>", "<p>Sold 4 new</p>")
        );
    }
}
