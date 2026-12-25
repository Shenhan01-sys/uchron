//! The verdict on a patched twin, whose answers are held against two histories: the one that happened, and, when the
//! operator says which requests were the attack, the one in which the attack never came.
//!
//! The patched twin got the attack like the machine did. A good patch makes its answers those of the history without
//! the attack; an empty one leaves them those of the history that happened. What it tells beyond both is the patch's
//! own doing, and somebody has to expect it.

use crate::{
    compare::Diff,
    record::Record,
    rules::Rule,
    twin::{Change, marks},
};
use std::collections::BTreeMap;

/// A request of the attack, as the machine got it.
pub struct Blow {
    pub target: String,
    pub marks: Vec<String>,
}

impl Blow {
    pub fn of(r: &Record) -> Self {
        Blow { target: r.request.target.clone(), marks: marks(&r.request) }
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
    /// The attack's requests, and those of them the patched twin answered otherwise.
    pub attack: Vec<u64>,
    pub fended: Vec<u64>,
    /// The answers that differ because the attack never happened.
    pub undone: Vec<u64>,
    /// Where the attack's work still shows.
    pub shows: Vec<u64>,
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
    let accepts = |no: u64, c: &Change, d: &Diff| accept.iter().any(|r| r.covers(no, c, d));
    let nothing = BTreeMap::new();
    let (clean, spared, apart) = match without {
        Some(w) => (w.changed, Some(w.spared), w.apart),
        None => (&nothing, None, BTreeMap::new()),
    };
    if let Some(spared) = spared {
        j.attack = spared.keys().copied().collect();
        j.fended = j.attack.iter().copied().filter(|no| candidate.contains_key(no)).collect();
        for (word, rule) in attack {
            let named: Vec<u64> =
                spared.iter().filter(|(no, b)| rule.names(**no, &b.target, &b.marks)).map(|(no, _)| *no).collect();
            if !named.iter().any(|no| j.fended.contains(no)) {
                j.against.push(match named.len() {
                    0 => format!("no request came that --attack {word} names"),
                    _ => {
                        format!("the attack is answered as it was then, so the hole is still open: {}", numbers(&named))
                    }
                });
            }
        }
    }
    let mut lost = Vec::new();
    let named = |no: &u64, c: &Change| accept.iter().any(|r| r.names(*no, &c.target, &c.marks));
    for (no, c) in candidate.iter().filter(|(no, _)| !j.fended.contains(no)) {
        let mut own = c.diffs.clone();
        if let Some(w) = clean.get(no) {
            // Told of the attack as the machine did, where the history without it tells something else.
            let still: Vec<Diff>;
            let mut shows = false;
            match apart.get(no) {
                Some(apart) => {
                    let of_the_attack = |d: &Diff| w.diffs.iter().any(|c| c.was == d.now && c.now == d.was);
                    (still, own) = apart.iter().cloned().partition(of_the_attack);
                    shows |= !still.is_empty();
                }
                None => {
                    shows |= w.diffs.iter().any(|d| !own.contains(d));
                    own.retain(|d| !w.diffs.contains(d));
                }
            }
            match shows {
                true if named(no, c) => {}
                true => j.shows.push(*no),
                false => {
                    j.undone.push(*no);
                    // Somebody honest got an answer then and an error now: their work may have stood on the intruder's.
                    if c.status.0 < 400 && c.status.1 >= 400 && own.is_empty() && !named(no, c) {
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
    j.shows.extend(clean.iter().filter(|(no, w)| !candidate.contains_key(no) && !named(no, w)).map(|(no, _)| *no));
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
    j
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
            diffs: diffs
                .iter()
                .map(|(was, now)| Diff { was: was.to_string(), now: now.to_string(), ..Diff::default() })
                .collect(),
            question: None,
            response: None,
            still: vec![],
        }
    }

    fn page(title: &str) -> Change {
        change("/board", &["cookie"], (200, 200), &[("intruder", title)])
    }

    /// The attack is request 3, and the boards of requests 5 and 8 showed what it did.
    fn verdict(candidate: Vec<(u64, Change)>, accept: &str) -> Judged {
        let clean = BTreeMap::from([(5, page("contested")), (8, page("contested"))]);
        let blow = Blow { target: "/old/rename.php".into(), marks: vec![] };
        let spared = BTreeMap::from([(3, blow)]);
        let attack = Rule::attack("path:/old/").unwrap();
        judge(
            &BTreeMap::from_iter(candidate),
            Some(Without { changed: &clean, spared: &spared, apart: BTreeMap::new() }),
            &attack,
            &Rule::parse(accept).unwrap(),
        )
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
        assert_eq!((j.against.len(), j.fended.as_slice()), (1, &[3][..]), "{:?}", j.against);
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
        let spared = BTreeMap::from([(3, Blow { target: "/x".into(), marks: vec![] })]);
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
        let spared = BTreeMap::from([(3, Blow { target: "/x".into(), marks: vec![] })]);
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
    fn with_no_attack_named_every_change_is_the_patchs_own() {
        let candidate = BTreeMap::from([(5, page("contested"))]);
        let j = judge(&candidate, None, &[], &[]);
        assert_eq!((j.unexpected.len(), j.undone.len(), j.against.len()), (1, 0, 1));
        assert!(judge(&BTreeMap::new(), None, &[], &[]).against.is_empty(), "nothing changed needs nothing accepted");
    }
}
