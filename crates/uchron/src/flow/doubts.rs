//! Writes whose answer never came. When a server goes away in the middle of one, nobody knows whether it still did what
//! it was asked: the journal has the request, and no more. Both happen, and a twin that does what the machine never did
//! tells another story from then on. So the witness decides. It gets such a write, like any other request; and when it
//! differs from the machine later on, the replay is done once more without it. If that is no better, the write was not
//! the reason, and it is given again.

use std::collections::BTreeSet;

/// How often a replay is done once more for this.
const TRIES: usize = 5;

#[derive(Default)]
pub struct Doubts {
    /// The writes that are taken never to have reached the machine.
    pub left: BTreeSet<u64>,
    /// The one that was left out last, and the first answer that was wrong before it was.
    last: Option<(u64, u64)>,
    tried: BTreeSet<u64>,
}

impl Doubts {
    /// Goes on from what earlier flows found out.
    pub fn from(left: BTreeSet<u64>) -> Self {
        Doubts { left, ..Default::default() }
    }

    /// The witness told something else than the machine, first at request `wrong`. `open` are the writes since the point
    /// that nobody knows the fate of. Gives the one to leave out next, when there is any left to try.
    pub fn next(&mut self, wrong: u64, open: &[u64]) -> Option<u64> {
        let mut wrong = wrong;
        if let Some((no, before)) = self.last.take()
            && wrong <= before
        {
            self.left.remove(&no);
            wrong = before;
        }
        if self.tried.len() >= TRIES {
            return None;
        }
        let no = *open.iter().rev().find(|no| **no < wrong && !self.left.contains(no) && !self.tried.contains(no))?;
        self.tried.insert(no);
        self.last = Some((no, wrong));
        self.left.insert(no);
        Some(no)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Leaves out one after the other as a flow does: what was left out in the end, whether the witness agreed then, and
    /// how many replays it took. The machine never got the writes in `never`. Each that is given all the same, or left
    /// out although the machine did it, shows two requests later.
    fn settled(open: &[u64], never: &[u64]) -> (Vec<u64>, bool, usize) {
        let mut doubts = Doubts::default();
        for replays in 1.. {
            let wrong = open.iter().find(|no| doubts.left.contains(no) != never.contains(no)).map(|no| no + 2);
            let more = wrong.is_some_and(|wrong| doubts.next(wrong, open).is_some());
            if !more {
                return (doubts.left.into_iter().collect(), wrong.is_none(), replays);
            }
        }
        unreachable!()
    }

    #[test]
    fn the_witness_finds_out_which_writes_never_reached_the_machine() {
        assert_eq!(settled(&[10, 20, 30], &[]), (vec![], true, 1));
        assert_eq!(settled(&[10], &[10]), (vec![10], true, 2));
        for never in [&[10][..], &[20], &[30], &[10, 20], &[10, 30], &[20, 30], &[10, 20, 30]] {
            let (left, agreed, replays) = settled(&[10, 20, 30], never);
            assert!(left == never && agreed && replays <= 4, "{never:?}: {left:?} after {replays}");
        }
        // Two that came right after one another show in the same answer: first the later one is left out, then the other.
        assert_eq!(settled(&[10, 11], &[10]).0, [10]);
    }

    #[test]
    fn a_witness_that_differs_for_another_reason_leaves_nothing_out() {
        let mut doubts = Doubts::default();
        let open: Vec<u64> = (10..30).collect();
        let tried = std::iter::from_fn(|| doubts.next(50, &open)).count();
        assert_eq!((tried, doubts.left.len()), (TRIES, 0));
        assert_eq!(doubts.next(50, &open), None);
        assert_eq!(Doubts::default().next(9, &open), None, "it differed before any of them");
    }
}
