//! Reads the journal back while the gate keeps writing it: each request in the gate's order, once both of its halves
//! are there, and the points and swaps between them.
//!
//! What is kept in memory of a request is where its halves stand in the file, and when it came. A journal of many days
//! is far larger than the memory of the machine that watches.

use crate::{
    compare::Window,
    gate,
    http1::{Headers, Request, Response},
    names::Tokens,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    fs::File,
    io::{self, BufRead, BufReader, Seek, SeekFrom},
    os::unix::fs::FileExt,
    path::Path,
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
}

/// A point taken while the gate was closed: it holds every request numbered below `next`, and none from `next` on.
#[derive(Clone, Debug)]
pub struct Point {
    pub id: String,
    pub next: u64,
    /// When it was taken, by the machine's clock.
    pub at: f64,
    /// Whether the gate took it of its own accord: those it may let go of again.
    pub own: bool,
    /// The machine it was taken of.
    pub of: Option<String>,
}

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
}

/// What is known of a whole request without reading it.
#[derive(Clone, Copy)]
struct Entry {
    question: Option<Place>,
    answer: Option<Place>,
    t0: f64,
    t1: f64,
    fate: Fate,
    writes: bool,
}

pub struct Tail {
    reader: BufReader<File>,
    /// The same file, to read any line of it again.
    file: File,
    partial: Vec<u8>,
    halves: HashMap<u64, (Option<Half>, Option<Half>)>,
    /// Every request up to `complete`, and those after it that are whole already.
    entries: Vec<Entry>,
    early: BTreeMap<u64, Entry>,
    /// How many requests have both halves written, counted from 0 without a gap.
    pub complete: u64,
    /// The number after the highest one seen.
    pub next: u64,
    /// The machine that answers since the newest `start` or `swap` line.
    pub machine: Option<String>,
    pub points: Vec<Point>,
    /// What each machine that a swap put in has in the place of visitors' tokens from the machine before.
    pub tokens: HashMap<String, Tokens>,
    /// The first request the machine that answers now got, when a swap put it in.
    pub swapped: Option<u64>,
    pub window: Window,
    /// Where the last whole line ends.
    whole: u64,
    /// The latest time any machine told, for a request whose own time is not known.
    latest: f64,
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
    let t1 = a.time.unwrap_or(t0).max(t0);
    Entry { question: q.place, answer: a.place, t0, t1, fate, writes: q.writes }
}

impl Tail {
    pub fn open(path: &Path) -> io::Result<Self> {
        Ok(Tail {
            reader: BufReader::new(File::open(path)?),
            file: File::open(path)?,
            partial: Vec::new(),
            halves: HashMap::new(),
            entries: Vec::new(),
            early: BTreeMap::new(),
            complete: 0,
            next: 0,
            machine: None,
            points: Vec::new(),
            tokens: HashMap::new(),
            swapped: None,
            window: Window::default(),
            whole: 0,
            latest: 0.0,
        })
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
                        writes: v["m"].as_str().is_some_and(gate::writes),
                    };
                    let halves = self.halves.entry(no).or_default();
                    if k == "q" {
                        halves.0 = Some(half)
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
                }),
                Some("gone") => self.points.retain(|p| Some(p.id.as_str()) != v["id"].as_str()),
                Some(k @ ("start" | "swap")) => {
                    self.machine = v["is"].as_str().map(String::from);
                    if k == "swap" {
                        self.swapped = v["next"].as_u64();
                        let pairs = v["tokens"].as_array().into_iter().flatten();
                        let tokens = pairs.map(|p| Ok((body(&p[0])?, body(&p[1])?))).collect::<io::Result<Tokens>>()?;
                        self.tokens.insert(self.machine.clone().unwrap_or_default(), tokens);
                    }
                    self.latest = self.latest.max(v["at"].as_f64().unwrap_or(0.0));
                }
                _ => {}
            }
            while let Some(e) = self.early.remove(&self.complete) {
                self.entries.push(e);
                self.complete += 1;
            }
        }
    }

    fn line(&self, place: Option<Place>) -> io::Result<Value> {
        let Some(place) = place else { return Ok(Value::Null) };
        let mut line = vec![0; place.len];
        self.file.read_exact_at(&mut line, place.at)?;
        serde_json::from_slice(&line).map_err(|e| bad(format!("a journal line: {e}")))
    }

    /// Request `no` as it stands in the journal, when it is whole.
    pub fn record(&self, no: u64) -> io::Result<Option<Record>> {
        let Some(e) = self.entries.get(no as usize) else { return Ok(None) };
        let (q, a) = (self.line(e.question)?, self.line(e.answer)?);
        let request = Request {
            method: q["m"].as_str().unwrap_or_default().to_string(),
            target: q["u"].as_str().unwrap_or_default().to_string(),
            version: q["v"].as_u64().unwrap_or(1) as u8,
            headers: headers(&q["h"]),
            body: body(&q["b"])?,
            framed: q["f"].as_bool().unwrap_or(false),
        };
        let response = Response {
            status: a["s"].as_u64().unwrap_or(0) as u16,
            reason: a["r"].as_str().unwrap_or_default().to_string(),
            headers: headers(&a["h"]),
            body: body(&a["b"])?,
        };
        Ok(Some(Record { no, t0: e.t0, t1: e.t1, fate: e.fate, request, response }))
    }

    /// Every whole request from `no` on that came at or after `at`, one after the other.
    pub fn since(&self, no: u64, at: f64) -> impl Iterator<Item = io::Result<Record>> {
        let later = (no..self.complete).filter(move |no| self.entries[*no as usize].t0 >= at);
        later.filter_map(|no| self.record(no).transpose())
    }

    /// What may be replayed next: the request numbered `no`, and when it only reads, the reads right after it as well,
    /// up to the next write and never into another second. The gate let such reads run side by side, so each of them
    /// saw the same data whatever their order, and one second of a held clock is right for all of them.
    pub fn turn(&self, no: u64, until: u64, longest: usize) -> io::Result<Vec<Record>> {
        let entry = |no: u64| self.entries.get(no as usize);
        let Some(first) = entry(no).filter(|_| no < until) else { return Ok(Vec::new()) };
        let alone = |e: &Entry| e.writes || e.fate != Fate::Answered;
        let second = first.t0.floor();
        let company = |no: &u64| entry(*no).is_some_and(|e| !alone(e) && e.t0.floor() == second);
        let more = if alone(first) { 0 } else { longest.saturating_sub(1) };
        let numbers = std::iter::once(no).chain((no + 1..until).take_while(company).take(more));
        numbers.filter_map(|no| self.record(no).transpose()).collect()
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
}
