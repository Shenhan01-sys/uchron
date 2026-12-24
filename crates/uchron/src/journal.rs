//! The journal: one line of JSON when a request goes in, one when its answer comes back, each with the number the gate
//! gave the request. Replaying in that order reaches the same data, because a request that may write had the gate to
//! itself.
//!
//! `t0` and `t1` are the machine's wall clock, `g0` and `g1` the gate's own steady clock, in seconds since the gate
//! started (the `start` line says when that was). Bodies are base64. Header names and values are kept byte for byte,
//! as Latin-1 strings. The journal holds passwords and customers' data, so only its owner may read it.

use crate::http1::{Request, Response};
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
    file: Mutex<File>,
    path: PathBuf,
}

fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

fn headers<'a>(all: impl IntoIterator<Item = &'a (String, Vec<u8>)>) -> Value {
    Value::Array(all.into_iter().map(|(k, v)| json!([k, latin1(v)])).collect())
}

impl Journal {
    pub fn open(dir: &Path, machine: &str, upstream: &str) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        let path = dir.join("journal.jsonl");
        if fs::metadata(&path).is_ok_and(|m| m.len() > 0) {
            // Requests are numbered from 0 again, so an earlier journal is set aside whole, never carried on.
            fs::rename(&path, dir.join(format!("journal-{:.6}.jsonl", crate::gate::now())))?;
        }
        let file = OpenOptions::new().create(true).append(true).mode(0o600).open(&path)?;
        let journal = Journal { file: Mutex::new(file), path };
        journal.write(&json!({
            "k": "start",
            "machine": machine,
            "upstream": upstream,
            "at": crate::gate::now(),
            "uchron": env!("CARGO_PKG_VERSION"),
        }))?;
        Ok(journal)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The request as the server gets it.
    pub fn request(&self, no: u64, t0: Option<f64>, g0: f64, write: bool, req: &Request, by: &str) -> io::Result<()> {
        self.write(&json!({
            "k": "q", "no": no, "t0": t0, "g0": g0, "w": write, "by": by,
            "m": req.method, "u": req.target, "v": req.version,
            "h": headers(req.forwarded_headers()), "f": req.framed, "b": STANDARD.encode(&req.body),
        }))
    }

    /// The answer as the server gave it, every header included.
    pub fn answer(&self, no: u64, t1: Option<f64>, g1: f64, res: &Response, error: Option<&str>) {
        let line = json!({
            "k": "a", "no": no, "t1": t1, "g1": g1,
            "s": res.status, "r": res.reason, "h": headers(&res.headers), "b": STANDARD.encode(&res.body), "e": error,
        });
        if let Err(e) = self.write(&line) {
            eprintln!("uchron: answer {no} is not in the journal: {e}");
        }
    }

    /// A time the gate was closed, how long it waited before that for the requests inside, and the number the next
    /// request will get.
    pub fn hold(&self, waited: f64, g0: f64, g1: f64, next: u64) {
        if let Err(e) = self.write(&json!({"k": "hold", "waited": waited, "g0": g0, "g1": g1, "next": next})) {
            eprintln!("uchron: a hold is not in the journal: {e}");
        }
    }

    /// A point taken while the gate was closed: it holds every request numbered below `next`.
    pub fn point(&self, id: &str, next: u64) -> io::Result<()> {
        self.write(&json!({"k": "point", "id": id, "next": next}))
    }

    /// From request `next` on, `to` answers.
    pub fn swap(&self, next: u64, to: &str) {
        if let Err(e) = self.write(&json!({"k": "swap", "next": next, "to": to})) {
            eprintln!("uchron: a swap is not in the journal: {e}");
        }
    }

    fn write(&self, line: &Value) -> io::Result<()> {
        let mut bytes = serde_json::to_vec(line).map_err(io::Error::other)?;
        bytes.push(b'\n');
        self.file.lock().unwrap_or_else(|e| e.into_inner()).write_all(&bytes)
    }

    pub fn sync(&self) {
        let _ = self.file.lock().unwrap_or_else(|e| e.into_inner()).sync_all();
    }
}
