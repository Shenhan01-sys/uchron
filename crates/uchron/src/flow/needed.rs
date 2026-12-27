//! Which reads a twin can do without that only has to get somewhere.
//!
//! A read changes nothing, but some of them tell what a later request brings back: a visitor's cookie, or the code of a
//! form. A twin tells other ones, and learns which by being asked the same. Without that, the write that brings the code
//! is turned away. Most pages tell nothing that anybody ever brings back, and a shop is looked at far more often than it is
//! written to.

use crate::{
    http1::{Request, Response},
    names,
    record::{Fate, Tail},
    secrets::unescaped,
};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    io,
    ops::Range,
    thread,
};

/// A part of a code is at least this long. One in base 64 has signs in it that are written in several ways, so only the
/// parts between them are sure to look the same wherever they stand.
const PART: usize = 8;
/// A part this long may be a code even though it has only letters in it, or only digits.
const LONG: usize = 16;
/// How many processors it takes at most: visitors come first.
const HANDS: usize = 4;

/// The parts that a code may consist of, as hashes.
fn parts(b: &[u8]) -> impl Iterator<Item = u64> {
    let word = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-');
    let mixed = |w: &[u8]| w.iter().any(u8::is_ascii_digit) && w.iter().any(u8::is_ascii_alphabetic);
    let code = move |w: &&[u8]| w.len() >= LONG || w.len() >= PART && mixed(w);
    b.split(move |b| !word(b)).filter(code).map(names::hash)
}

fn brought(req: &Request) -> Vec<u64> {
    let all = req.headers.iter().map(|(_, v)| v.as_slice()).chain([req.target.as_bytes(), &req.body]);
    all.flat_map(|part| {
        // A form and a link write some signs as `%2B`, where the page had them as they are.
        let plain = part.contains(&b'%').then(|| unescaped(&String::from_utf8_lossy(part)).into_bytes());
        parts(part).chain(plain.iter().flat_map(|plain| parts(plain)).collect::<Vec<_>>()).collect::<Vec<_>>()
    })
    .collect()
}

fn told(res: &Response) -> Vec<u64> {
    res.headers.iter().flat_map(|(_, v)| parts(v)).chain(parts(&res.plain())).collect()
}

/// Does something with each of these requests, several at once, and gives what came of it in their order.
fn each<T: Send>(numbers: Range<u64>, of: impl Fn(u64) -> io::Result<Option<T>> + Sync) -> io::Result<Vec<(u64, T)>> {
    let numbers: Vec<u64> = numbers.collect();
    let hands = thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, HANDS);
    let share = numbers.len().div_ceil(hands).max(1);
    let one = |no: &u64| of(*no).transpose().map(|done| done.map(|done| (*no, done)));
    thread::scope(|s| {
        let work: Vec<_> = numbers
            .chunks(share)
            .map(|some| s.spawn(move || some.iter().filter_map(one).collect::<io::Result<Vec<_>>>()))
            .collect();
        let mut all = Vec::with_capacity(numbers.len());
        for done in work {
            all.append(&mut done.join().map_err(|_| io::Error::other("reading the journal broke off"))??);
        }
        Ok(all)
    })
}

/// The reads on this way that a twin need not be asked. Behind the way it gets every request before `until`, and then this
/// question.
pub fn idle(tail: &Tail, way: Range<u64>, until: u64, question: &Request) -> io::Result<BTreeSet<u64>> {
    let requests: HashMap<u64, Vec<u64>> =
        each(way.start..until, |no| Ok(tail.request(no)?.map(|req| brought(&req))))?.into_iter().collect();
    let asked = brought(question);
    // When somebody came with it first. Whatever was told only then was no news to them.
    let mut came: HashMap<u64, u64> = asked.iter().map(|part| (*part, u64::MAX)).collect();
    for (no, parts) in &requests {
        for part in parts {
            came.entry(*part).and_modify(|first| *first = (*first).min(*no)).or_insert(*no);
        }
    }
    let answers = each(way.clone(), |no| {
        let whole = tail.record(no)?.filter(|r| r.fate == Fate::Answered);
        let news = |part: &u64| came.get(part).is_some_and(|first| *first > no);
        Ok(whole.map(|r| told(&r.response).into_iter().filter(news).collect::<Vec<_>>()))
    })?;
    // Only the first who was told a code needs to be asked for: from there on the twin knows its own.
    let mut known = HashSet::new();
    let answers: Vec<(u64, Vec<u64>)> = answers
        .into_iter()
        .map(|(no, parts)| (no, parts.into_iter().filter(|part| known.insert(*part)).collect()))
        .collect();
    let mut needed: HashSet<u64> = asked.into_iter().collect();
    let sure = requests.iter().filter(|(no, _)| **no >= way.end || tail.is_write(**no));
    needed.extend(sure.flat_map(|(_, parts)| parts));
    // From the end, for whoever has to be asked brought something, too.
    let mut idle = BTreeSet::new();
    for (no, parts) in answers.iter().rev().filter(|(no, _)| !tail.is_write(*no)) {
        if parts.iter().any(|part| needed.contains(part)) {
            needed.extend(requests.get(no).into_iter().flatten());
        } else {
            idle.insert(*no);
        }
    }
    Ok(idle)
}
