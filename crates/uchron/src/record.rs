//! Reads the journal back while the gate keeps writing it: each request in the gate's order, once both of its halves
//! are there, and the points and swaps between them.

use crate::{
    compare::Window,
    gate,
    http1::{Headers, Request, Response},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashMap},
    fs::File,
    io::{self, BufRead, BufReader},
    path::Path,
};

/// One request as the server got it, the answer it gave, and the machine's clock before and after.
#[derive(Clone)]
pub struct Record {
    pub no: u64,
    pub t0: f64,
    pub t1: f64,
    pub request: Request,
    pub response: Response,
}

/// A point taken while the gate was closed: it holds every request numbered below `next`, and none from `next` on.
pub struct Point {
    pub id: String,
    pub next: u64,
}

pub struct Tail {
    reader: BufReader<File>,
    partial: Vec<u8>,
    halves: HashMap<u64, (Option<Value>, Option<Value>)>,
    records: BTreeMap<u64, Record>,
    /// How many requests have both halves written, counted from 0 without a gap.
    pub complete: u64,
    pub points: Vec<Point>,
    pub window: Window,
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

fn record(q: &Value, a: &Value) -> io::Result<Record> {
    let no = q["no"].as_u64().ok_or_else(|| bad("a request without a number"))?;
    let (t0, t1) = (q["t0"].as_f64(), a["t1"].as_f64());
    let (Some(t0), Some(t1)) = (t0, t1) else {
        return Err(bad(format!("request {no} has no machine time, so it cannot be replayed faithfully")));
    };
    Ok(Record {
        no,
        t0,
        t1,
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
            points: Vec::new(),
            window: Window::default(),
        })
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
            match v["k"].as_str() {
                Some(k @ ("q" | "a")) => {
                    let no = v["no"].as_u64().ok_or_else(|| bad("a journal line without a number"))?;
                    let halves = self.halves.entry(no).or_default();
                    if k == "q" {
                        halves.0 = Some(v)
                    } else {
                        halves.1 = Some(v)
                    }
                    if let Some((Some(q), Some(a))) = self.halves.get(&no) {
                        let r = record(q, a)?;
                        self.window.add(r.t0, r.t1);
                        self.records.insert(no, r);
                        self.halves.remove(&no);
                    }
                }
                Some("point") => self.points.push(Point {
                    id: v["id"].as_str().unwrap_or_default().to_string(),
                    next: v["next"].as_u64().unwrap_or(0),
                }),
                _ => {}
            }
            while self.records.contains_key(&self.complete) {
                self.complete += 1;
            }
        }
    }

    /// What may be replayed next: the request numbered `no`, and when it only reads, the reads right after it as well,
    /// up to the next write and never into another second. The gate let such reads run side by side, so each of them
    /// saw the same data whatever their order, and one second of a held clock is right for all of them.
    pub fn turn(&self, no: u64, until: u64, longest: usize) -> Vec<Record> {
        let mut turn: Vec<Record> = Vec::new();
        for r in (no..until).map_while(|n| self.records.get(&n)).take(longest) {
            let alone = gate::writes(&r.request.method);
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
        assert_eq!(tail.point("pnt_1").map(|p| p.next), Some(1));
    }
}
