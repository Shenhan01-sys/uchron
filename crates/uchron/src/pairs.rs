//! Pairs of names, each side found by the other, in as little memory as they need. A page of a repository tells dozens of
//! commits, each is known by six beginnings as well, and in every twin each has another name: after some thousand
//! requests that is more than a million names. So the text of a pair is kept once, and a table holds only its number.

use hashbrown::{
    HashTable,
    hash_table::{Entry, OccupiedEntry},
};
use std::{
    collections::HashMap,
    hash::{BuildHasher, RandomState},
    ops::Range,
};

/// Names on one side, and in their place those on the other.
pub type Tokens = HashMap<Vec<u8>, Vec<u8>>;

/// How much of a hash is usually told where not all of it is.
const SHORT: Range<usize> = 7..13;

/// Whatever knows what a name is called on the other side.
pub trait Calls: Sync {
    fn call(&self, name: &[u8]) -> Option<&[u8]>;
    fn is_empty(&self) -> bool;
}

impl Calls for Tokens {
    fn call(&self, name: &[u8]) -> Option<&[u8]> {
        self.get(name).map(Vec::as_slice)
    }

    fn is_empty(&self) -> bool {
        HashMap::is_empty(self)
    }
}

/// How often a pair can be told short: both have to be hashes.
pub fn lengths(x: &[u8], y: &[u8]) -> Range<usize> {
    let hash = |s: &[u8]| matches!(s.len(), 40 | 64) && s.iter().all(u8::is_ascii_hexdigit);
    if hash(x) && hash(y) { SHORT } else { 0..0 }
}

#[derive(Clone)]
struct Pair {
    /// Where the text of both begins, one right behind the other.
    at: usize,
    long: [u32; 2],
    /// The request in which it was learned.
    no: u64,
}

/// A pair as a table names it: its number, and whether it is told whole (0) or how short.
#[derive(Clone, Copy)]
pub struct Name(u32);

const KINDS: u32 = 8;

#[derive(Clone, Default)]
pub struct Pairs {
    text: Vec<u8>,
    all: Vec<Pair>,
    hashes: RandomState,
}

impl Pairs {
    /// Keeps a pair, and gives its names: whole, and as short as the lengths say.
    pub fn keep(&mut self, x: &[u8], y: &[u8], short: Range<usize>, no: u64) -> impl Iterator<Item = Name> + use<> {
        let long = [x, y].map(|side| u32::try_from(side.len()).expect("no answer is that long"));
        let number = u32::try_from(self.all.len()).ok().and_then(|n| n.checked_mul(KINDS));
        let number = number.expect("so many pairs fill the memory long before");
        self.all.push(Pair { at: self.text.len(), long, no });
        self.text.extend_from_slice(x);
        self.text.extend_from_slice(y);
        let kind = |n| (n + 1 - SHORT.start) as u32;
        short.map(kind).chain([0]).map(move |kind| Name(number + kind))
    }

    /// The original's name and the twin's.
    pub fn both(&self, name: Name) -> [&[u8]; 2] {
        let (pair, kind) = (&self.all[(name.0 / KINDS) as usize], (name.0 % KINDS) as usize);
        let [x, y] = pair.long.map(|n| n as usize);
        let (x, y) = self.text[pair.at..pair.at + x + y].split_at(x);
        if kind == 0 { [x, y] } else { [x, y].map(|side| &side[..SHORT.start + kind - 1]) }
    }

    pub fn learned(&self, name: Name) -> u64 {
        self.all[(name.0 / KINDS) as usize].no
    }

    /// How many bytes all of it takes.
    #[cfg(test)]
    pub fn weighs(&self) -> usize {
        self.text.capacity() + self.all.capacity() * size_of::<Pair>()
    }
}

/// The pairs by the name on one side: 0 for the original's, 1 for the twin's.
#[derive(Clone, Default)]
pub struct Side<const BY: usize> {
    of: HashTable<Name>,
}

impl<const BY: usize> Side<BY> {
    pub fn get(&self, pairs: &Pairs, name: &[u8]) -> Option<Name> {
        self.of.find(pairs.hashes.hash_one(name), |n| pairs.both(*n)[BY] == name).copied()
    }

    /// Gives the one that stood in its place.
    pub fn insert(&mut self, pairs: &Pairs, new: Name) -> Option<Name> {
        match self.entry(pairs, new) {
            Entry::Occupied(mut old) => Some(std::mem::replace(old.get_mut(), new)),
            Entry::Vacant(free) => {
                free.insert(new);
                None
            }
        }
    }

    /// The same, but whoever stands there stays.
    pub fn insert_if_new(&mut self, pairs: &Pairs, new: Name) {
        self.entry(pairs, new).or_insert(new);
    }

    #[cfg(test)]
    pub fn weighs(&self) -> usize {
        self.of.allocation_size()
    }

    pub fn remove(&mut self, pairs: &Pairs, name: &[u8]) {
        let found = self.of.find_entry(pairs.hashes.hash_one(name), |n| pairs.both(*n)[BY] == name);
        found.ok().map(OccupiedEntry::remove);
    }

    fn entry(&mut self, pairs: &Pairs, new: Name) -> Entry<'_, Name> {
        let name = pairs.both(new)[BY];
        let hash = |n: &Name| pairs.hashes.hash_one(pairs.both(*n)[BY]);
        self.of.entry(pairs.hashes.hash_one(name), |n| pairs.both(*n)[BY] == name, hash)
    }
}

/// One side of the pairs, to look names up in.
pub struct Book<'a, const BY: usize>(pub &'a Pairs, pub &'a Side<BY>);

impl<const BY: usize> Calls for Book<'_, BY> {
    fn call(&self, name: &[u8]) -> Option<&[u8]> {
        self.1.get(self.0, name).map(|n| self.0.both(n)[1 - BY])
    }

    fn is_empty(&self) -> bool {
        self.1.of.is_empty()
    }
}

impl<const BY: usize> Book<'_, BY> {
    pub fn all(&self) -> impl Iterator<Item = [&[u8]; 2]> {
        self.1.of.iter().map(|n| self.0.both(*n))
    }

    /// The same as it is now, for as long as it is needed.
    pub fn kept(&self) -> Kept<BY> {
        Kept { pairs: self.0.clone(), side: self.1.clone() }
    }
}

/// One side as it was at some moment.
#[derive(Clone, Default)]
pub struct Kept<const BY: usize> {
    pairs: Pairs,
    side: Side<BY>,
}

impl<const BY: usize> Calls for Kept<BY> {
    fn call(&self, name: &[u8]) -> Option<&[u8]> {
        self.side.get(&self.pairs, name).map(|n| self.pairs.both(n)[1 - BY])
    }

    fn is_empty(&self) -> bool {
        self.side.of.is_empty()
    }
}
