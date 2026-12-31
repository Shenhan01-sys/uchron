//! The journal: one line of JSON when a request goes in, one when its answer comes back, each with the number the gate
//! gave the request. Replaying in that order reaches the same data, because a request that may write had the gate to
//! itself.
//!
//! An answer line with `e` says why nobody knows the answer, and one with `never` that the request never reached the
//! server. So every number has an end, whatever broke in between, and a gate that starts again carries the journal on.
//!
//! `t0` and `t1` are the machine's wall clock, `g0` and `g1` the gate's own steady clock, in seconds since the gate
//! started (the `start` line says when that was). Bodies are base64. Header names and values are kept byte for byte,
//! as Latin-1 strings. The journal holds passwords and customers' data, so only its owner may read it.

use crate::{
    http1::{Request, Response},
    names::Tokens,
    record::{Tail, beginning},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::Mutex,
};

pub struct Journal {
    out: Mutex<Out>,
    path: PathBuf,
    /// Held for as long as this gate lives: two gates that write one journal would number their requests alike.
    _only: File,
}

struct Out {
    file: File,
    /// Where the last line that was written whole ends.
    whole: u64,
    /// What could not be written when it happened, and goes before the next line: without it, a request would have a
    /// number and no end, and nothing after it could be replayed.
    owed: Vec<Value>,
}

impl Out {
    fn put(&mut self, lines: &[&Value]) -> io::Result<()> {
        let mut bytes = Vec::new();
        for line in self.owed.iter().chain(lines.iter().copied()) {
            serde_json::to_writer(&mut bytes, line).map_err(io::Error::other)?;
            bytes.push(b'\n');
        }
        if let Err(e) = self.file.write_all(&bytes) {
            let _ = self.file.set_len(self.whole);
            return Err(e);
        }
        self.whole += bytes.len() as u64;
        self.owed.clear();
        Ok(())
    }
}

/// The second half of a request that never reached the server.
fn never(no: u64) -> Value {
    json!({"k": "a", "no": no, "never": true})
}

/// The second half of a request whose answer nobody knows.
fn lost(no: u64, why: &str) -> Value {
    json!({"k": "a", "no": no, "e": why})
}

fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

fn headers<'a>(all: impl IntoIterator<Item = &'a (String, Vec<u8>)>) -> Value {
    Value::Array(all.into_iter().map(|(k, v)| json!([k, latin1(v)])).collect())
}

impl Journal {
    /// The journal of the machine `is`, carried on where an earlier gate left it, and a reader that has read all of
    /// it. A journal that is another machine's, or damaged, is set aside whole.
    pub fn open(dir: &Path, name: &str, is: &str, upstream: &str) -> io::Result<(Self, Tail)> {
        fs::create_dir_all(dir)?;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        let only = OpenOptions::new().create(true).append(true).mode(0o600).open(dir.join("lock"))?;
        only.try_lock().map_err(|_| io::Error::other(format!("another gate writes to {} already", dir.display())))?;
        let path = dir.join("journal.jsonl");
        let mut earlier = None;
        if fs::metadata(&path).is_ok_and(|m| m.len() > 0) {
            let why = match Tail::open(&path).and_then(|mut t| t.poll().map(|()| t)) {
                Ok(t) if t.machine.as_deref() == Some(is) => {
                    earlier = Some(t);
                    None
                }
                Ok(_) => Some("it is another machine's".to_string()),
                Err(e) => Some(format!("it is damaged ({e})")),
            };
            if let Some(why) = why {
                let aside = dir.join(format!("journal-{:.6}.jsonl", crate::gate::now()));
                fs::rename(&path, &aside)?;
                let _ = fs::rename(beginning(&path), beginning(&aside));
                eprintln!(
                    "uchron: {} is set aside, because {why}: no patch can go in from its points",
                    aside.display()
                );
            }
        }
        let file = OpenOptions::new().create(true).append(true).mode(0o600).open(&path)?;
        let mut tail = match earlier {
            Some(tail) => tail,
            None => Tail::open(&path)?,
        };
        let whole = tail.back_to_whole()?;
        file.set_len(whole)?;
        let journal = Journal { out: Mutex::new(Out { file, whole, owed: Vec::new() }), path, _only: only };
        for (no, came) in tail.unanswered() {
            journal.write(&if came { lost(no, "the gate stopped before the answer came") } else { never(no) })?;
        }
        journal.write(&json!({
            "k": "start",
            "machine": name,
            "is": is,
            "upstream": upstream,
            "at": crate::gate::now(),
            "uchron": env!("CARGO_PKG_VERSION"),
        }))?;
        tail.poll()?;
        Ok((journal, tail))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The request as the server gets it. When it cannot be written, the server never gets it.
    pub fn request(&self, no: u64, t0: Option<f64>, g0: f64, write: bool, req: &Request, by: &str) -> io::Result<()> {
        let written = self.write(&json!({
            "k": "q", "no": no, "t0": t0, "g0": g0, "w": write, "by": by,
            "m": req.method, "u": req.target, "v": req.version,
            "h": headers(req.forwarded_headers()), "f": req.framed, "b": STANDARD.encode(&req.body),
        }));
        if written.is_err() {
            self.owe(never(no));
        }
        written
    }

    /// The answer as the server gave it, every header included.
    /// `beside` is what ran beside it, as the gate tells it.
    pub fn answer(&self, no: u64, t1: Option<f64>, g1: f64, res: &Response, beside: Option<(u64, u64)>) {
        let mut line = json!({
            "k": "a", "no": no, "t1": t1, "g1": g1,
            "s": res.status, "r": res.reason, "h": headers(&res.headers), "b": STANDARD.encode(&res.body), "e": null,
        });
        line.as_object_mut().into_iter().for_each(|l| l.extend(beside.map(|b| ("beside".to_string(), json!(b)))));
        self.end(no, line);
    }

    /// The server gave no answer: `reached` tells whether the request may have got there.
    pub fn silence(&self, no: u64, reached: bool, why: &str, beside: Option<(u64, u64)>) {
        let mut line = if reached { lost(no, why) } else { never(no) };
        line.as_object_mut().into_iter().for_each(|l| l.extend(beside.map(|b| ("beside".to_string(), json!(b)))));
        self.end(no, line);
    }

    fn end(&self, no: u64, line: Value) {
        if let Err(e) = self.write(&line) {
            eprintln!("uchron: answer {no} is not in the journal: {e}");
            self.owe(if line["never"] == true { line } else { lost(no, "the answer could not be written down") });
        }
    }

    /// A time the gate was closed, how long it waited before that for the requests inside, and the number the next
    /// request will get.
    pub fn hold(&self, waited: f64, g0: f64, g1: f64, next: u64) {
        if let Err(e) = self.write(&json!({"k": "hold", "waited": waited, "g0": g0, "g1": g1, "next": next})) {
            eprintln!("uchron: a hold is not in the journal: {e}");
        }
    }

    /// A point taken while the gate was closed: it holds every request numbered below `next`. `at` is the machine's
    /// clock then, and `own` tells that nobody asked for it.
    pub fn point(&self, id: &str, next: u64, at: f64, own: bool) -> io::Result<()> {
        self.write(&json!({"k": "point", "id": id, "next": next, "at": at, "own": own}))
    }

    /// A point that virtax no longer has.
    pub fn gone(&self, id: &str) -> io::Result<()> {
        self.write(&json!({"k": "gone", "id": id}))
    }

    /// From request `next` on, the machine `is`, named `to`, answers. A twin born from a point of it needs `tokens`,
    /// what it has in the place of visitors' tokens from the machine before, or it would turn them away.
    pub fn swap(&self, next: u64, to: &str, is: &str, tokens: &Tokens) {
        let tokens: Vec<Value> = tokens.iter().map(|(a, b)| json!([STANDARD.encode(a), STANDARD.encode(b)])).collect();
        if let Err(e) = self.write(&json!({"k": "swap", "next": next, "to": to, "is": is, "tokens": tokens})) {
            eprintln!("uchron: a swap is not in the journal: {e}");
        }
    }

    /// What the machine that an undo brought back answered to request `no`, where that is other than what the visitor was
    /// told by the machine between. From here on it is what this machine answered, and the first line stays as it was.
    pub fn retold(&self, no: u64, res: &Response) {
        let line = json!({
            "k": "retold", "of": no,
            "s": res.status, "r": res.reason, "h": headers(&res.headers), "b": STANDARD.encode(&res.body),
        });
        if let Err(e) = self.write(&line) {
            eprintln!("uchron: what was answered to request {no} after the undo is not in the journal yet: {e}");
            self.owe(line);
        }
    }

    fn owe(&self, line: Value) {
        self.out.lock().unwrap_or_else(|e| e.into_inner()).owed.push(line);
    }

    /// Adds a line, after what is owed. A write that fails halfway, on a full disk, is taken back whole.
    fn write(&self, line: &Value) -> io::Result<()> {
        self.out.lock().unwrap_or_else(|e| e.into_inner()).put(&[line])
    }

    /// Has everything on the disk, for a clean stop: what is still owed as well, as nothing may come after it.
    pub fn sync(&self) {
        let mut out = self.out.lock().unwrap_or_else(|e| e.into_inner());
        if !out.owed.is_empty()
            && let Err(e) = out.put(&[])
        {
            eprintln!("uchron: {} lines are not in the journal: {e}", out.owed.len());
        }
        let _ = out.file.sync_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::Fate;
    use std::{thread::sleep, time::Duration};

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("uchron-journal-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    /// Opens it once more. A program that another test starts holds every open file for a moment, and so the lock.
    fn again(dir: &Path, name: &str, is: &str) -> (Journal, Tail) {
        let open = |_| Journal::open(dir, name, is, "ip").map_err(|_| sleep(Duration::from_millis(10))).ok();
        (0..100).find_map(open).unwrap()
    }

    fn get(target: &str) -> Request {
        let headers = vec![("Host".into(), b"t".to_vec())];
        Request { method: "GET".into(), target: target.into(), version: 1, headers, body: Vec::new(), framed: false }
    }

    fn whole(journal: &Journal, no: u64) {
        journal.request(no, Some(5.0 + no as f64), 0.0, false, &get("/"), "shop").unwrap();
        journal.answer(no, Some(5.5 + no as f64), 0.0, &Response::own(200, "OK", "ok"), None);
    }

    fn fates(tail: &Tail) -> Vec<Fate> {
        (0..tail.complete).map(|no| tail.turn(no, no + 1, 1).unwrap()[0].fate).collect()
    }

    #[test]
    fn a_gate_that_starts_again_goes_on_where_the_last_one_broke_off() {
        let dir = dir("again");
        let (journal, tail) = Journal::open(&dir, "shop", "mch_1", "ip").unwrap();
        assert_eq!(tail.next, 0);
        assert!(Journal::open(&dir, "shop", "mch_1", "ip").is_err(), "one gate at a time");
        whole(&journal, 0);
        journal.point("pnt_1", 1, 5.7, true).unwrap();
        journal.request(1, Some(6.0), 0.0, true, &get("/half"), "shop").unwrap();
        whole(&journal, 2);
        drop(journal); // it broke off: request 1 has no answer, and a line is half written
        let mut file = OpenOptions::new().append(true).open(dir.join("journal.jsonl")).unwrap();
        file.write_all(br#"{"k":"q","no":3,"t0"#).unwrap();
        let (journal, mut tail) = again(&dir, "shop", "mch_1");
        assert_eq!((tail.next, tail.complete), (3, 3), "no number is given twice");
        whole(&journal, 3);
        tail.poll().unwrap();
        assert_eq!(fates(&tail), [Fate::Answered, Fate::Unknown, Fate::Answered, Fate::Answered]);
        assert_eq!(tail.point("pnt_1").map(|p| p.next), Some(1), "earlier points stay good");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_journal_of_another_machine_or_a_damaged_one_is_set_aside_whole() {
        let dir = dir("aside");
        let journals = || {
            fs::read_dir(&dir)
                .unwrap()
                .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with("journal"))
                .count()
        };
        let (journal, _) = again(&dir, "shop", "mch_1");
        whole(&journal, 0);
        drop(journal);
        let (journal, tail) = again(&dir, "shop", "mch_2");
        assert_eq!((tail.next, journals()), (0, 2));
        whole(&journal, 0);
        journal.swap(1, "shop-candidate-1", "mch_3", &Tokens::from([(b"hers\xff".to_vec(), b"its".to_vec())]));
        drop(journal);
        let (journal, tail) = again(&dir, "shop-candidate-1", "mch_3");
        assert_eq!((tail.next, tail.swapped, journals()), (1, Some(1), 2), "a swap carries the journal on");
        assert_eq!(tail.tokens["mch_3"][&b"hers\xff"[..]], b"its", "and what became of visitors' tokens");
        drop(journal);
        fs::write(dir.join("journal.jsonl"), b"{\"k\":\n{\"k\":\"start\"}\n").unwrap();
        let (_, tail) = again(&dir, "shop", "mch_3");
        assert_eq!((tail.next, journals()), (0, 3));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_disk_that_was_full_for_a_while_leaves_no_hole() {
        let dir = dir("full");
        let (journal, mut tail) = Journal::open(&dir, "shop", "mch_1", "ip").unwrap();
        whole(&journal, 0);
        journal.request(1, Some(6.0), 0.0, true, &get("/"), "shop").unwrap();
        let shut = File::open(dir.join("journal.jsonl")).unwrap(); // not open for writing, so every write fails
        let good = std::mem::replace(&mut journal.out.lock().unwrap().file, shut);
        journal.answer(1, Some(6.5), 0.0, &Response::own(200, "OK", "ok"), None);
        assert!(journal.request(2, Some(7.0), 0.0, true, &get("/"), "shop").is_err());
        journal.out.lock().unwrap().file = good;
        whole(&journal, 3);
        tail.poll().unwrap();
        assert_eq!(fates(&tail), [Fate::Answered, Fate::Unknown, Fate::Never, Fate::Answered]);
        // What an undo has to write down goes in later as well, and not a word of it is lost.
        let shut = File::open(dir.join("journal.jsonl")).unwrap();
        let good = std::mem::replace(&mut journal.out.lock().unwrap().file, shut);
        journal.retold(0, &Response::own(200, "OK", "first"));
        journal.retold(3, &Response::own(200, "OK", "last"));
        journal.out.lock().unwrap().file = good;
        // Nobody comes any more, and the gate is stopped.
        journal.sync();
        tail.poll().unwrap();
        assert_eq!(tail.record(3).unwrap().unwrap().response.body, b"uchron: last\n");
        whole(&journal, 4);
        tail.poll().unwrap();
        let told = |no| String::from_utf8(tail.record(no).unwrap().unwrap().response.body).unwrap();
        assert_eq!([told(0), told(3), told(4)], ["uchron: first\n", "uchron: last\n", "uchron: ok\n"]);
        fs::remove_dir_all(&dir).unwrap();
    }
}
