//! What a twin calls the things an application makes up. A session, a form's token, a commit made anew in the twin: each
//! has another random name there than in the original, and a visitor who comes with the original's must get the twin's.
//!
//! The names go both ways, and that tells more. When the original shows its fourth commit and the twin its fifth, both
//! are random codes that never met before; only because the twin's is known by another name is it seen that the page
//! tells of something else.

pub use crate::pairs::Tokens;
use crate::{
    compare::{CODE, substitute, words},
    http1::Response,
    pairs::{Book, Calls, Kept, Pairs, Side, lengths},
    secrets::unescaped,
};
use std::{
    collections::HashSet,
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
};

/// The request in which a name was learned that was known from the start.
const BEFORE: u64 = u64::MAX;

/// A twin's names, and the original's in their place, as they were at some moment.
pub type Theirs = Kept<1>;

#[derive(Default)]
pub struct Names {
    pairs: Pairs,
    /// The original's names, and this twin's in their place.
    mine: Side<0>,
    /// This twin's names, and the original's.
    theirs: Side<1>,
    /// Codes that the original and this twin told alike, as hashes: from before the point, or put there by a visitor. Each
    /// is its own name, and never one for something else.
    alike: HashSet<u64>,
}

impl Names {
    pub fn knowing(known: &Tokens) -> Self {
        let mut names = Names::default();
        for (x, y) in known {
            names.insert(x, y, 0..0, BEFORE);
        }
        names
    }

    pub fn mine(&self) -> Book<'_, 0> {
        Book(&self.pairs, &self.mine)
    }

    pub fn theirs(&self) -> Book<'_, 1> {
        Book(&self.pairs, &self.theirs)
    }

    /// What `mine` holds, to be kept outside of this process.
    pub fn tokens(&self) -> Tokens {
        self.mine().all().map(|[x, y]| (x.to_vec(), y.to_vec())).collect()
    }

    /// Learns a pair, and as many of its beginnings as the lengths say.
    fn insert(&mut self, x: &[u8], y: &[u8], short: Range<usize>, no: u64) {
        let Names { pairs, mine, theirs, .. } = self;
        for name in pairs.keep(x, y, short, no) {
            theirs.insert(pairs, name);
            let Some(old) = mine.insert(pairs, name) else { continue };
            // What the twin called it until now is a name for nothing, unless it is one for something else as well.
            let old = pairs.both(old)[1];
            let still = theirs.get(pairs, old).and_then(|of| mine.get(pairs, pairs.both(of)[0]));
            if still.is_some_and(|now| pairs.both(now)[1] != old) {
                theirs.remove(pairs, old);
            }
        }
    }

    /// Where the original told `x` and this twin `y`, visitors will come with `x`, and the twin must get `y` if that is a
    /// name for the same thing. Whether it is, is not known, so in the twin's answers `y` stays what it is.
    pub fn lend(&mut self, x: &[u8], y: &[u8], no: u64) {
        if self.is_itself(x) || self.is_itself(y) {
            return;
        }
        let Names { pairs, mine, .. } = self;
        let short = lengths(x, y);
        if short.clone().map(|n| &x[..n]).chain([x]).all(|x| mine.get(pairs, x).is_some()) {
            return;
        }
        for name in pairs.keep(x, y, short, no) {
            mine.insert_if_new(pairs, name);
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

    #[cfg(test)]
    fn weighs(&self) -> usize {
        self.pairs.weighs() + self.mine.weighs() + self.theirs.weighs()
    }

    /// The request in which the original's name was learned.
    fn since(&self, x: &[u8]) -> Option<u64> {
        self.mine.get(&self.pairs, x).map(|name| self.pairs.learned(name))
    }

    /// Whether the original's name was known from the start.
    pub fn knew(&self, x: &[u8]) -> bool {
        self.since(x) == Some(BEFORE)
    }

    /// In the answer to request `no` the original told `x` where this twin told `y`. Gives what the original calls that,
    /// when the two are not the same thing. A twin that is asked the same again may give the same thing a new name; one
    /// that stood in two of the original's answers it has to keep.
    pub fn learn(&mut self, x: &[u8], y: &[u8], no: u64) -> Result<(), Vec<u8>> {
        if self.would_learn(x, y, no)? {
            self.insert(x, y, lengths(x, y), no);
        }
        Ok(())
    }

    /// The same without learning it: whether that is a name it did not know.
    pub fn would_learn(&self, x: &[u8], y: &[u8], no: u64) -> Result<bool, Vec<u8>> {
        if self.mine().call(x) == Some(y) {
            return Ok(false);
        }
        match self.theirs().call(y) {
            Some(other) if other != x => Err(other.to_vec()),
            _ if self.is_itself(x) || self.is_itself(y) => Err(y.to_vec()),
            _ if self.since(x).is_some_and(|since| since != no) => Err(y.to_vec()),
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
pub fn renamed(r: &Response, theirs: &dyn Calls) -> Response {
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
    use crate::compare::beginnings;
    use std::collections::HashMap;

    fn word(s: &str) -> Vec<u8> {
        s.as_bytes().to_vec()
    }

    #[test]
    fn a_twin_that_shows_another_thing_is_not_taken_for_one_that_named_it_anew() {
        let mut n = Names::default();
        let commit = |c: char| word(&format!("{c}1").repeat(20));
        let (fourth, fifth, mine_4, mine_5) = (commit('a'), commit('b'), commit('c'), commit('d'));
        assert_eq!(n.learn(&fourth, &mine_4, 7), Ok(()));
        assert_eq!(n.learn(&fifth, &mine_5, 8), Ok(()));
        assert_eq!(n.learn(&fourth, &mine_5, 9), Err(fifth.clone()), "the twin is one commit ahead");
        assert_eq!(n.mine().call(&fourth), Some(&*mine_4), "and the names stay as they were");
        assert_eq!(n.mine().call(&fifth[..10]), Some(&mine_5[..10]), "short names are known as well");
        assert_eq!(n.learn(&fourth, &commit('e'), 9), Err(commit('e')), "a commit has one name");
    }

    #[test]
    fn a_code_that_both_told_alike_is_no_name_for_another() {
        let mut n = Names::default();
        let (honest, fraud, drawn) =
            (word("order00000000000001"), word("order00000000000002"), word("other0000000000000x"));
        n.told_alike(b"<p>newest: order00000000000001</p>", b"<li>order00000000000001, other0000000000000y</li>");
        assert_eq!(n.learn(&fraud, &honest, 3), Err(honest.clone()), "it is there, and is another order");
        assert_eq!(n.learn(&honest, &drawn, 4), Err(drawn.clone()));
        n.lend(&fraud, &honest, 5);
        assert!(n.mine().is_empty());
        assert_eq!(n.learn(&fraud, &drawn, 6), Ok(()));
    }

    #[test]
    fn a_name_that_is_only_lent_is_sent_and_not_taken_back() {
        let mut n = Names::default();
        n.lend(b"theirs", b"mine", 3);
        assert_eq!((n.mine().call(b"theirs"), n.theirs().is_empty()), (Some(&b"mine"[..]), true));
    }

    #[test]
    fn asked_again_a_twin_may_give_a_new_name() {
        let mut n = Names::knowing(&Tokens::from([(word("old"), word("mine"))]));
        assert_eq!(n.learn(b"form", b"first", 3), Ok(()));
        assert_eq!(n.learn(b"form", b"second", 3), Ok(()));
        assert_eq!(n.mine().call(b"form"), Some(&b"second"[..]));
        assert_eq!(n.theirs().call(b"first"), None);
        assert_eq!(n.learn(b"old", b"other", 3), Err(word("other")), "known from before the replay");
    }

    /// The same names with nothing saved: every one of them stands there in full, on both sides.
    #[derive(Default)]
    struct Plain {
        mine: Tokens,
        since: HashMap<Vec<u8>, u64>,
        theirs: Tokens,
    }

    impl Plain {
        fn learn(&mut self, x: &[u8], y: &[u8], no: u64) -> Result<(), Vec<u8>> {
            if self.mine.get(x).is_some_and(|known| known == y) {
                return Ok(());
            }
            match self.theirs.get(y) {
                Some(other) if other != x => return Err(other.clone()),
                _ if self.since.get(x).is_some_and(|since| *since != no) => return Err(y.to_vec()),
                _ => {}
            }
            for (x, y) in beginnings(x, y).chain([(x.to_vec(), y.to_vec())]) {
                self.since.insert(x.clone(), no);
                self.theirs.insert(y.clone(), x.clone());
                if let Some(old) = self.mine.insert(x, y)
                    && self.theirs.get(&old).is_some_and(|x| self.mine.get(x) != Some(&old))
                {
                    self.theirs.remove(&old);
                }
            }
            Ok(())
        }

        fn lend(&mut self, x: &[u8], y: &[u8], no: u64) {
            for (x, y) in beginnings(x, y).chain([(x.to_vec(), y.to_vec())]) {
                self.since.entry(x.clone()).or_insert(no);
                self.mine.entry(x).or_insert(y);
            }
        }
    }

    /// Hashes that begin alike take each other's short names, so whoever keeps the text only once has to know which of
    /// them a short name belongs to now.
    #[test]
    fn names_that_are_kept_once_are_the_same_as_if_each_were_written_out() {
        for lot in 0..300_u64 {
            let mut seed = lot.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut dice = |sides: u64| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed >> 8) % sides
            };
            let (mut plain, mut names) = (Plain::default(), Names::default());
            if lot % 3 == 0 {
                for n in 0..4 {
                    plain.learn(format!("point{n}").as_bytes(), format!("twin{n}").as_bytes(), BEFORE).unwrap();
                }
                names = Names::knowing(&plain.mine);
            }
            // Few ways to begin, few to go on, and few ends: most of them share some of their short names. What ends with
            // an x is no hash and has none.
            let mut name = |side: char| match dice(5) {
                0 => format!("{}{}", ["point", "twin", "form"][dice(3) as usize], dice(6)).into_bytes(),
                kind => {
                    let start = format!("{side}{:06x}{}", dice(3), ["aaaaa", "aaabb", "bbbbb"][dice(3) as usize]);
                    let (width, end) = (if kind == 1 { 62 } else { 38 }, ["0", "1", "2", "x"][dice(4) as usize]);
                    format!("{start:0<width$}{}{end}", dice(3)).into_bytes()
                }
            };
            let mut all = HashSet::new();
            for no in 0..400 {
                let (x, y, turn) = (name('a'), name('b'), no / 3);
                if no % 5 == 4 {
                    plain.lend(&x, &y, turn);
                    names.lend(&x, &y, turn);
                } else {
                    assert_eq!(names.learn(&x, &y, turn), plain.learn(&x, &y, turn), "lot {lot}, request {no}");
                }
                let short = |w: &[u8]| (6..14).map(|n| w[..n.min(w.len())].to_vec()).collect::<Vec<_>>();
                all.extend(short(&x).into_iter().chain(short(&y)).chain([x, y]));
                if no % 40 != 39 {
                    continue;
                }
                for w in &all {
                    assert_eq!(names.mine().call(w), plain.mine.get(w).map(Vec::as_slice), "lot {lot}, request {no}");
                    assert_eq!(names.theirs().call(w), plain.theirs.get(w).map(Vec::as_slice), "lot {lot}, {no}");
                    assert_eq!(names.since(w), plain.since.get(w).copied(), "lot {lot}, request {no}");
                }
            }
            let kept = names.theirs().kept();
            assert!(all.iter().all(|w| kept.call(w) == plain.theirs.get(w).map(Vec::as_slice)));
            assert_eq!(names.tokens(), plain.mine, "lot {lot}");
        }
    }

    /// The history of a repository, as two thousand requests for its pages tell it: written out, the names of these commits
    /// take some 250 MB in every twin.
    #[test]
    fn a_hundred_thousand_commits_fit_in_thirty_megabytes() {
        let mut names = Names::default();
        let commit = |of: u64, n: u64| {
            let part = |k: u64| hash(format!("{of} {n} {k}").as_bytes());
            format!("{:016x}{:016x}{:08x}", part(0), part(1), part(2) as u32)
        };
        for n in 0..100_000 {
            names.learn(commit(1, n).as_bytes(), commit(2, n).as_bytes(), n).unwrap();
        }
        assert!(names.weighs() < 30 << 20, "{}", names.weighs());
    }
}
