//! The verdict on a patched twin, whose answers are held against two histories: the one that happened, and, when the
//! operator says which requests were the attack, the one in which the attack never came.
//!
//! The patched twin got the attack like the machine did. A good patch makes its answers those of the history without
//! the attack; an empty one leaves them those of the history that happened. What it tells beyond both is the patch's
//! own doing, and somebody has to expect it.

use crate::{
    compare::Diff,
    record::{Fate, Record},
    rules::Rule,
    twin::{Change, marks},
};
use std::collections::{BTreeMap, BTreeSet};

/// A request of the attack, as the machine got it.
pub struct Blow {
    pub target: String,
    pub marks: Vec<String>,
    /// What the machine answered, when that is known.
    pub status: Option<u16>,
}

impl Blow {
    pub fn of(r: &Record) -> Self {
        let status = (r.fate != Fate::Unknown).then_some(r.response.status);
        Blow { target: r.request.target.clone(), marks: marks(&r.request), status }
    }

    /// Whether a patched machine has to answer it otherwise: not when the machine itself said no, and not when nobody
    /// knows what it said.
    fn landed(&self) -> bool {
        self.status.is_some_and(|s| !(400..500).contains(&s))
    }
}

/// The history in which the attack never came: what it tells otherwise than the machine did, and the requests of the
/// attack that it was spared.
pub struct Without<'a> {
    pub changed: &'a BTreeMap<u64, Change>,
    pub spared: &'a BTreeMap<u64, Blow>,
    /// Where the patched twin told something else than the machine too: how its answer differs from the one in here.
    pub apart: BTreeMap<u64, Vec<Diff>>,
}

#[derive(Default)]
pub struct Judged {
    /// Everything that speaks against the patch, in words. Empty for a patch that may go in.
    pub against: Vec<String>,
    /// What the patch changed and nobody expects, and what somebody does.
    pub unexpected: BTreeMap<u64, Change>,
    pub expected: BTreeMap<u64, Change>,
    /// The attack's requests, and those of them the patched twin answered otherwise, with what became of the answer.
    pub attack: Vec<u64>,
    pub fended: BTreeMap<u64, Change>,
    /// Those that were turned away as it was, or whose answer nobody knows, and that got no other now: they tell nothing.
    pub silent: Vec<u64>,
    /// Those of the fended that still got most of what they got then: somebody has to look whether that is a no.
    pub unsure: Vec<u64>,
    /// The answers that differ because the attack never happened.
    pub undone: Vec<u64>,
    /// Where the attack's work still shows, and what differs there from the history without it.
    pub shows: Vec<u64>,
    pub still: BTreeMap<u64, Vec<Diff>>,
}

/// Requests, by their numbers, as somebody says them.
pub fn numbers<'a>(all: impl IntoIterator<Item = &'a u64>) -> String {
    let all: Vec<String> = all.into_iter().map(u64::to_string).collect();
    match all.len() {
        0 => "no request".into(),
        1 => format!("request {}", all[0]),
        n @ 2..6 => format!("requests {} and {}", all[..n - 1].join(", "), all[n - 1]),
        n => format!("requests {} and {} more", all[..5].join(", "), n - 5),
    }
}

pub fn judge(
    candidate: &BTreeMap<u64, Change>,
    without: Option<Without>,
    attack: &[(String, Rule)],
    accept: &[Rule],
) -> Judged {
    let mut j = Judged::default();
    let accepts = |no: u64, c: &Change, d: &Diff| accept.iter().any(|r| r.covers(no, &c.target, &c.marks, d));
    let nothing = BTreeMap::new();
    let (clean, spared, apart) = match without {
        Some(w) => (w.changed, Some(w.spared), w.apart),
        None => (&nothing, None, BTreeMap::new()),
    };
    // One that was spared nothing went through something else that is not the patch, such as a mere restart. That it may
    // tell more than the patched one, or fail somebody, is not held against the patch.
    let attacked = spared.is_some_and(|s| !s.is_empty()) || !attack.is_empty();
    if let Some(spared) = spared {
        j.attack = spared.keys().copied().collect();
        // A new version number at the bottom of the page is no answer to an attack.
        let of_any_page = |d: &Diff| accept.iter().any(|r| r.about_content() && r.covers(0, "", &[], d));
        for no in &j.attack {
            if let Some(c) = candidate.get(no)
                && let diffs = c.diffs.iter().filter(|d| !of_any_page(d)).cloned().collect::<Vec<Diff>>()
                && !diffs.is_empty()
            {
                j.fended.insert(*no, Change { diffs, ..c.clone() });
            }
        }
        j.silent =
            spared.iter().filter(|(no, b)| !b.landed() && !j.fended.contains_key(no)).map(|(no, _)| *no).collect();
        // Somebody who names a request of the attack in --accept as well says that its answer tells nothing.
        let excused = |no: &u64, b: &Blow| accept.iter().any(|r| r.names(*no, &b.target, &b.marks));
        let mut open: BTreeSet<u64> = BTreeSet::new();
        for (word, rule) in attack {
            let mut named = spared.iter().filter(|(no, b)| rule.names(**no, &b.target, &b.marks)).peekable();
            if named.peek().is_none() {
                j.against.push(format!("no request came that --attack {word} names"));
            }
            let still = named.filter(|(no, b)| b.landed() && !j.fended.contains_key(no) && !excused(no, b));
            open.extend(still.map(|(no, _)| *no));
        }
        if !open.is_empty() {
            let some = if j.fended.is_empty() { "" } else { ". Those that did no harm do not belong in --attack" };
            let open = numbers(&open);
            j.against.push(format!("the attack is answered as it was then, so the hole is still open: {open}{some}"));
        }
        // An application tells many a thing now one way and then another, and not all of that can be found out.
        let unsure =
            |(no, c): &(&u64, &Change)| c.alike && spared.get(*no).is_some_and(|b| b.landed() && !excused(no, b));
        j.unsure = j.fended.iter().filter(unsure).map(|(no, _)| *no).collect();
        if !j.unsure.is_empty() {
            let all: Vec<String> = j.unsure.iter().map(u64::to_string).collect();
            let (them, all) = (numbers(&j.unsure), all.join(","));
            j.against.push(format!(
                "the attack still gets most of what it got then: {them}. Look whether that is a no, and if it is, add \
                 --accept {all}"
            ));
        }
        if open.is_empty() && !spared.is_empty() && j.fended.is_empty() && clean.is_empty() {
            let all = numbers(spared.keys());
            j.against
                .push(format!("no answer shows whether the attack still works: not that to {all}, and no later one"));
        }
    }
    let mut lost = Vec::new();
    let named = |no: &u64, c: &Change| accept.iter().any(|r| r.names(*no, &c.target, &c.marks));
    for (no, c) in candidate.iter().filter(|(no, _)| spared.is_none_or(|s| !s.contains_key(no))) {
        let mut own = c.diffs.clone();
        if let Some(w) = clean.get(no) {
            // Told of the attack as the machine did, where the history without it tells something else.
            let still: Vec<Diff>;
            let mut shows = false;
            match apart.get(no) {
                Some(apart) => {
                    let of_the_attack = |d: &Diff| w.diffs.iter().any(|c| c.was == d.now && c.now == d.was);
                    j.still.insert(*no, apart.clone());
                    (still, own) = apart.iter().cloned().partition(of_the_attack);
                    shows |= !still.is_empty();
                }
                None => {
                    shows |= w.diffs.iter().any(|d| !own.contains(d));
                    own.retain(|d| !w.diffs.contains(d));
                }
            }
            match shows {
                true if !attacked || named(no, c) => {}
                true => j.shows.push(*no),
                false => {
                    j.undone.push(*no);
                    // Somebody honest got an answer then and an error now: their work may have stood on the intruder's.
                    if attacked && c.status.0 < 400 && c.status.1 >= 400 && own.is_empty() && !named(no, c) {
                        lost.push(*no);
                    }
                }
            }
        }
        let (fine, not): (Vec<Diff>, Vec<Diff>) = own.into_iter().partition(|d| accepts(*no, c, d));
        for (diffs, into) in [(fine, &mut j.expected), (not, &mut j.unexpected)] {
            if !diffs.is_empty() {
                into.insert(*no, Change { diffs, ..c.clone() });
            }
        }
    }
    let silent = clean.iter().filter(|(no, w)| attacked && !candidate.contains_key(no) && !named(no, w));
    j.shows.extend(silent.map(|(no, _)| *no));
    j.shows.sort();
    if !j.shows.is_empty() {
        j.against.push(format!("the attack's work still shows in {}", numbers(&j.shows)));
    }
    if !j.unexpected.is_empty() {
        let n = j.unexpected.len();
        let answers = if n == 1 { "an answer".into() } else { format!("{n} answers") };
        j.against.push(format!("the patch changed {answers} that nobody expects: {}", numbers(j.unexpected.keys())));
    }
    if !lost.is_empty() {
        j.against.push(format!("without the attack, {} of honest visitors would have failed", numbers(&lost)));
    }
    let given = |c: &Change| c.question.is_none() && c.diffs.iter().any(counted_address);
    let moved: BTreeMap<u64, &Change> =
        clean.iter().filter(|(no, w)| attacked && given(w) && !named(no, w)).map(|(no, w)| (*no, w)).collect();
    if !moved.is_empty() {
        let pairs = moved.values().filter_map(|w| w.diffs.iter().find(|d| counted_address(d)));
        let pairs: Vec<String> = pairs.take(3).map(|d| format!("{} is {}", d.was, d.now)).collect();
        j.against.push(format!(
            "the attack took a number, and all that came after it moved up: {} would have been sent elsewhere ({}{}), and \
             whoever comes back to the old place finds somebody else's. If that does no harm, --accept it by its number",
            numbers(moved.keys()),
            pairs.join(", "),
            if moved.len() > pairs.len() { ", ..." } else { "" }
        ));
    }
    j
}

/// Whether an answer leads to one number where the other leads to another one: `/order/12` and `/order/11`, `id=12`, or
/// `"orderId": 12`.
fn counted_address(d: &Diff) -> bool {
    let Some((label, _)) = d.habit.as_ref().filter(|(label, shape)| shape == b"#" && !label.contains(&b'#')) else {
        return false;
    };
    let label = String::from_utf8_lossy(label);
    let key = label.trim_end_matches('"').trim_end().strip_suffix(':').and_then(|l| l.trim_end().strip_suffix('"'));
    // Not `paid`, and not `valid`.
    let names = |key: &str| match key.strip_suffix("id") {
        Some(of) => !of.ends_with(|c: char| c.is_ascii_alphanumeric()),
        None => ["Id", "ID", "number", "Number"].iter().any(|name| key.ends_with(name)),
    };
    // `Max-Age=` is a time, and `<td colspan=` a measure.
    let asked = label.ends_with('=') && !label.to_ascii_lowercase().ends_with("max-age=");
    label.ends_with('/') || asked && (!label.starts_with('<') || label.contains('?')) || key.is_some_and(names)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn change(target: &str, marks: &[&str], status: (u16, u16), diffs: &[(&str, &str)]) -> Change {
        Change {
            method: "GET".into(),
            target: target.into(),
            marks: marks.iter().map(|m| m.to_string()).collect(),
            status,
            alike: false,
            diffs: diffs
                .iter()
                .map(|(was, now)| Diff { was: was.to_string(), now: now.to_string(), ..Diff::default() })
                .collect(),
            question: None,
            response: None,
            still: vec![],
            turned: 0.0,
        }
    }

    fn page(title: &str) -> Change {
        change("/board", &["cookie"], (200, 200), &[("intruder", title)])
    }

    /// The attack is request 3, and the boards of requests 5 and 8 showed what it did.
    fn verdict(candidate: Vec<(u64, Change)>, accept: &str) -> Judged {
        let clean = BTreeMap::from([(5, page("contested")), (8, page("contested"))]);
        let spared = BTreeMap::from([(3, blow("/old/rename.php", 200))]);
        let attack = Rule::attack("path:/old/").unwrap();
        judge(
            &BTreeMap::from_iter(candidate),
            Some(Without { changed: &clean, spared: &spared, apart: BTreeMap::new() }),
            &attack,
            &Rule::parse(accept).unwrap(),
        )
    }

    fn blow(target: &str, status: u16) -> Blow {
        Blow { target: target.into(), marks: vec![], status: Some(status) }
    }

    fn fended() -> (u64, Change) {
        (3, change("/old/rename.php", &[], (200, 403), &[("status 200", "status 403")]))
    }

    #[test]
    fn an_empty_patch_leaves_the_hole_open_and_the_work_of_the_attack_in_place() {
        let j = verdict(vec![], "none");
        assert_eq!(j.against.len(), 2, "{:?}", j.against);
        assert!(j.against[0].ends_with("the hole is still open: request 3"), "{:?}", j.against);
        assert!(j.against[1].ends_with("still shows in requests 5 and 8"), "{:?}", j.against);
    }

    #[test]
    fn a_patch_that_only_says_no_is_caught_by_what_visitors_saw() {
        let j = verdict(vec![fended()], "none");
        assert_eq!((j.against.len(), j.fended.keys().copied().collect::<Vec<_>>()), (1, vec![3]), "{:?}", j.against);
        assert!(j.against[0].contains("still shows"));
    }

    #[test]
    fn a_patch_after_which_the_attack_never_happened_needs_nobody_to_accept_anything() {
        let j = verdict(vec![fended(), (5, page("contested")), (8, page("contested"))], "none");
        assert!(j.against.is_empty() && j.unexpected.is_empty() && j.expected.is_empty(), "{:?}", j.against);
        assert_eq!(j.undone, [5, 8]);
    }

    #[test]
    fn what_the_patch_breaks_is_told_from_what_the_attack_had_done() {
        let style = || change("/css/light.css", &["cookie"], (200, 404), &[("status 200", "status 404")]);
        let mut board = page("contested");
        board.diffs.push(Diff { was: "28.4.0".into(), now: "28.5.0".into(), ..Diff::default() });
        let answers = || vec![fended(), (5, page("contested")), (7, style()), (8, board.clone())];
        let j = verdict(answers(), "none");
        assert_eq!(j.unexpected.keys().copied().collect::<Vec<_>>(), [7, 8]);
        assert_eq!(j.unexpected[&8].diffs.len(), 1, "only what the history without the attack does not explain");
        assert_eq!(j.against.len(), 1, "{:?}", j.against);
        let j = verdict(answers(), "change:28.4.0=>28.5.0,7");
        assert!(j.against.is_empty() && j.expected.len() == 2, "{:?}", j.against);
    }

    #[test]
    fn answers_are_held_against_each_other_and_not_what_a_diff_happened_to_say() {
        // The title has more words than before, so the two diffs cut the page in different places.
        let clean = BTreeMap::from([(5, page("one way to cut it")), (8, page("contested"))]);
        let spared = BTreeMap::from([(3, blow("/x", 200))]);
        let candidate = BTreeMap::from([fended(), (5, page("another way")), (8, page("intruder, on a new page"))]);
        let part = |was: &str, now: &str| Diff { was: was.into(), now: now.into(), ..Diff::default() };
        let told = |at_8: Diff| {
            let apart = BTreeMap::from([(5, vec![]), (8, vec![at_8])]);
            judge(
                &candidate,
                Some(Without { changed: &clean, spared: &spared, apart }),
                &Rule::attack("3").unwrap(),
                &[],
            )
        };
        let j = told(part("28.4.0", "28.5.0"));
        assert_eq!((j.undone.len(), j.unexpected.keys().copied().collect::<Vec<_>>(), j.shows.len()), (2, vec![8], 0));
        let j = told(part("contested", "intruder"));
        assert_eq!(
            (j.undone.len(), j.unexpected.len(), j.shows.as_slice()),
            (1, 0, &[8][..]),
            "the attack's own words"
        );
    }

    #[test]
    fn an_honest_visitor_who_fails_without_the_attack_is_a_loss_somebody_must_accept() {
        let gone = || change("/task/99", &["cookie"], (200, 404), &[("status 200", "status 404")]);
        let clean = BTreeMap::from([(6, gone())]);
        let spared = BTreeMap::from([(3, blow("/x", 200))]);
        let candidate = BTreeMap::from([fended(), (6, gone())]);
        let attack = Rule::attack("3").unwrap();
        let says = |accept: &str| {
            judge(
                &candidate,
                Some(Without { changed: &clean, spared: &spared, apart: BTreeMap::new() }),
                &attack,
                &Rule::parse(accept).unwrap(),
            )
            .against
        };
        assert_eq!(says("none"), ["without the attack, request 6 of honest visitors would have failed"]);
        assert!(says("6").is_empty() && says("path:/task/").is_empty());
    }

    #[test]
    fn every_request_of_the_attack_has_to_be_answered_otherwise_unless_the_machine_said_no_itself() {
        let nothing = BTreeMap::new();
        let says = |others: &[(u64, u16)], candidate: Vec<(u64, Change)>, accept: &str| {
            let spared = others.iter().map(|(no, status)| (*no, blow("/old/x", *status)));
            let spared = spared.chain([(3, blow("/old/rename.php", 200))]).collect();
            let without = Without { changed: &nothing, spared: &spared, apart: BTreeMap::new() };
            let accept = Rule::parse(accept).unwrap();
            judge(&BTreeMap::from_iter(candidate), Some(without), &Rule::attack("path:/old/").unwrap(), &accept).against
        };
        assert!(says(&[], vec![fended()], "none").is_empty());
        assert!(says(&[(4, 403)], vec![fended()], "none").is_empty(), "the machine had said no itself");
        let spared = BTreeMap::from([(3, blow("/old/rename.php", 200)), (4, blow("/old/x", 404))]);
        let without = Without { changed: &nothing, spared: &spared, apart: BTreeMap::new() };
        let j = judge(&BTreeMap::from([fended()]), Some(without), &Rule::attack("path:/old/").unwrap(), &[]);
        assert_eq!(j.silent, [4], "but whoever reads the report is told which one says nothing");
        let open = says(&[(4, 200), (7, 500)], vec![fended()], "none");
        assert!(
            open.len() == 1 && open[0].contains("still open: requests 4 and 7. Those that did no harm"),
            "{open:?}"
        );
        // The page of the attack tells the new version like every other page, and nothing else.
        let version = |no| (no, change("/old/x", &[], (200, 200), &[("1.0", "1.1")]));
        let open = says(&[(4, 200)], vec![fended(), version(4)], "change:1.0=>1.1");
        assert!(open.len() == 1 && open[0].contains("still open: request 4"), "{open:?}");
        assert!(says(&[(4, 200)], vec![fended(), version(4)], "none").is_empty(), "nobody said that means nothing");
        assert_eq!(says(&[], vec![version(3)], "change:1.0=>1.1").len(), 1);
        // One is answered alike whether it works or not. Somebody who knows says so.
        assert!(says(&[(4, 200)], vec![fended()], "4").is_empty());
        let blind = says(&[], vec![], "3");
        assert!(blind.len() == 1 && blind[0].starts_with("no answer shows whether"), "{blind:?}");
    }

    #[test]
    fn with_no_attack_named_every_change_is_the_patchs_own() {
        let candidate = BTreeMap::from([(5, page("contested"))]);
        let j = judge(&candidate, None, &[], &[]);
        assert_eq!((j.unexpected.len(), j.undone.len(), j.against.len()), (1, 0, 1));
        assert!(judge(&BTreeMap::new(), None, &[], &[]).against.is_empty(), "nothing changed needs nothing accepted");
    }

    /// The intruder placed an order, and the shop counts them.
    #[test]
    fn a_visitor_who_was_sent_to_a_number_that_is_another_ones_now_stops_the_patch() {
        let told = |was: &str, now: &str, label: &[u8]| {
            let mut c = change("/order", &["cookie"], (303, 303), &[(was, now)]);
            c.diffs[0].habit = Some((label.to_vec(), b"#".to_vec()));
            c
        };
        let judged = |label: &[u8], read: bool, accept: &str| {
            let mut c = told("12", "11", label);
            c.question = read.then(|| crate::http1::Request {
                method: "GET".into(),
                target: "/".into(),
                version: 1,
                headers: vec![],
                body: vec![],
                framed: false,
            });
            let (clean, spared) = (BTreeMap::from([(5, c.clone())]), BTreeMap::from([(3, blow("/old/order", 200))]));
            let candidate = BTreeMap::from([(3, change("/old/order", &[], (200, 403), &[("a", "b")])), (5, c)]);
            let without = Without { changed: &clean, spared: &spared, apart: BTreeMap::new() };
            let attack = Rule::attack("path:/old/").unwrap();
            judge(&candidate, Some(without), &attack, &Rule::parse(accept).unwrap()).against
        };
        assert!(judged(b"order/", false, "none")[0].contains("request 5 would have been sent elsewhere"));
        assert!(judged(b"order/", false, "none")[0].contains("(12 is 11)"));
        for label in [&b"id="[..], b"<a href=\"/order?id=", b"id\":", b"order_id\": ", b"orderId\":\"", b"number\":"] {
            assert_eq!(judged(label, false, "none").len(), 1, "{label:?}");
        }
        assert_eq!(judged(b"order/", false, "5"), Vec::<String>::new(), "somebody has looked, and it does no harm");
        let counts = [&b"Max-Age="[..], b"<td colspan=", b"cart: ", b"page #/", b"paid\":", b"items\":", b"id: "]
            .map(|label| (label, false));
        for (label, read) in counts.into_iter().chain([(&b"order/"[..], true)]) {
            assert_eq!(judged(label, read, "none"), Vec::<String>::new(), "{label:?}");
        }
    }

    #[test]
    fn what_a_mere_restart_changes_as_well_is_not_the_patchs_doing_and_no_attack() {
        // The third twin was spared nothing, and only started its services again: a counter begins anew, and somebody who
        // was logged in is not any more.
        let counter = |now: &str| change("/count", &[], (200, 200), &[("57", now)]);
        let login = || change("/account", &[], (200, 403), &[("status 200", "status 403")]);
        let (clean, none) = (BTreeMap::from([(5, counter("1")), (6, login()), (9, counter("2"))]), BTreeMap::new());
        let judged = |candidate: Vec<(u64, Change)>| {
            let without = Without { changed: &clean, spared: &none, apart: BTreeMap::new() };
            judge(&BTreeMap::from_iter(candidate), Some(without), &[], &[])
        };
        // The patched one need not tell all of it: it may have been started a moment later.
        let j = judged(vec![(5, counter("1")), (6, login())]);
        assert!(j.against.is_empty() && j.unexpected.is_empty() && j.shows.is_empty(), "{:?}", j.against);
        assert_eq!(j.undone, [5, 6]);
        // What the patch does on top of that is told, on the same page too.
        let mut both = counter("1");
        both.diffs.push(Diff { was: "Buy".into(), now: "Error".into(), ..Diff::default() });
        let j = judged(vec![(5, both), (6, login()), (7, counter("x"))]);
        assert_eq!(j.unexpected.keys().copied().collect::<Vec<_>>(), [5, 7]);
        assert_eq!(j.unexpected[&5].diffs[0].now, "Error");
    }
}
