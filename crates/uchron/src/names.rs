//! What a twin calls the things an application makes up. A session, a form's token, a commit made anew in the twin: each
//! has another random name there than in the original, and a visitor who comes with the original's must get the twin's.
//!
//! The names go both ways, and that tells more. When the original shows its fourth commit and the twin its fifth, both
//! are random codes that never met before; only because the twin's is known by another name is it seen that the page
//! tells of something else.

use crate::{
    compare::{CODE, beginnings, substitute, words},
    http1::Response,
    secrets::unescaped,
};
use std::{
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
};

/// Names on one side, and in their place those on the other.
pub type Tokens = HashMap<Vec<u8>, Vec<u8>>;

/// The request in which a name was learned that was known from the start.
const BEFORE: u64 = u64::MAX;

#[derive(Default)]
pub struct Names {
    /// The original's names, and this twin's in their place, with the request in which each was learned.
    mine: Tokens,
    since: HashMap<Vec<u8>, u64>,
    /// This twin's names, and the original's.
    theirs: Tokens,
    /// Codes that the original and this twin told alike, as hashes: from before the point, or put there by a visitor. Each
    /// is its own name, and never one for something else.
    alike: HashSet<u64>,
}

impl Names {
    pub fn knowing(mine: Tokens) -> Self {
        let theirs = mine.iter().map(|(x, y)| (y.clone(), x.clone())).collect();
        let since = mine.keys().map(|x| (x.clone(), BEFORE)).collect();
        Names { mine, since, theirs, alike: HashSet::new() }
    }

    pub fn mine(&self) -> &Tokens {
        &self.mine
    }

    pub fn theirs(&self) -> &Tokens {
        &self.theirs
    }

    fn insert(&mut self, x: Vec<u8>, y: Vec<u8>, no: u64) {
        self.since.insert(x.clone(), no);
        self.theirs.insert(y.clone(), x.clone());
        if let Some(old) = self.mine.insert(x, y)
            && self.theirs.get(&old).is_some_and(|x| self.mine.get(x) != Some(&old))
        {
            self.theirs.remove(&old);
        }
    }

    /// Where the original told `x` and this twin `y`, visitors will come with `x`, and the twin must get `y` if that is a
    /// name for the same thing. Whether it is, is not known, so in the twin's answers `y` stays what it is.
    pub fn lend(&mut self, x: Vec<u8>, y: Vec<u8>, no: u64) {
        if self.is_itself(&x) || self.is_itself(&y) {
            return;
        }
        for (x, y) in beginnings(&x, &y).chain([(x.clone(), y.clone())]) {
            self.since.entry(x.clone()).or_insert(no);
            self.mine.entry(x).or_insert(y);
        }
    }

    /// Remembers what both told in their answers to one question.
    pub fn told_alike(&mut self, theirs: &[u8], mine: &[u8]) {
        let of_mine: HashSet<&[u8]> = if theirs == mine { HashSet::new() } else { long_words(mine).collect() };
        let both = long_words(theirs).filter(|code| theirs == mine || of_mine.contains(code));
        self.alike.extend(both.map(hash));
    }

    fn is_itself(&self, code: &[u8]) -> bool {
        self.alike.contains(&hash(code))
    }

    /// Whether the original's name was known from the start.
    pub fn knew(&self, x: &[u8]) -> bool {
        self.since.get(x) == Some(&BEFORE)
    }

    /// In the answer to request `no` the original told `x` where this twin told `y`. Gives what the original calls that,
    /// when the two are not the same thing. A twin that is asked the same again may give the same thing a new name; one
    /// that stood in two of the original's answers it has to keep.
    pub fn learn(&mut self, x: Vec<u8>, y: Vec<u8>, no: u64) -> Result<(), Vec<u8>> {
        if self.would_learn(&x, &y, no)? {
            for (x, y) in beginnings(&x, &y) {
                self.insert(x, y, no);
            }
            self.insert(x, y, no);
        }
        Ok(())
    }

    /// The same without learning it: whether that is a name it did not know.
    pub fn would_learn(&self, x: &[u8], y: &[u8], no: u64) -> Result<bool, Vec<u8>> {
        if self.mine.get(x).is_some_and(|known| known == y) {
            return Ok(false);
        }
        match self.theirs.get(y) {
            Some(other) if other != x => Err(other.clone()),
            _ if self.is_itself(x) || self.is_itself(y) => Err(y.to_vec()),
            _ if self.since.get(x).is_some_and(|since| *since != no) => Err(y.to_vec()),
            _ => Ok(true),
        }
    }
}

/// The words of a request that may be codes, also as they were before a form or a link wrote signs as `%2B`.
pub fn codes(part: &[u8]) -> impl Iterator<Item = Vec<u8>> {
    let plain = part.contains(&b'%').then(|| unescaped(&String::from_utf8_lossy(part)));
    let of = |part: &[u8]| -> Vec<Vec<u8>> {
        words(part).into_iter().filter(|w| w.len() >= CODE).map(<[u8]>::to_vec).collect()
    };
    let mut all = of(part);
    all.extend(plain.iter().flat_map(|plain| of(plain.as_bytes())));
    all.into_iter()
}

/// The words of an answer that may be codes, found in one go: letters and digits, long enough, and both of them in it.
fn long_words(page: &[u8]) -> impl Iterator<Item = &[u8]> {
    let word = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-');
    let mixed = |w: &&[u8]| w.iter().any(u8::is_ascii_digit) && w.iter().any(u8::is_ascii_alphabetic);
    page.split(move |b| !word(b)).filter(|w| w.len() >= CODE).filter(mixed)
}

pub fn hash(code: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    code.hash(&mut hasher);
    hasher.finish()
}

/// An answer in the original's names, out of its compression.
pub fn renamed(r: &Response, theirs: &Tokens) -> Response {
    let headers = r
        .headers
        .iter()
        .filter(|(k, _)| !k.eq_ignore_ascii_case("content-encoding"))
        .map(|(k, v)| (k.clone(), substitute(theirs, v)))
        .collect();
    Response { status: r.status, reason: r.reason.clone(), headers, body: substitute(theirs, &r.plain()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(s: &str) -> Vec<u8> {
        s.as_bytes().to_vec()
    }

    #[test]
    fn a_twin_that_shows_another_thing_is_not_taken_for_one_that_named_it_anew() {
        let mut n = Names::default();
        let commit = |c: char| word(&format!("{c}1").repeat(20));
        let (fourth, fifth, mine_4, mine_5) = (commit('a'), commit('b'), commit('c'), commit('d'));
        assert_eq!(n.learn(fourth.clone(), mine_4.clone(), 7), Ok(()));
        assert_eq!(n.learn(fifth.clone(), mine_5.clone(), 8), Ok(()));
        assert_eq!(n.learn(fourth.clone(), mine_5.clone(), 9), Err(fifth.clone()), "the twin is one commit ahead");
        assert_eq!(n.mine()[&fourth], mine_4, "and the names stay as they were");
        assert_eq!(n.mine()[&fifth[..10]], mine_5[..10], "short names are known as well");
        assert_eq!(n.learn(fourth, commit('e'), 9), Err(commit('e')), "a commit has one name");
    }

    #[test]
    fn a_code_that_both_told_alike_is_no_name_for_another() {
        let mut n = Names::default();
        let (honest, fraud, drawn) =
            (word("order00000000000001"), word("order00000000000002"), word("other0000000000000x"));
        n.told_alike(b"<p>newest: order00000000000001</p>", b"<li>order00000000000001, other0000000000000y</li>");
        assert_eq!(n.learn(fraud.clone(), honest.clone(), 3), Err(honest.clone()), "it is there, and is another order");
        assert_eq!(n.learn(honest.clone(), drawn.clone(), 4), Err(drawn.clone()));
        n.lend(fraud.clone(), honest, 5);
        assert!(n.mine().is_empty());
        assert_eq!(n.learn(fraud, drawn, 6), Ok(()));
    }

    #[test]
    fn a_name_that_is_only_lent_is_sent_and_not_taken_back() {
        let mut n = Names::default();
        n.lend(word("theirs"), word("mine"), 3);
        assert_eq!((n.mine().get(&word("theirs")), n.theirs().len()), (Some(&word("mine")), 0));
    }

    #[test]
    fn asked_again_a_twin_may_give_a_new_name() {
        let mut n = Names::knowing(Tokens::from([(word("old"), word("mine"))]));
        assert_eq!(n.learn(word("form"), word("first"), 3), Ok(()));
        assert_eq!(n.learn(word("form"), word("second"), 3), Ok(()));
        assert_eq!(n.mine()[&word("form")], word("second"));
        assert_eq!(n.theirs().get(&word("first")), None);
        assert_eq!(n.learn(word("old"), word("other"), 3), Err(word("other")), "known from before the replay");
    }
}
