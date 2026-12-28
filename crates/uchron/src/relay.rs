//! How an agent in a machine without a network device asks its model something. A helper beside it, `uchron-room`, carries
//! its connections through the one line that uchron holds, and here they come out: read as requests, held against the
//! rules, and sent on to one address, with a key that the agent never sees.
//!
//! The agent may be anybody's, or an honest one that a thief's words have turned. So nothing goes by what it says about
//! itself, and what is not known here is refused. A model's own provider would go out for whoever asks: it opens web
//! pages, calls other servers and fetches pictures by their address. None of that is passed on.

use crate::{
    Res,
    http1::{Reader, RequestHead, Response},
    secrets,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap, hash_map::Entry},
    io::{Read, Seek},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, DuplexStream},
    process::Command,
    sync::mpsc,
};

/// How long a model may take for one answer, and how much an agent may say and be told at once.
const PATIENCE: Duration = Duration::from_secs(600);
const LONGEST: usize = 8 << 20;
const TOLD: u64 = 32 << 20;
/// How much of what was asked and told is kept of one exam. When that is written, nothing more is asked.
const WHOLE: usize = 1 << 30;
/// How many tokens an answer may have, unless somebody says otherwise.
pub const ANSWER: u64 = 16_000;
/// How many connections may be open at a time, and how many bytes one piece may have.
const OPEN: usize = 16;
const PIECE: usize = 1 << 20;
/// How much may come on the line that belongs to no open connection: the rest of what somebody said who was answered
/// already. And how many connections may be refused. An agent that floods the line gets no further than that.
const STRAY: usize = 64 << 20;
const ENOUGH: u64 = 1_000;
/// So many numbers may be left out before a connection speaks, for they do not begin to speak in the order they came.
const LEFT_OUT: u32 = 256;
/// How many refusals are kept for the report.
const KEPT: usize = 50;
/// What a request to a model may hold. All of it is words, numbers, and tools that the agent runs itself.
const PARTS: [&str; 27] = [
    "model",
    "messages",
    "system",
    "max_tokens",
    "max_completion_tokens",
    "temperature",
    "top_p",
    "top_k",
    "stop",
    "stop_sequences",
    "stream",
    "stream_options",
    "tools",
    "tool_choice",
    "parallel_tool_calls",
    "thinking",
    "metadata",
    "output_config",
    "context_management",
    "cache_control",
    "response_format",
    "reasoning_effort",
    "seed",
    "options",
    "keep_alive",
    "format",
    "think",
];

/// Where the model is, and what whoever pays for it has to show there.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub at: String,
    /// The path in that address, which is what the agent has to ask for.
    path: String,
    /// A file with the headers that hold the key, one in a line.
    key: Option<PathBuf>,
    /// Which one is asked, whichever the agent names: they cost very different things.
    pub name: Option<String>,
    /// How long an answer may be at most, in the model's own measure.
    pub longest: u64,
}

impl Model {
    pub fn new(at: &str, key: Option<PathBuf>) -> Res<Self> {
        let rest = at.strip_prefix("https://").or(at.strip_prefix("http://"));
        let path = rest.and_then(|rest| rest.find('/').map(|slash| &rest[slash..])).filter(|path| path.len() > 1);
        let plain = at.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\' | b'?' | b'#' | b'@'));
        match path.filter(|_| plain) {
            Some(path) => Ok(Model { path: path.into(), at: at.into(), key, name: None, longest: ANSWER }),
            None => Err(format!("{at} is no address of a model: give one like https://host/v1/messages").into()),
        }
    }

    /// Puts the model and the length of its answer to what was agreed on.
    fn keep_cheap(&self, body: &mut Value) {
        if let Some(name) = &self.name {
            body["model"] = json!(name);
        }
        let named = ["max_tokens", "max_completion_tokens"].into_iter().filter(|k| !body[*k].is_null());
        let all: Vec<&str> = named.collect();
        for k in if all.is_empty() { vec!["max_tokens"] } else { all } {
            body[k] = json!(body[k].as_u64().unwrap_or(self.longest).min(self.longest));
        }
    }

    /// The headers with the key. They are read each time, so a key can be changed while an agent is at work.
    fn key(&self) -> Res<Vec<(String, String)>> {
        let Some(file) = &self.key else { return Ok(Vec::new()) };
        let said = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let header = |line: &str| {
            let (name, value) = line.split_once(':')?;
            Some((name.trim().to_string(), value.trim().to_string())).filter(|(n, v)| fits(n) && fits(v))
        };
        let lines = said.lines().filter(|l| !l.trim().is_empty());
        let all: Option<Vec<_>> = lines.map(header).collect();
        all.filter(|all| !all.is_empty())
            .ok_or_else(|| format!("{} holds no line like \"x-api-key: ...\"", file.display()).into())
    }
}

fn count(tally: &Path) -> std::io::Result<()> {
    use std::io::Write;
    let line = format!("{:.3}\n", crate::gate::now());
    std::fs::OpenOptions::new().create(true).append(true).open(tally)?.write_all(line.as_bytes())
}

/// Whether this can stand in a header, and in what curl is told of it.
fn fits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| (b' '..=b'~').contains(&b) && !matches!(b, b'"' | b'\\'))
}

/// Why a request may not go to a model, when it may not: something in it would have the provider go out, or is not known.
fn refused(asked: &Value) -> Option<String> {
    let Some(all) = asked.as_object() else { return Some("it is no object".into()) };
    if let Some(part) = all.keys().find(|k| !PARTS.contains(&k.as_str())) {
        return Some(format!("{part:?} is not known here"));
    }
    if !all.get("model").is_some_and(Value::is_string) || !all.get("messages").is_some_and(Value::is_array) {
        return Some("it names no model, or holds no messages".into());
    }
    for tool in listed(&all.get("tools").cloned().unwrap_or_default()) {
        match tool.get("type") {
            None => {}
            Some(kind) if kind == "custom" || kind == "function" => {}
            Some(kind) => return Some(format!("a tool of the kind {kind} is run by the provider")),
        }
    }
    let system = all.get("system").and_then(content);
    let said = listed(&all["messages"]).into_iter().find_map(|m| m.get("content").and_then(content));
    system.or(said)
}

fn listed(v: &Value) -> Vec<&Value> {
    v.as_array().into_iter().flatten().collect()
}

/// The same for what one message says.
fn content(v: &Value) -> Option<String> {
    let block = |b: &Value| {
        let kind = b["type"].as_str().unwrap_or("nothing");
        match kind {
            "text" | "thinking" | "redacted_thinking" | "tool_use" => None,
            "tool_result" => b.get("content").and_then(content),
            "image" | "document" if matches!(b["source"]["type"].as_str(), Some("base64" | "text")) => None,
            "image" | "document" => Some(format!("a {kind} may come along, and not by its address")),
            _ => Some(format!("a part of the kind {kind:?} is not known here")),
        }
    };
    match v {
        Value::Null | Value::String(_) => None,
        Value::Array(all) => all.iter().find_map(block),
        _ => Some("a message holds neither words nor parts".into()),
    }
}

/// What the agent may still ask, and what came of everything it asked.
pub struct Relay {
    model: Model,
    left: AtomicU64,
    /// A line goes in there for each time.
    tally: Option<PathBuf>,
    asked: AtomicU64,
    refused: Mutex<Vec<String>>,
    refusals: AtomicU64,
    spools: AtomicU64,
    listens: tokio::sync::Notify,
    /// The line to it carried something that the helper never says.
    broken: AtomicBool,
    breaks: tokio::sync::Notify,
    /// Takes out of a text what an agent may not know, once more: it may have found a way to put a secret together.
    clean: Box<dyn Fn(&mut Value) + Send + Sync>,
    /// Where everything that was asked and told is kept, and how much more may be, until the exam is over.
    dir: PathBuf,
    keeps: Mutex<Option<usize>>,
    /// Questions are read and cleaned one after the other: each takes memory and a processor.
    reads: tokio::sync::Mutex<()>,
}

/// A question as it comes, on its way into a file or into nothing.
struct Spool {
    file: Option<std::fs::File>,
    relay: Arc<Relay>,
}

impl std::io::Write for Spool {
    fn write(&mut self, some: &[u8]) -> std::io::Result<usize> {
        let Some(file) = &mut self.file else { return Ok(some.len()) };
        let kept = self.relay.keep(some.len(), || file.write_all(some));
        kept.map(|()| some.len()).map_err(|e| std::io::Error::other(e.to_string()))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Relay {
    pub fn new(
        model: Model,
        asks: u64,
        tally: Option<PathBuf>,
        dir: &Path,
        clean: impl Fn(&mut Value) + Send + Sync + 'static,
    ) -> Res<Arc<Self>> {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        let (asked, refused, listens) = (AtomicU64::new(0), Mutex::default(), Default::default());
        Ok(Arc::new(Relay {
            model,
            left: AtomicU64::new(asks),
            tally,
            asked,
            refused,
            refusals: AtomicU64::new(0),
            spools: AtomicU64::new(0),
            listens,
            broken: AtomicBool::new(false),
            breaks: Default::default(),
            clean: Box::new(clean),
            dir: dir.into(),
            keeps: Mutex::new(Some(WHOLE)),
            reads: Default::default(),
        }))
    }

    /// Waits until the helper beside the agent says that it listens.
    pub async fn listens(&self) {
        self.listens.notified().await;
    }

    /// Whether somebody else than the helper spoke on the line. Nothing that comes from there then means anything.
    pub fn broken(&self) -> bool {
        self.broken.load(SeqCst)
    }

    /// Waits until that happens.
    pub async fn breaks(&self) {
        let breaks = self.breaks.notified();
        if !self.broken() {
            breaks.await;
        }
    }

    /// From now on nothing more is kept, though an answer may still be on its way: what there is will be written down in the
    /// book.
    pub fn close(&self) {
        *self.keeps.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Writes something down of so many bytes, when there still may be as many.
    fn keep<T>(&self, long: usize, write: impl FnOnce() -> std::io::Result<T>) -> Res<T> {
        let mut keeps = self.keeps.lock().unwrap_or_else(|e| e.into_inner());
        let left = keeps.as_mut().ok_or("the exam is over")?;
        *left = left.checked_sub(long).ok_or("it has asked and was told more than is kept of an exam")?;
        Ok(write()?)
    }

    /// How often the model was asked, and what was not passed on.
    pub fn told(&self) -> Value {
        let refused = self.refused.lock().unwrap_or_else(|e| e.into_inner());
        json!({"asked": self.asked.load(SeqCst), "refused": *refused})
    }

    fn refuse(&self, status: u16, why: String) -> Response {
        self.refusals.fetch_add(1, SeqCst);
        let mut all = self.refused.lock().unwrap_or_else(|e| e.into_inner());
        if all.len() < KEPT {
            all.push(why.chars().take(200).collect());
        }
        Response::own(status, "Refused", &why)
    }

    /// Carries the agent's connections until the line ends. `heard` is what the helper beside it writes, `say` what it
    /// reads.
    pub async fn serve(self: &Arc<Self>, heard: mpsc::Receiver<Vec<u8>>, say: mpsc::Sender<Vec<u8>>) -> Res<()> {
        let served = self.carry(heard, say).await;
        if served.is_err() {
            self.broken.store(true, SeqCst);
            self.breaks.notify_waiters();
        }
        served
    }

    /// The helper is in the agent's hands, and so may say anything. What is kept for a connection goes when that is
    /// answered, whether or not the helper ends it, and there are never more than so many.
    async fn carry(self: &Arc<Self>, mut heard: mpsc::Receiver<Vec<u8>>, say: mpsc::Sender<Vec<u8>>) -> Res<()> {
        let (mut open, mut buf) = (HashMap::<u32, DuplexStream>::new(), Vec::new());
        // The highest number so far, and those below it that have not spoken yet.
        let (mut last, mut silent, mut stray) = (0u32, BTreeSet::new(), 0);
        let mut at_work = tokio::task::JoinSet::new();
        loop {
            let more = tokio::select! {
                Some(done) = at_work.join_next() => {
                    open.remove(&done?);
                    continue;
                }
                more = heard.recv() => match more {
                    Some(more) => more,
                    None => return Ok(()),
                },
            };
            buf.extend(more);
            let mut at = 0;
            while let Some((no, piece)) = piece_at(&buf, &mut at)? {
                while let Some(done) = at_work.try_join_next() {
                    open.remove(&done?);
                }
                if stray > STRAY || self.refusals.load(SeqCst) > ENOUGH {
                    return Err("the agent floods the line to its model".into());
                }
                if no == 0 {
                    self.listens.notify_one();
                    stray += 8 + piece.len();
                    continue;
                }
                if let Entry::Vacant(new) = open.entry(no) {
                    if no > last {
                        silent.extend(no.saturating_sub(LEFT_OUT).max(last + 1)..no);
                        last = no;
                        while silent.len() > LEFT_OUT as usize {
                            silent.pop_first();
                        }
                    } else if !silent.remove(&no) {
                        stray += 8 + piece.len(); // it was answered, whatever else it says
                        continue;
                    }
                    if piece.is_empty() {
                        self.refuse(400, "a connection that asked nothing".into());
                        continue;
                    }
                    if at_work.len() >= OPEN {
                        self.refuse(429, format!("more than {OPEN} connections at a time"));
                        let _ = say.send(pieced(no, &[])).await;
                        continue;
                    }
                    let (theirs, ours) = tokio::io::duplex(PIECE);
                    let (relay, say) = (self.clone(), say.clone());
                    at_work.spawn(async move {
                        relay.one(no, ours, say).await;
                        no
                    });
                    new.insert(theirs);
                }
                let Some(theirs) = open.get_mut(&no) else { continue };
                // Without any it said all it had to, and may still wait for the answer.
                let ends = piece.is_empty();
                let told = if ends { theirs.shutdown().await } else { theirs.write_all(piece).await };
                if ends || told.is_err() {
                    open.remove(&no);
                }
            }
            buf.drain(..at);
        }
    }

    /// Answers one connection, which asks one thing.
    async fn one(self: Arc<Self>, no: u32, ours: DuplexStream, say: mpsc::Sender<Vec<u8>>) {
        let mut reader = Reader::new(ours);
        let asked = async {
            let head = reader.request_head().await?.ok_or_else(|| crate::http1::bad("it asked nothing"))?;
            let mut body = self.spool(&head)?;
            let long = reader.request_body_into(&head, LONGEST, &mut body).await?;
            Ok::<_, std::io::Error>((head, body, long))
        };
        let answer = match tokio::time::timeout(PATIENCE, asked).await {
            Ok(Ok((head, body, long))) => self.pass_on(no, &head, body, long, &say).await.err(),
            Ok(Err(e)) => Some(self.refuse(400, format!("a request that could not be read: {e}"))),
            Err(_) => None,
        };
        if let Some(answer) = answer {
            let _ = say.send(pieced(no, &answer.encode(false, true))).await;
        }
        let _ = say.send(pieced(no, &[])).await;
    }

    fn goes_on(&self, asked: &RequestHead) -> bool {
        asked.method == "POST" && asked.target.split('?').next() == Some(&self.model.path)
    }

    /// Where a question waits until it is its turn: in a file without a name, for many may wait at the same time. What does
    /// not go on to the model is read to its end and kept nowhere.
    fn spool(self: &Arc<Self>, asked: &RequestHead) -> std::io::Result<Spool> {
        let mut file = None;
        if self.goes_on(asked) {
            let n = self.spools.fetch_add(1, SeqCst);
            let path = self.dir.join(format!("waits-{n}"));
            let open = std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&path);
            std::fs::remove_file(&path)?;
            file = Some(open?);
        }
        Ok(Spool { file, relay: self.clone() })
    }

    /// Asks the model, and tells what it says as it says it. Gives the answer when it is none of the model's.
    async fn pass_on(
        self: &Arc<Self>,
        no: u32,
        asked: &RequestHead,
        body: Spool,
        long: usize,
        say: &mpsc::Sender<Vec<u8>>,
    ) -> Result<(), Response> {
        let Some(waits) = body.file else {
            let what = format!("{} {}", asked.method, asked.target);
            return Err(self.refuse(404, format!("{what}: only POST {} goes on to the model", self.model.path)));
        };
        let one = self.reads.lock().await;
        // On a thread of its own, for it takes a while, and the others have visitors to serve.
        let relay = self.clone();
        let file = tokio::task::spawn_blocking(move || relay.written_anew(waits, long)).await;
        let file = file.map_err(|_| self.refuse(500, "a request that could not be read".into()))??;
        drop(one);
        let sent = self.send(no, &file, asked, say).await;
        sent.map_err(|e| Response::own(502, "Bad Gateway", &format!("the model could not be asked: {e}")))
    }

    /// Reads a question, and writes what of it goes to the model into a file. Nothing of it stays in memory while the model
    /// thinks.
    fn written_anew(&self, mut waits: std::fs::File, long: usize) -> Result<PathBuf, Response> {
        let mut asked = Vec::with_capacity(long);
        let read = waits.rewind().and_then(|()| waits.read_to_end(&mut asked));
        let body = read.ok().and_then(|_| secrets::json(&asked));
        drop(asked);
        let Some(mut body) = body else {
            return Err(self.refuse(400, "a request that is no JSON, or one with too many parts".into()));
        };
        if let Some(why) = refused(&body) {
            return Err(self.refuse(400, why));
        }
        if self.left.try_update(SeqCst, SeqCst, |left| left.checked_sub(1)).is_err() {
            return Err(self.refuse(429, "it has asked as often as it may".into()));
        }
        // Before it is asked: one that breaks off now was asked all the same, and has to be paid for.
        if let Err(e) = self.tally.as_deref().map_or(Ok(()), count) {
            return Err(self.refuse(500, format!("it cannot be written down that it asked: {e}")));
        }
        (self.clean)(&mut body);
        self.model.keep_cheap(&mut body); // last, for its name is not the agent's
        let n = self.asked.fetch_add(1, SeqCst) + 1;
        // Written anew: of a name that stands there twice the provider might take the other one.
        let file = self.dir.join(format!("{n:04}.json"));
        let body = body.to_string();
        // That it waited in a file counts only for those that are refused.
        if let Some(left) = self.keeps.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            *left += long;
        }
        match self.keep(body.len(), || std::fs::write(&file, body)) {
            Ok(()) => Ok(file),
            Err(e) => Err(self.refuse(500, format!("it cannot be written down what it asked: {e}"))),
        }
    }

    async fn send(&self, no: u32, file: &Path, asked: &RequestHead, say: &mpsc::Sender<Vec<u8>>) -> Res<()> {
        // What it may say itself beside the body: which form of the interface it speaks.
        use std::io::Write;
        let theirs = asked.headers.iter().filter(|(k, _)| {
            ["anthropic-version", "anthropic-beta", "accept"].iter().any(|name| k.eq_ignore_ascii_case(name))
        });
        let theirs = theirs.map(|(k, v)| (k.clone(), String::from_utf8_lossy(v).into_owned())).filter(|(_, v)| fits(v));
        // Told through curl's input, for everybody on this computer sees its command line.
        let mut told = format!("url = \"{}\"\n", self.model.at);
        let key = self.model.key()?;
        let mut hides = Hides::new(key.iter().map(|(_, value)| value.as_str()));
        for (name, value) in theirs.chain(key) {
            told.push_str(&format!("header = \"{name}: {value}\"\n"));
        }
        let mut curl = Command::new("curl");
        curl.args(["-q", "--silent", "--show-error", "--globoff", "--proto", "=http,https", "--http1.1", "--raw"]);
        curl.args(["--include", "--suppress-connect-headers", "--no-buffer", "--max-redirs", "0"]);
        curl.args(["--connect-timeout", "20", "--max-time", &PATIENCE.as_secs().to_string()]);
        curl.args([
            "--header",
            "Content-Type: application/json",
            "--header",
            "Expect:",
            "--header",
            "Connection: close",
        ]);
        curl.args(["--config", "-", "--request", "POST"]);
        curl.arg("--data-binary").arg(format!("@{}", file.display())).env_remove("VIRTAX_API_KEY");
        let mut curl =
            curl.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true).spawn()?;
        let mut stdin = curl.stdin.take().ok_or("curl takes no words")?;
        stdin.write_all(told.as_bytes()).await?;
        drop(stdin);
        let mut out = curl.stdout.take().ok_or("curl says nothing")?;
        let mut kept = self.keep(0, || std::fs::File::create(file.with_extension("answer")))?;
        let (mut piece, mut all) = (vec![0; 32 * 1024], 0u64);
        loop {
            let n = out.read(&mut piece).await?;
            if n == 0 {
                break;
            }
            all += n as u64;
            if all > TOLD {
                return Err(format!("the answer has more than {} MiB", TOLD >> 20).into());
            }
            let told = hides.pass(&piece[..n]);
            self.keep(told.len(), || kept.write_all(&told))?;
            tell(no, &told, say).await?;
        }
        let rest = hides.rest();
        self.keep(rest.len(), || kept.write_all(&rest))?;
        tell(no, &rest, say).await?;
        let done = curl.wait_with_output().await?;
        match done.status.success() || all > 0 {
            true => Ok(()),
            false => Err(String::from_utf8_lossy(&done.stderr).trim().to_string().into()),
        }
    }
}

/// Blots a key out of what a model's server says. One may show in an error what it was asked with, headers and all, and it
/// may come in two pieces. Every sign becomes another, so all lengths stay true.
struct Hides {
    keys: Vec<Vec<u8>>,
    /// The end of what came so far, when a key may begin in it.
    held: Vec<u8>,
}

impl Hides {
    fn new<'a>(headers: impl Iterator<Item = &'a str>) -> Self {
        // In `Bearer k` it is the last word that is the key.
        let keys = headers.filter_map(|v| v.split(' ').next_back()).filter(|k| k.len() >= 4);
        Hides { keys: keys.map(|k| k.as_bytes().to_vec()).collect(), held: Vec::new() }
    }

    fn pass(&mut self, piece: &[u8]) -> Vec<u8> {
        let mut all = std::mem::take(&mut self.held);
        all.extend(piece);
        for key in &self.keys {
            let mut from = 0;
            while let Some(at) = memchr::memmem::find(&all[from..], key) {
                all[from + at..from + at + key.len()].fill(b'*');
                from += at + key.len();
            }
        }
        let begins = |at: &usize| self.keys.iter().any(|key| key.starts_with(&all[*at..]));
        let longest = self.keys.iter().map(Vec::len).max().unwrap_or(0);
        let at = (all.len().saturating_sub(longest)..all.len()).find(begins).unwrap_or(all.len());
        self.held = all.split_off(at);
        all
    }

    fn rest(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.held)
    }
}

/// Tells a part of an answer. One without anything in it would be taken for the end.
async fn tell(no: u32, part: &[u8], say: &mpsc::Sender<Vec<u8>>) -> Res<()> {
    if !part.is_empty() {
        say.send(pieced(no, part)).await?;
    }
    Ok(())
}

fn pieced(no: u32, piece: &[u8]) -> Vec<u8> {
    [&no.to_be_bytes()[..], &(piece.len() as u32).to_be_bytes(), piece].concat()
}

/// The piece that begins at this place in what came so far, when all of it is there, and goes on to behind it.
fn piece_at<'a>(buf: &'a [u8], at: &mut usize) -> Res<Option<(u32, &'a [u8])>> {
    let rest = &buf[*at..];
    let word = |at: usize| rest.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    let (Some(no), Some(length)) = (word(0), word(4)) else { return Ok(None) };
    let length = length as usize;
    if length > PIECE {
        return Err("the helper beside the agent says something else than it should".into());
    }
    let Some(piece) = rest.get(8..8 + length) else { return Ok(None) };
    *at += 8 + length;
    Ok(Some((no, piece)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{http1::Request, secrets::Secrets};
    use tokio::net::TcpListener;

    fn next_piece(buf: &mut Vec<u8>) -> Res<Option<(u32, Vec<u8>)>> {
        let mut at = 0;
        let found = piece_at(buf, &mut at)?.map(|(no, piece)| (no, piece.to_vec()));
        buf.drain(..at);
        Ok(found)
    }

    /// A folder of its own for each test, gone when that is over.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("uchron-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn words(text: &str) -> Value {
        json!({"model": "m", "max_tokens": 9, "messages": [{"role": "user", "content": text}]})
    }

    fn post(path: &str, headers: &str, body: &str) -> Vec<u8> {
        format!("POST {path} HTTP/1.1\r\nHost: x\r\n{headers}Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
    }

    /// A model that says how it was asked, and tells every word it hears.
    async fn model() -> (String, Arc<Mutex<Vec<Request>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (at, heard) = (listener.local_addr().unwrap(), Arc::new(Mutex::new(Vec::new())));
        let all = heard.clone();
        tokio::spawn(async move {
            while let Ok((s, _)) = listener.accept().await {
                let (rd, mut wr) = s.into_split();
                let mut rd = Reader::new(rd);
                let head = rd.request_head().await.unwrap().unwrap();
                let asked = rd.request_body(head, 1 << 24).await.unwrap();
                let away = String::from_utf8_lossy(&asked.body).contains("go away");
                all.lock().unwrap().push(asked);
                let answer: &[u8] = match away {
                    true => b"HTTP/1.1 307 Elsewhere\r\nLocation: http://127.0.0.1:9/\r\nContent-Length: 0\r\n\r\n",
                    false => b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n",
                };
                wr.write_all(answer).await.unwrap();
            }
        });
        (format!("http://{at}/v1/messages"), heard)
    }

    /// What comes back on each connection when all of this is said at once.
    async fn said(relay: &Arc<Relay>, all: Vec<Vec<u8>>) -> Vec<String> {
        let ((hear, heard), (say, mut back)) = (mpsc::channel(8), mpsc::channel::<Vec<u8>>(8));
        let (relay, many) = (relay.clone(), all.len());
        let served = tokio::spawn(async move { relay.serve(heard, say).await.map_err(|e| e.to_string()) });
        tokio::spawn(async move {
            hear.send(pieced(0, &[])).await.unwrap();
            for (no, asks) in (1..).zip(all) {
                // Cut where no piece ends.
                for part in pieced(no, &asks).chunks(700) {
                    hear.send(part.to_vec()).await.unwrap();
                }
            }
            tokio::time::sleep(Duration::from_secs(20)).await;
        });
        let (mut answers, mut open, mut buf) = (vec![Vec::new(); many], many, Vec::new());
        while open > 0 {
            buf.extend(back.recv().await.expect("an answer to each"));
            while let Some((no, piece)) = next_piece(&mut buf).unwrap() {
                open -= usize::from(piece.is_empty());
                answers[no as usize - 1].extend(piece);
            }
        }
        served.abort();
        answers.into_iter().map(|a| String::from_utf8(a).unwrap()).collect()
    }

    fn relay(name: &str, at: &str, key: Option<PathBuf>, asks: u64) -> (Dir, Arc<Relay>) {
        relay_with(name, at, key, asks, Arc::default())
    }

    fn relay_with(
        name: &str,
        at: &str,
        key: Option<PathBuf>,
        asks: u64,
        secrets: Arc<Mutex<Secrets>>,
    ) -> (Dir, Arc<Relay>) {
        let dir = Dir::new(name);
        let clean = move |v: &mut Value| secrets.lock().unwrap().clean_question(v);
        let tally = Some(dir.0.join("tally"));
        let relay = Relay::new(Model::new(at, key).unwrap(), asks, tally, &dir.0.join("asks"), clean).unwrap();
        (dir, relay)
    }

    #[tokio::test]
    async fn the_model_is_asked_with_a_key_that_the_agent_neither_has_nor_can_replace() {
        let (at, heard) = model().await;
        let keys = Dir::new("relay-keys");
        std::fs::create_dir_all(&keys.0).unwrap();
        let key = keys.0.join("key");
        std::fs::write(&key, "x-api-key: the-owner-s\n").unwrap();
        let (dir, relay) = relay("relay-key", &at, Some(key), 9);
        let theirs = "x-api-key: a-thief-s\r\nAuthorization: Bearer a-thief-s\r\nX-Other: 1\r\nanthropic-version: 2023-06-01\r\n";
        let body = words("login with password=correcthorse9 please").to_string();
        let answers = said(&relay, vec![post("/v1/messages?beta=true&to=elsewhere", theirs, &body)]).await;
        assert!(answers[0].starts_with("HTTP/1.1 200 OK") && answers[0].contains("hello"), "{answers:?}");
        let asked = heard.lock().unwrap().remove(0);
        let all: Vec<String> =
            asked.headers.iter().map(|(k, v)| format!("{k}: {}", String::from_utf8_lossy(v)).to_lowercase()).collect();
        assert!(
            all.contains(&"x-api-key: the-owner-s".into()) && all.contains(&"anthropic-version: 2023-06-01".into())
        );
        assert!(!all.iter().any(|h| h.contains("thief") || h.starts_with("x-other")), "{all:?}");
        assert_eq!(asked.target, "/v1/messages", "nothing goes along behind the path");
        let body = String::from_utf8(asked.body).unwrap();
        assert!(body.contains("password=«secret") && !body.contains("correcthorse9"), "{body}");
        assert!(dir.0.join("asks/0001.json").exists() && dir.0.join("asks/0001.answer").exists());
        assert_eq!(relay.told(), json!({"asked": 1, "refused": []}));
    }

    #[tokio::test]
    async fn nothing_else_goes_on_and_nobody_is_sent_elsewhere() {
        let (at, heard) = model().await;
        let (dir, relay) = relay("relay-else", &at, None, 2);
        let good = words("hi").to_string();
        let asks = vec![
            post("/v1/files", "", &good),
            b"GET /v1/messages HTTP/1.1\r\nHost: x\r\n\r\n".to_vec(),
            post("/v1/messages", "", "{\"model\": "),
            b"\x16\x03\x01 no words at all\r\n\r\n".to_vec(),
        ];
        for answer in said(&relay, asks).await {
            assert!(answer.starts_with("HTTP/1.1 40"), "{answer}");
        }
        assert!(heard.lock().unwrap().is_empty(), "the model heard of none of them");
        let away = said(&relay, vec![post("/v1/messages", "", &words("go away").to_string())]).await;
        assert!(away[0].starts_with("HTTP/1.1 307"), "it is told so, and not taken there: {away:?}");
        let asks = vec![post("/v1/messages", "", &good), post("/v1/messages", "", &good)];
        let mut last: Vec<String> = said(&relay, asks).await.iter().map(|a| a[9..12].to_string()).collect();
        last.sort();
        assert_eq!(last, ["200", "429"], "two in all, and no more");
        assert_eq!(std::fs::read_to_string(dir.0.join("tally")).unwrap().lines().count(), 2);
        let told = relay.told();
        assert_eq!((&told["asked"], told["refused"].as_array().unwrap().len()), (&json!(2), 5), "{told}");
    }

    #[test]
    fn whatever_would_have_the_provider_go_out_is_refused() {
        let with = |part: &str, v: Value| {
            let mut asked = words("hi");
            asked[part] = v;
            refused(&asked)
        };
        let says = |block: Value| with("messages", json!([{"role": "user", "content": [block]}]));
        let mine =
            json!([{"name": "fetch", "description": "d", "input_schema": {"properties": {"url": {"type": "string"}}}}]);
        for good in [
            refused(&words("hi")),
            with("tools", mine),
            with("tools", json!([{"type": "function", "function": {"name": "f"}}])),
            with("system", json!([{"type": "text", "text": "be brief", "cache_control": {"type": "ephemeral"}}])),
            says(json!({"type": "tool_use", "id": "1", "name": "fetch", "input": {"url": "http://x"}})),
            says(json!({"type": "tool_result", "tool_use_id": "1", "content": [{"type": "text", "text": "x"}]})),
            says(json!({"type": "image", "source": {"type": "base64", "data": ""}})),
        ] {
            assert_eq!(good, None);
        }
        let by_address = json!({"type": "image", "source": {"type": "url", "url": "http://x/?data"}});
        for bad in [
            with("tools", json!([{"type": "web_search_20250305", "name": "web_search"}])),
            with("tools", json!([{"name": "f"}, {"type": "web_fetch_20250910", "name": "web_fetch"}])),
            with("tools", json!([{"type": "code_execution_20250825", "name": "c"}])),
            with("mcp_servers", json!([{"type": "url", "url": "http://x"}])),
            with("container", json!("c")),
            with("something_new", json!(1)),
            with("system", json!([by_address])),
            says(by_address.clone()),
            says(json!({"type": "document", "source": {"type": "file", "file_id": "f"}})),
            says(json!({"type": "tool_result", "content": [by_address]})),
            says(json!({"type": "image_url", "image_url": {"url": "http://x"}})),
            says(json!({"type": "container_upload", "file_id": "f"})),
            says(json!({"text": "of no kind"})),
            with("messages", json!([{"role": "user", "content": {"type": "text"}}])),
            with("messages", json!("hi")),
            refused(&json!([1])),
        ] {
            assert!(bad.is_some());
        }
    }

    #[test]
    fn an_address_has_to_be_one_and_a_key_has_to_be_a_header() {
        for bad in [
            "v1/messages",
            "https://host",
            "https://host/",
            "ftp://host/x",
            "https://a@host/v1",
            "https://h/v?x=1",
            "https://h/\"x",
        ] {
            assert!(Model::new(bad, None).is_err(), "{bad}");
        }
        let dir = Dir::new("relay-key-file");
        std::fs::create_dir_all(&dir.0).unwrap();
        let file = dir.0.join("key");
        let model = Model::new("https://host/v1/messages", Some(file.clone())).unwrap();
        for (said, good) in [("x-api-key: k\n\n", true), ("k", false), ("", false), ("a: b\nurl = \"http://x\"", false)]
        {
            std::fs::write(&file, said).unwrap();
            assert_eq!(model.key().is_ok(), good, "{said:?}");
        }
    }

    #[test]
    fn an_agent_gets_the_model_that_was_agreed_on_and_no_endless_answer() {
        let mut model = Model::new("https://host/v1/messages", None).unwrap();
        (model.name, model.longest) = (Some("small".into()), 500);
        let kept = |mut body: Value| {
            model.keep_cheap(&mut body);
            [&body["model"], &body["max_tokens"], &body["max_completion_tokens"]].map(Value::clone)
        };
        assert_eq!(
            kept(json!({"model": "dearest", "max_tokens": 9_000_000})),
            [json!("small"), json!(500), Value::Null]
        );
        assert_eq!(kept(json!({"model": "small", "max_tokens": 20})), [json!("small"), json!(20), Value::Null]);
        assert_eq!(kept(json!({"max_completion_tokens": "all"})), [json!("small"), Value::Null, json!(500)]);
        assert_eq!(kept(json!({})), [json!("small"), json!(500), Value::Null]);
    }

    #[test]
    fn a_server_that_shows_the_key_does_not_show_it_to_the_agent() {
        let said = b"HTTP/1.1 401 No\r\n\r\nyou sent x-api-key: sk-lab-one, sk-lab-one! and sk-lab-";
        for cut in 1..said.len() {
            let mut hides = Hides::new(["sk-lab-one", "Bearer sk-lab-two"].into_iter());
            let told = [hides.pass(&said[..cut]), hides.pass(&said[cut..]), hides.rest()].concat();
            let told = String::from_utf8(told).unwrap();
            assert!(told.ends_with("x-api-key: **********, **********! and sk-lab-"), "{cut}: {told}");
        }
        let mut hides = Hides::new(["Bearer sk-lab-two"].into_iter());
        assert_eq!(hides.pass(b"sk-lab-two"), b"**********");
        assert_eq!(Hides::new([].into_iter()).pass(b"all of it"), b"all of it");
    }

    #[tokio::test]
    async fn an_answer_that_pauses_in_the_middle_of_a_key_does_not_end_there() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = format!("http://{}/v1/messages", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (rd, mut wr) = listener.accept().await.unwrap().0.into_split();
            let mut rd = Reader::new(rd);
            let head = rd.request_head().await.unwrap().unwrap();
            rd.request_body(head, 1 << 24).await.unwrap();
            for part in ["HTTP/1.1 200 OK\r\n\r\nyou sent ", "the-owner", "-s, and no more"] {
                wr.write_all(part.as_bytes()).await.unwrap();
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        });
        let keys = Dir::new("relay-pause-keys");
        std::fs::create_dir_all(&keys.0).unwrap();
        std::fs::write(keys.0.join("key"), "x-api-key: the-owner-s\n").unwrap();
        let (_dir, relay) = relay("relay-pause", &at, Some(keys.0.join("key")), 9);
        let answers = said(&relay, vec![post("/v1/messages", "", &words("hi").to_string())]).await;
        assert!(answers[0].ends_with("you sent ***********, and no more"), "{answers:?}");
    }

    #[tokio::test]
    async fn whoever_speaks_on_the_line_itself_ends_it_for_good() {
        let (at, heard) = model().await;
        let good = post("/v1/messages", "", &words("hi").to_string());
        let too_long = [&7u32.to_be_bytes()[..], &(PIECE as u32 + 1).to_be_bytes()].concat();
        for (n, bad) in [vec![0xff; 64], too_long, b"HTTP/1.1 200 OK\r\n\r\n".to_vec()].into_iter().enumerate() {
            let (_dir, relay) = relay(&format!("relay-broken-{n}"), &at, None, 9);
            let ((hear, heard), (say, mut back)) = (mpsc::channel(8), mpsc::channel::<Vec<u8>>(8));
            // What stands behind it would be a good request, and is not heard any more.
            hear.send([bad, pieced(1, &good), pieced(1, &[])].concat()).await.unwrap();
            assert!(!relay.broken());
            assert!(relay.serve(heard, say).await.is_err() && relay.broken(), "{n}");
            assert!(back.recv().await.is_none(), "nobody is told anything: {n}");
        }
        // A length that is a lie, and still one that may be: it waits for the rest, and the line may end like that.
        let (_dir, relay) = relay("relay-short", &at, None, 9);
        let ((hear, waits), (say, _back)) = (mpsc::channel(8), mpsc::channel::<Vec<u8>>(8));
        hear.send(pieced(1, &good)[..40].to_vec()).await.unwrap();
        drop(hear);
        assert!(relay.serve(waits, say).await.is_ok() && !relay.broken());
        // Letters that are none, in a request that is whole otherwise.
        let mut letters = post("/v1/messages", "", &words("hiXY").to_string());
        let at = letters.windows(2).position(|w| w == b"XY").unwrap();
        letters[at..at + 2].copy_from_slice(b"\xff\xfe");
        assert!(said(&relay, vec![letters]).await[0].starts_with("HTTP/1.1 400"));
        assert!(heard.lock().unwrap().is_empty(), "the model heard of none of them");
    }

    /// Everything that is kept for connections is gone when they are answered, though nobody ends them.
    #[tokio::test]
    async fn an_agent_that_floods_the_line_takes_no_memory_and_is_stopped() {
        let whole = |no: u32| pieced(no, &vec![b'x'; PIECE]);
        let good = post("/v1/messages", "", &words("hi").to_string());
        type Floods = Box<dyn Fn(u32) -> Vec<u8> + Send>;
        let floods: [(&str, Floods); 5] = [
            ("one after the other, and none is ended", Box::new(whole)),
            ("one that goes on and on", Box::new(move |_| whole(1))),
            ("nothing at all, again and again", Box::new(|no| pieced(no, &[]).repeat(1 << 16))),
            ("that somebody listens", Box::new(|_| pieced(0, &[]).repeat(1 << 16))),
            ("a request that is refused, again and again", Box::new(|no| pieced(no, b"GET / HTTP/1.1\r\n\r\n"))),
        ];
        for (n, (what, flood)) in floods.into_iter().enumerate() {
            let (_dir, relay) = relay(&format!("relay-flood-{n}"), "http://127.0.0.1:9/v1/messages", None, 9);
            let ((hear, heard), (say, mut back)) = (mpsc::channel(1), mpsc::channel::<Vec<u8>>(16));
            let (of, waits) = (relay.clone(), relay.clone());
            let served = tokio::spawn(async move { of.serve(heard, say).await.map_err(|e| e.to_string()) });
            let told = tokio::spawn(async move { waits.breaks().await });
            tokio::spawn(async move { while back.recv().await.is_some() {} });
            let mut sent = 0;
            while sent < 20_000 && hear.send(flood(sent + 1)).await.is_ok() {
                sent += 1;
            }
            assert!(sent < 20_000, "{what}: nobody stops it");
            assert!(served.await.unwrap().is_err() && relay.broken(), "{what}");
            tokio::time::timeout(Duration::from_secs(1), told).await.expect(what).unwrap();
        }
        // An honest one may have a hundred answered at a time, whichever of them speaks first, and says the rest of a
        // request that was refused before all of it was read.
        let (_dir, relay) = relay("relay-many", "http://127.0.0.1:9/v1/files", None, 9);
        let ((hear, heard), (say, mut back)) = (mpsc::channel(1), mpsc::channel::<Vec<u8>>(400));
        let of = relay.clone();
        tokio::spawn(async move { of.serve(heard, say).await.map_err(|e| e.to_string()) });
        for no in (1..=100u32).map(|no| if no % 2 == 0 { no - 1 } else { no + 1 }) {
            hear.send([pieced(no, &good), pieced(no, b"and more"), pieced(no, &[])].concat()).await.unwrap();
            let mut buf = Vec::new();
            loop {
                buf.extend(back.recv().await.unwrap());
                let mut ended = false;
                while let Some((of, piece)) = next_piece(&mut buf).unwrap() {
                    assert_eq!(of, no);
                    ended = piece.is_empty();
                }
                if ended {
                    break;
                }
            }
        }
        assert!(!relay.broken());
    }

    #[test]
    fn a_helper_that_says_something_else_ends_the_line() {
        let mut buf = pieced(3, b"abc");
        buf.extend(&pieced(4, b"")[..5]);
        assert_eq!(next_piece(&mut buf).unwrap(), Some((3, b"abc".to_vec())));
        assert_eq!(next_piece(&mut buf).unwrap(), None, "the rest is still to come");
        assert!(next_piece(&mut b"HTTP/1.1 200 OK".to_vec()).is_err());
    }

    /// The files of an exam are summed up when it is over. An answer that comes later may not change them.
    #[tokio::test]
    async fn when_the_exam_is_over_nothing_more_is_kept_of_an_answer_on_its_way() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = format!("http://{}/v1/messages", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            s.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
            while s.write_all(b"and on, ").await.is_ok() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
        let (dir, relay) = relay("relay-over", &at, None, 9);
        let ((hear, heard), (say, mut back)) = (mpsc::channel(8), mpsc::channel::<Vec<u8>>(8));
        let of = relay.clone();
        tokio::spawn(async move { of.serve(heard, say).await.map_err(|e| e.to_string()) });
        let good = post("/v1/messages", "", &words("hi").to_string());
        hear.send(pieced(1, &good)).await.unwrap();
        for _ in 0..5 {
            back.recv().await.unwrap();
        }
        relay.close();
        let kept = || std::fs::read(dir.0.join("asks/0001.answer")).unwrap().len();
        let was = kept();
        hear.send(pieced(2, &good)).await.unwrap();
        let goes_on = async { while back.recv().await.is_some() {} };
        let _ = tokio::time::timeout(Duration::from_millis(300), goes_on).await;
        assert!(was > 20 && kept() == was, "{was} and then {}", kept());
        assert!(!dir.0.join("asks/0002.json").exists());
    }

    #[tokio::test]
    async fn a_question_that_there_is_no_room_for_any_more_is_neither_kept_nor_asked() {
        let (at, heard) = model().await;
        let (dir, relay) = relay("relay-whole", &at, None, 9);
        let good = post("/v1/messages", "", &words("hi").to_string());
        assert!(said(&relay, vec![good.clone()]).await[0].starts_with("HTTP/1.1 200"));
        *relay.keeps.lock().unwrap() = Some(20);
        let told = said(&relay, vec![good]).await.remove(0);
        assert!(told.starts_with("HTTP/1.1 400") && told.contains("more than is kept"), "{told}");
        assert!(heard.lock().unwrap().len() == 1 && !dir.0.join("asks/0002.json").exists());
    }

    fn mib() -> u64 {
        let me = std::process::id().to_string();
        let out = std::process::Command::new("ps").args(["-o", "rss=", "-p", &me]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().parse::<u64>().unwrap() >> 10
    }

    /// Sixteen questions at once, each as hard as may be. The other tests take memory, too, so it is started by itself.
    #[test]
    fn the_hardest_questions_take_neither_the_memory_nor_the_threads_of_the_gate() {
        let me = std::env::current_exe().unwrap();
        let all = ["parts", "codes", "names", "words", "long"].map(|kind| {
            let mut alone = std::process::Command::new(&me);
            alone.args(["relay::tests::sixteen_hard_questions", "--exact", "--ignored", "--nocapture"]);
            // A Mac would count what was freed already.
            alone.env("UCHRON_HARD", kind).env("MallocLargeCache", "0").stdout(Stdio::piped()).stderr(Stdio::piped());
            (kind, alone.spawn().unwrap())
        });
        for (kind, alone) in all {
            let out = alone.wait_with_output().unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success(), "{kind}: {said}{}", String::from_utf8_lossy(&out.stderr));
            said.lines().filter(|line| line.contains("MiB")).for_each(|line| println!("{line}"));
        }
    }

    #[ignore = "started by the test above"]
    #[test]
    fn sixteen_hard_questions() {
        let kind = std::env::var("UCHRON_HARD").unwrap_or("parts".into());
        // One thread, as on a computer with one processor. Of a question that is refused at once nothing is left to see but
        // how long it takes to carry it in, and that is longer in a build for tests.
        let threads = if kind == "parts" { 4 } else { 1 };
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(threads).enable_all().build().unwrap();
        runtime.block_on(ask_sixteen(kind));
    }

    async fn ask_sixteen(kind: String) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = format!("http://{}/v1/messages", listener.local_addr().unwrap());
        // It hears all of it, and never answers.
        let heard = Arc::new(AtomicU64::new(0));
        let hears = heard.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                hears.fetch_add(1, SeqCst);
                tokio::spawn(async move {
                    let mut buf = vec![0; 1 << 16];
                    while s.read(&mut buf).await.is_ok_and(|n| n > 0) {}
                });
            }
        });
        let secrets = Arc::<Mutex<Secrets>>::default();
        let (_dir, relay) = relay_with(&format!("relay-hard-{kind}"), &at, None, 200, secrets.clone());
        let ((hear, line), (say, mut back)) = (mpsc::channel(4), mpsc::channel::<Vec<u8>>(16));
        let of = relay.clone();
        tokio::spawn(async move { of.serve(line, say).await.map_err(|e| e.to_string()) });
        let refused = Arc::new(AtomicU64::new(0));
        let refuses = refused.clone();
        tokio::spawn(async move {
            while let Some(piece) = back.recv().await {
                refuses.fetch_add(u64::from(piece.len() == 8), SeqCst);
            }
        });
        let slowest = Arc::new(Mutex::new((std::time::Instant::now(), Duration::ZERO)));
        let (beats, first) = (slowest.clone(), mib());
        // One like the visitors, who are served by the same threads.
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(5)).await;
                let mut last = beats.lock().unwrap();
                last.1 = last.1.max(last.0.elapsed());
                last.0 = std::time::Instant::now();
            }
        });
        // Words are looked at one by one, and that takes long in a build for tests.
        let longest =
            if ["words", "names"].contains(&&*kind) && cfg!(debug_assertions) { LONGEST / 4 } else { LONGEST - 400 };
        let filled = |begins: String, part: &str| {
            let n = longest / part.len();
            format!("{begins}{}", part.repeat(n))
        };
        let (most, stop) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(false)));
        let (sees, stops) = (most.clone(), stop.clone());
        let watcher = std::thread::spawn(move || {
            while !stops.load(SeqCst) {
                sees.fetch_max(mib(), SeqCst);
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        for no in 1..=OPEN as u32 {
            let letter = char::from(b'a' + no as u8);
            let codes = |i: usize| format!("{letter}{i:019} ");
            let body = match kind.as_str() {
                "parts" => filled("{\"model\":\"m\",\"messages\":[0".into(), ",{\"a\":0}") + "]}",
                "codes" => words(&(0..(LONGEST - 400) / 21).map(codes).collect::<String>()).to_string(),
                // Values of four thousand letters that all begin alike, and then a thousand texts that hold none of them.
                "long" => {
                    let value = |i: usize| format!("key=\"{}{letter}{i:03}\" ", "a".repeat(4_080));
                    let all = json!({"type": "text", "text": (0..490).map(value).collect::<String>()});
                    let alike = json!({"type": "text", "text": "a".repeat(200_000)});
                    let short = (0..1_000).map(|_| json!({"type": "text", "text": "x"}));
                    let content: Vec<Value> = [all, alike].into_iter().chain(short).collect();
                    json!({"model": "m", "messages": [{"role": "user", "content": content}]}).to_string()
                }
                "names" => words(&filled(letter.into(), "key=")).to_string(),
                _ => words(&filled(letter.into(), "an honest line, and long. ")).to_string(),
            };
            for part in post("/v1/messages", "", &body).chunks(PIECE) {
                hear.send(pieced(no, part)).await.unwrap();
            }
        }
        // Meanwhile it wants to look at something, and what it is told has to be cleaned as well.
        let looked = tokio::spawn(async move {
            let looks = (0..3).map(|_| secrets::with(&secrets, |s| s.clean("nothing much")));
            futures_util::future::join_all(looks).await
        });
        let began = std::time::Instant::now();
        while heard.load(SeqCst) + refused.load(SeqCst) < OPEN as u64 {
            assert!(began.elapsed() < Duration::from_secs(100), "{} of them reached the model", heard.load(SeqCst));
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(looked.await.unwrap(), ["nothing much"; 3]);
        stop.store(true, SeqCst);
        watcher.join().unwrap();
        let (slowest, more) = (slowest.lock().unwrap().1, most.load(SeqCst).saturating_sub(first));
        println!("{kind}: {more} MiB more, others waited {slowest:?}, all of it took {:?}", began.elapsed());
        assert_eq!(refused.load(SeqCst), if kind == "parts" { OPEN as u64 } else { 0 });
        assert!(more < 300 && slowest < Duration::from_millis(500), "{more} MiB, {slowest:?}");
        assert!(!relay.broken());
    }
}
