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
/// And that many of its last answers must not all tell the same: work that is finished piece by piece shows as one number
/// after another too, but then it comes to rest.
const REST: usize = 8;
/// Among more differences than that, nobody looks for the one that changed.
const MANY: usize = 200;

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

fn words_of(diffs: &[Diff]) -> HashSet<Vec<u8>> {
    diffs.iter().flat_map(words).filter(|w| !blank(w)).map(<[u8]>::to_vec).collect()
}

fn blank(word: &[u8]) -> bool {
    word.iter().all(u8::is_ascii_whitespace)
}

/// How many words each of these pages has that the other lacks.
type Balance<'a> = HashMap<&'a [u8], i64>;

fn weigh<'a>(balance: &mut Balance<'a>, d: &'a Diff, times: i64) {
    for (part, n) in [(&d.was, times), (&d.now, -times)] {
        for word in compare::words(part.as_bytes()).into_iter().filter(|w| !blank(w)) {
            *balance.entry(word).or_default() += n;
        }
    }
}

/// How far apart two pages would be, in words, if this were the same in both.
fn without(balance: &Balance, d: &Diff) -> i64 {
    let mut own = Balance::new();
    weigh(&mut own, d, 1);
    own.iter().map(|(w, n)| balance.get(w).map_or(n.abs(), |all| (all - n).abs() - all.abs())).sum()
}

/// Tells the parts that changed from those that only changed places. A part changed when the pages have the same words
/// but for it: with it gone, fewer are gained or lost.
fn apart(diffs: Vec<Diff>) -> (Vec<Diff>, Vec<Diff>) {
    let mut balance = Balance::new();
    diffs.iter().for_each(|d| weigh(&mut balance, d, 1));
    let mut changed: HashSet<usize> = (0..diffs.len()).filter(|i| words(&diffs[*i]).all(blank)).collect();
    let several = diffs.len() <= MANY;
    while balance.values().any(|n| *n != 0) {
        let rest = (0..diffs.len()).filter(|i| !changed.contains(i));
        let gain = rest.map(|i| (without(&balance, &diffs[i]), i)).min().filter(|(gain, _)| *gain < 0 && several);
        let Some((_, i)) = gain else {
            // Nothing alone explains it, so whatever has a word that is gained or lost counts as changed.
            let odd = |d: &Diff| words(d).any(|w| balance.get(w).is_some_and(|n| *n != 0));
            changed.extend((0..diffs.len()).filter(|i| odd(&diffs[*i])));
            break;
        };
        weigh(&mut balance, &diffs[i], -1);
        changed.insert(i);
    }
    let (mut parts, mut moved) = (Vec::new(), Vec::new());
    for (i, d) in diffs.iter().enumerate() {
        if changed.contains(&i) { parts.push(d.clone()) } else { moved.push(d.clone()) }
    }
    (parts, moved)
}

/// Whether a number has a word of its own behind it.
fn named(d: &Diff) -> bool {
    d.habit.as_ref().is_some_and(|(_, shape)| shape.iter().any(u8::is_ascii_alphabetic))
}

/// Whether nothing is written on to a number and no word follows it.
fn bare(d: &Diff) -> bool {
    d.habit.is_some() && !named(d)
}

fn label(d: &Diff) -> &[u8] {
    d.habit.as_ref().map_or(&[], |(label, _)| label)
}

/// The labels of the numbers that are known by nothing but their place in a row of them, as in `Load: 2 5 0`: no word stands
/// between such a one and the one before it, or after it. A row in which only one changed is none.
fn in_rows(diffs: &[Diff]) -> HashSet<&[u8]> {
    let labels: HashSet<&[u8]> = diffs.iter().filter(|d| bare(d)).map(label).collect();
    let mut found = HashSet::new();
    for after in labels.iter().filter(|label| label.ends_with(b"#")) {
        for before in (1..after.len()).filter_map(|n| labels.get(&after[..n])) {
            found.extend([*before, *after]);
        }
    }
    found
}

/// Whether everything stands where it stood, so that a number that is another one now is the same one. When a word is gone
/// in one place and there in another, or a number of a row, things may have changed places. So they have when a long number
/// did that, for rows are known by such, as in `#1042: 2 items`, and small ones meet by chance.
fn in_order(diffs: &[Diff], moved: &[Diff], rows: &HashSet<&[u8]>) -> bool {
    const LONG: usize = 3;
    let of = |part: fn(&Diff) -> &String| -> HashSet<Vec<u8>> {
        let loose =
            diffs.iter().filter(|d| d.habit.is_none() || part(d).len() >= LONG || bare(d) && rows.contains(label(d)));
        loose.flat_map(|d| compare::words(part(d).as_bytes())).filter(|w| !blank(w)).map(<[u8]>::to_vec).collect()
    };
    moved.is_empty() && of(|d| &d.was).is_disjoint(&of(|d| &d.now))
}

/// The numbers that changed between two pages, those first of which it is certain what they go by: when everything stands
/// where it stood, or, whatever else changed places, when a number stands between the same words in both and no other one
/// that changed does.
fn certain(diffs: Vec<Diff>) -> (Vec<Diff>, Vec<Diff>) {
    let (changed, moved) = apart(diffs.clone());
    let (rows, mut named_so) = (in_rows(&diffs), HashMap::<_, usize>::new());
    diffs.iter().for_each(|d| *named_so.entry(&d.habit).or_default() += 1);
    let known = |d: &Diff| d.stays.in_place && !(bare(d) && rows.contains(label(d))) && named_so[&d.habit] == 1;
    let all = in_order(&diffs, &moved, &rows);
    changed.into_iter().filter(|d| d.habit.is_some()).partition(|d| all || known(d))
}

/// The numbers of which it is certain that they go by a name whose number is drawn anew, although many rows share that name
/// and all changed places, as in cards that each say `seen 7 times`. When a page has the same words as before but for its
/// numbers, and tells one number less often, then that one was given up for another. Where every place that told it has one
/// name, and has it still, it was given up there. Rows that change places tell the same numbers as before, and where one of
/// that name does, only some of them are drawn.
fn drawn_anew(diffs: &[Diff]) -> Vec<Diff> {
    let mut balance = Balance::new();
    diffs.iter().for_each(|d| weigh(&mut balance, d, 1));
    let mut names = Balance::new();
    for (word, n) in balance.iter().filter(|(word, _)| !word[0].is_ascii_digit()) {
        *names.entry(compare::singular(word)).or_default() += n;
    }
    if names.values().any(|n| *n != 0) {
        return Vec::new();
    }
    // By what name each word was told, or none when by several, and the names whose numbers are all told less often.
    let mut told: HashMap<&[u8], Option<&Habit>> = HashMap::new();
    let mut drawn: HashMap<&Habit, bool> = HashMap::new();
    for d in diffs {
        for word in compare::words(d.was.as_bytes()) {
            let by = told.entry(word).or_insert(d.habit.as_ref());
            *by = by.filter(|name| Some(*name) == d.habit.as_ref());
        }
        if let Some(name) = &d.habit {
            *drawn.entry(name).or_insert(true) &= balance.get(d.was.as_bytes()).is_some_and(|n| *n > 0);
        }
    }
    let given_up = |d: &&Diff| {
        let one_name = told.get(d.was.as_bytes()).is_some_and(|by| by.is_some());
        d.stays.named && one_name && d.habit.as_ref().is_some_and(|name| drawn[name])
    };
    diffs.iter().filter(given_up).cloned().collect()
}

/// The numbers that changed between the answers of one twin to one question, each by all that it goes by there. `between`
/// holds what any two of them differ in.
///
/// A number goes by the words before it. Where those changed places another one may stand behind them, and 2 may have become
/// 3 for that alone. So what changed is told by two answers in the same order, or by a number that stands between the same
/// words in both. Any other only counts when it is just that, in one place, and has a word of its own behind it: of two
/// icons with a number each nobody knows which it was.
pub fn numbers(between: Vec<Vec<Diff>>) -> Vec<Diff> {
    let (mut known, mut open, mut sure) = (Vec::new(), Vec::new(), HashSet::new());
    let just_so = |d: &Diff| d.habit.as_ref().map(|(_, shape)| (pair(d), shape.clone()));
    for diffs in between {
        let mut places: HashMap<Pair, usize> = HashMap::new();
        diffs.iter().for_each(|d| *places.entry(pair(d)).or_default() += 1);
        let (these, others) = certain(diffs);
        known.extend(these.into_iter().inspect(|d| sure.extend(just_so(d))));
        open.extend(others.into_iter().filter(|d| places[&pair(d)] == 1));
    }
    known.extend(open.into_iter().filter(|d| named(d) && just_so(d).is_some_and(|it| sure.contains(&it))));
    known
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
        let (changed, places) = apart(diffs);
        Unrest { changed, moved: words_of(&places) }
    }

    /// What the first of two answers to one question told otherwise than the original, and the later one does not.
    fn gone(first: &[Diff], later: &[Diff]) -> Self {
        // From the later answer to the first: what only the later one tells otherwise goes the other way round.
        let back = |d: &Diff| Diff { was: d.now.clone(), now: d.was.clone(), ..d.clone() };
        let only_first: Vec<Diff> = first.iter().filter(|d| !later.contains(d)).cloned().collect();
        let only_later = later.iter().filter(|d| !first.contains(d)).map(back);
        let mut unrest = Unrest::of(only_first.iter().cloned().chain(only_later).collect());
        unrest.changed.retain(|d| only_first.contains(d));
        unrest
    }

    /// Within the answers one twin gave to one question, from each to the next. What changed once and for good was work
    /// it still had to finish, so only what came back counts, or went on changing to the end.
    fn within(steps: Vec<Vec<Diff>>) -> Self {
        let mut out = Unrest::default();
        let (mut at_last, resting) = (HashSet::new(), steps.len().saturating_sub(REST));
        let mut often: HashMap<(Option<Habit>, Option<Vec<u8>>), usize> = HashMap::new();
        let mut there: HashSet<Pair> = HashSet::new();
        for (i, step) in steps.into_iter().enumerate() {
            let Unrest { changed, moved } = Unrest::of(step);
            out.moved.extend(moved);
            let named: HashSet<_> = changed.iter().map(|d| (d.habit.clone(), d.code.clone())).collect();
            if i >= resting {
                at_last.extend(named.iter().cloned());
            }
            named.into_iter().for_each(|n| *often.entry(n).or_default() += 1);
            there.extend(changed.iter().map(pair));
            out.changed.extend(changed);
        }
        let goes_on = |d: &Diff| {
            let name = (d.habit.clone(), d.code.clone());
            name != (None, None) && often[&name] >= OFTEN && at_last.contains(&name)
        };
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
    /// What numbers without a label are numbers of, such as commits.
    units: HashSet<String>,
}

impl Moments {
    pub fn learn(&mut self, d: &Diff) {
        match (&d.habit, &d.unit) {
            (Some(habit), _) => drop(self.habits.insert(habit.clone())),
            (None, Some(unit)) => drop(self.units.insert(unit.clone())),
            (None, None) => drop(self.pairs.insert(either(d))),
        }
    }

    pub fn covers(&self, d: &Diff) -> bool {
        match (&d.habit, &d.unit) {
            (Some(habit), _) => self.habits.contains(habit),
            (None, Some(unit)) => self.units.contains(unit),
            (None, None) => self.pairs.contains(&either(d)),
        }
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
        let count = self.to_count(&all(own));
        let (mut changed, places) = apart(count.clone());
        // Another number may stand in the place of one that changed places with it, and that one is not other every time.
        changed.retain(|d| d.habit.is_none());
        changed.extend(drawn_anew(&count));
        changed.extend(certain(count).0);
        let Unrest { changed, moved } = self.unknown(Unrest { changed, moved: words_of(&places) });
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
    let (mut changed, places) = in_two(diffs, known);
    changed.extend(places);
    changed
}

/// The same in two: what changed, and what is there still but in an order that is not known.
fn in_two(diffs: Vec<Diff>, known: impl Fn(&[u8]) -> bool) -> (Vec<Diff>, Vec<Diff>) {
    let (changed, places) = apart(diffs);
    let new = !words_of(&places).iter().all(|w| known(w));
    (changed, if new { places } else { Vec::new() })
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

    /// The same for an answer that nobody may ask for again: what stands in another order there is a way of the
    /// application's when it is one on any of its pages.
    pub fn left_unasked(&self, diffs: Vec<Diff>) -> Vec<Diff> {
        but_for_order(diffs, |w| self.0.values().any(|sway| sway.moved.contains(w)))
    }

    /// The words that such an answer tells in another order, when it differs in nothing else and no page is known to do so.
    pub fn moved_unasked(&self, diffs: &[Diff]) -> HashSet<Vec<u8>> {
        let (changed, places) = in_two(diffs.to_vec(), |w| self.0.values().any(|sway| sway.moved.contains(w)));
        if changed.is_empty() { words_of(&places) } else { HashSet::new() }
    }

    /// The same, with what only changed places told apart.
    pub fn left_apart(&self, target: &str, diffs: &[Diff]) -> Unrest {
        let nothing = Sway::default();
        let sway = self.0.get(&report::kind(target)).unwrap_or(&nothing);
        let (mut changed, mut places) = in_two(sway.to_count(diffs), |w| sway.moved.contains(w));
        changed.retain(|d| !sway.knows(d));
        places.retain(|d| !sway.knows(d));
        Unrest { changed, moved: words_of(&places) }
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
    fn what_changed_is_found_although_its_word_changes_places_elsewhere() {
        let page =
            |icons: [&str; 2], new: u8| format!("<p><i>{} </i><i>{} </i></p><p>{new} new</p>", icons[0], icons[1]);
        let unrest = Unrest::of(between(&page(["star 3", "box 12"], 2), &page(["box 12", "star 3"], 3)).diffs);
        assert_eq!(unrest.changed.iter().map(|d| (&*d.was, &*d.now)).collect::<Vec<_>>(), [("2", "3")]);
        assert_eq!(unrest.moved.len(), 4);
    }

    #[test]
    fn a_number_that_only_stood_in_another_ones_place_is_not_other_every_time() {
        let page = |flipped: bool, stars: u32, cart: u32, online: u32, more: bool| {
            let (a, b) = (format!("<i class=star>* {stars}</i>"), format!("<i class=box># {cart}</i>"));
            let icons = if flipped { format!("{b}{a}") } else { format!("{a}{b}") };
            let guests = if more { format!("<p>guests: {}</p>", online + 1) } else { String::new() };
            format!("<h1>shop 1.0</h1><p>{icons}</p><p>online now: {online}</p>{guests}")
        };
        for (stars, cart, more) in [(2, 3, false), (3, 2, false), (2, 4, true), (4, 7, true)] {
            let page = |flipped, stars, cart, online| page(flipped, stars, cart, online, more);
            let mut sways = Sways::default();
            // The icons changed places just when 2 became 3 below them.
            sways.learn("/", &between(&page(false, stars, cart, 2), &page(true, stars, cart, 3)));
            sways.learn("/", &between(&page(true, stars, cart, 3), &page(false, stars, cart, 2)));
            let left = |now: &str| sways.left("/", between(&page(false, stars, cart, 1), now).diffs).len();
            for bad in
                [page(false, stars, 0, 1), page(false, 8, cart, 1), page(true, stars, 0, 1), page(true, 8, cart, 1)]
            {
                assert!(left(&bad) > 0, "{stars} and {cart}: {bad}");
            }
            // What is other every time is found out by answers in the same order.
            sways.learn("/", &between(&page(false, stars, cart, 5), &page(false, stars, cart, 1)));
            sways.learn("/", &between(&page(true, stars, cart, 5), &page(true, stars, cart, 1)));
            let left = |now: &str| sways.left("/", between(&page(false, stars, cart, 1), now).diffs).len();
            assert_eq!((left(&page(false, stars, cart, 4)), left(&page(true, stars, cart, 4))), (0, 0));
            assert!(left(&page(false, stars, 0, 4)) > 0 && left(&page(false, 8, cart, 4)) > 0);
        }
    }

    #[test]
    fn the_number_of_a_row_that_is_known_by_another_number_is_not_other_every_time() {
        type Row = fn(u32, u32) -> String;
        let rows: [Row; 5] = [
            |id, n| format!("<li>#{id}: {n} new</li>"),
            |id, n| format!("<tr><td>{n}</td><td>of {id}</td></tr>"),
            |id, n| format!("<li><b>{n}</b><br>{id}</li>"),
            |id, n| format!("<li><b>{n}</b> new for <a>#{id}</a></li>"),
            |id, n| format!("<li data-n={n} data-id={id}>row</li>"),
        ];
        for row in rows {
            let page = |flipped: bool, first: u32, below: u32| {
                let (a, b) = (row(1042, first), row(1049, 3));
                let both = if flipped { format!("{b}{a}") } else { format!("{a}{b}") };
                format!("<h1>shop</h1><p>who has what</p><ul>{both}</ul><p>in the cart now: {below} new</p>")
            };
            let mut sways = Sways::default();
            for (a, b) in
                [((false, 2), (true, 3)), ((true, 3), (true, 1)), ((true, 1), (false, 4)), ((false, 4), (false, 2))]
            {
                sways.learn("/", &between(&page(a.0, 2, a.1), &page(b.0, 2, b.1)));
            }
            let left = |first| sways.left("/", between(&page(false, 2, 4), &page(false, first, 1)).diffs).len();
            assert_eq!(left(2), 0, "{}: what is below is other every time", row(1042, 2));
            assert!(left(0) > 0 && left(9) > 0, "{}: and that of a row is not", row(1042, 2));
        }
    }

    #[test]
    fn a_number_that_many_rows_tell_anew_is_known_although_they_change_places() {
        // Rows in another order every time, each with a number of its own that is drawn anew.
        type Row = fn(&str, usize) -> String;
        let rows: [Row; 4] = [
            |name, n| format!("<div><h3>{name}</h3><p>seen {n} times</p></div>"),
            |name, n| format!("<div><h3>{name}</h3><p>seen {n} time{}</p></div>", if n < 30 { "" } else { "s" }),
            |name, n| format!("{{\"name\":\"{name}\",\"seen\":{n}}},"),
            |name, n| format!("<li>{name} came in {n} times</li>"),
        ];
        let names = ["ana", "bob", "eve", "tom", "kim", "joe"];
        let list = |row: Row, turn: usize, what: &str| {
            let one = |i: usize| row(names[(i * [1, 5][turn % 2] + turn) % 6], 1 + (turn * 37 + i * 11) % 90);
            // And a code that is another one every time: known as such from the second answer on.
            let code = format!("{:016x}", (turn as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
            let form = format!("<input name=csrf value={code}>");
            format!("<h1>shop</h1>{form}<p>{what}</p>{}<p>bye now</p>", (0..6).map(one).collect::<String>())
        };
        for row in rows {
            let mut sways = Sways::default();
            (1..8).for_each(|turn| sways.learn("/", &between(&list(row, turn, "open"), &list(row, turn + 1, "open"))));
            let left = |what: &str| sways.left("/", between(&list(row, 20, "open"), &list(row, 33, what)).diffs).len();
            assert_eq!(left("open"), 0, "{}", row("ana", 7));
            assert!(left("closed") > 0, "{}", row("ana", 7));
        }
        // Of rows with a name each only one draws its number anew, and another one stands in its place then.
        let page = |turn: usize, bob: usize| {
            let row = |i: usize| match (i + turn) % 3 {
                0 => format!("<li>ana {} tasks</li>", 10 + turn * 7 % 50),
                1 => format!("<li>bob {bob} tasks</li>"),
                _ => "<li>eve 5 tasks</li>".to_string(),
            };
            format!("<h1>shop</h1><ul>{}</ul>", (0..3).map(row).collect::<String>())
        };
        let mut sways = Sways::default();
        for turn in 1..12 {
            sways.learn("/", &between(&page(turn, 3), &page(turn + 1, 3)));
            sways.learn("/", &between(&page(turn, 3), &page(turn + 3, 3)));
        }
        // For once ana had as many as bob, so that only his place tells another number now.
        let two = |a: &str, b: &str| format!("<h1>shop</h1><ul><li>{a} tasks</li><li>{b} tasks</li></ul>");
        sways.learn("/", &between(&two("bob 3", "ana 3"), &two("ana 9", "bob 3")));
        for turn in 3..6 {
            let left = |bob| sways.left("/", between(&page(turn, 3), &page(turn + 3, bob)).diffs).len();
            assert_eq!(left(3), 0, "what ana has is other every time");
            assert!(left(0) > 0, "and what bob has is not");
        }
        // Three rows with one name for their number, of which one draws it. The others keep theirs, wherever they stand.
        let page = |turn: usize, bob: usize| {
            let row = |i: usize| match (i + turn) % 3 {
                0 => format!("<li>ana came in {} times</li>", 10 + turn * 7 % 50),
                1 => format!("<li>bob came in {bob} times</li>"),
                _ => "<li>eve came in 5 times</li>".to_string(),
            };
            format!("<h1>shop</h1><ul>{}</ul>", (0..3).map(row).collect::<String>())
        };
        let mut sways = Sways::default();
        (1..12).for_each(|turn| sways.learn("/", &between(&page(turn, 3), &page(turn + 1, 3))));
        assert!(!sways.left("/", between(&page(3, 3), &page(6, 0)).diffs).is_empty(), "what bob has is no other");
        // But not when a row went and another one came, for its number was never drawn.
        for row in rows {
            let page = |all: [(&str, usize); 2]| format!("<h1>shop</h1>{}", all.map(|(name, n)| row(name, n)).concat());
            let mut sways = Sways::default();
            sways.learn("/", &between(&page([("ana", 5), ("bob", 7)]), &page([("bob", 7), ("eve", 9)])));
            let bad = between(&page([("ana", 5), ("bob", 7)]), &page([("ana", 0), ("bob", 7)]));
            assert!(!sways.left("/", bad.diffs).is_empty(), "{}", row("ana", 5));
        }
    }

    #[test]
    fn a_page_with_many_numbers_takes_no_longer_for_each_of_them() {
        let page = |turn: usize| {
            let row = |i: usize| {
                let name = (i * 7 + turn * 3001) % 20_000;
                format!(
                    "<li>of {} seen {} times</li>\nLoad: {} {}\n",
                    name % 97,
                    name * turn % 9973,
                    i * turn % 89,
                    turn
                )
            };
            format!("<ul>{}</ul>", (0..20_000).map(row).collect::<String>())
        };
        let own = between(&page(1), &page(2));
        assert!(own.diffs.len() > 40_000, "{}", own.diffs.len());
        let began = std::time::Instant::now();
        Sways::default().learn("/", &own);
        numbers(vec![own.diffs]);
        let soon = if cfg!(debug_assertions) { 20 } else { 2 };
        assert!(began.elapsed().as_secs() < soon, "{:?}", began.elapsed());
    }

    /// What is learned of the numbers in these answers to one question: what each goes by.
    fn learned(pages: &[String]) -> Vec<String> {
        let all = 0..pages.len();
        let two = all.clone().flat_map(|a| all.clone().filter(move |b| a != *b).map(move |b| (a, b)));
        let found = numbers(two.map(|(a, b)| between(&pages[a], &pages[b]).diffs).collect());
        let mut out: Vec<String> = found
            .into_iter()
            .map(|d| d.habit.map(|(l, s)| format!("{} {}", String::from_utf8_lossy(&l), String::from_utf8_lossy(&s))))
            .map(|name| name.unwrap())
            .collect();
        out.sort();
        out.dedup();
        out
    }

    #[test]
    fn a_number_is_known_by_the_words_around_it_and_never_by_its_value() {
        let page =
            |rows: &str, n: u32| format!("<h1>shop</h1><p>{rows}</p><p>online now: {n}</p><p>guests: {}</p>", n + 1);
        let below = ["guests: #", "now: #"];
        // In each of these two rows change places, and by its value 2 became 4 there, or 4 became 2.
        for (one, other) in [
            ("<i>* 2</i><i># 4</i>", "<i># 4</i><i>* 2</i>"),
            ("<li>ana 2</li><li>bob 4</li>", "<li>bob 4</li><li>ana 2</li>"),
            ("<li>new 2</li><li>new 4</li>", "<li>new 4</li><li>new 2</li>"),
            ("<li>* 2 new</li><li># 4 new</li>", "<li># 4 new</li><li>* 2 new</li>"),
            ("2 4", "4 2"),
            ("4 2", "2 4"),
            // Known by a number of their own, or by what stands behind.
            ("<li>#1042: 2 new</li><li>#1049: 4 new</li>", "<li>#1049: 4 new</li><li>#1042: 2 new</li>"),
            (
                "<li>2026-12-11 2 new</li><li>2026-12-12 4 new</li>",
                "<li>2026-12-12 4 new</li><li>2026-12-11 2 new</li>",
            ),
            ("<td>2</td><td>ana</td><td>4</td><td>bob</td>", "<td>4</td><td>bob</td><td>2</td><td>ana</td>"),
            ("<li>2 for #1042</li><li>4 for #1049</li>", "<li>4 for #1049</li><li>2 for #1042</li>"),
            (
                "<li><b>2</b> for <a>1042</a></li><li><b>4</b> for <a>1049</a></li>",
                "<li><b>4</b> for <a>1049</a></li><li><b>2</b> for <a>1042</a></li>",
            ),
            (
                "<li data-n=2 data-id=1042>it</li><li data-n=4 data-id=1049>it</li>",
                "<li data-n=4 data-id=1049>it</li><li data-n=2 data-id=1042>it</li>",
            ),
        ] {
            let told = learned(&[page(one, 2), page(other, 3)]);
            assert!(told.iter().all(|name| below.contains(&name.as_str())), "{one}: {told:?}");
            // And where they stood still the numbers below are known.
            assert_eq!(learned(&[page(one, 2), page(one, 3), page(other, 3)]), below, "{one}");
        }
        // A row went and another one came.
        let list = |rows: &str| format!("<h1>shop</h1><ul>{rows}</ul>");
        for (one, other) in [
            ("<li>ana 5</li><li>bob 7</li>", "<li>bob 7</li><li>eve 9</li>"),
            ("<i>* 5</i><i># 7</i>", "<i># 7</i><i>+ 9</i>"),
            ("5 7", "7 9"),
            ("<li>#1042: 5 new</li><li>#1049: 7 new</li>", "<li>#1049: 7 new</li><li>#1056: 9 new</li>"),
            ("<li>#1042: 5 new</li><li>#1049: 7 new</li>", "<li>#1035: 9 new</li><li>#1042: 5 new</li>"),
        ] {
            assert!(learned(&[list(one), list(other)]).is_empty(), "{one}: {:?}", learned(&[list(one), list(other)]));
        }
        // In a row of numbers of which each is another one every time none has to have changed places.
        assert_eq!(learned(&[list("Load: 2 5 0"), list("Load: 3 7 1")]), ["Load: #", "Load:# #", "Load:## #"]);
        // News come late, from 2 to 3, and the rows are told in the same words. One of them went from 2 to 3 only because the
        // other one stood there.
        let news = |rows: &str, n: u32| format!("<h1>shop</h1><p>{rows}</p><p>{n} new</p>");
        let (one, other) = ("<i>* 2 new</i><i>+ 3 new</i>", "<i>+ 3 new</i><i>* 2 new</i>");
        let told = learned(&[news(one, 2), news(one, 3), news(other, 3)]);
        assert!(!told.is_empty() && !told.iter().any(|name| name.starts_with("shop* ")), "{told:?}");
    }

    #[test]
    fn what_changes_once_and_for_good_is_no_unrest() {
        let told = |pages: &[&str]| Unrest::within(pages.windows(2).map(|two| all(&between(two[0], two[1]))).collect());
        assert!(told(&["<p>none</p>", "<p>none</p>", "<p>done now</p>", "<p>done now</p>"]).is_empty());
        assert_eq!(told(&["<p>up</p>", "<p>down</p>", "<p>up</p>"]).changed.len(), 1);
        assert_eq!(told(&["Sum: 3", "Sum: 9", "Sum: 7", "Sum: 1"]).changed.len(), 3, "it never comes to rest");
        let counting: Vec<&str> = ["Sum: 3", "Sum: 4", "Sum: 5", "Sum: 6"].into_iter().chain(["Sum: 6"; 8]).collect();
        assert!(told(&counting).is_empty(), "it was finished piece by piece, and then stayed");
        assert_eq!(told(&["<b>x y</b>", "<b>y x</b>"]).moved.len(), 2);
    }

    #[test]
    fn what_was_gone_later_is_told_from_what_changed_places() {
        let (was, first) = ("<i>a</i><i>b</i> 2 new", "<i>b</i><i>a</i> 1 new");
        let gone = Unrest::gone(&between(was, first).diffs, &between(was, was).diffs);
        assert_eq!((gone.changed.len(), gone.changed[0].now.as_str(), gone.moved.len()), (1, "1", 2));
    }

    #[test]
    fn a_page_that_is_never_the_same_hides_no_rows_that_broke() {
        let page = |rows: usize, odd: &[usize], broken: usize| {
            let seat = |i| if odd.contains(&i) { "taken" } else { "free" };
            let row =
                |i| format!("<tr><td>free</td><td>{}</td></tr>\n", if i < broken { seat(i) } else { "no database" });
            format!("<h1>Seats</h1>\n{}<p>end</p>\n", (0..rows).map(row).collect::<String>())
        };
        for rows in [60, 100, 300, 3000] {
            let (was, mut sways) = (page(rows, &[10, rows - 10], rows), Sways::default());
            sways.learn("/seats", &between(&was, &page(rows + 1, &[], rows + 1)));
            let left = sways.left("/seats", between(&was, &page(rows + 1, &[], rows / 2)).diffs);
            assert!(left.len() >= rows / 5, "{rows}: {}", left.len());
        }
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
        let count = |n: u32, what: &str| format!("<svg></svg> <b>{n}</b> {what}");
        diffs(&count(58, "Commits"), &count(59, "Commits")).iter().for_each(|d| moments.learn(d));
        let covers = |a: &str, b: &str| diffs(a, b).iter().all(|d| moments.covers(d));
        assert!(covers(&count(101, "Commits"), &count(102, "Commits")), "a number without a label, by what it counts");
        assert!(!covers(&count(58, "Branches"), &count(59, "Branches")));
        assert!(
            !covers("<p>Inbox 3 old</p>", "<p>Inbox 4 old</p>") && !covers("<p>Sold 3 new</p>", "<p>Sold 4 new</p>")
        );
    }
}
