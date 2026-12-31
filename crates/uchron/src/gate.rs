//! The gate: every visitor's request goes through here, in an order that makes the server's changes certain, and
//! into the journal, with the server's own clock read before and after it.
//!
//! Requests that may write run one after the other, so the order of the changes is certain. Requests that only read run
//! side by side, and a write waits until they are out. That holds up everybody where many come, so a gate can be told to
//! let them run beside a write as well. Then they may see the data as it was before it or after it. Which writes a read
//! ran beside is written down with its answer, so that a replay can ask it in every place it may have had.

use crate::{
    arrive::{Arrivals, SMALL},
    clock::Clock,
    http1::{Reader, Request, Response},
    journal::Journal,
    rules::Rule,
    twin::marks,
};
use serde_json::{Value, json};
use std::{
    io,
    net::SocketAddr,
    sync::{
        Arc, RwLock as Slot,
        atomic::{AtomicU64, Ordering::SeqCst},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncWrite, AsyncWriteExt},
    net::{
        TcpListener, TcpStream,
        tcp::{OwnedReadHalf, OwnedWriteHalf},
    },
    sync::{Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard, Semaphore, SemaphorePermit, watch},
    time::{sleep, timeout},
};

const CONNECT: Duration = Duration::from_secs(5);
/// How long the server has to take a request and to answer it.
pub const ANSWER: Duration = Duration::from_secs(300);
/// How long a visitor may say nothing, and how long they have to send the head of a request, to send a body, or to take an
/// answer.
const IDLE: Duration = Duration::from_secs(75);
const TRANSFER: Duration = Duration::from_secs(900);
/// How many visitors are served at once, when the system allows as many open files, and what is kept for everything
/// else. The rest wait to be let in, and are not turned away.
const VISITORS: usize = 4096;
const SPARE_FILES: usize = 128;
/// A body from this size on is one of only a few that are in memory at once. The others wait on the disk.
const LARGE: usize = 1 << 20;
const LARGE_AT_ONCE: usize = 16;
/// Smaller ones take their room out of so many KiB together, but for those that no crowd can fill a memory with.
const ROOM_KIB: usize = 512 << 10;
/// The largest body the gate passes on, and a replay reads back, unless told otherwise.
pub const MAX_BODY: usize = 64 << 20;

/// The machine the gate sends requests to, and the helper that tells its time.
pub struct Upstream {
    pub name: String,
    /// The machine's id in virtax.
    pub id: String,
    pub addr: SocketAddr,
    pub clock: Clock,
    /// Random tokens visitors were given by an earlier machine, and this machine's in their place. Empty for the
    /// machine that gave them.
    pub tokens: std::sync::Mutex<std::collections::HashMap<Vec<u8>, Vec<u8>>>,
}

impl Upstream {
    pub fn new(name: String, id: String, addr: SocketAddr, clock: Clock) -> Self {
        Upstream { name, id, addr, clock, tokens: std::sync::Mutex::new(Default::default()) }
    }

    /// What tells this machine from every other in the journal: its id, or its address when virtax does not know it.
    pub fn is(&self) -> String {
        if self.id.is_empty() { self.addr.to_string() } else { self.id.clone() }
    }

    /// The request as this machine must get it: a visitor's token from an earlier machine becomes this one's.
    pub fn translate(&self, req: &Request) -> Option<Request> {
        let tokens = self.tokens.lock().unwrap_or_else(|e| e.into_inner());
        if tokens.is_empty() {
            return None;
        }
        let mut out = req.clone();
        out.target = String::from_utf8_lossy(&crate::compare::substitute(&*tokens, req.target.as_bytes())).into_owned();
        for (_, v) in out.headers.iter_mut() {
            *v = crate::compare::substitute(&*tokens, v);
        }
        out.body = crate::compare::substitute(&*tokens, &req.body);
        Some(out)
    }
}

/// How far the writes have come: the number after that of the last one let in, and of the last one answered.
#[derive(Default)]
struct Writes {
    begun: u64,
    done: u64,
}

#[allow(dead_code)] // a turn is only ever held, for as long as its request runs
enum Turn<'a> {
    Shared(RwLockReadGuard<'a, ()>),
    Alone(RwLockWriteGuard<'a, ()>),
}

pub struct Gate {
    /// Every request inside has a share in it, and whoever closes the gate or may not have company has it alone.
    order: RwLock<()>,
    /// The one request inside that may write holds it.
    writing: Mutex<()>,
    /// Whether reads run beside it.
    beside: bool,
    progress: std::sync::Mutex<Writes>,
    next: AtomicU64,
    upstream: Slot<Arc<Upstream>>,
    journal: Journal,
    max_body: usize,
    /// The requests that write although their method says they only read.
    also: Vec<Rule>,
    in_flight: AtomicU64,
    holds: AtomicU64,
    /// Tells the streams that another machine answers now.
    moved: watch::Sender<()>,
    arrivals: Arrivals,
    large: Semaphore,
    /// The room that is left for the others, in KiB.
    room: Semaphore,
    started: Instant,
}

/// What follows the head of a stream of events, and the news that ends it.
struct Stream {
    rest: Reader<OwnedReadHalf>,
    /// Nothing more is sent on it, but many a server takes a half that is closed for a visitor who left.
    _open: OwnedWriteHalf,
    moved: watch::Receiver<()>,
}

/// How long everybody waits for the requests inside before the gate is opened again, how long it is open then, and how
/// often that is done.
pub const PATIENCE: Duration = Duration::from_secs(3);
pub const AIR: Duration = Duration::from_secs(6);
pub const TRIES: usize = 7;

/// How long a hold waited for the requests inside to finish, and how long it kept the gate closed.
pub struct Held {
    pub waited: Duration,
    pub held: Duration,
}

/// The closed gate. It opens when this is dropped.
pub struct Shut<'a> {
    closed: RwLockWriteGuard<'a, ()>,
    asked: Instant,
}

impl Held {
    /// The longest a visitor can have waited: a request that comes in while the gate waits for the ones inside waits
    /// too, not only one that finds the gate closed.
    pub fn whole(&self) -> Duration {
        self.waited + self.held
    }
}

/// The gate's own wall clock, seconds since the epoch. Used only to say when the gate started, never for what the
/// server wrote, and never to measure a span: a wall clock can be set back (the lab VM's is, every 30 s).
pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// Safe methods only read (RFC 9110 section 9.2.1), so they may run side by side; every other request runs alone.
pub fn writes(method: &str) -> bool {
    !matches!(method, "GET" | "HEAD" | "OPTIONS")
}

impl Gate {
    /// `next` is the number the journal gives its next request.
    pub fn new(upstream: Upstream, journal: Journal, next: u64, max_body: usize) -> Self {
        Gate {
            arrivals: Arrivals::beside(journal.path(), max_body),
            order: RwLock::new(()),
            writing: Mutex::new(()),
            beside: false,
            progress: std::sync::Mutex::new(Writes { begun: next, done: next }),
            next: AtomicU64::new(next),
            upstream: Slot::new(Arc::new(upstream)),
            journal,
            max_body,
            also: Vec::new(),
            in_flight: AtomicU64::new(0),
            holds: AtomicU64::new(0),
            moved: watch::Sender::new(()),
            large: Semaphore::new(LARGE_AT_ONCE),
            room: Semaphore::new(ROOM_KIB),
            started: Instant::now(),
        }
    }

    /// Some applications write when they are only asked for a page. Those requests run alone as well.
    pub fn writing(mut self, also: Vec<Rule>) -> Self {
        self.also = also;
        self
    }

    pub fn beside(mut self, beside: bool) -> Self {
        self.beside = beside;
        self
    }

    fn writes(&self, req: &Request) -> bool {
        let named = || self.also.iter().any(|r| r.names(u64::MAX, &req.target, &marks(req)));
        writes(&req.method) || !self.also.is_empty() && named()
    }

    /// Seconds since the gate started, by a clock that never jumps: the gate's times in the journal.
    fn since(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    pub fn requests(&self) -> u64 {
        self.next.load(SeqCst)
    }

    pub fn journal_path(&self) -> &std::path::Path {
        self.journal.path()
    }

    /// Lets visitors in for as long as the gate runs. Nothing a visitor does ends it.
    pub async fn serve(self: Arc<Self>, listener: TcpListener) {
        // Each visitor takes a connection of their own and one to the server.
        let room = Arc::new(Semaphore::new((open_files().saturating_sub(SPARE_FILES) / 2).clamp(16, VISITORS)));
        loop {
            let Ok(seat) = room.clone().acquire_owned().await else { return };
            let sock = match listener.accept().await {
                Ok((sock, _)) => sock,
                Err(e) => {
                    eprintln!("uchron: a visitor could not be let in: {e}");
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    continue;
                }
            };
            let _ = sock.set_nodelay(true);
            let gate = self.clone();
            tokio::spawn(async move {
                let _ = gate.visitor(sock).await; // a visitor who leaves early only ends their own connection
                drop(seat);
            });
        }
    }

    async fn visitor(&self, sock: TcpStream) -> io::Result<()> {
        let (rd, mut wr) = sock.into_split();
        let mut rd = Reader::new(rd).quiet_for(IDLE);
        while let Some(head) = in_time(IDLE, rd.request_head()).await? {
            if head.expects_continue() {
                tell(&mut wr, IDLE, b"HTTP/1.1 100 Continue\r\n\r\n").await?;
            }
            let mut body = self.arrivals.next();
            let came = in_time(TRANSFER, rd.request_body_into(&head, self.max_body, &mut body)).await;
            // Only what is there as a whole takes room, until its answer is there: what a crowd of visitors sends must not
            // fill the memory, and whoever sends nothing must not keep the room from others.
            let room = match came {
                Ok(long) => self.room_for(long).await,
                Err(_) => None,
            };
            let req = match came.and_then(|_| head.with(body.whole()?)) {
                Ok(mut req) => {
                    req.readable();
                    req
                }
                Err(e) => {
                    let refused = match e.kind() {
                        io::ErrorKind::StorageFull => Response::own(503, "Service Unavailable", &e.to_string()),
                        _ => Response::own(400, "Bad Request", &e.to_string()),
                    };
                    tell(&mut wr, IDLE, &refused.encode(false, true)).await?;
                    break;
                }
            };
            let (close, only_head) = (!req.keep_alive(), req.is_head());
            let (res, stream) = self.answer(&req).await;
            drop((req, room)); // the visitor may take long to read the answer
            if let Some(stream) = stream {
                return pass_by(&res, stream, &mut wr, &mut rd).await;
            }
            in_time(TRANSFER, wr.write_all(&res.encode(only_head, close))).await?;
            if close {
                break;
            }
        }
        let _ = wr.shutdown().await;
        Ok(())
    }

    /// Waits until there is room in the memory for a body that is so long.
    async fn room_for(&self, length: usize) -> Option<SemaphorePermit<'_>> {
        match length {
            0..=SMALL => None,
            n if n < LARGE => self.room.acquire_many((n >> 10) as u32 + 1).await.ok(),
            _ => self.large.acquire().await.ok(),
        }
    }

    #[cfg(test)]
    pub async fn pass(&self, req: &Request) -> Response {
        self.answer(req).await.0
    }

    /// One request: its turn, its number, the server's clock before and after, and both halves in the journal. The
    /// request half is written before the server sees it, so the journal never misses a change the server made.
    ///
    /// A stream of events has its turn until its head is there, and is in the journal like any other request. What
    /// follows goes past the order: kept inside, it would hold back every write for as long as somebody looks at the
    /// page.
    async fn answer(&self, req: &Request) -> (Response, Option<Stream>) {
        let write = self.writes(req);
        let _one_by_one = if write { Some(self.writing.lock().await) } else { None };
        let _turn = match write && !self.beside {
            true => Turn::Alone(self.order.write().await),
            false => Turn::Shared(self.order.read().await),
        };
        self.in_flight.fetch_add(1, SeqCst);
        let (no, since) = self.lets_in(write);
        let moved = self.moved.subscribe();
        let up = self.upstream();
        let t0 = up.clock.read().await.ok();
        let g0 = self.since();
        let mut stream = None;
        let res = match self.journal.request(no, t0, g0, write, req, &up.name) {
            Err(e) => {
                self.lets_out(no, write, since);
                Response::own(503, "Service Unavailable", &format!("the journal cannot be written: {e}"))
            }
            Ok(()) => {
                let translated = up.translate(req);
                let (reached, answer) = match connect(up.addr).await {
                    Ok(sock) => (true, ask(sock, translated.as_ref().unwrap_or(req), self.max_body).await),
                    Err(e) => (false, Err(e)),
                };
                match answer {
                    Ok((res, rest, open)) => {
                        let t1 = up.clock.read().await.ok();
                        self.journal.answer(no, t1, self.since(), &res, self.lets_out(no, write, since));
                        stream = res.streams().then_some(Stream { rest, _open: open, moved });
                        res
                    }
                    Err(e) => {
                        self.journal.silence(no, reached, &e.to_string(), self.lets_out(no, write, since));
                        Response::own(502, "Bad Gateway", &format!("{} did not answer: {e}", up.name))
                    }
                }
            }
        };
        self.in_flight.fetch_sub(1, SeqCst);
        (res, stream)
    }

    /// The number of a request, and for a read how far the writes had come when it was let in. Both at one moment: what
    /// was answered before that it surely sees.
    fn lets_in(&self, write: bool) -> (u64, u64) {
        let mut writes = self.progress.lock().unwrap_or_else(|e| e.into_inner());
        let no = self.next.fetch_add(1, SeqCst);
        if write {
            writes.begun = no + 1;
        }
        (no, writes.done)
    }

    /// What ran beside a request that was answered. For a read: how far the writes had come when it was let in, and how
    /// far when it was answered. For a write: the numbers that were given while it was inside. None when it was alone.
    fn lets_out(&self, no: u64, write: bool, since: u64) -> Option<(u64, u64)> {
        let mut writes = self.progress.lock().unwrap_or_else(|e| e.into_inner());
        if write {
            writes.done = no + 1;
            let next = self.next.load(SeqCst);
            return (next > no + 1).then_some((no + 1, next));
        }
        (writes.begun > since).then_some((since, writes.begun))
    }

    /// Closes the gate at a quiet moment: waits for every request inside to finish, lets no new one start, then
    /// starts `work` and opens again when it is done. Visitors only wait; none is turned away. The work is made only
    /// once the gate is closed, so a timer in it counts from then.
    ///
    /// While a request inside takes long, everybody who comes would wait for it, and that can be a report of half a minute
    /// that one of them asked for. So the gate opens again after a while, and it is tried anew. The last time it stays
    /// closed: in some places there is always one inside.
    pub async fn hold<F: Future>(&self, work: impl FnOnce() -> F) -> (F::Output, Held) {
        for _ in 0..TRIES {
            if let Some(shut) = self.shut_within(PATIENCE).await {
                return self.held(shut, work).await;
            }
            sleep(AIR).await;
        }
        let shut = self.shut().await;
        self.held(shut, work).await
    }

    /// The same for work nobody waits for: when the requests inside are not done within `patience`, it is left for
    /// another time, or one visitor's long download would keep all the others waiting for it.
    pub async fn hold_if_quiet<F: Future>(
        &self,
        patience: Duration,
        work: impl FnOnce() -> F,
    ) -> Option<(F::Output, Held)> {
        let shut = self.shut_within(patience).await?;
        Some(self.held(shut, work).await)
    }

    /// The turn of a read of ours at the machine, which goes to it past the gate. Where reads do not run beside a write, it
    /// has to wait like anybody's.
    pub async fn turn_to_read(&self) -> RwLockReadGuard<'_, ()> {
        self.order.read().await
    }

    /// Closes the gate, however long the requests inside still take.
    pub async fn shut(&self) -> Shut<'_> {
        let asked = Instant::now();
        Shut { closed: self.order.write().await, asked }
    }

    /// The same when they are done within `patience`; or else the gate is open again.
    pub async fn shut_within(&self, patience: Duration) -> Option<Shut<'_>> {
        let asked = Instant::now();
        Some(Shut { closed: timeout(patience, self.order.write()).await.ok()?, asked })
    }

    /// Does the work behind the closed gate, and opens it.
    pub async fn held<F: Future>(&self, shut: Shut<'_>, work: impl FnOnce() -> F) -> (F::Output, Held) {
        let (Shut { closed, asked }, shut) = (shut, Instant::now());
        let g0 = self.since();
        let out = work().await;
        let held = shut.elapsed();
        let g1 = self.since();
        self.journal.hold((shut - asked).as_secs_f64(), g0, g1, self.next.load(SeqCst));
        self.holds.fetch_add(1, SeqCst);
        drop(closed);
        (out, Held { waited: shut - asked, held })
    }

    /// The machine requests go to now.
    pub fn upstream(&self) -> Arc<Upstream> {
        self.upstream.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Sends every request from now on to another machine. Called only while the gate is held, so no request is
    /// inside when the machine changes.
    pub fn set_upstream(&self, up: Arc<Upstream>) -> Arc<Upstream> {
        let next = self.next.load(SeqCst);
        self.journal.swap(next, &up.name, &up.is(), &up.tokens.lock().unwrap_or_else(|e| e.into_inner()));
        let old = std::mem::replace(&mut *self.upstream.write().unwrap_or_else(|e| e.into_inner()), up);
        self.moved.send_replace(());
        old
    }

    /// The largest body the gate passes on, and so the largest a replay has to read back.
    pub fn max_body(&self) -> usize {
        self.max_body
    }

    pub fn journal(&self) -> &Journal {
        &self.journal
    }

    pub fn next_number(&self) -> u64 {
        self.next.load(SeqCst)
    }

    /// Lets every request inside finish and writes the journal out, for a clean stop. The gate stays closed for as
    /// long as what this gives is kept.
    pub async fn close(&self) -> RwLockWriteGuard<'_, ()> {
        let closed = self.order.write().await;
        self.journal.sync();
        closed
    }

    pub fn status(&self) -> Value {
        let up = self.upstream.read().unwrap_or_else(|e| e.into_inner()).clone();
        json!({
            "machine": up.name,
            "upstream": up.addr.to_string(),
            "requests": self.next.load(SeqCst),
            "in_flight": self.in_flight.load(SeqCst),
            "holds": self.holds.load(SeqCst),
            "journal": self.journal.path().display().to_string(),
        })
    }
}

/// Passes a stream of events on. It ends when another machine takes over, and browsers then ask for a new one; and when
/// the visitor leaves, which only their side of the connection tells while the stream is quiet.
async fn pass_by(
    head: &Response,
    mut stream: Stream,
    wr: &mut OwnedWriteHalf,
    visitor: &mut Reader<OwnedReadHalf>,
) -> io::Result<()> {
    wr.write_all(&head.encode_stream()).await?;
    let (early, mut rest) = stream.rest.into_parts();
    wr.write_all(&early).await?;
    tokio::select! {
        copied = tokio::io::copy(&mut rest, wr) => copied.map(drop),
        _ = stream.moved.changed() => Ok(()),
        () = visitor.hung_up() => Ok(()),
    }
}

/// How many files this process may have open, after asking for as many as the system lets it.
pub fn open_files() -> usize {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    let now = getrlimit(Resource::Nofile);
    let _ = setrlimit(Resource::Nofile, Rlimit { current: now.maximum, maximum: now.maximum });
    getrlimit(Resource::Nofile).current.map_or(usize::MAX, |n| n as usize)
}

async fn in_time<T>(limit: Duration, work: impl Future<Output = io::Result<T>>) -> io::Result<T> {
    let late = || io::Error::new(io::ErrorKind::TimedOut, format!("nothing within {} s", limit.as_secs()));
    timeout(limit, work).await.map_err(|_| late())?
}

/// A few words of the gate's own. A visitor who does not take them must not keep the room they have for ever.
async fn tell(to: &mut (impl AsyncWrite + Unpin), limit: Duration, words: &[u8]) -> io::Result<()> {
    in_time(limit, to.write_all(words)).await
}

/// Sends one request to the server on a connection of its own and reads the whole answer.
pub async fn forward(addr: SocketAddr, req: &Request, max: usize) -> io::Result<Response> {
    reach(addr, req, max).await?
}

/// The same, for whoever has to know whether the server got the request: an error within is one after that.
pub async fn reach(addr: SocketAddr, req: &Request, max: usize) -> io::Result<io::Result<Response>> {
    let sock = connect(addr).await?;
    Ok(ask(sock, req, max).await.map(|(res, ..)| res))
}

async fn connect(addr: SocketAddr) -> io::Result<TcpStream> {
    in_time(CONNECT, TcpStream::connect(addr)).await
}

/// The answer, and both halves of the connection, on which more comes when it is a stream.
async fn ask(
    sock: TcpStream,
    req: &Request,
    max: usize,
) -> io::Result<(Response, Reader<OwnedReadHalf>, OwnedWriteHalf)> {
    let _ = sock.set_nodelay(true);
    let (rd, mut wr) = sock.into_split();
    let mut rd = Reader::new(rd);
    let whole = async {
        // A server may answer, and hang up, before it has read all of a large body.
        let sent = wr.write_all(&req.encode()).await;
        match rd.response(req.is_head(), max).await {
            Err(_) if sent.is_err() => Err(sent.err().unwrap_or_else(|| io::ErrorKind::BrokenPipe.into())),
            answer => answer,
        }
    };
    let res = in_time(ANSWER, whole).await?;
    Ok((res, rd, wr))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, atomic::AtomicI64};
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

    /// A clock helper that always gives the same time.
    async fn still_clock() -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((s, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let (rd, mut wr) = s.into_split();
                    let mut lines = BufReader::new(rd).lines();
                    while let Ok(Some(_)) = lines.next_line().await {
                        let _ = wr.write_all(b"1767225600.000000\n").await;
                    }
                });
            }
        });
        addr
    }

    /// A server that counts how often a write met another, notes when each request reached it, and tells everybody how
    /// many writes there were before.
    async fn counting_server(crowded: Arc<AtomicI64>, arrived: Arc<Mutex<Vec<Instant>>>) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (inside, written) = (Arc::new(AtomicI64::new(0)), Arc::new(AtomicU64::new(0)));
        tokio::spawn(async move {
            while let Ok((s, _)) = listener.accept().await {
                let (inside, crowded, arrived) = (inside.clone(), crowded.clone(), arrived.clone());
                let written = written.clone();
                tokio::spawn(async move {
                    let (rd, mut wr) = s.into_split();
                    let mut rd = Reader::new(rd);
                    let head = rd.request_head().await.unwrap().unwrap();
                    let req = rd.request_body(head, 1 << 20).await.unwrap();
                    arrived.lock().unwrap().push(Instant::now());
                    let write = writes(&req.method) || req.target.starts_with("/also");
                    if write && inside.fetch_add(1, SeqCst) > 0 {
                        crowded.fetch_add(1, SeqCst);
                    }
                    tokio::time::sleep(Duration::from_millis(1 + req.target.len() as u64 % 3)).await;
                    let before = written.fetch_add(u64::from(write), SeqCst);
                    tokio::time::sleep(Duration::from_millis(1)).await;
                    if write {
                        inside.fetch_sub(1, SeqCst);
                    }
                    let _ = wr
                        .write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\n{before:4}").as_bytes())
                        .await;
                });
            }
        });
        addr
    }

    async fn gate(name: &str, server: SocketAddr) -> (Arc<Gate>, SocketAddr, std::path::PathBuf) {
        gate_that(name, server, false).await
    }

    async fn gate_that(name: &str, server: SocketAddr, beside: bool) -> (Arc<Gate>, SocketAddr, std::path::PathBuf) {
        gate_with(name, server, beside, 1 << 20).await
    }

    async fn gate_with(
        name: &str,
        server: SocketAddr,
        beside: bool,
        max_body: usize,
    ) -> (Arc<Gate>, SocketAddr, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("uchron-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let up = Upstream::new(name.into(), String::new(), server, Clock::new(still_clock().await, 2));
        let (journal, tail) = Journal::open(&dir, name, &up.is(), &server.to_string()).unwrap();
        let gate = Gate::new(up, journal, tail.next, max_body).writing(vec![Rule::Path("/also".into())]).beside(beside);
        let gate = Arc::new(gate);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(gate.clone().serve(listener));
        (gate, addr, dir)
    }

    async fn visit(gate: SocketAddr, write: bool, n: usize) -> String {
        let mut s = TcpStream::connect(gate).await.unwrap();
        let req = if write {
            format!("POST /{n} HTTP/1.1\r\nHost: t\r\nContent-Length: 1\r\nConnection: close\r\n\r\nx")
        } else {
            let also = if n % 5 == 1 { "also/" } else { "" };
            format!("GET /{also}{n} HTTP/1.1\r\nHost: t\r\nConnection: close\r\n\r\n")
        };
        s.write_all(req.as_bytes()).await.unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).await.unwrap();
        answer
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn writes_come_one_after_the_other_and_a_read_tells_which_of_them_it_ran_beside() {
        for beside in [false, true] {
            one_after_the_other(beside).await;
        }
    }

    async fn one_after_the_other(beside: bool) {
        let crowded = Arc::new(AtomicI64::new(0));
        let server = counting_server(crowded.clone(), Arc::new(Mutex::new(Vec::new()))).await;
        let (gate, addr, dir) = gate_that(if beside { "beside" } else { "order" }, server, beside).await;
        let visits: Vec<_> = (0..60).map(|n| tokio::spawn(visit(addr, n % 3 == 0, n))).collect();
        for v in visits {
            assert!(v.await.unwrap().starts_with("HTTP/1.1 200 OK"));
        }
        assert_eq!(crowded.load(SeqCst), 0);
        let _closed = gate.close().await;
        let journal = std::fs::read_to_string(dir.join("journal.jsonl")).unwrap();
        let lines: Vec<Value> = journal.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        for kind in ["q", "a"] {
            let mut numbers: Vec<u64> =
                lines.iter().filter(|l| l["k"] == kind).map(|l| l["no"].as_u64().unwrap()).collect();
            numbers.sort();
            assert_eq!(numbers, (0..60).collect::<Vec<u64>>());
        }
        let tail = crate::record::Tail::open(gate.journal_path()).map(|mut t| t.poll().map(|()| t)).unwrap().unwrap();
        let all: Vec<_> = (0..60).map(|no| tail.record(no).unwrap().unwrap()).collect();
        let written = |until: u64| all[..until as usize].iter().filter(|r| r.writes).count();
        for r in &all {
            let saw: usize = String::from_utf8_lossy(&r.response.body).trim().parse().unwrap();
            let (from, until) = r.beside.unwrap_or((r.no, r.no));
            assert!((written(from)..=written(until)).contains(&saw), "{} saw {saw}, beside {:?}", r.no, r.beside);
            if !r.writes && r.beside.is_some_and(|(since, _)| since < r.no) {
                let before = all[from as usize..r.no as usize].iter().filter(|w| w.writes);
                for w in before {
                    assert!(tail.beside(w.no).unwrap().iter().any(|b| b.no == r.no), "{} ran beside {}", w.no, r.no);
                }
            }
        }
        let company = all.iter().filter(|r| r.beside.is_some()).count();
        assert!(if beside { company > 5 } else { company == 0 }, "{company} reads ran beside a write");
        let named = lines.iter().filter(|l| l["k"] == "q" && l["m"] == "GET" && l["w"] == true);
        assert_eq!(named.count(), 8, "a page that writes is written down as such");
    }

    #[tokio::test]
    async fn what_a_crowd_sends_has_only_so_much_room_and_small_things_need_none() {
        let (gate, _, dir) = gate("room", still_clock().await).await;
        let soon = |n| timeout(Duration::from_millis(50), gate.room_for(n));
        let mut held = Vec::new();
        while let Ok(room) = soon(LARGE - 1).await {
            held.push(room.expect("a middling body takes room"));
        }
        assert_eq!(held.len() * LARGE, ROOM_KIB << 10);
        assert!(soon(SMALL).await.unwrap().is_none(), "a form gets through");
        assert!(soon(LARGE).await.is_ok(), "the large ones have a room of their own");
        held.pop();
        assert!(soon(LARGE - 1).await.is_ok(), "whoever is done makes room");
        drop(held);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A server that keeps every body it is sent.
    async fn keeping_server() -> (SocketAddr, Arc<Mutex<Vec<Vec<u8>>>>) {
        let got = Arc::new(Mutex::new(Vec::new()));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (server, kept) = (listener.local_addr().unwrap(), got.clone());
        tokio::spawn(async move {
            while let Ok((s, _)) = listener.accept().await {
                let (rd, mut wr) = s.into_split();
                let mut rd = Reader::new(rd);
                let head = rd.request_head().await.unwrap().unwrap();
                let req = rd.request_body(head, 8 << 20).await.unwrap();
                kept.lock().unwrap().push(req.body);
                let _ = wr.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").await;
            }
        });
        (server, got)
    }

    /// Two requests on one connection, right behind each other. The first is long and waits to be told to go on.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn what_comes_behind_a_long_body_is_the_next_request() {
        let (server, got) = keeping_server().await;
        let (_gate, addr, dir) = gate("behind", server).await;
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(b"POST /a HTTP/1.1\r\nHost: t\r\nExpect: 100-continue\r\nContent-Length: 40000\r\n\r\n")
            .await
            .unwrap();
        let mut told = [0; 25];
        timeout(Duration::from_secs(5), s.read_exact(&mut told)).await.unwrap().unwrap();
        assert_eq!(&told, b"HTTP/1.1 100 Continue\r\n\r\n");
        let next = b"POST /b HTTP/1.1\r\nHost: t\r\nConnection: close\r\nContent-Length: 4\r\n\r\nlast";
        s.write_all(&[&[b'a'; 40_000][..], next].concat()).await.unwrap();
        let mut answers = String::new();
        timeout(Duration::from_secs(5), s.read_to_string(&mut answers)).await.unwrap().unwrap();
        assert_eq!(answers.matches("HTTP/1.1 200").count(), 2, "{answers}");
        assert!(*got.lock().unwrap() == [vec![b'a'; 40_000], b"last".to_vec()]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A crowd announces much, sends a little of it, and then nothing. Somebody else has a large file to send.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn whoever_announces_much_and_sends_little_holds_up_nobody() {
        let (server, got) = keeping_server().await;
        let (gate, addr, dir) = gate_with("silent", server, false, 8 << 20).await;
        let mut crowd = Vec::new();
        for n in 0..3 * LARGE_AT_ONCE {
            let mut s = TcpStream::connect(addr).await.unwrap();
            let (announced, piece) = match n % 3 {
                0 => ("Content-Length: 8388608".to_string(), "x".repeat(40_000)),
                1 => (format!("Content-Length: {}", LARGE - 1), "x".repeat(40_000)),
                _ => ("Transfer-Encoding: chunked".into(), format!("9c40\r\n{}\r\n", "x".repeat(40_000))),
            };
            s.write_all(format!("POST /{n} HTTP/1.1\r\nHost: t\r\n{announced}\r\n\r\n{piece}").as_bytes())
                .await
                .unwrap();
            crowd.push(s);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!((gate.large.available_permits(), gate.room.available_permits()), (LARGE_AT_ONCE, ROOM_KIB));
        let file: Vec<u8> = (0..3u32 << 20).map(|i| (i % 251) as u8).collect();
        for framed in ["Content-Length: 3145728", "Transfer-Encoding: chunked"] {
            let mut s = TcpStream::connect(addr).await.unwrap();
            let head = format!("POST /file HTTP/1.1\r\nHost: t\r\nConnection: close\r\n{framed}\r\n\r\n");
            let mut all = head.into_bytes();
            match framed.ends_with("chunked") {
                true => all.extend([b"300000\r\n", &file[..], b"\r\n0\r\n\r\n"].concat()),
                false => all.extend(&file),
            }
            let sent = async {
                s.write_all(&all).await.unwrap();
                let mut answer = String::new();
                s.read_to_string(&mut answer).await.unwrap();
                answer
            };
            let answer = timeout(Duration::from_secs(5), sent).await.expect("it waits for the crowd");
            assert!(answer.starts_with("HTTP/1.1 200"), "{framed}: {answer}");
        }
        let got = got.lock().unwrap();
        assert!(got.len() == 2 && got.iter().all(|body| *body == file), "the file came through as it was");
        assert!(
            !std::fs::read_dir(&dir).unwrap().any(|f| f.unwrap().file_name().to_string_lossy().starts_with("arrives"))
        );
        drop(crowd);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Somebody sends a large file, and does not read the long answer to it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn whoever_reads_no_answer_does_not_keep_the_room_of_what_they_sent() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (s, _) = listener.accept().await.unwrap();
            let (rd, mut wr) = s.into_split();
            let mut rd = Reader::new(rd);
            let head = rd.request_head().await.unwrap().unwrap();
            rd.request_body(head, 8 << 20).await.unwrap();
            let long = 48 << 20;
            let _ = wr.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {long}\r\n\r\n").as_bytes()).await;
            let _ = wr.write_all(&vec![b'y'; long]).await;
        });
        let (gate, addr, dir) = gate_with("unread", server, false, 64 << 20).await;
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(format!("POST / HTTP/1.1\r\nHost: t\r\nContent-Length: {LARGE}\r\n\r\n").as_bytes()).await.unwrap();
        s.write_all(&vec![b'x'; LARGE]).await.unwrap();
        s.read_exact(&mut [0; 12]).await.unwrap(); // the answer is on its way, and stays there
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(gate.large.available_permits(), LARGE_AT_ONCE);
        drop(s);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn a_visitor_who_stops_in_the_middle_of_a_body_is_not_listened_to_for_ever() {
        let (mut visitor, gate) = tokio::io::duplex(1 << 10);
        visitor.write_all(b"POST / HTTP/1.1\r\nContent-Length: 9\r\n\r\nhalf").await.unwrap();
        let mut rd = Reader::new(gate).quiet_for(Duration::from_millis(30));
        let head = rd.request_head().await.unwrap().unwrap();
        let came =
            timeout(Duration::from_secs(5), rd.request_body(head, 1 << 10)).await.expect("it gives up by itself");
        assert_eq!(came.err().unwrap().kind(), io::ErrorKind::TimedOut);
    }

    #[tokio::test]
    async fn a_visitor_who_takes_nothing_is_not_waited_for_for_ever() {
        let (mut to, _never_reads) = tokio::io::duplex(8);
        let soon = Duration::from_millis(20);
        let told = timeout(Duration::from_secs(5), tell(&mut to, soon, b"HTTP/1.1 100 Continue\r\n\r\n")).await;
        assert_eq!(told.expect("it gives up by itself").unwrap_err().kind(), io::ErrorKind::TimedOut);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn work_nobody_waits_for_gives_way_to_a_long_request() {
        let server = counting_server(Arc::new(AtomicI64::new(0)), Arc::new(Mutex::new(Vec::new()))).await;
        let (gate, addr, _) = gate("quiet", server).await;
        let long = gate.order.read().await; // a request that takes its time
        assert!(gate.hold_if_quiet(Duration::from_millis(50), || async {}).await.is_none());
        let others = tokio::time::timeout(Duration::from_secs(2), visit(addr, false, 2)).await;
        assert!(others.unwrap().starts_with("HTTP/1.1 200"), "nobody waits behind it any more");
        drop(long);
        assert!(gate.hold_if_quiet(Duration::from_secs(2), || async {}).await.is_some());
    }

    /// A server that sends an event, then nothing more for as long as it is listened to.
    async fn event_server() -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let _ = s.read(&mut [0; 2048]).await;
                    let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: 1\n\n").await;
                    tokio::time::sleep(Duration::from_secs(60)).await;
                });
            }
        });
        addr
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_stream_of_events_holds_nobody_back_and_ends_with_a_swap() {
        let (gate, addr, _) = gate("stream", event_server().await).await;
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(b"GET /events HTTP/1.1\r\nHost: t\r\nAccept: text/event-stream\r\n\r\n").await.unwrap();
        let mut told = [0; 2048];
        let mut seen = String::new();
        while !seen.ends_with("data: 1\n\n") {
            let n = timeout(Duration::from_secs(2), s.read(&mut told)).await.unwrap().unwrap();
            seen.push_str(std::str::from_utf8(&told[..n]).unwrap());
        }
        let server = counting_server(Arc::new(AtomicI64::new(0)), Arc::new(Mutex::new(Vec::new()))).await;
        let other = Upstream::new("other".into(), String::new(), server, Clock::new(still_clock().await, 2));
        let held = timeout(Duration::from_secs(2), gate.hold(|| async { gate.set_upstream(Arc::new(other)) })).await;
        assert!(held.is_ok(), "the gate closes although somebody listens");
        assert_eq!(timeout(Duration::from_secs(2), s.read(&mut told)).await.unwrap().unwrap(), 0, "the stream ends");
        assert_eq!(gate.requests(), 1, "nobody keeps a request out of the journal by asking for a stream");
        assert!(visit(addr, true, 1).await.starts_with("HTTP/1.1 200 OK"));
        let mut s = TcpStream::connect(addr).await.unwrap();
        let ask = b"GET /page HTTP/1.1\r\nHost: t\r\nAccept: text/event-stream\r\nConnection: close\r\n\r\n";
        s.write_all(ask).await.unwrap();
        let mut page = String::new();
        timeout(Duration::from_secs(2), s.read_to_string(&mut page)).await.unwrap().unwrap();
        assert!(page.contains("Content-Length: ") && gate.requests() == 3, "a page is one, whatever was asked for");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_visitor_who_leaves_a_quiet_stream_leaves_nothing_behind() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = listener.local_addr().unwrap();
        let (_gate, addr, _) = gate("left", server).await;
        let mut visitor = TcpStream::connect(addr).await.unwrap();
        visitor.write_all(b"GET /events HTTP/1.1\r\nHost: t\r\n\r\n").await.unwrap();
        let (mut s, _) = listener.accept().await.unwrap();
        let _ = s.read(&mut [0; 2048]).await.unwrap();
        s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n").await.unwrap();
        assert!(visitor.read(&mut [0; 2048]).await.unwrap() > 0, "the stream has begun");
        assert!(
            timeout(Duration::from_millis(200), s.read(&mut [0; 8])).await.is_err(),
            "and lasts while it is quiet, for the server too"
        );
        drop(visitor);
        let ends = timeout(Duration::from_secs(2), s.read(&mut [0; 8])).await;
        assert!(matches!(ends, Ok(Ok(0) | Err(_))), "the gate hangs up on the server too");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn nothing_reaches_the_server_while_the_gate_is_held() {
        let arrived = Arc::new(Mutex::new(Vec::new()));
        let server = counting_server(Arc::new(AtomicI64::new(0)), arrived.clone()).await;
        let (gate, addr, _) = gate("hold", server).await;
        let busy = tokio::spawn(async move {
            for n in 0..120 {
                visit(addr, n % 2 == 0, n).await;
            }
        });
        tokio::time::sleep(Duration::from_millis(30)).await;
        let ((from, to), held) = gate
            .hold(|| async {
                let from = Instant::now();
                tokio::time::sleep(Duration::from_millis(200)).await;
                (from, Instant::now())
            })
            .await;
        busy.await.unwrap();
        assert!(held.held >= Duration::from_millis(200));
        let arrived = arrived.lock().unwrap();
        assert!(arrived.iter().any(|t| *t > to), "visitors went on after the hold");
        assert!(!arrived.iter().any(|t| *t > from && *t < to), "a request reached the server during the hold");
    }
}
