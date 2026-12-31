//! Reads the journal back while the gate keeps writing it: each request in the gate's order, once both of its halves
//! are there, and the points and swaps between them.
//!
//! What is kept in memory of a request is where its halves stand in the file, and when it came. A journal of many days
//! is far larger than the memory of the machine that watches.

use crate::{
    compare::Window,
    gate,
    http1::{Headers, Request, Response},
    names::{self, Tokens},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    fs::File,
    io::{self, BufRead, BufReader, Seek, SeekFrom, Write},
    os::unix::fs::{FileExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

/// What is known of how the server answered a request.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fate {
    Answered,
    /// It may have reached the application, but its answer is not known, or only says that the application did not
    /// answer. It is replayed, because it may have changed something, and nothing is compared.
    Unknown,
    /// It never reached the server, so a replay leaves it out.
    Never,
}

/// One request as the server got it, the answer it gave, and the machine's clock before and after.
#[derive(Clone)]
pub struct Record {
    pub no: u64,
    pub t0: f64,
    pub t1: f64,
    pub request: Request,
    pub response: Response,
    pub fate: Fate,
    /// Whether it may have changed something, as the gate judged it.
    pub writes: bool,
    /// For a read that ran beside writes: it saw every write before the first number, and none from the second on. What
    /// it saw of those between, nobody knows.
    pub beside: Option<(u64, u64)>,
}

impl Record {
    /// How many times the second turned while the machine was at it.
    pub fn turned(&self) -> f64 {
        (self.t1.floor() - self.t0.floor()).max(0.0)
    }
}

/// A point taken while the gate was closed: it holds every request numbered below `next`, and none from `next` on.
#[derive(Clone, Debug, Default)]
pub struct Point {
    pub id: String,
    pub next: u64,
    /// When it was taken, by the machine's clock.
    pub at: f64,
    /// Whether the gate took it of its own accord: those it may let go of again.
    pub own: bool,
    /// The machine it was taken of.
    pub of: Option<String>,
    /// What that machine had by then in the place of visitors' tokens from the machine before.
    pub tokens: Arc<Tokens>,
    /// Where its line stands in the journal, and the first request that machine got when a swap had put it in.
    pub line: u64,
    pub swapped: Option<u64>,
}

/// What somebody must know who reads the journal from a point on, because the lines before it are gone.
fn base(p: &Point) -> Value {
    let pairs = p.tokens.iter().map(|(a, b)| json!([STANDARD.encode(a), STANDARD.encode(b)]));
    json!({"line": p.line, "next": p.next, "at": p.at, "is": p.of, "swapped": p.swapped, "tokens": pairs.collect::<Vec<_>>()})
}

fn pairs(v: &Value) -> io::Result<Tokens> {
    v.as_array().into_iter().flatten().map(|p| Ok((body(&p[0])?, body(&p[1])?))).collect()
}

/// Gives the first `len` bytes of a file back to the disk. Everything after them stays where it is.
#[cfg(target_os = "linux")]
fn punch(file: &File, len: u64) -> io::Result<()> {
    use rustix::fs::FallocateFlags;
    Ok(rustix::fs::fallocate(file, FallocateFlags::PUNCH_HOLE | FallocateFlags::KEEP_SIZE, 0, len)?)
}

/// virtax runs on Linux. Elsewhere there are only journals to read, and their room is not given back.
#[cfg(not(target_os = "linux"))]
fn punch(_: &File, _: u64) -> io::Result<()> {
    Ok(())
}

/// The file that says where a journal begins, when its beginning is gone.
pub fn beginning(journal: &Path) -> PathBuf {
    journal.with_extension("begins.json")
}

/// No request is inside for longer: the server has five minutes to answer, and the clock is asked before and after.
const LONGEST: f64 = 330.0;
/// How many bytes of the journal one turn of a replay may take, unless a single request is larger.
const TURN: usize = 64 << 20;
/// And how many requests are read at once by whoever only wants to see all of them.
const FEW: usize = 64;

/// Requests by their numbers, without what they were answered.
pub type Asked = Vec<(u64, Request)>;

/// Where a line stands in the journal.
#[derive(Clone, Copy)]
struct Place {
    at: u64,
    len: usize,
}

/// One half of a request, while the other is not there yet: its place, its time, and what else is said of its fate.
#[derive(Clone, Copy)]
struct Half {
    place: Option<Place>,
    time: Option<f64>,
    /// Whether the machine never got the request, and whether its answer says nothing of the application.
    never: bool,
    silent: bool,
    writes: bool,
    beside: Option<(u64, u64)>,
}

/// What is known of a whole request without reading it.
#[derive(Clone, Copy)]
struct Entry {
    question: Option<Place>,
    answer: Option<Place>,
    /// What the machine answered that an undo brought back, where it is other than what the visitor was told.
    retold: Option<Place>,
    t0: f64,
    t1: f64,
    fate: Fate,
    writes: bool,
    /// As the gate wrote it down: for a read as in [`Record`], for a write the numbers given while it was inside.
    beside: Option<(u64, u64)>,
}

pub struct Tail {
    reader: BufReader<File>,
    /// The same file, to read any line of it again.
    file: File,
    partial: Vec<u8>,
    halves: HashMap<u64, (Option<Half>, Option<Half>)>,
    /// Every request from `first` up to `complete`, and those after it that are whole already.
    first: u64,
    entries: Vec<Entry>,
    early: BTreeMap<u64, Entry>,
    /// How many requests have both halves written, counted from 0 without a gap.
    pub complete: u64,
    /// The same, as far as everything that ran beside them is whole, too.
    settled: u64,
    /// The last number up to there which nobody's read goes across: see [`Tail::cut`].
    pub clean: u64,
    /// The number after the highest one seen.
    pub next: u64,
    /// The machine that answers since the newest `start` or `swap` line.
    pub machine: Option<String>,
    pub points: Vec<Point>,
    /// What each machine that a swap put in has in the place of visitors' tokens from the machine before.
    pub tokens: HashMap<String, Arc<Tokens>>,
    /// The first request the machine that answers now got, when a swap put it in.
    pub swapped: Option<u64>,
    pub window: Window,
    /// Where the first line stands that is not gone, and where the last whole line ends.
    begun: u64,
    whole: u64,
    /// The latest time any machine told, for a request whose own time is not known.
    latest: f64,
    pub written: Written,
}

/// How many codes from before the beginning of the journal are still known to be a visitor's own: a few dozen megabytes.
const RECALLED: usize = 1_000_000;

/// The codes that visitors wrote, as hashes, and in which request first. A clone sees the same.
#[derive(Default, Clone)]
pub struct Written(Arc<RwLock<HashMap<u64, u64>>>);

impl Written {
    fn add(&self, no: u64, part: &[u8]) {
        let mut codes = names::codes(part).peekable();
        if codes.peek().is_some() {
            let mut all = self.0.write().unwrap_or_else(|e| e.into_inner());
            codes.for_each(|code| _ = all.entry(names::hash(&code)).or_insert(no));
        }
    }

    /// Whether somebody wrote this code before that request.
    pub fn before(&self, no: u64, code: &[u8]) -> bool {
        self.0.read().unwrap_or_else(|e| e.into_inner()).get(&names::hash(code)).is_some_and(|first| *first < no)
    }

    /// Of what was written before that request, keeps no more than the newest codes. Gives them, the oldest first, for
    /// whoever reads a journal whose beginning is gone.
    fn recall(&self, no: u64, most: usize) -> Vec<u64> {
        let mut all = self.0.write().unwrap_or_else(|e| e.into_inner());
        let mut old: Vec<(u64, u64)> =
            all.iter().map(|(code, first)| (*first, *code)).filter(|(first, _)| *first < no).collect();
        old.sort_unstable();
        for (_, code) in old.drain(..old.len().saturating_sub(most)) {
            all.remove(&code);
        }
        old.into_iter().map(|(_, code)| code).collect()
    }

    /// The same read again, by a journal that begins with that request.
    fn recalled(v: &Value, begins: u64) -> Self {
        let codes = v.as_array().into_iter().flatten().filter_map(Value::as_u64).zip(0..);
        let all = codes.map(|(code, i): (u64, u64)| (code, i.min(begins.saturating_sub(1))));
        Written(Arc::new(RwLock::new(all.collect())))
    }
}

fn bad(why: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.into())
}

fn latin1(v: &Value) -> Vec<u8> {
    v.as_str().unwrap_or_default().chars().map(|c| c as u32 as u8).collect()
}

fn headers(v: &Value) -> Headers {
    v.as_array()
        .map(|all| all.iter().filter_map(|h| Some((h.get(0)?.as_str()?.to_string(), latin1(h.get(1)?)))).collect())
        .unwrap_or_default()
}

fn body(v: &Value) -> io::Result<Vec<u8>> {
    STANDARD.decode(v.as_str().unwrap_or_default()).map_err(|e| bad(format!("a body is not base64: {e}")))
}

/// Both halves of a request as one. A time that is not known is taken to be `latest`.
fn whole(q: Half, a: Half, latest: f64) -> Entry {
    let fate = match a.never {
        true => Fate::Never,
        false if a.silent || q.time.is_none() || a.time.is_none() => Fate::Unknown,
        false => Fate::Answered,
    };
    let t0 = q.time.unwrap_or(latest);
    // A clock that jumps while a request is inside tells nothing of how long it took.
    let t1 = a.time.filter(|t1| (0.0..LONGEST).contains(&(t1 - t0))).unwrap_or(t0);
    Entry { question: q.place, answer: a.place, retold: None, t0, t1, fate, writes: q.writes, beside: a.beside }
}

impl Tail {
    pub fn open(path: &Path) -> io::Result<Self> {
        let mut tail = Tail {
            reader: BufReader::new(File::open(path)?),
            file: File::open(path)?,
            partial: Vec::new(),
            halves: HashMap::new(),
            first: 0,
            entries: Vec::new(),
            early: BTreeMap::new(),
            complete: 0,
            settled: 0,
            clean: 0,
            next: 0,
            machine: None,
            points: Vec::new(),
            tokens: HashMap::new(),
            swapped: None,
            window: Window::default(),
            begun: 0,
            whole: 0,
            latest: 0.0,
            written: Written::default(),
        };
        match std::fs::read(beginning(path)) {
            Ok(base) => {
                let base: Value = serde_json::from_slice(&base).map_err(|e| bad(format!("where it begins: {e}")))?;
                let number = |k: &str| base[k].as_u64().ok_or_else(|| bad(format!("where it begins: no {k}")));
                (tail.whole, tail.first) = (number("line")?, number("next")?);
                (tail.complete, tail.settled, tail.next) = (tail.first, tail.first, tail.first);
                tail.clean = tail.first;
                (tail.swapped, tail.latest) = (base["swapped"].as_u64(), base["at"].as_f64().unwrap_or(0.0));
                tail.machine = base["is"].as_str().map(String::from);
                tail.tokens.insert(tail.machine.clone().unwrap_or_default(), Arc::new(pairs(&base["tokens"])?));
                tail.written = Written::recalled(&base["written"], tail.first);
                tail.begun = tail.whole;
                tail.reader.seek(SeekFrom::Start(tail.whole))?;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        Ok(tail)
    }

    /// Lets go of everything before the oldest point, in memory and on the disk, when that is worth `least` bytes and the
    /// requests from `needed` on stay. What the lines before it said is written down first, so that a journal that is
    /// read again from its new beginning says the same.
    pub fn forget(&mut self, path: &Path, needed: u64, least: u64) -> io::Result<u64> {
        // Every point that is left needs what came after it, so the oldest one decides.
        let Some(p) = self.points.iter().min_by_key(|p| p.line).filter(|p| p.next <= needed) else { return Ok(0) };
        let gone = p.line - self.begun;
        if gone < least.max(1) {
            return Ok(0);
        }
        let (to, new) = (beginning(path), beginning(path).with_extension("new"));
        let mut file = File::options().create(true).write(true).truncate(true).mode(0o600).open(&new)?;
        let mut base = base(p);
        base["written"] = json!(self.written.recall(p.next, RECALLED));
        file.write_all(base.to_string().as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&new, &to)?;
        self.begun = p.line;
        self.entries.drain(..(p.next - self.first) as usize);
        self.first = p.next;
        punch(&File::options().write(true).open(path)?, p.line)?;
        Ok(gone)
    }

    /// Goes back to the end of the last whole line, and tells where that is: what comes after it was never finished.
    pub fn back_to_whole(&mut self) -> io::Result<u64> {
        self.partial.clear();
        self.reader.seek(SeekFrom::Start(self.whole))
    }

    /// Every request that got a number but no second half, and whether its first half is there.
    pub fn unanswered(&self) -> Vec<(u64, bool)> {
        let open = (self.complete..self.next).filter(|no| !self.early.contains_key(no));
        open.map(|no| (no, self.halves.get(&no).is_some_and(|h| h.0.is_some()))).collect()
    }

    /// Reads whatever the gate wrote since the last call. A line still being written waits for the next call.
    pub fn poll(&mut self) -> io::Result<()> {
        let read = self.read_on();
        self.clean = self.cut(self.clean, self.settled);
        read
    }

    fn read_on(&mut self) -> io::Result<()> {
        loop {
            // Bytes, not text: the gate may be halfway through writing a line, even halfway through a character.
            if self.reader.read_until(b'\n', &mut self.partial)? == 0 || self.partial.last() != Some(&b'\n') {
                return Ok(());
            }
            let full = std::mem::take(&mut self.partial);
            let v: Value = serde_json::from_slice(&full).map_err(|e| bad(format!("a journal line: {e}")))?;
            let place = Place { at: self.whole, len: full.len() };
            self.whole += full.len() as u64;
            self.next = self.next.max(v["next"].as_u64().unwrap_or(0)).max(v["no"].as_u64().map_or(0, |no| no + 1));
            match v["k"].as_str() {
                Some(k @ ("q" | "a")) => {
                    let no = v["no"].as_u64().ok_or_else(|| bad("a journal line without a number"))?;
                    let half = Half {
                        place: Some(place),
                        time: v[if k == "q" { "t0" } else { "t1" }].as_f64(),
                        never: v["never"] == true,
                        silent: !v["e"].is_null() || matches!(v["s"].as_u64(), None | Some(502..=504)),
                        writes: v["w"] == true || v["m"].as_str().is_some_and(gate::writes),
                        beside: v["beside"][0].as_u64().zip(v["beside"][1].as_u64()),
                    };
                    let halves = self.halves.entry(no).or_default();
                    if k == "q" {
                        halves.0 = Some(half);
                        self.written.add(no, v["u"].as_str().unwrap_or_default().as_bytes());
                        self.written.add(no, &body(&v["b"])?);
                    } else {
                        halves.1 = Some(half)
                    }
                    if half.never && halves.0.is_none() {
                        halves.0 = Some(Half { place: None, ..half }); // it could not even be written down
                    }
                    if let (Some(q), Some(a)) = *halves {
                        let e = whole(q, a, self.latest);
                        if e.fate == Fate::Answered {
                            self.window.add(e.t0, e.t1);
                            self.latest = self.latest.max(e.t1);
                        }
                        self.early.insert(no, e);
                        self.halves.remove(&no);
                    }
                }
                Some("point") => self.points.push(Point {
                    id: v["id"].as_str().unwrap_or_default().to_string(),
                    next: v["next"].as_u64().unwrap_or(0),
                    at: v["at"].as_f64().unwrap_or(self.latest),
                    own: v["own"] == true,
                    of: self.machine.clone(),
                    tokens: self.tokens.get(self.machine.as_deref().unwrap_or_default()).cloned().unwrap_or_default(),
                    line: place.at,
                    swapped: self.swapped,
                }),
                Some("retold") => {
                    let at = v["of"].as_u64().and_then(|no| no.checked_sub(self.first));
                    if let Some(e) = at.and_then(|at| self.entries.get_mut(at as usize)) {
                        e.retold = Some(place);
                    }
                }
                Some("gone") => self.points.retain(|p| Some(p.id.as_str()) != v["id"].as_str()),
                Some(k @ ("start" | "swap")) => {
                    self.machine = v["is"].as_str().map(String::from);
                    if k == "swap" {
                        self.swapped = v["next"].as_u64();
                        self.tokens.insert(self.machine.clone().unwrap_or_default(), Arc::new(pairs(&v["tokens"])?));
                    }
                    self.latest = self.latest.max(v["at"].as_f64().unwrap_or(0.0));
                }
                _ => {}
            }
            while let Some(e) = self.early.remove(&self.complete) {
                self.entries.push(e);
                self.complete += 1;
            }
            let ready = |e: &Entry| e.beside.is_none_or(|(_, next)| next <= self.complete);
            while self.settled < self.complete && self.entry(self.settled).is_some_and(ready) {
                self.settled += 1;
            }
        }
    }

    fn line(&self, place: Option<Place>) -> io::Result<Value> {
        let Some(place) = place else { return Ok(Value::Null) };
        let mut line = vec![0; place.len];
        self.file.read_exact_at(&mut line, place.at)?;
        serde_json::from_slice(&line).map_err(|e| bad(format!("a journal line: {e}")))
    }

    fn entry(&self, no: u64) -> Option<&Entry> {
        self.entries.get(no.checked_sub(self.first)? as usize)
    }

    /// What request `no` asked for, when it is whole.
    pub fn request(&self, no: u64) -> io::Result<Option<Request>> {
        let Some(e) = self.entry(no) else { return Ok(None) };
        let q = self.line(e.question)?;
        Ok(Some(Request {
            method: q["m"].as_str().unwrap_or_default().to_string(),
            target: q["u"].as_str().unwrap_or_default().to_string(),
            version: q["v"].as_u64().unwrap_or(1) as u8,
            headers: headers(&q["h"]),
            body: body(&q["b"])?,
            framed: q["f"].as_bool().unwrap_or(false),
        }))
    }

    /// Request `no` for whoever replays it, when it is whole: with the answer of the machine whose data the twins have.
    /// That is another one than the visitor was given where an undo brought a machine back since.
    pub fn record(&self, no: u64) -> io::Result<Option<Record>> {
        self.with_answer(no, |e| e.retold.or(e.answer))
    }

    /// The same with the answer that the visitor was given, for whoever asks what people saw.
    pub fn seen(&self, no: u64) -> io::Result<Option<Record>> {
        self.with_answer(no, |e| e.answer)
    }

    fn with_answer(&self, no: u64, which: impl Fn(&Entry) -> Option<Place>) -> io::Result<Option<Record>> {
        let (Some(e), Some(request)) = (self.entry(no), self.request(no)?) else { return Ok(None) };
        let a = self.line(which(e))?;
        let beside = e.beside.filter(|_| !e.writes && e.fate == Fate::Answered);
        let response = Response {
            status: a["s"].as_u64().unwrap_or(0) as u16,
            reason: a["r"].as_str().unwrap_or_default().to_string(),
            headers: headers(&a["h"]),
            body: body(&a["b"])?,
        };
        Ok(Some(Record { no, t0: e.t0, t1: e.t1, fate: e.fate, writes: e.writes, beside, request, response }))
    }

    /// Where a replay may stop: the last number up to `until`, or else the first one after it, which no read goes across.
    /// A read that ran beside writes may stand before each of them or behind it, so whoever is to say where has to live
    /// through all of these in one go. `from` is such a number, and what this gives when there is no other yet.
    pub fn cut(&self, from: u64, until: u64) -> u64 {
        // What is looked at so far, what has to be, how far those reads go that began before the cut, and the others.
        let (mut best, mut looked, mut reach, mut held) = (from, from, from, from);
        let mut later: BTreeMap<u64, u64> = BTreeMap::new();
        for cut in from + 1..=self.settled {
            if cut > until && best > from {
                break;
            }
            // Who was let in beside a write before the cut has a number behind it.
            let last = self.entry(cut - 1).filter(|e| e.writes);
            let let_in = last.map(|e| match e.beside {
                Some((_, next)) => next,
                None => self.next_write(cut, self.complete).unwrap_or(self.complete),
            });
            reach = reach.max(cut).max(let_in.unwrap_or(0)).min(self.complete);
            for (first, next) in (looked..reach).filter_map(|no| self.goes_across(no)) {
                let to = later.entry(first).or_default();
                *to = next.max(*to);
            }
            looked = looked.max(reach);
            while let Some(began) = later.first_entry().filter(|began| *began.key() < cut) {
                held = held.max(began.remove());
            }
            if held <= cut {
                best = cut;
            }
        }
        best
    }

    /// Between which numbers the replay of a read must not stop: behind the first, and before the second.
    fn goes_across(&self, no: u64) -> Option<(u64, u64)> {
        let e = self.entry(no).filter(|e| !e.writes && e.fate == Fate::Answered)?;
        let (since, next) = e.beside?;
        Some((self.next_write(since, next).map_or(no, |write| write.min(no)), next))
    }

    pub fn is_write(&self, no: u64) -> bool {
        self.whether(no, |writes, _| writes)
    }

    /// Whether something is so of a request that is whole: that it may have changed something, and its fate.
    pub fn whether(&self, no: u64, so: impl Fn(bool, Fate) -> bool) -> bool {
        self.entry(no).is_some_and(|e| so(e.writes, e.fate))
    }

    /// The first write from `no` on and before `until`.
    pub fn next_write(&self, no: u64, until: u64) -> Option<u64> {
        (no.max(self.first)..until.min(self.complete)).find(|no| self.is_write(*no))
    }

    /// The reads numbered after the write `no` that were let in before it was answered, and may have seen the data as it
    /// was before.
    pub fn beside(&self, no: u64) -> io::Result<Vec<Record>> {
        self.numbers_beside(no).filter_map(|n| self.record(n).transpose()).collect()
    }

    /// Whether a request was answered after another one was.
    pub fn answered_after(&self, no: u64, other: u64) -> bool {
        let at = |no| Some(self.entry(no)?.answer?.at);
        at(no) > at(other)
    }

    pub fn numbers_beside(&self, no: u64) -> impl DoubleEndedIterator<Item = u64> + '_ {
        // A gate that was killed did not write down how far that goes: no further than the next write.
        let told = self.entry(no).and_then(|e| e.beside).map(|(_, next)| next);
        let until = told.unwrap_or_else(|| {
            (no + 1..self.complete).find(|n| self.entry(*n).is_some_and(|e| e.writes)).unwrap_or(self.complete)
        });
        let early =
            move |e: &Entry| !e.writes && e.fate == Fate::Answered && e.beside.is_some_and(|(since, _)| since <= no);
        (no + 1..until).filter(move |n| self.entry(*n).is_some_and(early))
    }

    /// Every whole request from `no` on that came at or after `at`, one after the other.
    pub fn since(&self, no: u64, at: f64) -> impl Iterator<Item = io::Result<Record>> {
        let later = (no.max(self.first)..self.complete).filter(move |no| self.entry(*no).is_some_and(|e| e.t0 >= at));
        later.filter_map(|no| self.seen(no).transpose())
    }

    /// The reads before `until` that somebody was answered, but for those that came before `at` and those of which it is
    /// not sure yet what they saw.
    pub fn reads(&self, at: f64, until: u64) -> impl Iterator<Item = io::Result<Record>> {
        let read = move |e: &Entry| !e.writes && e.fate == Fate::Answered && e.t0 >= at;
        let reads = (self.first..self.clean.min(until)).filter(move |no| self.entry(*no).is_some_and(read));
        reads.filter_map(|no| self.seen(no).transpose())
    }

    /// The writes from `no` on and before `until` that may have reached the machine.
    pub fn writes(&self, no: u64, until: u64) -> Vec<u64> {
        let write = |no: &u64| self.whether(*no, |writes, fate| writes && fate != Fate::Never);
        (no.max(self.first)..until.min(self.complete)).filter(write).collect()
    }

    /// Every request from `no` on and before `until` that may have reached the machine.
    pub fn numbers(&self, no: u64, until: u64) -> Vec<u64> {
        let there = |no: &u64| self.whether(*no, |_, fate| fate != Fate::Never);
        (no.max(self.first)..until.min(self.complete)).filter(there).collect()
    }

    /// The writes from `no` up to `until` whose answer never came, though they may have reached the machine.
    pub fn doubtful(&self, no: u64, until: u64) -> Vec<u64> {
        let open = |no: &u64| self.entry(*no).is_some_and(|e| e.writes && e.fate == Fate::Unknown);
        (no.max(self.first)..until.min(self.complete)).filter(open).collect()
    }

    /// The writes from `no` up to and with `last` that a second turned in: when each came, and when it was answered.
    pub fn turned(&self, no: u64, last: u64) -> Vec<(u64, f64, f64)> {
        let turned = |no: u64| {
            let e = self.entry(no).filter(|e| e.writes && e.fate == Fate::Answered && e.t1.floor() > e.t0.floor())?;
            Some((no, e.t0, e.t1))
        };
        (no.max(self.first)..(last + 1).min(self.complete)).filter_map(turned).collect()
    }

    /// What may be replayed next: the request numbered `no`, and when it only reads, the reads right after it as well,
    /// up to the next write and never into another second. The gate let such reads run side by side, so each of them
    /// saw the same data whatever their order, and one second of a held clock is right for all of them.
    /// Large ones come alone or in small company: a turn is held in memory whole.
    pub fn turn(&self, no: u64, until: u64, longest: usize) -> io::Result<Vec<Record>> {
        let Some(first) = self.entry(no).filter(|_| no < until) else { return Ok(Vec::new()) };
        let alone = |e: &Entry| e.writes || e.fate != Fate::Answered;
        let second = first.t0.floor();
        let company = |no: &u64| self.entry(*no).is_some_and(|e| !alone(e) && e.t0.floor() == second);
        let more = if alone(first) { 0 } else { longest.saturating_sub(1) };
        let mut held = self.size(no);
        let fits = |no: &u64| {
            held += self.size(*no);
            held <= TURN
        };
        let numbers = std::iter::once(no).chain((no + 1..until).take_while(company).take(more).take_while(fits));
        numbers.filter_map(|no| self.record(no).transpose()).collect()
    }

    /// How much of the journal a request and its answer take.
    fn size(&self, no: u64) -> usize {
        let halves = self.entry(no).map_or([None; 3], |e| [e.question, e.answer, e.retold]);
        halves.into_iter().flatten().map(|place| place.len).sum()
    }

    /// The next requests from `no` on that take no more than so many bytes, or one that is larger by itself, and where to
    /// go on behind them. Nothing when there is none any more.
    pub fn few(&self, no: u64, bytes: usize) -> io::Result<Option<(Vec<Record>, u64)>> {
        let (first, mut held) = (no.max(self.first), 0);
        let fits = |no: &u64| {
            held += self.size(*no);
            held <= bytes || *no == first
        };
        let numbers: Vec<u64> = (first..self.complete).take(FEW).take_while(fits).collect();
        let Some(last) = numbers.last() else { return Ok(None) };
        let twice = |no: &u64| self.entry(*no).is_some_and(|e| e.retold.is_some());
        let again = numbers.iter().filter(|no| twice(no)).map(|no| self.seen(*no));
        let all: io::Result<Vec<Record>> =
            numbers.iter().map(|no| self.record(*no)).chain(again).filter_map(Result::transpose).collect();
        Ok(Some((all?, last + 1)))
    }

    /// What the next requests from `no` on and before `until` asked for, in no more than so many bytes or one that is larger,
    /// and where to go on behind them. Nothing when there is none any more. Their answers are not read.
    pub fn asked(&self, no: u64, until: u64, bytes: usize) -> io::Result<Option<(Asked, u64)>> {
        let (first, mut held) = (no.max(self.first), 0);
        let fits = |no: &u64| {
            held += self.asks(*no);
            held <= bytes || *no == first
        };
        let numbers: Vec<u64> = (first..until.min(self.complete)).take(FEW).take_while(fits).collect();
        let Some(last) = numbers.last() else { return Ok(None) };
        let all: io::Result<Asked> =
            numbers.iter().filter_map(|no| Some(self.request(*no).transpose()?.map(|r| (*no, r)))).collect();
        Ok(Some((all?, last + 1)))
    }

    /// The first of at most so many requests before `no` whose questions take no more than so many bytes together.
    pub fn back(&self, no: u64, most: u64, bytes: usize) -> u64 {
        let mut held = 0;
        let fits = |no: &u64| {
            held += self.asks(*no);
            held <= bytes
        };
        (no.saturating_sub(most).max(self.first)..no).rev().take_while(fits).last().unwrap_or(no)
    }

    /// How much of the journal a request takes without its answer.
    fn asks(&self, no: u64) -> usize {
        self.entry(no).and_then(|e| e.question).map_or(0, |place| place.len)
    }

    pub fn point(&self, id: &str) -> Option<&Point> {
        self.points.iter().rev().find(|p| p.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    #[test]
    fn the_newest_codes_from_a_part_of_the_journal_that_is_gone_are_still_known() {
        let written = Written::default();
        let code = |n: u64| format!("account{n:013}").into_bytes();
        (0..5).for_each(|no| written.add(no, &code(no)));
        let kept = json!(written.recall(4, 3));
        let again = Written::recalled(&kept, 4);
        for (all, last) in [(&written, true), (&again, false)] {
            let known: Vec<bool> = (0..5).map(|no| all.before(5, &code(no))).collect();
            assert_eq!(known, [false, true, true, true, last], "three from before, and what came since");
        }
        assert!(!written.before(4, &code(4)), "that was written later");
        assert_eq!(
            json!(again.recall(4, 2)),
            json!([names::hash(&code(2)), names::hash(&code(3))]),
            "the oldest goes first"
        );
    }

    #[test]
    fn a_clock_that_jumps_while_a_request_is_inside_explains_no_time() {
        for (t1, told) in [(6.5, 6.5), (4.0, 5.0), (5e9, 5.0)] {
            let half =
                |time| Half { time: Some(time), place: None, never: false, silent: false, writes: false, beside: None };
            let e = whole(half(5.0), half(t1), 0.0);
            assert_eq!((e.t0, e.t1), (5.0, told), "answered at {t1}");
        }
    }

    #[test]
    fn a_replay_stops_only_where_no_read_goes_across() {
        let path = std::env::temp_dir().join(format!("uchron-cut-test-{}.jsonl", std::process::id()));
        // Writes at 1, 3 and 6. Somebody looks from before the first until the second is begun, somebody else beside the
        // second only, and the last one before the third comes and is told of it.
        let (writes, beside) = ([1, 3, 6], [(2, (1, 4)), (4, (2, 4)), (5, (4, 7))]);
        let q =
            |no: u64| json!({"k": "q", "no": no, "t0": 5.0, "m": if writes.contains(&no) { "POST" } else { "GET" }});
        let a = |no: u64| {
            let ran = match no {
                1 => json!([2, 3]),
                3 => json!([4, 5]),
                _ => json!(beside.iter().find(|(r, _)| *r == no).map(|(_, b)| b)),
            };
            json!({"k": "a", "no": no, "t1": 5.0, "s": 200, "beside": ran})
        };
        let mut file = File::create(&path).unwrap();
        let mut say = |lines: Vec<Value>| lines.iter().for_each(|l| writeln!(file, "{l}").unwrap());
        say((0..8).map(q).collect());
        let mut tail = Tail::open(&path).unwrap();
        for (answered, clean) in [(vec![0, 1], 1), (vec![2, 3], 1), (vec![4], 5), (vec![6, 7], 5), (vec![5], 8)] {
            say(answered.iter().copied().map(a).collect());
            tail.poll().unwrap();
            assert_eq!(tail.clean, clean, "with {answered:?}");
        }
        std::fs::remove_file(&path).unwrap();
        assert_eq!([1, 2, 3, 4, 5, 6, 7, 8].map(|until| tail.cut(0, until)), [1, 1, 1, 4, 5, 5, 7, 8]);
        assert_eq!([2, 3, 4].map(|until| tail.cut(1, until)), [4, 4, 4], "the first one after it, when there is none");
        assert_eq!(tail.cut(5, 6), 7);
        assert_eq!(tail.cut(8, 9), 8, "nothing came since");
    }

    #[test]
    fn a_line_written_in_pieces_is_read_once_whole() {
        let dir = std::env::temp_dir().join(format!("uchron-record-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("journal.jsonl");
        let mut f = File::create(&path).unwrap();
        let mut tail = Tail::open(&path).unwrap();
        let q = json!({"k": "q", "no": 0, "t0": 1.25, "m": "GET", "u": "/caf\u{e9}", "v": 1,
                       "h": [["Host", "t"]], "f": false, "b": ""})
        .to_string()
            + "\n";
        let a = json!({"k": "a", "no": 0, "t1": 1.5, "s": 200, "r": "OK", "h": [], "b": "b2s="}).to_string() + "\n";
        let point = json!({"k": "point", "id": "pnt_1", "next": 1}).to_string() + "\n";
        let cut = q.find('\u{e9}').unwrap() + 1; // inside the two bytes of the é
        f.write_all(&q.as_bytes()[..cut]).unwrap();
        tail.poll().unwrap();
        f.write_all(&q.as_bytes()[cut..]).unwrap();
        f.write_all(&a.as_bytes()[..9]).unwrap();
        tail.poll().unwrap();
        assert_eq!(tail.complete, 0, "half an answer is no answer");
        f.write_all(&a.as_bytes()[9..]).unwrap();
        f.write_all(point.as_bytes()).unwrap();
        tail.poll().unwrap();
        assert_eq!(tail.complete, 1);
        let r = tail.turn(0, 1, 1).unwrap().remove(0);
        assert_eq!(
            (r.request.target.as_str(), r.t0, r.t1, r.response.body.as_slice()),
            ("/caf\u{e9}", 1.25, 1.5, &b"ok"[..])
        );
        assert_eq!(tail.point("pnt_1").map(|p| (p.next, p.at, p.own)), Some((1, 1.5, false)), "one without a time");
        f.write_all((json!({"k": "gone", "id": "pnt_1"}).to_string() + "\n").as_bytes()).unwrap();
        tail.poll().unwrap();
        assert!(tail.point("pnt_1").is_none(), "nobody can go back to a point that was let go of");
    }

    /// A machine that undo put back has learned what visitors were told in its absence. A twin born from before that
    /// lives through those requests itself, and would be taken for a liar when it gives them names of its own.
    #[test]
    fn a_point_knows_no_name_that_its_machine_learned_later() {
        let path = std::env::temp_dir().join(format!("uchron-names-test-{}.jsonl", std::process::id()));
        let swap = |next: u64, is: &str, tokens: Value| json!({"k": "swap", "next": next, "to": is, "is": is, "tokens": tokens});
        let point = |id: &str, next: u64| json!({"k": "point", "id": id, "next": next, "at": 5.0, "own": true});
        let (first, later) = (json!([["YQ==", "Yg=="]]), json!([["YQ==", "Yg=="], ["Yw==", "ZA=="]]));
        let lines = [
            json!({"k": "start", "is": "shop", "at": 5.0}),
            point("before", 0),
            swap(0, "patched", first),
            point("patched", 0),
            swap(0, "shop", later),
            point("after", 0),
        ];
        std::fs::write(&path, lines.map(|l| l.to_string() + "\n").concat()).unwrap();
        let mut tail = Tail::open(&path).unwrap();
        tail.poll().unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            tail.points.iter().map(|p| (p.id.as_str(), p.tokens.len())).collect::<Vec<_>>(),
            [("before", 0), ("patched", 1), ("after", 2)]
        );
    }

    #[test]
    fn a_journal_forgets_what_no_point_needs_and_says_the_same_as_before() {
        use std::os::unix::fs::MetadataExt;
        let dir = std::env::temp_dir().join(format!("uchron-forget-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("journal.jsonl");
        let mut f = File::create(&path).unwrap();
        let mut say = |v: Value| f.write_all((v.to_string() + "\n").as_bytes()).unwrap();
        let page = STANDARD.encode(vec![b'x'; 60_000]);
        say(json!({"k": "start", "is": "mch_1", "at": 5.0}));
        for no in 0..40 {
            if no == 10 {
                say(json!({"k": "swap", "next": 10, "to": "b", "is": "mch_2", "tokens": [["YQ==", "Yg=="]]}));
            }
            if no % 10 == 5 {
                say(json!({"k": "point", "id": format!("pnt_{no}"), "next": no, "at": 5.0 + no as f64, "own": true}));
            }
            say(
                json!({"k": "q", "no": no, "t0": 5.0 + no as f64, "m": "GET", "u": format!("/{no}"), "h": [], "b": ""}),
            );
            say(json!({"k": "a", "no": no, "t1": 5.5 + no as f64, "s": 200, "h": [], "b": page}));
        }
        let mut tail = Tail::open(&path).unwrap();
        tail.poll().unwrap();
        assert_eq!(tail.forget(&path, 40, 1).unwrap(), tail.points[0].line, "all before the oldest point");
        say(json!({"k": "gone", "id": "pnt_5"}));
        say(json!({"k": "gone", "id": "pnt_15"}));
        tail.poll().unwrap();
        let before = std::fs::metadata(&path).unwrap();
        assert_eq!(tail.forget(&path, 20, 1).unwrap(), 0, "somebody needs a request before the oldest point");
        assert_eq!(tail.forget(&path, 40, u64::MAX).unwrap(), 0, "not worth it");
        assert!(tail.forget(&path, 40, 1).unwrap() > 1_000_000);
        let after = std::fs::metadata(&path).unwrap();
        assert_eq!(after.len(), before.len());
        let room = after.blocks() * 512;
        assert!(room < after.len() / 2 || cfg!(not(target_os = "linux")), "the disk has its room back");
        let mut again = Tail::open(&path).unwrap();
        again.poll().unwrap();
        for t in [&tail, &again] {
            assert_eq!((t.complete, t.next, t.machine.as_deref(), t.swapped), (40, 40, Some("mch_2"), Some(10)));
            assert_eq!(
                t.points.iter().map(|p| (p.id.as_str(), p.next)).collect::<Vec<_>>(),
                [("pnt_25", 25), ("pnt_35", 35)]
            );
            assert!(t.points.iter().all(|p| p.tokens[&b"a"[..]] == b"b"));
            assert!(t.record(24).unwrap().is_none());
            assert_eq!(t.record(25).unwrap().unwrap().request.target, "/25");
            assert_eq!(t.since(0, 0.0).count(), 15);
            assert_eq!(t.turn(39, 40, 9).unwrap()[0].response.body.len(), 60_000);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
