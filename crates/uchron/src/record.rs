//! Reads the journal back while the gate keeps writing it: each request in the gate's order, once both of its halves
//! are there, and the points and swaps between them.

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

pub struct Tail {
    reader: BufReader<File>,
    partial: Vec<u8>,
    halves: HashMap<u64, (Option<Value>, Option<Value>)>,
    records: BTreeMap<u64, Record>,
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

/// Both halves of request `no` as one. A time that is not known is taken to be `latest`.
fn record(no: u64, q: &Value, a: &Value, latest: f64) -> io::Result<Record> {
    let (t0, t1) = (q["t0"].as_f64(), a["t1"].as_f64());
    let silent = matches!(a["s"].as_u64(), None | Some(502..=504));
    let fate = match a["never"].as_bool() {
        Some(true) => Fate::Never,
        _ if silent || !a["e"].is_null() || t0.is_none() || t1.is_none() => Fate::Unknown,
        _ => Fate::Answered,
    };
    let t0 = t0.unwrap_or(latest);
    Ok(Record {
        no,
        t0,
        t1: t1.unwrap_or(t0).max(t0),
        fate,
        request: Request {
            method: q["m"].as_str().unwrap_or_default().to_string(),
            target: q["u"].as_str().unwrap_or_default().to_string(),
            version: q["v"].as_u64().unwrap_or(1) as u8,
            headers: headers(&q["h"]),
            body: body(&q["b"])?,
            framed: q["f"].as_bool().unwrap_or(false),
        },
        response: Response {
            status: a["s"].as_u64().unwrap_or(0) as u16,
            reason: a["r"].as_str().unwrap_or_default().to_string(),
            headers: headers(&a["h"]),
            body: body(&a["b"])?,
        },
    })
}

impl Tail {
    pub fn open(path: &Path) -> io::Result<Self> {
        Ok(Tail {
            reader: BufReader::new(File::open(path)?),
            partial: Vec::new(),
            halves: HashMap::new(),
            records: BTreeMap::new(),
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
        let open = (self.complete..self.next).filter(|no| !self.records.contains_key(no));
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
            self.whole += full.len() as u64;
            self.next = self.next.max(v["next"].as_u64().unwrap_or(0)).max(v["no"].as_u64().map_or(0, |no| no + 1));
            match v["k"].as_str() {
                Some(k @ ("q" | "a")) => {
                    let no = v["no"].as_u64().ok_or_else(|| bad("a journal line without a number"))?;
                    let never = v["never"] == true;
                    let halves = self.halves.entry(no).or_default();
                    if k == "q" {
                        halves.0 = Some(v)
                    } else {
                        halves.1 = Some(v)
                    }
                    if never && halves.0.is_none() {
                        halves.0 = Some(Value::Null); // it could not even be written down before it was turned away
                    }
                    if let Some((Some(q), Some(a))) = self.halves.get(&no) {
                        let r = record(no, q, a, self.latest)?;
                        if r.fate == Fate::Answered {
                            self.window.add(r.t0, r.t1);
                            self.latest = self.latest.max(r.t1);
                        }
                        self.records.insert(no, r);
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
            while self.records.contains_key(&self.complete) {
                self.complete += 1;
            }
        }
    }

    pub fn record(&self, no: u64) -> Option<&Record> {
        self.records.get(&no)
    }

    /// Every whole request from `no` on.
    pub fn since(&self, no: u64) -> impl Iterator<Item = &Record> {
        self.records.range(no..self.complete.max(no)).map(|(_, r)| r)
    }

    /// What may be replayed next: the request numbered `no`, and when it only reads, the reads right after it as well,
    /// up to the next write and never into another second. The gate let such reads run side by side, so each of them
    /// saw the same data whatever their order, and one second of a held clock is right for all of them.
    pub fn turn(&self, no: u64, until: u64, longest: usize) -> Vec<Record> {
        let mut turn: Vec<Record> = Vec::new();
        for r in (no..until).map_while(|n| self.records.get(&n)).take(longest) {
            let alone = gate::writes(&r.request.method) || r.fate != Fate::Answered;
            if turn.first().is_some_and(|f| alone || f.t0.floor() != r.t0.floor()) {
                break;
            }
            turn.push(r.clone());
            if alone {
                break;
            }
        }
        turn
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
        let r = tail.turn(0, 1, 1).remove(0);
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
