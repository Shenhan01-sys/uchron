//! Writes in the middle of which a second turned. An application that makes a commit's hash or a receipt out of the time
//! did that on one side of the turn, and nobody saw on which. A read can be asked in both seconds, and a write only once.
//! So a twin's clock is held in one of them, and the twins find out whether that was the wrong one: two that nobody
//! patched then make the same code, and it is not the machine's. When the patched one makes a third, the replay is done
//! once more with the clock held in the other second. If that is no better, that write was not the reason.

use crate::twin::{Heard, held, moments};
use std::collections::{BTreeMap, BTreeSet};

/// How often a replay is done once more for this.
const TRIES: usize = 5;

/// A write that a second turned in: its number, when it came, and when it was answered.
pub type Turned = (u64, f64, f64);

#[derive(Default)]
pub struct Seconds {
    /// Where the clock is held for a write, when that is not where a twin holds it by itself.
    pub held: BTreeMap<u64, f64>,
    /// What the replays so far heard: a code that stays the same whatever is moved was made of no second.
    pub before: Vec<Heard>,
    /// The write that was moved last, where the clock was held for it before, and the first code that was odd then.
    last: Option<(u64, Option<f64>, u64)>,
    tried: BTreeSet<(u64, u64)>,
}

impl Seconds {
    /// The first code that both unpatched twins made alike, and nobody else did, was told at request `odd`. Gives the write
    /// that is done in another second next time, the last one up to there that was not tried yet, and moves it.
    pub fn next(&mut self, odd: u64, turned: &[Turned]) -> Option<u64> {
        if let Some((no, before, was)) = self.last.take()
            && odd <= was
        {
            match before {
                Some(at) => drop(self.held.insert(no, at)),
                None => drop(self.held.remove(&no)),
            }
        }
        if self.tried.len() >= TRIES {
            return None;
        }
        let (no, at) = turned.iter().rev().filter(|(no, ..)| *no <= odd).find_map(|(no, t0, t1)| {
            let now = self.held.get(no).copied().unwrap_or_else(|| held(*t0, *t1));
            let new = |at: &f64| at.floor() != now.floor() && !self.tried.contains(&(*no, at.floor() as u64));
            Some((*no, moments(*t0, *t1).find(new)?))
        })?;
        self.tried.insert((no, at.floor() as u64));
        self.last = Some((no, self.held.insert(no, at), odd));
        Some(no)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goes on as a flow does. Every write made a code that the next one is made of, so from the first one that is done in
    /// the wrong second on all of them are odd. Gives how many replays it took, or none when it gave up.
    fn settled(turned: &[Turned], did: &[u64]) -> Option<usize> {
        let mut seconds = Seconds::default();
        for replays in 1.. {
            let at =
                |(no, t0, t1): &Turned| seconds.held.get(no).copied().unwrap_or_else(|| held(*t0, *t1)).floor() as u64;
            let Some((wrong, _)) = turned.iter().zip(did).find(|(t, did)| at(t) != **did) else { return Some(replays) };
            seconds.next(wrong.0, turned)?;
        }
        unreachable!()
    }

    #[test]
    fn the_twins_find_out_on_which_side_of_a_second_the_machine_wrote() {
        let turned = [(4, 10.98, 11.02), (9, 12.5, 13.1), (12, 20.95, 21.3)];
        assert_eq!(settled(&turned, &[11, 12, 21]), Some(1), "as twins do by themselves");
        assert_eq!(settled(&turned, &[10, 12, 21]), Some(2));
        assert_eq!(settled(&turned, &[10, 13, 20]), Some(4));
        assert_eq!(settled(&[(4, 10.5, 13.2)], &[13]), Some(4), "one that took seconds may have been in any of them");
        let many: Vec<Turned> = (0..9).map(|no| (no, no as f64 * 10.0 + 0.98, no as f64 * 10.0 + 1.02)).collect();
        assert_eq!(settled(&many, &(0..9).map(|no| no * 10).collect::<Vec<_>>()), None, "that would never end");
    }

    #[test]
    fn a_write_that_was_not_the_reason_stays_where_it_was() {
        let turned = [(4, 10.98, 11.02), (9, 12.98, 13.02)];
        let mut seconds = Seconds::default();
        assert_eq!((seconds.next(10, &turned), seconds.held.get(&9)), (Some(9), Some(&12.9)));
        assert_eq!((seconds.next(10, &turned), seconds.held.contains_key(&9)), (Some(4), false));
        assert_eq!((seconds.next(10, &turned), seconds.held.len()), (None, 0));
        assert_eq!(Seconds::default().next(3, &turned), None, "it was odd before any of them");
    }
}
