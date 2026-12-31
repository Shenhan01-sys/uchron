//! A machine that is brought up to date by replaying the journal into it, with its clock held at the moment the
//! original request came in. Used for the twins born from a point, and for the old machine on undo.
//!
//! A write is replayed alone, as the gate let it run alone. Reads between two writes are replayed side by side, as
//! the gate let them run side by side, but one visitor's reads keep their order.

use crate::{
    clock::Clock,
    compare::{self, Code, Diff, Habit, Outcome, Window},
    gate::{self, Upstream},
    http1::{Request, Response},
    judge::Blow,
    names::{self, Names, Theirs, Tokens, hash, renamed},
    pairs::Calls,
    record::{Fate, Record, Tail, Written},
    report,
    rules::Rule,
    ways::{self, Moments, Pair, Sways, Unrest, pair},
};
use futures_util::{StreamExt, future::join_all, stream};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    io,
    net::{Ipv4Addr, SocketAddr},
    pin::Pin,
    sync::{
        Arc, Mutex as Slot, OnceLock, Weak,
        atomic::{
            AtomicBool, AtomicU64,
            Ordering::{Relaxed, SeqCst},
        },
    },
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

/// How many requests go into one turn at most, so that a turn's answers fit in memory.
const LONGEST_TURN: usize = 64;
/// How long a twin is given, in steps, to finish what earlier requests set off, when an answer differs. Applications do
/// part of their work after they answered, and the visitor who asked back then left them more time than a replay does.
const SETTLING: [Duration; 6] = [
    Duration::ZERO,
    Duration::from_millis(50),
    Duration::from_millis(200),
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
];
/// The last steps are only for an application that is known to work on after it answered, and only as long as that has
/// rarely been in vain.
const USUAL: usize = 4;
/// And of one that never was seen to do so, although it was given time again and again, not even the usual ones are
/// waited for: a patch that changes every page would be a long wait.
const SOON: usize = 2;
const RARELY: usize = 10;
/// Such an application is also given time after each write: as much as the original had until each later request, and no
/// more than this. Without it, somebody reads a message before it is written, and it stays unread for ever.
const BREATH: Duration = Duration::from_millis(100);
/// And no more than this when that was not enough.
const DEEP_BREATH: Duration = Duration::from_millis(500);
/// The same at the end, while visitors wait: the machine may be at work on what the last of them asked for.
pub const AT_LAST: [Duration; 5] = [
    Duration::ZERO,
    Duration::from_millis(50),
    Duration::from_millis(200),
    Duration::from_millis(500),
    Duration::from_millis(1000),
];
/// How often one question is asked in a row to see what the application makes anew for every answer.
const IN_A_ROW: usize = 4;
/// How often an answer that came right is asked for once more, to see whether it stays right.
const STAYS: usize = 6;
/// How often the patched twin is asked in a row, once it has nothing left to do, whether it wavers still.
const CALM: usize = 20;
/// And how often, and by how many at once, side by side.
const CROWDS: usize = 5;
const CROWD: usize = 4;
/// How often an unpatched twin is asked in a row whether it tells now one thing and then another, as the patched did.
const SWAYS: usize = 12;
/// And how often when nothing is left to explain but an order. A program in Go that goes through a map of two things
/// tells the second one first only once in eight times, so twelve answers show one order only in one case of six, and
/// sixty-four in one of five thousand, which three thousand histories by lot did come upon.
const ORDERS: usize = 128;
/// How many answers of one kind of page that came right only later are looked into.
const EARLY: usize = 6;
/// How many words of one kind of page are remembered at most that were seen to change places.
const MOVES: usize = 4096;
/// On how many kinds of page a value must be made anew before it is taken to be so on every page.
const EVERYWHERE: usize = 3;
/// How long an application that was just patched may take to start.
const STARTS: Duration = Duration::from_secs(60);
/// How far back somebody looks for a page to knock with.
const KNOCKS: u64 = 1000;
/// How many pages it looks at, for one that is no picture and no style sheet.
const FACES: usize = 50;
/// How many requests the witness is ahead when the patched twin is given something to write. What comes right after a
/// write is then asked right after it: an application that is late with its work would have caught up while the twin
/// waited for the witness.
const AHEAD: u64 = 8;
/// The role of the unpatched twin that is spared the attack.
const SPARED: &str = "without";
/// How many codes the witness draws beforehand.
const DRAWS: usize = 3;
/// After so many answers that stayed different however long they were given, no other is given any time.
const IN_VAIN: usize = 50;
/// And after so many, none is asked for again.
const TIRED: usize = 200;
/// On so many pages of a kind the same sort of difference has to stay, however long they are given, before it is taken
/// as it is on the next ones. Somebody who sets three hundred prices changes every page of a store, and each of them
/// otherwise.
const SAME_SORT: usize = 3;

/// A request whose answer from this machine differs from the original's in a way nothing explains.
#[derive(Clone)]
pub struct Change {
    pub method: String,
    pub target: String,
    /// The request's header names in lower case, so that `--accept header:NAME` can tell whose request it was.
    pub marks: Vec<String>,
    pub status: (u16, u16),
    /// Whether the status is the same, and at least half of what the original told is told here too. A browser that had
    /// the page already was told only that it is still the same: then a whole page may be that one.
    pub alike: bool,
    pub diffs: Vec<Diff>,
    /// The request, when it only reads and so can be asked again.
    pub question: Option<Request>,
    /// This machine's answer, as long as there is room for it.
    pub response: Option<Arc<Response>>,
    /// What still differed when it was asked again at the end.
    pub still: Vec<Diff>,
    /// How many times the second turned while the original was at it.
    pub turned: f64,
}

impl Change {
    /// The kind of page, when it can be asked for again.
    pub fn page(&self) -> Option<String> {
        self.question.as_ref().map(|_| report::kind(&self.target))
    }
}

/// Whether at least half of the words of one answer are in the other. Where somebody is sent on, that is told as well.
fn mostly_told(then: &Response, now: &Response) -> bool {
    let told = |res: &Response| {
        let to = res.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("location"));
        let to = to.map(|(_, v)| String::from_utf8_lossy(v).into_owned()).unwrap_or_default();
        let way = to.split_once("://").map_or(to.as_str(), |(_, rest)| rest.find('/').map_or("", |at| &rest[at..]));
        [way.as_bytes(), b" ", &res.plain()].concat()
    };
    let (then, now) = (told(then), told(now));
    let words = |page| compare::words(page).into_iter().filter(|w: &&[u8]| w.iter().any(u8::is_ascii_alphanumeric));
    let mut there: HashMap<&[u8], usize> = HashMap::new();
    words(&now).for_each(|w| *there.entry(w).or_default() += 1);
    let (mut all, mut told) = (0, 0);
    for word in words(&then) {
        all += 1;
        if let Some(n) = there.get_mut(word).filter(|n| **n > 0) {
            *n -= 1;
            told += 1;
        }
    }
    told * 2 >= all
}

/// The kind of page a request asks for, when it only reads.
fn page(req: &Request) -> Option<String> {
    (!gate::writes(&req.method)).then(|| report::kind(&req.target))
}

/// Whether an answer is a page, or data, and no part of how pages look.
pub fn tells_things(res: &Response) -> bool {
    let kind = res.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-type"));
    let kind = kind.map(|(_, v)| String::from_utf8_lossy(v).to_ascii_lowercase()).unwrap_or_default();
    let looks = ["image/", "font/", "video/", "audio/", "text/css", "javascript", "octet-stream"];
    !looks.iter().any(|look| kind.contains(look))
}

/// Whether a web server may say this while no application stands behind it: that nobody is there, a file, where a page
/// has moved, or that there is none.
fn by_itself(res: &Response) -> bool {
    matches!(res.status, 301 | 304 | 308 | 404 | 502 | 503) || !tells_things(res)
}

/// Counts one that waits for as long as this is kept, also when nobody wants its answer any more.
struct Waits<'a>(&'a AtomicU64);

impl<'a> Waits<'a> {
    fn new(all: &'a AtomicU64) -> Self {
        all.fetch_add(1, SeqCst);
        Self(all)
    }
}

impl Drop for Waits<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, SeqCst);
    }
}

/// The same question from somebody whom nobody knows. What an application puts away for everybody it puts away for them
/// too, but a message that is told once, or a form's code that is good until the form is opened again, stays as it is.
fn from_a_stranger(req: &Request) -> Request {
    const WHOSE: [&str; 4] = ["cookie", "authorization", "if-none-match", "if-modified-since"];
    let headers = req.headers.iter().filter(|(k, _)| !WHOSE.contains(&k.to_ascii_lowercase().as_str())).cloned();
    Request { headers: headers.collect(), ..req.clone() }
}

/// A question for a page that is not there, at the same host.
fn no_page(like: &Request) -> Request {
    let headers = like.headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case("host")).cloned().collect();
    let target = "/no-page-of-this-name".to_string();
    Request { method: "GET".into(), target, version: 1, headers, body: Vec::new(), framed: false }
}

/// The names of a request's headers, in lower case: they tell whose request it was.
pub fn marks(req: &Request) -> Vec<String> {
    req.headers.iter().map(|(k, _)| k.to_ascii_lowercase()).collect()
}

/// How many requests that never got an answer are named one by one.
const UNANSWERED: usize = 10_000;
/// How many questions the last look asks at most: more differences than that are not a matter of moments.
pub const QUESTIONS: usize = 20;
/// How many bytes of changed answers a twin keeps, to hold them against another twin's.
const ROOM: usize = 256 << 20;
/// How long another unpatched twin is given at a request the patched one answered otherwise.
const LATER: [Duration; 6] = [
    Duration::ZERO,
    Duration::from_millis(50),
    Duration::from_millis(200),
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
];

/// Where the time of the replays went, and how long the original took for the same requests.
#[derive(Default)]
struct Spent {
    clock: Duration,
    answer: Duration,
    compare: Duration,
    original: f64,
}

/// Whether an application was seen to work on after it answered. Every twin is given more time once one of them saw it.
/// That it does so without the patch is known only when it did in a twin that nobody patched.
#[derive(Default)]
pub struct Late {
    seen: AtomicBool,
    unpatched: AtomicBool,
    /// Whether an unpatched twin was too early once, although it told the right thing as soon as it was asked again.
    hasty: AtomicBool,
    /// Where it was seen first, for whoever reads the report.
    at: Slot<Option<String>>,
}

impl Late {
    /// Whether twins are given a breath after a write.
    fn breathes(&self) -> bool {
        self.seen() || self.hasty.load(Relaxed)
    }

    fn note(&self, twin: &str, rec: &Record, d: Option<&Diff>) {
        let mut at = self.at.lock().unwrap_or_else(|e| e.into_inner());
        at.get_or_insert_with(|| {
            let what = d.map(|d| format!(": {:?} was {:?} a moment before", d.was, d.now)).unwrap_or_default();
            format!("{twin} at request {}, {} {}{what}", rec.no, rec.request.method, rec.request.target)
        });
    }

    pub fn at(&self) -> Option<String> {
        self.at.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn seen(&self) -> bool {
        self.seen.load(Relaxed)
    }

    pub fn unpatched(&self) -> bool {
        self.unpatched.load(Relaxed)
    }
}

/// What the witness showed so far, for the other twins to go by. A machine nobody patched, which got every request,
/// tells what an application does by itself. What only another twin does is the patch's doing, or the attack's.
#[derive(Default)]
pub struct Shown {
    /// Every request before this one it has answered. The others stay behind it.
    seen: AtomicU64,
    /// The same of the patched twin, for whoever wants to know how long it will take.
    patched: AtomicU64,
    /// The original's codes in whose place it told others, and the labels such codes stand behind.
    codes: Slot<HashSet<Vec<u8>>>,
    labels: Slot<HashSet<Vec<u8>>>,
    /// What an unpatched twin told a moment earlier or later than the original.
    moments: Slot<Moments>,
    /// Where the reads stood that ran beside writes, and the first of them of which that is not known yet.
    places: Slot<HashMap<u64, Place>>,
    open: AtomicU64,
    /// Of those that stood in no place alone: what the witness told in each, in the original's names.
    among: Slot<HashMap<u64, Vec<(u64, Response)>>>,
    /// Whether a second unpatched twin comes behind the witness.
    paired: AtomicBool,
    /// The original's codes for which the witness told others, since a second turned in the middle of a write.
    made: Slot<HashMap<Vec<u8>, Made>>,
    /// Those of them for which the other unpatched twin told a third one, as hashes.
    apart: Slot<HashSet<u64>>,
    /// The labels and kinds of page of codes that both told alike in an earlier replay, and by that are known to be drawn.
    /// That excuses no code that is held against the machine's: another one behind such a label may be a receipt.
    lucky: Slot<HashSet<(Vec<u8>, String)>>,
    /// The labels of codes that are drawn anew, and the kinds of page: no second had turned yet, or no attack was spared,
    /// and still they were others. A program that draws from its memory goes on alike in two copies of it, now and then.
    drawn: Slot<HashMap<Vec<u8>, HashSet<String>>>,
    /// The writes in the middle of which a second turned, and the one the witness did them in.
    turned: Slot<BTreeMap<u64, Over>>,
    /// What earlier replays heard of the same requests, with some of those writes done in another second.
    before: Vec<Heard>,
}

/// The second in which the witness did such a write, and those it may have been done in: from when it came until it was
/// answered. Of one that never was, nobody knows the last.
#[derive(Clone, Copy)]
struct Over {
    at: i64,
    from: i64,
    until: i64,
}

/// What both unpatched twins of a replay told alike in place of the original's codes, for which of them each told another,
/// as hashes, and in which second they did each write in the middle of which one had turned.
#[derive(Clone, Default)]
pub struct Heard {
    turned: BTreeMap<u64, Over>,
    codes: HashMap<Vec<u8>, Vec<u8>>,
    apart: HashSet<u64>,
}

/// What the witness told in place of a code, and first at which request. When the other unpatched twin tells the same, the
/// code was not drawn. It was made of what all of them have, and of a second that was not the machine's.
struct Made {
    now: Vec<u8>,
    label: Vec<u8>,
    no: u64,
    /// It may be made of what any write before this number did: a page that was read beside writes tells of those, too.
    behind: u64,
    target: String,
    marks: Vec<String>,
    by_both: bool,
}

/// Where a read stood that ran beside writes: what the original told there is what the witness tells in that place.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Place {
    /// Behind every write before this number, and no other.
    Behind(u64),
    /// In none alone. It read one part of its page before a write, and another after it.
    Between,
}

/// A read that ran beside writes and may have stood further on than where this twin is, and what it told so far.
struct Open {
    rec: Record,
    said: Vec<Said>,
}

/// What a twin told where a read may have stood.
struct Said {
    /// Behind every write before this number.
    behind: u64,
    told: Told,
    /// Whether it is what the original told, but for what is made anew for every answer and for names.
    fits: bool,
    /// Whether it is so only when nobody minds in which order the words of it stand.
    order: bool,
    /// Whether one of those words stands in a row that the original did not tell at all, beside words of another.
    mixed: bool,
    /// How many names it takes for that which nobody knew.
    names: usize,
    /// Whether something else changed from one of its answers to the next.
    anew: bool,
}

/// Whether an answer that holds the same words as the original's puts one of those that changed places into a row that the
/// original does not have.
fn mixes(theirs: &Response, told: &Told) -> bool {
    fn rows(page: &[u8]) -> HashMap<&[u8], usize> {
        let tags = page.contains(&b'<');
        let ends =
            |b: &u8| if tags { matches!(b, b'<' | b'>') } else { matches!(b, b'{' | b'}' | b'[' | b']' | b'\n') };
        // Behind every other end stands what a tag says, which nobody reads.
        let every = if tags { 2 } else { 1 };
        page.split(ends).step_by(every).fold(HashMap::new(), |mut all, row| {
            *all.entry(row).or_default() += 1;
            all
        })
    }
    let (theirs, mine) = (theirs.plain(), told.res.plain());
    let (theirs, mine) = (rows(&theirs), rows(&mine));
    // A space, or a comma, stands everywhere.
    let word = |w: &&[u8]| w.iter().any(u8::is_ascii_alphanumeric);
    let moved = told.out.diffs.iter().flat_map(|d| compare::words(d.now.as_bytes()));
    let moved: HashSet<&[u8]> = moved.filter(word).collect();
    mine.iter()
        .any(|(row, n)| theirs.get(row).is_none_or(|m| m < n) && compare::words(row).iter().any(|w| moved.contains(w)))
}

/// A read that is asked again and again where it may have stood.
struct Trying {
    rec: Record,
    told: Told,
    /// What it told at first.
    first: Vec<Diff>,
    /// What changed from one of its answers to the next: these values, and the names for these codes.
    anew: HashSet<Habit>,
    drawn: HashSet<Vec<u8>>,
    /// Whether it was given time only after its first answer.
    waited: bool,
}

/// A read that stood before a write it ran beside, and may still have been at work after it. Many an application puts away
/// what it found for the next one who asks, and throws all of that away with a write. What was put away after that
/// stays, and the next pages tell it. So the page is asked for once more behind the write, by a stranger, and nobody looks
/// at the answer.
struct Trace {
    no: u64,
    /// It ran beside the writes before this number, and was answered then.
    until: u64,
    t1: f64,
    request: Request,
}

/// A read whose answer differs, though it is known where it stood. It takes a while to make sure of that, so it is left
/// for the end of that place: what comes right after a write has to be asked right after it.
enum Due {
    Here(Record, Told),
    /// Nothing else differs, but this kind of page makes something anew for every answer, and what that is has to be
    /// learned.
    Learn(Record),
    /// It stood in no place alone, and told this in the last one, and that in those before.
    Between(Record, Told, Vec<Said>),
    /// The same for a twin that goes by the witness: this is what it told here, and that before.
    Among(Open, Told),
}

/// What to do with a read where a twin is now.
enum Stand {
    /// It stood here, so this answer counts.
    Here,
    /// It may have.
    Perhaps,
    /// It stood further on.
    Later,
}

impl Shown {
    pub fn from(next: u64) -> Arc<Self> {
        Arc::new(Shown {
            seen: AtomicU64::new(next),
            patched: AtomicU64::new(next),
            open: AtomicU64::new(u64::MAX),
            ..Shown::default()
        })
    }

    /// The same for a replay of what others went through before.
    pub fn after(next: u64, before: &[Heard]) -> Arc<Self> {
        let mut shown = Arc::into_inner(Shown::from(next)).expect("nobody else has it yet");
        shown.before = before.to_vec();
        Arc::new(shown)
    }

    /// What the next replay should know of this one.
    pub fn heard(&self) -> Heard {
        let by_both = |(was, m): (&Vec<u8>, &Made)| m.by_both.then(|| (was.clone(), m.now.clone()));
        let apart = self.apart.lock().unwrap_or_else(|e| e.into_inner()).clone();
        Heard { turned: self.turned().clone(), codes: self.made().iter().filter_map(by_both).collect(), apart }
    }

    fn turned(&self) -> std::sync::MutexGuard<'_, BTreeMap<u64, Over>> {
        self.turned.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether this code came out the same in whichever second each of the writes was done that it may be made of. Then it was
    /// made of none, and two copies of a program drew it alike from what both have in memory. All of its seconds have to be
    /// tried: one made of the minute stays the same in most of them.
    fn of_no_second(&self, was: &[u8], m: &Made) -> bool {
        let told = |h: &&Heard| h.codes.contains_key(was);
        let same = self.before.iter().filter(told).all(|h| h.codes[was] == m.now);
        let turned = self.turned();
        let mut writes = turned.range(..m.behind).peekable();
        let tried = |no: &u64, second: i64| {
            self.before.iter().filter(told).any(|h| h.turned.get(no).is_some_and(|over| over.at == second))
        };
        let everywhere = |(no, over): (&u64, &Over)| {
            over.until.saturating_sub(over.from) < SECONDS
                && (over.from..=over.until).all(|second| second == over.at || tried(no, second))
        };
        same && writes.peek().is_some() && writes.all(everywhere)
    }

    /// Whether this code was drawn, for the two that nobody patched told the same in its place in one replay, and in another
    /// each its own. Two copies of a program that draws from its memory go on alike now and then. That they were apart may
    /// have been the attack's doing, which only one of them went through. So every way has to be tried as well.
    fn told_both_ways(&self, was: &[u8], m: &Made, apart: bool) -> bool {
        let (once_apart, once_alike) =
            (|h: &Heard| h.apart.contains(&hash(was)), |h: &Heard| h.codes.contains_key(was));
        let both = if apart { self.before.iter().any(once_alike) } else { self.before.iter().any(once_apart) };
        both && self.tried_every_way(was, m)
    }

    /// Whether every way was tried in which the seconds of the writes can fall that this code may be made of. One of these
    /// is the machine's, and still the witness told another code in each.
    fn tried_every_way(&self, was: &[u8], m: &Made) -> bool {
        let turned = self.turned();
        let ways = turned.range(..m.behind).try_fold(1_i64, |ways, (_, over)| {
            let seconds = over.until.saturating_sub(over.from).saturating_add(1);
            ways.checked_mul(seconds).filter(|ways| *ways <= SECONDS)
        });
        let way =
            |all: &BTreeMap<u64, Over>| all.range(..m.behind).map(|(no, over)| (*no, over.at)).collect::<Vec<_>>();
        let of = hash(was);
        let others = self.before.iter().filter(|h| h.apart.contains(&of) || h.codes.contains_key(was));
        let tried: HashSet<Vec<(u64, i64)>> = others.map(|h| way(&h.turned)).chain([way(&turned)]).collect();
        ways.is_some_and(|ways| ways > 1 && tried.len() as i64 == ways)
    }

    /// How far the witness is, and how far the patched twin.
    pub fn how_far(&self) -> (u64, u64) {
        (self.seen.load(SeqCst), self.patched.load(SeqCst))
    }

    fn place(&self, no: u64) -> Option<Place> {
        self.places.lock().unwrap_or_else(|e| e.into_inner()).get(&no).copied()
    }

    /// Whether the witness knows where every read before this number stood. It finds out before it stops at `whole`, for
    /// no replay stops where a read goes across.
    fn placed(&self, until: u64, whole: u64) -> bool {
        self.seen.load(SeqCst) >= until.min(whole) && self.open.load(SeqCst) >= until
    }

    /// What the witness told at this read in each of the places it may have had.
    fn among(&self, no: u64) -> Vec<(u64, Response)> {
        self.among.lock().unwrap_or_else(|e| e.into_inner()).get(&no).cloned().unwrap_or_default()
    }

    fn made(&self) -> std::sync::MutexGuard<'_, HashMap<Vec<u8>, Made>> {
        self.made.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The codes that both unpatched twins made alike, and otherwise than the original, and that are not drawn.
    fn made_by_both<T>(&self, wanted: impl Fn(&Vec<u8>, &Made) -> Option<T>) -> Vec<T> {
        let made = self.made();
        let place = |m: &Made| (m.label.clone(), report::kind(&m.target));
        let by_luck = |(was, m): &(&Vec<u8>, &Made)| m.by_both && self.told_both_ways(was, m, false);
        let mut lucky = self.lucky.lock().unwrap_or_else(|e| e.into_inner()).clone();
        lucky.extend(made.iter().filter(by_luck).map(|(_, m)| place(m)));
        // Another code behind the same label may still be one of a second that was not looked for yet.
        let drawn = |was: &[u8], m: &Made| {
            self.is_drawn(&m.label, &report::kind(&m.target))
                || self.of_no_second(was, m)
                || lucky.contains(&place(m)) && self.tried_every_way(was, m)
        };
        let of_a_second = |(was, m): &(&Vec<u8>, &Made)| m.by_both && !drawn(was, m);
        made.iter().filter(of_a_second).filter_map(|(was, m)| wanted(was, m)).collect()
    }

    /// Whether the codes behind this label are drawn, and not made of a second: on this kind of page, or on so many that it
    /// is so on all of them.
    fn is_drawn(&self, label: &[u8], page: &str) -> bool {
        let drawn = self.drawn.lock().unwrap_or_else(|e| e.into_inner());
        drawn.get(label).is_some_and(|on| on.len() >= EVERYWHERE || on.contains(page))
    }

    fn has(all: &Slot<HashSet<Vec<u8>>>, one: &[u8]) -> bool {
        all.lock().unwrap_or_else(|e| e.into_inner()).contains(one)
    }
}

/// One answer of this machine, compared with the original's.
#[derive(Clone)]
struct Told {
    out: Outcome,
    /// The same differences before what is known to be none was left out.
    raw: Vec<Diff>,
    /// By how many seconds it told an earlier time than the original.
    early: i64,
    /// Names for things that it told and nobody knew, when it was only asked on trial.
    names: Vec<Code>,
    res: Response,
    /// Whether nobody knows if the application did what it was asked.
    lost: bool,
    answer: Duration,
    compare: Duration,
}

/// Two answers that were held against each other, without keeping them.
type Two = (Weak<Response>, Weak<Response>);

/// The closest of several answers to one question, and what all of them differed in.
struct Best {
    told: Told,
    /// Whether any other answer is worth more, because the application had time to work since.
    stale: bool,
    always: HashSet<Pair>,
    /// The answer before, to see what the twin tells now and another way then.
    last: Response,
}

/// An answer that was wrong and came right when it was asked for again.
pub struct Early {
    /// The first answer, as a change.
    pub change: Change,
    /// How it differs from the original's, and how the later answer does.
    pub first: Vec<Diff>,
    pub later: Vec<Diff>,
    /// The kind of page, and what the difference was about: the next one like it says nothing new.
    like: (String, BTreeSet<Pair>),
}

/// Over more seconds than this no write is moved to find out in which of them it was done.
const SECONDS: i64 = 16;

/// Holding the clock sets it back every few hundredths of a second, so it runs on for that long. This close to the end
/// of a second it would tell now one second and now the next.
const TURN: f64 = 0.1;

/// Where a twin's clock is held for a request that came at `t0` and was answered at `t1`: where it came in, but never so
/// close to the end of a second that one twin writes that second and another the next. A commit's hash is made of the
/// second it was made in, and that of every later commit of it.
pub fn held(t0: f64, t1: f64) -> f64 {
    let next = t0.floor() + 1.0;
    match (t0 > next - TURN, t1 >= next) {
        (false, _) => t0,
        (true, true) => next,
        (true, false) => next - TURN,
    }
}

/// A moment in each second between two times, and none so close to the end of its second that a held clock runs over it.
pub fn moments(t0: f64, t1: f64) -> impl Iterator<Item = f64> {
    let first = t0.floor();
    (0..=(t1.floor() - first).max(0.0) as u64).map(move |second| match second {
        0 => t0.min(first + 1.0 - TURN),
        _ => first + second as f64,
    })
}

/// Does the same with each of many things, on as many processors as there are: after a busy day there are thousands of
/// answers to think about, and at the end visitors wait for it.
pub fn at_once<T: Sync, R: Send>(all: &[T], think: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let hands = std::thread::available_parallelism().map_or(1, usize::from).min(all.len() / 32).max(1);
    if hands == 1 {
        return all.iter().map(think).collect();
    }
    let think = &think;
    std::thread::scope(|s| {
        let each = all.chunks(all.len().div_ceil(hands)).map(|part| s.spawn(move || part.iter().map(think).collect()));
        let each: Vec<std::thread::ScopedJoinHandle<'_, Vec<R>>> = each.collect();
        each.into_iter().flat_map(|part| part.join().expect("a part of the thinking broke off")).collect()
    })
}

/// How much two answers differ. Not in how many places: a page that tells more in one stretch differs in fewer.
fn much(told: &Told) -> (usize, usize) {
    let words = |d: &Diff| d.was.trim().len() + d.now.trim().len();
    (told.out.diffs.iter().map(words).sum(), told.out.diffs.len())
}

/// Whether an answer differs as another did, but for parts that it lacks and the other had. "Task created", says a page
/// once and never again, so a twin that is asked the same again does not say it any more. The visitor was told.
fn said_once(before: &Told, again: &Told) -> bool {
    let (had, has): (HashSet<Pair>, HashSet<Pair>) =
        (before.out.diffs.iter().map(pair).collect(), again.out.diffs.iter().map(pair).collect());
    let mut lost = has.difference(&had).peekable();
    lost.peek().is_some() && had.is_subset(&has) && lost.all(|(was, now)| now.trim().is_empty() && !was.is_empty())
}

/// What a second witness listens for.
#[derive(Default)]
pub struct Hearing {
    /// What the patched twin told at the requests in doubt, when it was not what the machine told.
    told: BTreeMap<u64, Option<Change>>,
    /// The patched twin's names for things, and the original's for the same.
    names: Theirs,
    /// What the patch may change.
    accept: Vec<Rule>,
    window: Window,
    sways: Sways,
    /// Where this one told the same, and what it said where it did not.
    heard: BTreeSet<u64>,
    said: Vec<(u64, String, Response, f64, Vec<Response>)>,
}

impl Hearing {
    pub fn of(
        candidate: &Twin,
        told: BTreeMap<u64, Option<Change>>,
        accept: &[Rule],
        window: Window,
        sways: Sways,
    ) -> Self {
        Hearing { told, names: candidate.theirs(), accept: accept.to_vec(), window, sways, ..Default::default() }
    }
}

/// One visitor's reads on their way, borrowing the records longer than the twin.
type Lane<'r, 't> = Pin<Box<dyn Future<Output = Vec<(&'r Record, Told)>> + Send + 't>>;

pub struct Twin {
    pub role: &'static str,
    pub name: String,
    pub id: String,
    pub addr: SocketAddr,
    pub clock: Clock,
    names: Slot<Names>,
    /// The codes that visitors wrote before anybody told them one, as hashes: an account, the number of a parcel. Those
    /// mean the same to every machine, so none is another machine's name for anything.
    written: Slot<HashSet<u64>>,
    /// The same of what the journal holds from before this twin set out.
    written_before: Written,
    /// The first request it was to replay.
    set_out: u64,
    /// What this machine makes anew for every answer, so that it tells nothing, and the kinds of page where it does.
    restless: HashMap<Habit, HashSet<String>>,
    /// Whether the witness has looked at pages of later on, to know that.
    looked_ahead: bool,
    /// Words that changed places between two of its answers to one question, by the kind of page.
    moves: HashMap<String, HashSet<Vec<u8>>>,
    /// What stayed different although it was given time.
    stubborn: HashSet<Part>,
    /// The same, with the kind of page it was found on.
    stubborn_on: HashSet<(String, Part)>,
    /// On how many pages of a kind such a sort of difference stayed.
    stubborn_sorts: HashMap<(String, Pair), usize>,
    /// Answers in which this twin was found to tell what the one spared the attack told, or nothing else than somebody
    /// expects, so that large pages are held against each other once and not at every look.
    pub as_spared: Slot<HashMap<u64, (Two, Vec<Diff>)>>,
    in_vain: usize,
    /// Whether the application was seen to work on after it answered, by any of the twins that share this.
    late: Arc<Late>,
    /// The number after that of the last write this twin has come past.
    behind: u64,
    /// Reads that were asked before their turn, because they ran beside a write with a lower number.
    ahead: BTreeSet<u64>,
    /// Reads of which it is not clear yet where they stood.
    open: BTreeMap<u64, Open>,
    due: Vec<Due>,
    traces: Vec<Trace>,
    asked_behind: u64,
    /// Whether this twin came past a write since it asked those.
    looks: bool,
    /// The requests before this one are replayed in step with the visitors, because an earlier replay was too fast.
    in_step: u64,
    /// Where the machines were that belonged together at the point, and nobody is now.
    gone: Vec<Ipv4Addr>,
    /// When this twin and the original answered the last write.
    wrote: Option<(Instant, f64)>,
    /// Writes that are taken never to have reached the machine, though nobody knows.
    left_out: Arc<BTreeSet<u64>>,
    /// Where the clock is held for writes in the middle of which a second turned, when that was found out.
    seconds: Arc<BTreeMap<u64, f64>>,
    /// Whether it came past a write in which one may have turned.
    turned: bool,
    /// Reads that nobody needs of this twin. It is never asked them.
    idle: Arc<BTreeSet<u64>>,
    /// The largest body of an answer it reads.
    largest: usize,
    /// How many bytes of answers are kept.
    kept: usize,
    /// Whether this is the witness, whose replay is worth nothing once it differs in more than a few answers.
    strict: bool,
    /// What the witness showed: written by it, and believed by the others.
    shown: Option<Arc<Shown>>,
    /// The changes somebody expects of this one, the patched twin. Nothing is asked for again because of them.
    expected: Vec<Rule>,
    /// The answers of the patched twin that were wrong and came right when they were asked for again, a few of each kind.
    pub again: BTreeMap<u64, Early>,
    /// What is known to be the application's way, so that none of these is looked into twice.
    pub cleared: Sways,
    /// Answers in which this patched twin tells now one thing and then another, and no unpatched one does.
    pub unsteady: BTreeMap<u64, Change>,
    /// Whether the application in a patched twin was seen to answer: until then it is given time to start.
    up: AtomicBool,
    /// How many requests are asked again right now, for it does not answer them yet.
    starting: AtomicU64,
    /// When the first of these was, and how long after that the last one is.
    first_wait: OnceLock<Instant>,
    pub starts: Duration,
    /// The pages that somebody opened, by their kind: the last of each. Only the witness keeps them.
    opened: BTreeMap<String, Record>,
    /// How many reads are replayed at once.
    at_once: usize,
    /// The next request to replay.
    pub next: u64,
    pub changed: BTreeMap<u64, Change>,
    pub replayed: u64,
    /// How many of them could not be compared, because nobody knows what the original answered.
    pub unknown: u64,
    /// The first few of those.
    unanswered: Vec<u64>,
    /// How many requests were left out, because they never reached the original.
    never: u64,
    /// Answers of which one was right and another was not, with no time between them: the wrong one, and what differed
    /// between this twin's own answers. Held against the patch unless an unpatched twin does the same.
    pub wavered: BTreeMap<u64, (Change, Vec<Vec<Diff>>)>,
    wavering: HashSet<Pair>,
    /// Whose numbers may be any: `KiB`, when the operator says that sizes differ from one machine to the next.
    units: Vec<String>,
    /// Whether requests are only passed on to this one, once each, and whether writes it does not take are passed over.
    passes_on: Option<bool>,
    /// The write that such a machine is at.
    at_write: Option<u64>,
    /// Those writes.
    pub missed: Vec<u64>,
    /// And writes that were taken, and answered otherwise than visitors were told.
    pub otherwise: Vec<u64>,
    /// Which requests this twin is spared, and those it was: the attack, for the history in which it never came.
    spare: Vec<Rule>,
    pub spared: BTreeMap<u64, Blow>,
    times: u64,
    asked_again: u64,
    /// Where this patched twin told something that another unpatched one told too, given a moment: what that was, or none
    /// for what the machine told.
    pub explained: BTreeMap<u64, Option<Change>>,
    /// How many answers differed only for a moment, as an unpatched machine showed when it was asked again.
    pub moments: u64,
    /// Those of them in which the original itself, asked again, told what this twin does, and not what is in the journal.
    pub agreed: Vec<Value>,
    hearing: Hearing,
    /// How many requests were replayed in the company of others.
    side_by_side: u64,
    /// How long the replays took altogether, and the slowest answer.
    busy: Duration,
    slowest: (Duration, u64),
    spent: Spent,
}

/// What was told in several places as one answer: whoever tells something else in any of them tells something else here.
fn joined<'a>(told: impl IntoIterator<Item = &'a Response>) -> Response {
    let mut all = Response::own(0, "", "");
    all.headers.clear();
    for r in told {
        all.status = all.status.max(r.status);
        all.headers.extend(r.headers.iter().filter(|(k, _)| !k.eq_ignore_ascii_case("content-encoding")).cloned());
        all.body.extend_from_slice(&r.plain());
        all.body.push(b'\n');
    }
    all
}

/// Whether an answer gives this code as a cookie, whatever name that has.
fn gives_as_cookie(res: &Response, code: &[u8]) -> bool {
    let mut cookies = res.headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie"));
    cookies.any(|(_, v)| names::codes(v).any(|c| c == code))
}

/// Whose request it is, as far as the request tells: the same cookie and credentials mean the same visitor.
pub fn visitor(req: &Request) -> Vec<&[u8]> {
    let named = |k: &str| k.eq_ignore_ascii_case("cookie") || k.eq_ignore_ascii_case("authorization");
    req.headers.iter().filter(|(k, _)| named(k)).map(|(_, v)| v.as_slice()).collect()
}

/// One part of a page and what it became, and what it goes by when it is a number: 12 that became 3 behind one word says
/// nothing of the 12 that became 3 behind another.
type Part = (Pair, Option<Habit>);

fn part(d: &Diff) -> Part {
    (pair(d), d.habit.clone())
}

/// Whether two requests may be of one visitor: they share a cookie, or credentials. Of the cookies that a browser sends
/// some are others on every page, such as those that count visits.
fn may_be_one(a: &Request, b: &Request) -> bool {
    let parts = |req| {
        let all = visitor(req).into_iter().flat_map(|all| all.split(|b| *b == b';'));
        all.map(<[u8]>::trim_ascii).filter(|part| !part.is_empty())
    };
    let of_b: HashSet<&[u8]> = parts(b).collect();
    parts(a).any(|part| of_b.contains(part))
}

/// What a difference looks like whatever the numbers are: one price for another.
fn sort(d: &Diff) -> Pair {
    let shape = |s: &str| {
        let mut out = String::with_capacity(s.len());
        for c in s.chars() {
            match c.is_ascii_digit() {
                true if out.ends_with('#') => {}
                true => out.push('#'),
                false => out.push(c),
            }
        }
        out
    };
    (shape(&d.was), shape(&d.now))
}

/// Whether two differences are about the same part of the original's answer. Where that is not known, whether either tells
/// some of the other's words, or the original told nothing there.
fn touch(a: &Diff, b: &Diff) -> bool {
    if let Some(touches) = a.at.touches(b.at) {
        return touches;
    }
    let words: HashSet<&str> = a.was.split_whitespace().collect();
    a.was == b.was || b.was.split_whitespace().any(|w| words.contains(w))
}

/// Whether a twin told something else there in that place as well.
fn tells_too(s: &Said, d: &Diff) -> bool {
    s.told.out.diffs.iter().any(|o| touch(o, d)) || s.told.names.iter().any(|c| c.was == d.was.as_bytes())
}

/// A turn as lanes to run side by side, one for each visitor; a request that names no visitor has its own.
fn lanes(turn: Vec<&Record>) -> Vec<Vec<&Record>> {
    let mut lanes: Vec<(Vec<&[u8]>, Vec<&Record>)> = Vec::new();
    for r in turn {
        let who = visitor(&r.request);
        match lanes.iter_mut().find(|(w, _)| !who.is_empty() && *w == who) {
            Some((_, lane)) => lane.push(r),
            None => lanes.push((who, vec![r])),
        }
    }
    lanes.into_iter().map(|(_, lane)| lane).collect()
}

impl Twin {
    pub fn new(role: &'static str, name: String, id: String, addr: SocketAddr, clock_port: u16, next: u64) -> Self {
        let clock = Clock::new(SocketAddr::new(addr.ip(), clock_port), 1);
        Twin {
            role,
            name,
            id,
            addr,
            clock,
            names: Slot::new(Names::default()),
            written: Slot::default(),
            written_before: Written::default(),
            set_out: next,
            restless: HashMap::new(),
            looked_ahead: false,
            moves: HashMap::new(),
            stubborn: HashSet::new(),
            stubborn_on: HashSet::new(),
            stubborn_sorts: HashMap::new(),
            as_spared: Slot::default(),
            in_vain: 0,
            late: Arc::default(),
            behind: next,
            ahead: BTreeSet::new(),
            open: BTreeMap::new(),
            due: Vec::new(),
            traces: Vec::new(),
            asked_behind: 0,
            looks: false,
            in_step: 0,
            gone: Vec::new(),
            wrote: None,
            left_out: Arc::default(),
            seconds: Arc::default(),
            turned: false,
            idle: Arc::default(),
            largest: gate::MAX_BODY,
            kept: 0,
            strict: false,
            shown: None,
            expected: Vec::new(),
            again: BTreeMap::new(),
            cleared: Sways::default(),
            unsteady: BTreeMap::new(),
            up: AtomicBool::new(false),
            starting: AtomicU64::new(0),
            first_wait: OnceLock::new(),
            starts: STARTS,
            opened: BTreeMap::new(),
            at_once: 1,
            next,
            changed: BTreeMap::new(),
            replayed: 0,
            unknown: 0,
            unanswered: Vec::new(),
            never: 0,
            wavered: BTreeMap::new(),
            wavering: HashSet::new(),
            units: Vec::new(),
            passes_on: None,
            at_write: None,
            missed: Vec::new(),
            otherwise: Vec::new(),
            spare: Vec::new(),
            spared: BTreeMap::new(),
            times: 0,
            asked_again: 0,
            explained: BTreeMap::new(),
            moments: 0,
            agreed: Vec::new(),
            hearing: Hearing::default(),
            side_by_side: 0,
            busy: Duration::ZERO,
            slowest: (Duration::ZERO, 0),
            spent: Spent::default(),
        }
    }

    /// One that was born with others, of machines that were at these addresses.
    pub fn without_those_at(mut self, gone: Vec<Ipv4Addr>) -> Self {
        self.gone = gone;
        self
    }

    /// Told the time by these, which are its own machine's and those of the machines that belong to it.
    pub fn timed_by(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    /// Twins of one machine learn from each other that its application works on after it answered.
    pub fn sharing(mut self, late: &Arc<Late>, in_step: u64) -> Self {
        self.late = late.clone();
        self.in_step = in_step;
        self
    }

    pub fn not_counting(mut self, units: &[String]) -> Self {
        self.units = units.to_vec();
        self
    }

    /// Only passes requests on, and every write once: this is a machine that shall answer visitors again, and nothing may
    /// be asked of it that nobody asked. Or one that nobody compares with anything, and then reads may go side by side.
    pub fn passing_on(mut self, anyway: bool) -> Self {
        self.passes_on = Some(anyway);
        self
    }

    /// What it tells somebody who asks at the time of a request. When it is given time, it has as much of it to finish
    /// its work as the original had before that.
    pub async fn tells(&mut self, question: &Request, at: &Record, in_time: bool) -> io::Result<Response> {
        if let Some((mine, theirs)) = self.wrote.filter(|_| in_time) {
            let gap = Duration::try_from_secs_f64(at.t0 - theirs).unwrap_or_default();
            tokio::time::sleep(gap.min(DEEP_BREATH).saturating_sub(mine.elapsed())).await;
        }
        self.set_clock(self.held(at)).await?;
        Ok(self.send(question).await)
    }

    pub fn without(mut self, idle: &Arc<BTreeSet<u64>>) -> Self {
        self.idle = idle.clone();
        self
    }

    pub fn leaving_out(mut self, writes: &Arc<BTreeSet<u64>>) -> Self {
        self.left_out = writes.clone();
        self
    }

    /// Writes are done in these seconds, and not in those a twin takes by itself.
    pub fn writing_at(mut self, seconds: &Arc<BTreeMap<u64, f64>>) -> Self {
        self.seconds = seconds.clone();
        self
    }

    /// Whether it told something too early or too late by itself, though it told the right thing when it was asked again.
    pub fn had_moments(&self) -> bool {
        self.asked_again + self.moments > 0
    }

    pub fn reading(mut self, largest: usize) -> Self {
        self.largest = largest;
        self
    }

    pub fn at_once(mut self, n: usize) -> Self {
        self.at_once = n.max(1);
        self
    }

    pub fn strict(mut self) -> Self {
        self.strict = true;
        self
    }

    pub fn going_by(mut self, shown: &Arc<Shown>) -> Self {
        self.shown = Some(shown.clone());
        self
    }

    pub fn expecting(mut self, rules: &[Rule]) -> Self {
        self.expected = rules.to_vec();
        self
    }

    /// Whether unpatched twins are known to tell this a moment earlier or later: they told it too early and right when
    /// they were asked again, or otherwise than the machine and the same as it a little later.
    pub fn momentary(&self, d: &Diff) -> bool {
        self.shown.as_ref().is_some_and(|s| s.moments.lock().unwrap_or_else(|e| e.into_inner()).covers(d))
    }

    /// Remembers what an unpatched twin was seen to tell at another moment than the machine.
    pub fn learn_moments<'a>(&self, diffs: impl IntoIterator<Item = &'a Diff>) {
        if let Some(shown) = &self.shown {
            let mut moments = shown.moments.lock().unwrap_or_else(|e| e.into_inner());
            diffs.into_iter().for_each(|d| moments.learn(d));
        }
    }

    /// What another twin showed, when this is not the witness itself.
    fn believes(&self) -> Option<&Shown> {
        self.shown.as_deref().filter(|_| !self.strict)
    }

    /// Whether the witness differs in so many answers that nothing can explain them any more.
    pub fn lost(&self) -> bool {
        self.strict && self.changed.len() > QUESTIONS
    }

    /// Leaves out every request one of the rules names.
    pub fn sparing(mut self, rules: Vec<Rule>) -> Self {
        self.spare = rules;
        self.shown.iter().filter(|_| self.role == SPARED).for_each(|shown| shown.paired.store(true, SeqCst));
        self
    }

    /// The part of a turn this twin gets. What it is spared counts as done.
    fn unspared(&mut self, turn: Vec<Record>) -> Vec<Record> {
        if self.spare.is_empty() {
            return turn;
        }
        let (out, rest): (Vec<Record>, Vec<Record>) = turn.into_iter().partition(|r| {
            let marks = marks(&r.request);
            self.spare.iter().any(|rule| rule.names(r.no, &r.request.target, &marks))
        });
        out.iter().for_each(|r| self.heed_written(&r.request));
        self.spared.extend(out.iter().map(|r| (r.no, Blow::of(r))));
        rest
    }

    /// Starts from what an earlier replay into the same machine learned.
    pub fn knowing(mut self, tokens: &Tokens) -> Self {
        self.names = Slot::new(Names::knowing(tokens));
        self
    }

    pub fn tokens(&self) -> Tokens {
        self.own_names().tokens()
    }

    /// This twin's names for things, and the original's for the same.
    pub fn theirs(&self) -> Theirs {
        self.own_names().theirs().kept()
    }

    /// Whether the server inside the machine answers right now.
    pub async fn answers(&self) -> io::Result<()> {
        let asked = tokio::time::timeout(Duration::from_secs(5), tokio::net::TcpStream::connect(self.addr));
        let gone = |why: String| io::Error::other(format!("{} does not answer: {why}", self.name));
        asked.await.map_err(|_| gone("nothing within 5 s".into()))?.map(drop).map_err(|e| gone(e.to_string()))
    }

    /// Waits until the clock helper and the server inside the machine both answer, a minute at most. Before anybody asks
    /// the server, nobody in there waits for a machine any more that is not on this network.
    pub async fn ready(&self) -> io::Result<()> {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let tried = match self.clock.hang_up(&self.gone).await {
                Ok(()) => tokio::net::TcpStream::connect(self.addr).await.map(drop),
                Err(e) => Err(e),
            };
            match tried {
                Ok(()) => return Ok(()),
                Err(e) if Instant::now() > deadline => {
                    return Err(io::Error::new(e.kind(), format!("{} does not answer after a minute: {e}", self.name)));
                }
                Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
            }
        }
    }

    /// Holds the clocks of both at one moment, while their services are started again: what tells since when it runs then
    /// tells the same in both. A newborn twin's clock is held too, but each at the last time it saw before its clock leapt to
    /// today, and those are some hundredths of a second apart: one says 14:20:40 and the other :41. And after a minute it is
    /// today all the same.
    pub async fn stand_still(&self, other: &Twin) -> io::Result<()> {
        let now = self.clock.read().await?;
        let at = now.min(now.floor() + 0.5);
        tokio::try_join!(self.clock.set(at, true), other.clock.set(at, true)).map(drop)
    }

    /// Sends one request, in this twin's names.
    async fn send(&self, request: &Request) -> Response {
        self.try_to_send(request).await.0
    }

    /// The same, and whether the application may have done what it was asked although nobody was told.
    async fn try_to_send(&self, request: &Request) -> (Response, bool) {
        let mut req = request.clone();
        {
            let names = self.names.lock().unwrap_or_else(|e| e.into_inner());
            req.target =
                String::from_utf8_lossy(&compare::substitute(&names.mine(), req.target.as_bytes())).into_owned();
            for (_, v) in req.headers.iter_mut() {
                *v = compare::substitute(&names.mine(), v);
            }
            req.body = compare::substitute(&names.mine(), &req.body);
        }
        // A twin that does not answer has answered differently, and the report says so.
        let silent = |e| Response::own(502, "Bad Gateway", &format!("{} did not answer: {e}", self.name));
        match gate::reach(self.addr, &req, self.largest).await {
            // A web server that says 502 or 504 has asked the application and got no answer.
            Ok(Ok(res)) => {
                let lost = matches!(res.status, 502 | 504);
                (res, lost)
            }
            Ok(Err(e)) => (silent(e), true),
            Err(e) => (silent(e), false),
        }
    }

    /// Sends a request of the journal. An application that was just patched may still be starting behind a web server
    /// that says so: nobody visits a machine then, so it is asked again until it is up. But no write is sent twice that
    /// may have been done. What a web server says by itself tells nothing of the application, and whoever was sent before
    /// that was seen to answer is asked again as well. All of them together wait only so long.
    async fn deliver(&self, rec: &Record) -> (Response, bool) {
        let (was_up, mut waits) = (self.up.load(SeqCst), None);
        let (res, lost) = loop {
            let (res, lost) = self.try_to_send(&rec.request).await;
            let down = matches!(res.status, 502 | 503) && rec.response.status != res.status;
            let done = down && rec.writes && lost;
            let starts = !was_up || self.starting.load(SeqCst) > 0;
            if self.role != "candidate" || !starts || !down || done {
                break (res, lost);
            }
            if self.first_wait.get_or_init(Instant::now).elapsed() > self.starts {
                break (res, lost);
            }
            waits.get_or_insert_with(|| Waits::new(&self.starting));
            tokio::time::sleep(Duration::from_millis(200)).await;
        };
        if waits.is_some() || rec.writes || !by_itself(&res) {
            self.up.store(true, SeqCst);
        }
        (res, lost)
    }

    /// Before a machine that was just patched gets the write `no`, it is asked for a page until it is up: the last one that
    /// somebody asked for before, for that leaves nothing behind which is not there already, or one that is not there.
    /// Better one that the application makes than what a web server hands out by itself.
    async fn knock(&mut self, no: u64, tail: &Mutex<Tail>) -> io::Result<()> {
        let page = {
            let tail = tail.lock().await;
            let read = |no: &u64| tail.whether(*no, |writes, fate| !writes && fate == Fate::Answered);
            let (mut page, mut any) = (None, None);
            for read in (no.saturating_sub(KNOCKS)..no).rev().filter(read).take(FACES) {
                let Some(rec) = tail.record(read)? else { continue };
                if !by_itself(&rec.response) {
                    page = Some(rec);
                    break;
                }
                any = any.or(Some(rec));
            }
            let page = page.or(any).map(|page| from_a_stranger(&page.request));
            tail.record(no)?.map(|at| {
                let request = page.unwrap_or_else(|| no_page(&at.request));
                Record { request, writes: false, ..at }
            })
        };
        if let Some(page) = page {
            self.set_clock(self.held(&page)).await?;
            self.deliver(&page).await;
        }
        self.up.store(true, SeqCst);
        Ok(())
    }

    /// Sends one request, compares the answer, and learns its names at once: the same visitor's next one needs them.
    async fn ask(&self, rec: &Record, window: &Window) -> Told {
        self.ask_as(rec, window, false).await
    }

    /// The same, or on trial: where it is not sure that the read stood here, two codes that differ may be two things. A
    /// visitor may have changed one account for another just now. So nothing is learned from it. A machine that requests
    /// are only passed on to, one by one, is never sure of a read that ran beside a write.
    async fn ask_as(&self, rec: &Record, window: &Window, trial: bool) -> Told {
        let unsure = self.passes_on.is_some() && rec.beside.is_some();
        self.heed_written(&rec.request);
        let sent = Instant::now();
        let (res, lost) = self.deliver(rec).await;
        let (answer, read) = (sent.elapsed(), Instant::now());
        let (mut out, mut unknown) = (compare::answers(&rec.response, &res, window), Vec::new());
        {
            let mut names = self.names.lock().unwrap_or_else(|e| e.into_inner());
            if tells_things(&rec.response) {
                names.told_alike(&rec.response.plain(), &res.plain());
            }
            let text = |code: &[u8]| String::from_utf8_lossy(code).into_owned();
            let mut others: Vec<Diff> = Vec::new();
            let mut short = Tokens::new();
            for code in out.codes.drain(..) {
                let Code { was, now, .. } = &code;
                if names.mine().call(was) != Some(now) && (self.wrote(&names, was) || self.wrote(&names, now)) {
                    others.push(Diff::of_code(&code));
                    continue;
                }
                let cookie = gives_as_cookie(&res, now);
                if trial || unsure && !cookie {
                    match names.would_learn(was, now, rec.no) {
                        Err(other) => {
                            others.push(Diff { was: text(was), now: text(&other), at: code.at, ..Diff::default() })
                        }
                        Ok(false) => {}
                        Ok(true) => {
                            short.extend(compare::beginnings(was, now));
                            unknown.push(code);
                        }
                    }
                    continue;
                }
                // The witness told the same code as the original, so it may be none that is drawn anew: an invoice's
                // number, or an account that somebody changed. A cookie is nobody's but the server's own name.
                let kept = !cookie && self.believes().is_some_and(|w| !names.knew(was) && !Shown::has(&w.codes, was));
                if kept {
                    others.push(Diff::of_code(&code));
                    names.lend(was, now, rec.no);
                    continue;
                }
                let new = names.mine().call(was) != Some(now);
                match names.learn(was, now, rec.no) {
                    Err(other) => {
                        others.push(Diff { was: text(was), now: text(&other), at: code.at, ..Diff::default() })
                    }
                    Ok(()) => {
                        if new {
                            self.made(&code, rec);
                        }
                        if self.strict {
                            self.show(code.was, code.label);
                        }
                    }
                }
            }
            let known = |d: &Diff, of: &dyn Calls| compare::shortened(d.was.as_bytes(), d.now.as_bytes(), of);
            out.diffs.retain(|d| !known(d, &names.mine()) && !known(d, &short));
            out.diffs.extend(others);
        }
        // Where the second turned while the original was at it, nobody knows in which of them it did which part of its work.
        // A cookie tells that by when it runs out, and by how long that is from then.
        let before = out.diffs.len();
        let early = out.diffs.iter().find_map(compare::earlier_by).unwrap_or(0);
        out.diffs.retain(|d| !compare::as_it_turned(d, rec.turned()));
        out.times += (before - out.diffs.len()) as u64;
        let raw = out.diffs.clone();
        self.leave_out(page(&rec.request).as_deref(), &mut out.diffs);
        Told { out, raw, early, names: unknown, res, lost, answer, compare: read.elapsed() }
    }

    /// Remembers the codes in what a visitor sends that nobody knows another name for. A cookie is the server's own.
    fn heed_written(&self, req: &Request) {
        let names = self.own_names();
        let mut written = self.written.lock().unwrap_or_else(|e| e.into_inner());
        for part in [req.target.as_bytes(), &req.body] {
            written.extend(names::codes(part).filter(|code| names.mine().call(code).is_none()).map(|code| hash(&code)));
        }
    }

    /// Whether a visitor wrote this code, before anybody told one of them a name for it.
    fn wrote(&self, names: &Names, code: &[u8]) -> bool {
        let here = || self.written.lock().unwrap_or_else(|e| e.into_inner()).contains(&hash(code));
        here() || self.written_before.before(self.set_out, code) && !names.knew(code)
    }

    fn show(&self, code: Vec<u8>, label: Option<Vec<u8>>) {
        if let Some(shown) = &self.shown {
            shown.codes.lock().unwrap_or_else(|e| e.into_inner()).insert(code);
            shown.labels.lock().unwrap_or_else(|e| e.into_inner()).extend(label);
        }
    }

    /// Remembers a name of the witness for as long as the other unpatched twin may have the same one.
    fn made(&self, code: &Code, rec: &Record) {
        let Some(shown) = self.shown.as_ref().filter(|s| s.paired.load(SeqCst)) else { return };
        let (Code { was, now, .. }, label) = (code, code.label.clone().unwrap_or_default());
        let target = &rec.request.target;
        let drawn = |label| {
            let mut drawn = shown.drawn.lock().unwrap_or_else(|e| e.into_inner());
            drawn.entry(label).or_default().insert(report::kind(target));
        };
        if self.strict && !self.turned {
            drawn(label);
        } else if self.strict {
            let (now, target, marks) = (now.clone(), target.clone(), marks(&rec.request));
            let behind = rec.beside.map_or(0, |(_, until)| until).max(rec.no + 1);
            shown.made().insert(was.clone(), Made { now, label, no: rec.no, behind, target, marks, by_both: false });
        } else if self.role == SPARED {
            let mut made = shown.made();
            match made.get_mut(was) {
                Some(m) if m.now == *now => m.by_both = true,
                Some(_) => {
                    let gone = made.remove(was);
                    shown.apart.lock().unwrap_or_else(|e| e.into_inner()).insert(hash(was));
                    if gone.is_some_and(|m| shown.told_both_ways(was, &m, true)) {
                        let place = (label.clone(), report::kind(target));
                        shown.lucky.lock().unwrap_or_else(|e| e.into_inner()).insert(place);
                    }
                    if self.spared.is_empty() {
                        drawn(label);
                    }
                }
                None => {}
            }
        }
    }

    /// The first requests at which both unpatched twins told a code that is not the original's, and this one a third. Not
    /// those that one of the rules names.
    pub fn odd(&self, accept: &[Rule]) -> BTreeSet<u64> {
        let Some(shown) = &self.shown else { return BTreeSet::new() };
        let names = self.own_names();
        let other = |was: &Vec<u8>, m: &Made| {
            let named = accept.iter().any(|r| r.names(m.no, &m.target, &m.marks));
            (names.mine().call(was).is_some_and(|now| now != m.now) && !named).then_some(m.no)
        };
        shown.made_by_both(other).into_iter().collect()
    }

    /// The first request at which both unpatched twins told a code that is not the original's, whatever the patched one
    /// told.
    pub fn made_otherwise(&self) -> Option<u64> {
        self.shown.as_ref()?.made_by_both(|_, m| Some(m.no)).into_iter().min()
    }

    /// Takes out what is no difference for this twin: what is made anew, and what only stands in another order. `page` is
    /// none for an answer that cannot be asked for again.
    fn leave_out(&self, page: Option<&str>, diffs: &mut Vec<Diff>) {
        diffs.retain(|d| !self.makes_anew(page, d));
        let moves = self.moves.iter().filter(|(kind, _)| page.is_none_or(|p| *kind == p));
        let moves: HashSet<&[u8]> = moves.flat_map(|(_, words)| words.iter().map(Vec::as_slice)).collect();
        if !moves.is_empty() {
            *diffs = ways::but_for_order(std::mem::take(diffs), |w| moves.contains(w));
        }
    }

    /// Whether this value is another in every answer: on this kind of page, or on so many that it is on all of them.
    fn makes_anew(&self, page: Option<&str>, d: &Diff) -> bool {
        let here = |kinds: &HashSet<String>| page.is_none_or(|p| kinds.contains(p)) || kinds.len() >= EVERYWHERE;
        d.habit.as_ref().and_then(|h| self.restless.get(h)).is_some_and(here)
            || d.unit.as_ref().is_some_and(|u| self.units.contains(u))
    }

    /// Remembers which words changed places between two of its own answers to one question.
    fn learn_moves(&mut self, page: &str, own: &Outcome) {
        let mut diffs = ways::all(own);
        diffs.retain(|d| !self.makes_anew(Some(page), d));
        let moved = Unrest::of(diffs).moved;
        if !moved.is_empty() {
            let known = self.moves.entry(page.to_string()).or_default();
            known.extend(moved.into_iter().take(MOVES.saturating_sub(known.len())));
        }
    }

    /// What the unpatched twin makes anew, the patched one may as well.
    pub fn learn_from(&mut self, other: &Twin) {
        for (habit, kinds) in &other.restless {
            self.restless.entry(habit.clone()).or_default().extend(kinds.iter().cloned());
        }
        for (page, words) in &other.moves {
            self.moves.entry(page.clone()).or_default().extend(words.iter().cloned());
        }
        self.settle();
    }

    /// Whether every difference is one that asking again could explain.
    pub fn askable(&self) -> bool {
        self.changed.len() <= QUESTIONS && self.changed.values().all(|c| c.question.is_some())
    }

    pub fn question(&self, no: u64) -> Option<Request> {
        self.changed.get(&no)?.question.clone()
    }

    /// Which of the questions this twin answers now as the other machine does, but for what the rules accept. Both have
    /// seen the same requests, and this one's clock is held where the other's stands. `pauses` are the times it is given.
    /// Where visitors go on at the other one, `gate` lets the questions in.
    #[allow(clippy::too_many_arguments)]
    pub async fn same_now(
        &mut self,
        pauses: &[Duration],
        other: &Upstream,
        gate: Option<&gate::Gate>,
        names: &dyn Calls,
        questions: &[(u64, Request)],
        window: &Window,
        accept: &[Rule],
        sways: &Sways,
    ) -> io::Result<Vec<u64>> {
        let (mut open, mut same): (Vec<&(u64, Request)>, Vec<u64>) = (questions.iter().collect(), Vec::new());
        // While the gate is shut everybody waits for all of the witness's questions together. When it is open the machine has
        // visitors to serve.
        let hurry = gate.is_none() && self.strict;
        for pause in pauses {
            tokio::time::sleep(*pause).await;
            // What one visitor asked for several times is asked once then.
            let mut asked: Vec<(&Request, Vec<u64>)> = Vec::new();
            for (no, request) in open {
                match asked.iter_mut().find(|(r, _)| hurry && *r == request) {
                    Some((_, all)) => all.push(*no),
                    None => asked.push((request, vec![*no])),
                }
            }
            // But never two of one visitor's pages at once: an application that shows what they looked at last would have
            // had another one last than the twin.
            let mut groups: Vec<Vec<(&Request, Vec<u64>)>> = Vec::new();
            for one in asked {
                let theirs = |g: &Vec<(&Request, _)>| g.iter().any(|(r, _)| may_be_one(r, one.0));
                let behind = groups.iter().rposition(theirs).map_or(0, |last| last + 1);
                match groups.iter_mut().skip(behind).find(|g| hurry && g.len() < self.at_once) {
                    Some(g) => g.push(one),
                    None => groups.push(vec![one]),
                }
            }
            let mut still = HashSet::new();
            for some in &groups {
                // For the few of each time, or the last ones would be asked long after the moment at which this clock is held.
                self.set_clock(other.clock.read().await?).await?;
                let told = join_all(some.iter().map(|(r, _)| self.ask_beside(other, gate, r, window, hurry))).await;
                for ((request, all), told) in some.iter().zip(told) {
                    let (theirs, mine) = told?;
                    for no in all {
                        let mut diffs =
                            self.apart(page(request).as_deref(), &theirs, names, &mine, window, 0.0, self.known(*no));
                        diffs.retain(|d| !self.accepted(*no, d, accept));
                        let diffs = sways.left(&request.target, diffs);
                        if diffs.is_empty() {
                            same.push(*no);
                        } else {
                            still.insert(*no);
                            if let Some(c) = self.changed.get_mut(no) {
                                c.still = diffs;
                            }
                        }
                    }
                }
            }
            let still = questions.iter().filter(|(no, _)| still.contains(no)).collect();
            open = still;
            if open.is_empty() {
                break;
            }
        }
        Ok(same)
    }

    /// What the other machine and this twin say to one question: one after the other, or when somebody waits, both at once.
    async fn ask_beside(
        &self,
        other: &Upstream,
        gate: Option<&gate::Gate>,
        request: &Request,
        window: &Window,
        hurry: bool,
    ) -> io::Result<(Response, Response)> {
        let asked = other.translate(request).unwrap_or_else(|| request.clone());
        let theirs = async {
            let _turn = match gate {
                Some(gate) => Some(gate.turn_to_read().await),
                None => None,
            };
            let t0 = other.clock.read().await?;
            let theirs = gate::forward(other.addr, &asked, self.largest).await?;
            let t1 = other.clock.read().await?;
            window.add(t0, t1); // this twin's clock is held within, so both may tell any moment of it
            io::Result::Ok(theirs)
        };
        if !hurry {
            return Ok((theirs.await?, self.send(request).await));
        }
        let (theirs, mine) = tokio::join!(theirs, self.send(request));
        Ok((theirs?, mine))
    }

    /// What it told there otherwise than the original.
    fn known(&self, no: u64) -> &[Diff] {
        self.changed.get(&no).map_or(&[], |c| &c.diffs)
    }

    fn accepted(&self, no: u64, d: &Diff, accept: &[Rule]) -> bool {
        self.changed.get(&no).is_some_and(|c| accept.iter().any(|r| r.covers(no, &c.target, &c.marks, d)))
    }

    /// Leaves of a change what the rules accept, and nothing of it when that is nothing.
    pub fn keep_expected(&mut self, no: u64, accept: &[Rule]) {
        if let Some(mut c) = self.changed.remove(&no) {
            let covers = |d: &Diff| accept.iter().any(|r| r.covers(no, &c.target, &c.marks, d));
            let diffs: Vec<Diff> = c.diffs.iter().filter(|d| covers(d)).cloned().collect();
            if !diffs.is_empty() {
                c.diffs = diffs;
                self.changed.insert(no, c);
            }
        }
    }

    /// The machine itself may have answered before it had finished its work. Both are asked the same now, and where they
    /// agree, the difference was one of a moment. Gives what this twin told in those. While the gate is held this twin has
    /// seen every request. When it is not, `gate` lets the questions in.
    pub async fn ask_both(
        &mut self,
        up: &Upstream,
        gate: Option<&gate::Gate>,
        window: &Window,
        sways: &Sways,
    ) -> io::Result<Vec<(u64, Change)>> {
        if self.changed.is_empty() || !self.askable() {
            return Ok(Vec::new());
        }
        let questions: Vec<(u64, Request)> =
            self.changed.iter().filter_map(|(no, c)| Some((*no, c.question.clone()?))).collect();
        let same = self.same_now(&AT_LAST, up, gate, &Tokens::new(), &questions, window, &[], sways).await?;
        self.moments += same.len() as u64;
        let same: Vec<(u64, Change)> =
            same.into_iter().filter_map(|no| Some((no, self.changed.remove(&no)?))).collect();
        self.agreed.extend(same.iter().map(|(no, c)| {
            let first = c.diffs.first().map(|d| json!([d.was, d.now]));
            json!({"no": no, "method": c.method, "target": c.target.chars().take(120).collect::<String>(), "first": first})
        }));
        Ok(same)
    }

    /// Listens, at some requests, for what the patched twin told there, or for what the machine told where the patched
    /// one told the same.
    pub fn hearing(mut self, hearing: Hearing) -> Self {
        self.hearing = hearing;
        self
    }

    /// What differs between another machine's answer and this twin's, but for what is made anew for every answer.
    /// `names` are the other machine's for things, and the original's for the same. Both were made in one of the seconds of
    /// a request in which the second turned so many times. `known` is what one of the two told otherwise than the original.
    #[allow(clippy::too_many_arguments)]
    pub fn apart(
        &self,
        page: Option<&str>,
        theirs: &Response,
        names: &dyn Calls,
        mine: &Response,
        window: &Window,
        turned: f64,
        known: &[Diff],
    ) -> Vec<Diff> {
        self.apart_by(&self.own_names(), page, theirs, names, mine, window, turned, known)
    }

    /// What this twin calls things, for as long as nobody else has to know.
    pub fn own_names(&self) -> std::sync::MutexGuard<'_, Names> {
        self.names.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The same for many answers, by the names it has at that moment.
    #[allow(clippy::too_many_arguments)]
    pub fn apart_by(
        &self,
        own: &Names,
        page: Option<&str>,
        theirs: &Response,
        names: &dyn Calls,
        mine: &Response,
        window: &Window,
        turned: f64,
        known: &[Diff],
    ) -> Vec<Diff> {
        let out = compare::answers(&renamed(theirs, names), &renamed(mine, &own.theirs()), window);
        let short: Tokens = out.codes.iter().flat_map(|c| compare::beginnings(&c.was, &c.now)).collect();
        // Both are in the original's names. Two names that the original gave are two different things. What has no such
        // name was drawn since, and stands where such codes do.
        let other_thing = |c: &Code| [&c.was, &c.now].iter().all(|code| own.mine().call(code).is_some());
        let drawn = |c: &Code| {
            self.shown.as_ref().is_none_or(|s| c.label.as_ref().is_some_and(|label| Shown::has(&s.labels, label)))
        };
        let wrote = |c: &Code| self.wrote(own, &c.was) || self.wrote(own, &c.now);
        // The witness told this one as the original did, or it would not be known as a difference. Another code behind the
        // same label came out otherwise later, but it may be that a second turned there: no reason to think this one drawn.
        let told_by_all = |c: &Code| {
            let is_it = |d: &&Diff| d.code.is_some() && [&c.was, &c.now].iter().any(|code| d.was.as_bytes() == **code);
            let label = c.label.as_deref().unwrap_or_default();
            known.iter().any(|d| is_it(&d))
                && !self.shown.as_ref().is_some_and(|s| s.is_drawn(label, page.unwrap_or_default()))
        };
        let differs = |c: &&Code| other_thing(c) || !drawn(c) || wrote(c) || told_by_all(c);
        let codes: Vec<Diff> = out.codes.iter().filter(differs).map(Diff::of_code).collect();
        let mut diffs = out.diffs;
        diffs.retain(|d| !compare::shortened(d.was.as_bytes(), d.now.as_bytes(), &short));
        diffs.retain(|d| !compare::as_it_turned(d, turned));
        self.leave_out(page, &mut diffs);
        diffs.extend(codes);
        diffs
    }

    /// Whether an answer of this twin to a request for `target` is what the patched one told there, but for what the
    /// patch may change.
    #[allow(clippy::too_many_arguments)]
    fn alike(
        &self,
        no: u64,
        target: &str,
        told: &Option<Change>,
        names: &dyn Calls,
        original: &Response,
        mine: &Response,
        turned: f64,
    ) -> bool {
        let (kind, theirs) = (report::kind(target), told.as_ref().and_then(|c| c.response.as_deref()));
        let mut left = match (told, theirs) {
            (Some(c), Some(theirs)) => {
                self.apart(Some(&kind), theirs, names, mine, &self.hearing.window, turned, &c.diffs)
            }
            (Some(_), None) => return false,
            (None, _) => self.apart(Some(&kind), original, &Tokens::new(), mine, &self.hearing.window, turned, &[]),
        };
        // Held against each other the other way round, what the patch may change goes from new to old.
        let back = |d: &Diff| Diff { was: d.now.clone(), now: d.was.clone(), ..d.clone() };
        if let Some(c) = told {
            left.retain(|d| !self.hearing.accept.iter().any(|r| r.covers(no, &c.target, &c.marks, &back(d))));
        }
        self.hearing.sways.left(target, left).is_empty()
    }

    /// Holds one of its answers against the one it listens for.
    fn heed(&mut self, rec: &Record, mine: &Response) {
        let (told, target) = (self.hearing.told.get(&rec.no).cloned().flatten(), &rec.request.target);
        if self.alike(rec.no, target, &told, &self.hearing.names, &rec.response, mine, rec.turned()) {
            self.hearing.heard.insert(rec.no);
        } else if !self.hearing.heard.contains(&rec.no) {
            match self.hearing.said.last_mut().filter(|(no, ..)| *no == rec.no) {
                Some((.., said)) => said.push(mine.clone()),
                None => {
                    self.hearing.said.push((
                        rec.no,
                        target.clone(),
                        rec.response.clone(),
                        rec.turned(),
                        vec![mine.clone()],
                    ));
                }
            }
        }
    }

    /// Asks one request again and again, with more and more time between, until the answer is the one it listens for.
    async fn listen(&mut self, rec: &Record) -> io::Result<()> {
        if !self.hearing.told.contains_key(&rec.no) || rec.writes {
            return Ok(());
        }
        self.set_clock(self.held(rec)).await?;
        for pause in LATER {
            if self.hearing.heard.contains(&rec.no) {
                break;
            }
            tokio::time::sleep(pause).await;
            let mine = self.ask(rec, &self.hearing.window).await.res;
            self.heed(rec, &mine);
        }
        Ok(())
    }

    /// The requests at which it told what the patched twin told. Some names are learned only later in the replay, so
    /// what sounded different then is held against it once more. A number that it told now one way and a moment later
    /// another way is remembered as one that is late sometimes: the patched one may have been a piece ahead or behind.
    pub fn heard(&mut self) -> BTreeSet<u64> {
        for (no, target, original, turned, said) in std::mem::take(&mut self.hearing.said) {
            let two = |a: usize, b: usize| compare::answers(&said[a], &said[b], &self.hearing.window).diffs;
            let all = 0..said.len();
            let between = all.clone().flat_map(|a| all.clone().filter(move |b| a != *b).map(move |b| (a, b)));
            self.learn_moments(&ways::numbers(between.map(|(a, b)| two(a, b)).collect()));
            let told = self.hearing.told.get(&no).cloned().flatten();
            if said.iter().any(|mine| self.alike(no, &target, &told, &self.hearing.names, &original, mine, turned)) {
                self.hearing.heard.insert(no);
            }
        }
        self.hearing.heard.clone()
    }

    /// Takes back what the unpatched twin told in the same way: that is not the patch's doing.
    pub fn forgive(&mut self, agreed: &[(u64, Change)], names: &dyn Calls, window: &Window) {
        for (no, told) in agreed {
            let Some(c) = self.changed.get(no) else { continue };
            // Where the unpatched one told another moment and this one told the original's, there is nothing to forgive,
            // and nothing to blame it for.
            let theirs_alone = |d: &Diff| {
                told.diffs.iter().any(|t| t.was == d.now && t.now == d.was)
                    && !c.diffs.iter().any(|m| m.was == d.was && m.now == d.now)
            };
            let left = match (&told.response, &c.response) {
                (Some(theirs), Some(mine)) => {
                    let mut left = self.apart(c.page().as_deref(), theirs, names, mine, window, c.turned, &c.diffs);
                    left.retain(|d| !theirs_alone(d));
                    left
                }
                _ => c.diffs.iter().filter(|d| !told.diffs.contains(d)).cloned().collect(),
            };
            if left.is_empty() {
                self.changed.remove(no);
            } else if let Some(c) = self.changed.get_mut(no) {
                c.diffs = left;
            }
        }
    }

    /// Lets go of the answers in which nothing differs but what the witness tells one way as well as another.
    pub fn all_its_ways(&mut self) {
        let all: Vec<(&u64, &Change)> = self.changed.iter().collect();
        let nothing = at_once(&all, |(_, c)| self.cleared.left(&c.target, c.diffs.clone()).is_empty());
        let gone: Vec<u64> = all.iter().zip(nothing).filter(|(_, nothing)| *nothing).map(|((no, _), _)| **no).collect();
        gone.iter().for_each(|no| drop(self.changed.remove(no)));
    }

    /// Looks at every change once more with what was learned since.
    fn settle(&mut self) {
        let all: Vec<(&u64, &Change)> = self.changed.iter().collect();
        let left = at_once(&all, |(_, c)| {
            let mut diffs = c.diffs.clone();
            self.leave_out(c.page().as_deref(), &mut diffs);
            (diffs.len() < c.diffs.len()).then_some(diffs)
        });
        let less: Vec<(u64, Vec<Diff>)> = all.iter().zip(left).filter_map(|((no, _), d)| Some((**no, d?))).collect();
        for (no, diffs) in less {
            match diffs.is_empty() {
                true => drop(self.changed.remove(&no)),
                false => drop(self.changed.get_mut(&no).map(|c| c.diffs = diffs)),
            }
        }
    }

    /// Whether every write this read ran beside is behind this twin. A twin that only passes on what a machine missed
    /// takes everything as it comes.
    fn past_all(&self, rec: &Record) -> bool {
        self.passes_on.is_some() || rec.beside.is_none_or(|(_, until)| until <= self.behind)
    }

    fn stand(&self, rec: &Record) -> Stand {
        if self.past_all(rec) {
            return Stand::Here;
        }
        match self.believes().map(|w| w.place(rec.no)) {
            None | Some(Some(Place::Between)) => Stand::Perhaps,
            Some(Some(Place::Behind(at))) if at <= self.behind => Stand::Here,
            // Or nobody knows yet, and the witness will tell before the next write.
            Some(_) => Stand::Later,
        }
    }

    /// Whether a read is asked here on trial: a twin that has to find out where it stood does so in every place.
    fn on_trial(&self, rec: &Record) -> bool {
        let finds_out = self.leads() && self.passes_on.is_none() && rec.beside.is_some();
        // What stood in no place alone teaches nothing in the last one either, before it is held against the witness.
        let nowhere = self.believes().is_some_and(|w| matches!(w.place(rec.no), Some(Place::Between)));
        finds_out || nowhere || matches!(self.stand(rec), Stand::Perhaps)
    }

    /// The witness tells the others where a read stood.
    fn stood(&self, no: u64, place: Place) {
        if let Some(shown) = self.shown.as_ref().filter(|_| self.strict) {
            shown.places.lock().unwrap_or_else(|e| e.into_inner()).insert(no, place);
        }
    }

    /// And what it told in each of its places, when it stood in none alone.
    fn tell_among<'a>(&self, no: u64, said: impl Iterator<Item = &'a Said>) {
        if let Some(shown) = self.shown.as_ref().filter(|_| self.strict) {
            let names = self.own_names();
            let told = said.map(|s| (s.behind, renamed(&s.told.res, &names.theirs()))).collect();
            drop(names);
            shown.among.lock().unwrap_or_else(|e| e.into_inner()).insert(no, told);
        }
    }

    /// Whoever stood here may have left something behind the writes that come next.
    fn leaves_a_trace(&mut self, rec: &Record) {
        if let Some((_, until)) = rec.beside.filter(|_| !self.past_all(rec)) {
            self.traces.push(Trace { no: rec.no, until, t1: rec.t1, request: from_a_stranger(&rec.request) });
        }
    }

    /// Behind the write `no`: asks once more what was answered after it, though it stood before.
    async fn leave_traces(&mut self, no: u64, tail: &Mutex<Tail>) -> io::Result<()> {
        if self.traces.is_empty() {
            return Ok(());
        }
        let after: Vec<Trace> = {
            let tail = tail.lock().await;
            self.traces.extract_if(.., |t| t.until <= no + 1 || tail.answered_after(t.no, no)).collect()
        };
        let after: Vec<Trace> = after.into_iter().filter(|t| t.until > no).collect();
        if after.is_empty() {
            return Ok(());
        }
        self.set_clock(after.iter().map(|t| t.t1).fold(0.0, f64::max)).await?;
        let mut asked: Vec<Pin<Box<dyn Future<Output = Response> + Send + '_>>> = Vec::new();
        for trace in &after {
            asked.push(Box::pin(self.send(&trace.request)));
        }
        let told: Vec<Response> = stream::iter(asked).buffer_unordered(self.at_once).collect().await;
        self.asked_behind += told.len() as u64;
        Ok(())
    }

    /// Whether nothing differs but what somebody expects, or what such a page went on telling however often it was asked
    /// for.
    fn fits(&self, rec: &Record, told: &Told) -> bool {
        let kind = report::kind(&rec.request.target);
        // The witness has to be sure of every single one.
        let stays = |d: &Diff| self.stubborn_sorts.get(&(kind.clone(), sort(d))).is_some_and(|n| *n >= SAME_SORT);
        let known = |d: &Diff| {
            self.stubborn_on.contains(&(kind.clone(), part(d)))
                || !self.leads() && stays(d)
                || self.as_expected(rec, std::slice::from_ref(d))
        };
        told.out.diffs.is_empty() || rec.fate != Fate::Unknown && told.out.diffs.iter().all(known)
    }

    /// What this twin told at a read that stood in no place alone, held against what the witness told in this one. It is
    /// given time to come right here, for it does not come back.
    async fn as_the_witness(&mut self, rec: &Record, mut told: Told, window: &Window) -> io::Result<Told> {
        let all = self.believes().map(|w| w.among(rec.no)).unwrap_or_default();
        let Some((_, theirs)) = all.into_iter().find(|(behind, _)| *behind == self.behind) else { return Ok(told) };
        let page = report::kind(&rec.request.target);
        let differs = |twin: &Self, told: &mut Told| {
            told.out.diffs = twin.apart(Some(&page), &theirs, &Tokens::new(), &told.res, window, rec.turned(), &[]);
            !twin.fits(rec, told)
        };
        let mut wrong = differs(self, &mut told);
        let first = (told.out.diffs.clone(), told.res.clone());
        if wrong {
            self.set_clock(self.held(rec)).await?;
        }
        for pause in &SETTLING[..if self.in_vain < IN_VAIN { USUAL } else { 0 }] {
            if !wrong {
                break;
            }
            tokio::time::sleep(*pause).await;
            let mut again = self.ask_as(rec, window, true).await;
            self.count(rec.no, &again);
            wrong = differs(self, &mut again);
            if much(&again) <= much(&told) {
                told = again;
            }
        }
        self.in_vain += usize::from(wrong);
        let (diffs, res) = first;
        if diffs.iter().any(|d| !told.out.diffs.contains(d)) {
            // That is as good as a page that everybody saw: what was wrong at first has to be looked into.
            let rec = Record { response: theirs, ..rec.clone() };
            let now = Told { raw: told.out.diffs.clone(), ..told.clone() };
            self.wrong_at_first(&rec, &now, diffs.clone(), diffs, res);
        }
        Ok(told)
    }

    /// Goes on with a read that stood in no place alone, and judges it once this twin came past all of them.
    async fn among(&mut self, open: Open, told: Told, window: &Window) -> io::Result<()> {
        let Open { rec, mut said } = open;
        let told = self.as_the_witness(&rec, told, window).await?;
        said.push(Said { behind: self.behind, told, fits: false, order: false, mixed: false, names: 0, anew: false });
        if !self.past_all(&rec) {
            self.open.insert(rec.no, Open { rec, said });
            return Ok(());
        }
        let theirs = self.believes().map(|w| w.among(rec.no)).unwrap_or_default();
        let at = |behind: u64| said.iter().find(|s| s.behind == behind).map(|s| &s.told.res);
        let mine = joined(theirs.iter().filter_map(|(behind, _)| at(*behind)));
        let response = joined(theirs.iter().map(|(_, told)| told));
        let page = report::kind(&rec.request.target);
        let diffs = self.apart(Some(&page), &response, &Tokens::new(), &mine, window, rec.turned(), &[]);
        // Whoever reads what is said of it finds what an unpatched twin tells there, and not half a page.
        let rec = Record { response, ..rec };
        if self.hearing.told.contains_key(&rec.no) {
            self.heed(&rec, &mine);
        }
        if !diffs.is_empty() {
            let change = self.change(&rec, diffs, mine);
            self.changed.insert(rec.no, change);
        }
        if let Some(last) = said.last_mut() {
            self.learn_names(&rec, &mut last.told);
        }
        Ok(())
    }

    /// This is what it told at that request.
    fn take(&mut self, rec: &Record, told: Told) {
        self.was_opened(rec);
        self.times += told.out.times;
        if !told.out.diffs.is_empty() {
            let change = self.change(rec, told.out.diffs, told.res);
            self.changed.insert(rec.no, change);
        }
    }

    /// Keeps a page that somebody opened, as the machine told it.
    fn was_opened(&mut self, rec: &Record) {
        const LARGE: usize = 1 << 20;
        if !self.strict || rec.writes || rec.response.body.len() > LARGE || !tells_things(&rec.response) {
            return;
        }
        self.opened.insert(report::kind(&rec.request.target), rec.clone());
        if self.opened.len() > QUESTIONS {
            let first = self.opened.iter().min_by_key(|(_, r)| r.no).map(|(page, _)| page.clone());
            first.and_then(|page| self.opened.remove(&page));
        }
    }

    /// Those of them that told all of these words and tell them still, the last ones first, and no more than `most`. The
    /// others are left alone, for to open one again may change something: one of them signs its visitor out.
    pub async fn pages_with(&self, words: &HashSet<Vec<u8>>, most: usize) -> Vec<Request> {
        let tells = |res: &Response| {
            let plain = res.plain();
            let there: HashSet<&[u8]> = compare::words(&plain).into_iter().collect();
            words.iter().all(|w| there.contains(w.as_slice()))
        };
        let mut then: Vec<&Record> = self.opened.values().filter(|r| tells(&r.response)).collect();
        then.sort_by_key(|r| std::cmp::Reverse(r.no));
        let mut now = Vec::new();
        for rec in then.into_iter().take(most) {
            if tells(&self.send(&rec.request).await) {
                now.push(rec.request.clone());
            }
        }
        now
    }

    /// Whether nobody tells this twin where the reads stood, so that it has to find out.
    fn leads(&self) -> bool {
        self.believes().is_none()
    }

    /// Asks reads side by side, each visitor's in their order, with the clock held where the first of them came in. A page
    /// that a busy machine made a second or two later tells so itself, and is asked again in that second.
    async fn ask_all(&mut self, reads: Vec<&Record>, window: &Window) -> io::Result<Vec<Told>> {
        let mut all: BTreeMap<u64, Told> = BTreeMap::new();
        let mut seconds: BTreeMap<i64, Vec<&Record>> = BTreeMap::new();
        reads.iter().for_each(|r| seconds.entry(r.t0.floor() as i64).or_default().push(r));
        // One second of a held clock is right for those that came in it, and no other. It is held well before the end of that
        // second, or it runs over it, and one twin tells this second and another the next.
        for (second, reads) in seconds {
            let at = reads.iter().map(|r| r.t0).fold(second as f64 + 1.0 - TURN, f64::min);
            all.extend(self.ask_at(at, reads, window).await?);
        }
        let mut later: BTreeMap<i64, Vec<&Record>> = BTreeMap::new();
        for rec in &reads {
            let by = all.get(&rec.no).filter(|t| !t.out.diffs.is_empty()).map_or(0, |t| t.early);
            if by > 0 && rec.t0.floor() as i64 + by <= rec.t1.floor() as i64 {
                later.entry(rec.t0.floor() as i64 + by).or_default().push(rec);
            }
        }
        for (second, reads) in later {
            for (no, again) in self.ask_at(second as f64, reads, window).await? {
                // What else was wrong at first, and is not any more, has to be looked into.
                let only_time = |told: &Told| {
                    let mut rest = told.out.diffs.iter().filter(|d| compare::earlier_by(d).is_none());
                    rest.all(|d| again.out.diffs.contains(d))
                };
                if all.get(&no).is_none_or(|told| much(&again) < much(told) && only_time(told)) {
                    all.insert(no, again);
                }
            }
        }
        Ok(all.into_values().collect())
    }

    async fn ask_at(&mut self, at: f64, reads: Vec<&Record>, window: &Window) -> io::Result<Vec<(u64, Told)>> {
        self.set_clock(at).await?;
        let mut at_work: Vec<Lane<'_, '_>> = Vec::new();
        for lane in lanes(reads) {
            at_work.push(Box::pin(self.lane(lane, window)));
        }
        let told: Vec<Vec<(&Record, Told)>> = stream::iter(at_work).buffer_unordered(self.at_once).collect().await;
        let told: Vec<(u64, Told)> = told.into_iter().flatten().map(|(rec, told)| (rec.no, told)).collect();
        told.iter().for_each(|(no, told)| self.count(*no, told));
        Ok(told)
    }

    /// Asks again in a row the reads that may have stood here and whose answers differ, with no less time after the last
    /// write than the original had. Gives of each the answer that comes closest, and what speaks for this place.
    async fn at_this_place(&mut self, reads: Vec<(Record, Told)>, window: &Window) -> io::Result<Vec<(Record, Said)>> {
        let begin = |(rec, told): (Record, Told)| {
            let (first, waited) = (told.raw.clone(), !self.fits(&rec, &told));
            Trying { rec, told, first, anew: HashSet::new(), drawn: HashSet::new(), waited }
        };
        let mut all: Vec<Trying> = reads.into_iter().map(begin).collect();
        let time_left = all.iter().filter(|t| t.waited).map(|t| self.time_left(&t.rec)).max();
        tokio::time::sleep(time_left.unwrap_or_default()).await;
        for _ in 0..IN_A_ROW {
            let sure = |t: &Trying| self.fits(&t.rec, &t.told) && t.told.names.iter().all(|c| t.drawn.contains(&c.was));
            let mut unsure: Vec<&mut Trying> = all.iter_mut().filter(|t| !sure(t)).collect();
            if unsure.is_empty() {
                break;
            }
            let told = self.ask_all(unsure.iter().map(|t| &t.rec).collect(), window).await?;
            for (t, again) in unsure.iter_mut().zip(told) {
                let own = compare::answers(&t.told.res, &again.res, window);
                self.learn_moves(&report::kind(&t.rec.request.target), &own);
                t.anew.extend(Unrest::of(own.diffs).changed.into_iter().filter_map(|d| d.habit));
                let other = |c: &&Code| again.names.iter().any(|a| a.was == c.was && a.now != c.now);
                t.drawn.extend(t.told.names.iter().filter(other).map(|c| c.was.clone()));
                if std::mem::take(&mut t.waited) || much(&again) <= much(&t.told) {
                    t.told = again;
                }
            }
        }
        let end = |Trying { rec, mut told, first, anew, drawn, .. }| {
            if !self.fits(&rec, &told) {
                told.out.diffs.retain(|d| !d.habit.as_ref().is_some_and(|h| anew.contains(h)));
            }
            // An order that is not known yet is no other content.
            let order = !self.fits(&rec, &told);
            let fits = !order || ways::but_for_order(told.out.diffs.clone(), |_| true).is_empty();
            if fits {
                self.was_hasty(&rec, &first, &told.raw);
            }
            let names = told.names.iter().filter(|c| !drawn.contains(&c.was)).count();
            let mixed = fits && order && mixes(&rec.response, &told);
            (rec, Said { behind: self.behind, told, fits, order, mixed, names, anew: !anew.is_empty() })
        };
        Ok(all.into_iter().map(end).collect())
    }

    /// Learns the names of an answer that was given on trial.
    fn learn_names(&self, rec: &Record, told: &mut Told) {
        let mut names = self.names.lock().unwrap_or_else(|e| e.into_inner());
        for code in told.names.drain(..) {
            let Code { was, now, .. } = &code;
            // As in any other answer: a code that the witness told as well is none that is drawn anew.
            let cookie = gives_as_cookie(&told.res, now);
            if !cookie && self.believes().is_some_and(|w| !names.knew(was) && !Shown::has(&w.codes, was)) {
                continue;
            }
            if names.learn(was, now, rec.no).is_ok() {
                self.made(&code, rec);
                if self.strict {
                    self.show(code.was, code.label);
                }
            }
        }
    }

    /// Takes the answer to a read that stood here, or asks it again until it is sure what differs.
    async fn stood_here(&mut self, rec: &Record, window: &Window, told: Option<Told>) -> io::Result<()> {
        if let Some(told) = told.as_ref().filter(|_| self.hearing.told.contains_key(&rec.no)) {
            self.heed(rec, &told.res);
        }
        match told {
            Some(told) if self.fits(rec, &told) => self.take(rec, told),
            told => self.alone(rec, window, told).await?,
        }
        if rec.beside.is_some() {
            self.stood(rec.no, Place::Behind(self.behind));
        }
        self.listen(rec).await
    }

    /// The same as soon as it is known, but what takes a while is left for later.
    async fn stood_here_for_now(&mut self, rec: Record, window: &Window, told: Told) -> io::Result<()> {
        if self.fits(&rec, &told) {
            return self.stood_here(&rec, window, Some(told)).await;
        }
        self.stood(rec.no, Place::Behind(self.behind));
        self.due.push(Due::Here(rec, told));
        Ok(())
    }

    /// What is left to do in this place, before the next write.
    async fn do_what_is_due(&mut self, window: &Window) -> io::Result<()> {
        let mut learned = HashSet::new();
        for due in std::mem::take(&mut self.due) {
            let (rec, told, said) = match due {
                Due::Here(rec, mut told) => {
                    // Something was learned since of what this page makes anew.
                    self.leave_out(Some(&report::kind(&rec.request.target)), &mut told.out.diffs);
                    self.stood_here(&rec, window, Some(told)).await?;
                    continue;
                }
                Due::Learn(rec) => {
                    if learned.insert(report::kind(&rec.request.target)) {
                        self.learn_anew(&rec, window).await?;
                    }
                    continue;
                }
                Due::Among(open, told) => {
                    self.among(open, told, window).await?;
                    continue;
                }
                Due::Between(rec, told, said) => (rec, told, said),
            };
            let nowhere = |d: &Diff| said.iter().all(|s| tells_too(s, d));
            if told.out.diffs.iter().any(nowhere) {
                self.alone(&rec, window, Some(told)).await?;
                if let Some(c) = self.changed.get_mut(&rec.no) {
                    c.diffs.retain(nowhere);
                    if c.diffs.is_empty() {
                        self.changed.remove(&rec.no);
                    }
                }
            }
            self.listen(&rec).await?;
        }
        Ok(())
    }

    /// Where people only sent something so far, nobody could be asked again, and nobody knows what this application tells
    /// anew every time. Before the witness gives up it looks at pages that somebody comes to later.
    async fn look_ahead(&mut self, tail: &Mutex<Tail>, window: &Window) -> io::Result<()> {
        self.looked_ahead = true;
        let (now, mut pages) = (self.next.saturating_sub(1), HashMap::<String, Record>::new());
        {
            let tail = tail.lock().await;
            let Some(at) = tail.record(now)? else { return Ok(()) };
            for no in (self.next..tail.clean.min(self.next + KNOCKS)).filter(|no| !tail.is_write(*no)) {
                let Some(rec) = tail.record(no)? else { continue };
                // Whoever comes with a code got it in between. Nobody knows here what it is called.
                if names::codes(rec.request.target.as_bytes()).any(|c| c.iter().any(u8::is_ascii_digit)) {
                    continue;
                }
                let page = report::kind(&rec.request.target);
                if tells_things(&rec.response) && !pages.contains_key(&page) {
                    pages.insert(page, Record { t0: at.t0, t1: at.t1, ..rec });
                }
                if pages.len() == EVERYWHERE {
                    break;
                }
            }
        }
        for rec in pages.values() {
            self.learn_anew(rec, window).await?;
        }
        Ok(())
    }

    /// Asks the same in a row, once the application had time to finish its work, and remembers what changes every time.
    async fn learn_anew(&mut self, rec: &Record, window: &Window) -> io::Result<()> {
        if let Some((wrote, _)) = self.wrote {
            tokio::time::sleep(DEEP_BREATH.saturating_sub(wrote.elapsed())).await;
        }
        self.set_clock(self.held(rec)).await?;
        let page = report::kind(&rec.request.target);
        let (mut last, mut often) = (self.ask_as(rec, window, true).await, HashMap::<Habit, usize>::new());
        for _ in 0..IN_A_ROW {
            let again = self.ask_as(rec, window, true).await;
            self.count(rec.no, &again);
            let own = compare::answers(&last.res, &again.res, window);
            self.learn_moves(&page, &own);
            for habit in Unrest::of(own.diffs).changed.into_iter().filter_map(|d| d.habit) {
                *often.entry(habit).or_default() += 1;
            }
            last = again;
        }
        for (habit, _) in often.into_iter().filter(|(_, n)| *n > 1) {
            self.restless.entry(habit).or_default().insert(page.clone());
        }
        Ok(())
    }

    /// The reads that ran beside writes and are to be asked where this twin is now: behind a write all of which it is not
    /// clear yet where they stood, or those of which the witness has told that they stood here, or in no place alone.
    fn open_here(&mut self) -> Vec<Open> {
        self.looks = false;
        let mut now: Vec<Open> = Vec::new();
        for no in self.open.keys().copied().collect::<Vec<_>>() {
            let asked = |o: &Open| o.said.last().is_some_and(|s| s.behind == self.behind);
            if self.open.get(&no).is_some_and(|o| !matches!(self.stand(&o.rec), Stand::Later) && !asked(o)) {
                now.extend(self.open.remove(&no));
            }
        }
        now
    }

    /// Asks all of these reads where this twin is now, side by side, and takes what they tell where they stood. The
    /// witness has to find that out, and what it tells in no place is a difference. Of the others, whoever stood in no
    /// place alone has to tell in each what the witness tells there.
    async fn ask_here(&mut self, mut reads: Vec<Open>, window: &Window) -> io::Result<()> {
        reads.sort_by_key(|o| o.rec.no);
        let told = self.ask_all(reads.iter().map(|o| &o.rec).collect(), window).await?;
        let (mut trial, mut before, mut sure) = (Vec::new(), Vec::new(), Vec::new());
        for (Open { rec, said }, told) in reads.into_iter().zip(told) {
            if self.on_trial(&rec) && self.leads() {
                trial.push((rec, told));
                before.push(said);
            } else if self.on_trial(&rec) || !said.is_empty() {
                self.due.push(Due::Among(Open { rec, said }, told));
            } else if rec.beside.is_some() {
                self.side_by_side += u64::from(self.fits(&rec, &told));
                self.leaves_a_trace(&rec);
                self.stood_here_for_now(rec, window, told).await?;
            } else {
                sure.push((rec, told));
            }
        }
        for ((rec, now), mut said) in self.at_this_place(trial, window).await?.into_iter().zip(before) {
            self.side_by_side += u64::from(now.fits && said.is_empty());
            said.push(now);
            self.weigh(rec, said, window).await?;
        }
        for (rec, told) in sure {
            self.side_by_side += u64::from(self.fits(&rec, &told));
            self.stood_here(&rec, window, Some(told)).await?;
        }
        Ok(())
    }

    /// Finds out where a read stood, from what this twin told in each place so far.
    async fn weigh(&mut self, rec: Record, mut said: Vec<Said>, window: &Window) -> io::Result<()> {
        let sure = said.last().is_some_and(|s| s.fits && !s.order && s.names == 0);
        if !sure && !self.past_all(&rec) {
            self.open.insert(rec.no, Open { rec, said });
            return Ok(());
        }
        self.leaves_a_trace(&rec);
        // A code of the original's that this twin told as well, in another place, is none that is drawn anew: something
        // else was put there meanwhile.
        let named = said.len() > 1 && said.iter().any(|s| !s.told.names.is_empty());
        let pages = said.iter().filter(|_| named).map(|s| (s.behind, s.told.res.plain().into_owned()));
        let pages: Vec<(u64, Vec<u8>)> = pages.collect();
        for s in &mut said {
            let tells = |page: &[u8], code: &[u8]| compare::words(page).contains(&code);
            let elsewhere = |c: &Code| pages.iter().any(|(behind, page)| *behind != s.behind && tells(page, &c.was));
            let (told, names): (Vec<Code>, Vec<Code>) =
                std::mem::take(&mut s.told.names).into_iter().partition(elsewhere);
            s.fits &= told.is_empty();
            s.names -= told.len().min(s.names);
            s.told.out.diffs.extend(told.iter().map(Diff::of_code));
            s.told.names = names;
        }
        // Two names that seem to have changed places may as well be a page read half here and half there. Then each was
        // told where it stands in some other place, and no other place told both: one that did has the other order.
        let halves = |s: &Said| {
            let right = |o: &Said| s.told.out.diffs.iter().filter(|d| !tells_too(o, d)).count();
            let somewhere = |d: &Diff| said.iter().any(|o| !tells_too(o, d));
            let all = s.told.out.diffs.len();
            s.order && s.told.out.diffs.iter().all(somewhere) && said.iter().all(|o| right(o) < all)
        };
        // It stood where the fewest names have to be made up for it, and there as early as may be. Rows that stand in another
        // order say nothing of the place, for many a page has none. But where two things have changed names, the words are
        // the same and every row is another one: then it stood where it was told row for row, if there is such a place.
        let places = said.iter().enumerate().filter(|(_, s)| s.fits && !halves(s));
        let place = places.min_by_key(|(_, s)| (s.names, s.mixed, s.behind)).map(|(i, _)| i);
        let Some(mut there) = place.or(said.len().checked_sub(1)).map(|i| said.remove(i)) else { return Ok(()) };
        self.learn_names(&rec, &mut there.told);
        if place.is_some() && there.anew {
            self.due.push(Due::Learn(rec.clone()));
        }
        if place.is_none() {
            self.tell_among(rec.no, said.iter().chain([&there]));
            self.stood(rec.no, Place::Between);
            self.due.push(Due::Between(rec, there.told, said));
        } else if there.behind == self.behind {
            self.stood_here_for_now(rec, window, there.told).await?;
        } else {
            // What is left there is made anew for every answer, or an order.
            there.told.out.diffs.clear();
            self.take(&rec, there.told);
            self.stood(rec.no, Place::Behind(there.behind));
        }
        Ok(())
    }

    /// One visitor's reads, in their order.
    async fn lane<'a>(&self, lane: Vec<&'a Record>, window: &Window) -> Vec<(&'a Record, Told)> {
        let mut told = Vec::with_capacity(lane.len());
        for rec in lane {
            self.breathe(rec).await;
            told.push((rec, self.ask_as(rec, window, self.on_trial(rec)).await));
        }
        told
    }

    /// Waits until as much time went by since the last write as the original had before this request. Somebody may read
    /// one page at once and stop to think before the next.
    async fn breathe(&self, rec: &Record) {
        if self.late.breathes() || self.in_step > 0 {
            tokio::time::sleep(self.time_left(rec)).await;
        }
    }

    /// What is left of the time the original had, between its last write and this request, to finish its work.
    fn time_left(&self, rec: &Record) -> Duration {
        let Some((mine, theirs)) = self.wrote else { return Duration::ZERO };
        let gap = Duration::try_from_secs_f64(rec.t0 - theirs).unwrap_or_default();
        gap.min(self.breath(rec.no)).saturating_sub(mine.elapsed())
    }

    /// Behind what the earlier replay had seen, a twin is as fast as ever, or it never overtakes a busy machine.
    fn breath(&self, no: u64) -> Duration {
        if no < self.in_step { DEEP_BREATH } else { BREATH }
    }

    fn count(&mut self, no: u64, told: &Told) {
        self.spent.answer += told.answer;
        self.spent.compare += told.compare;
        if told.answer > self.slowest.0 {
            self.slowest = (told.answer, no);
        }
    }

    /// Where the clock is held for a request: where the flow found out, or else where [`held`] says.
    fn held(&self, rec: &Record) -> f64 {
        self.seconds.get(&rec.no).copied().unwrap_or_else(|| held(rec.t0, rec.t1))
    }

    async fn set_clock(&mut self, secs: f64) -> io::Result<()> {
        let began = Instant::now();
        self.clock.set(secs, true).await?;
        self.spent.clock += began.elapsed();
        Ok(())
    }

    /// Replays one request with the clock held where the original's was, and compares the answers. `before` is what it
    /// told already, in the company of others, when that was neither what the original had told nor what is expected.
    async fn alone(&mut self, rec: &Record, window: &Window, before: Option<Told>) -> io::Result<()> {
        self.set_clock(self.held(rec)).await?;
        self.at_write = (self.passes_on.is_some() && rec.writes).then_some(rec.no);
        // Of one that was never answered nobody knows how long it took.
        if rec.writes && (rec.turned() > 0.0 || rec.fate == Fate::Unknown) {
            self.turned = true;
            if let Some(shown) = self.shown.as_ref().filter(|_| self.strict) {
                let [at, from, until] = [self.held(rec), rec.t0, rec.t1].map(|t| t.floor() as i64);
                let until = if rec.fate == Fate::Unknown { i64::MAX } else { until };
                shown.turned().insert(rec.no, Over { at, from, until });
            }
        }
        let told = self.ask(rec, window).await;
        self.at_write = None;
        self.count(rec.no, &told);
        if let Some(anyway) = self.passes_on {
            // Two things are asked of it twice: a page that was made right as a second, and with it a minute, turned, and one
            // that tells codes and was read beside a write. A code that is another now was drawn for this page, as that of
            // a form is, and visitors come back with it. One that is the same may be of something else than theirs.
            let told = if rec.writes { told } else { self.at_its_second(rec, window, told).await?.0 };
            if !told.names.is_empty() {
                let mut again = self.ask_as(rec, window, true).await;
                // And somebody whom nobody knew has another cookie by now, which that code belongs to.
                let cookie = |c: &Code| gives_as_cookie(&again.res, &c.now);
                let anew = |c: &Code| cookie(c) || told.names.iter().any(|t| t.was == c.was && t.now != c.now);
                again.names = std::mem::take(&mut again.names).into_iter().filter(anew).collect();
                self.learn_names(rec, &mut again);
            }
            return self.pass_on(rec, told, anyway);
        }
        if self.hearing.told.contains_key(&rec.no) {
            self.heed(rec, &told.res);
        }
        if rec.fate == Fate::Unknown {
            self.unknown += 1;
            if self.unanswered.len() < UNANSWERED {
                self.unanswered.push(rec.no);
            }
            return Ok(());
        }
        let first = before.as_ref().unwrap_or(&told);
        let first =
            (!first.out.diffs.is_empty()).then(|| (first.raw.clone(), first.out.diffs.clone(), first.res.clone()));
        let read = !rec.writes;
        self.was_opened(rec);
        let told = match before {
            Some(before) if said_once(&before, &told) => before,
            _ => told,
        };
        // One that only listens is not judged itself, and shall tell what the patched one did: at once.
        let told = match self.as_expected(rec, &told.out.diffs) || !read || !self.hearing.told.is_empty() {
            true => told,
            false => {
                let (told, at) = self.at_its_second(rec, window, told).await?;
                let (raw, wrong) = (told.raw.clone(), !told.out.diffs.is_empty());
                let told = if wrong { self.once_more(rec, window, told, at).await? } else { told };
                self.was_hasty(rec, &raw, &told.raw);
                told
            }
        };
        if let Some((raw, diffs, res)) = first.filter(|_| read) {
            self.wrong_at_first(rec, &told, raw, diffs, res);
        }
        self.times += told.out.times;
        if !told.out.diffs.is_empty() {
            let change = self.change(rec, told.out.diffs, told.res);
            self.changed.insert(rec.no, change);
        }
        Ok(())
    }

    /// What comes of a request that was only passed on. A write that is not taken is somebody's work, and must not be
    /// lost without a word; that a page reads otherwise is only counted.
    fn pass_on(&mut self, rec: &Record, told: Told, anyway: bool) -> io::Result<()> {
        let (then, now) = (rec.response.status, told.res.status);
        if rec.writes && told.lost && rec.fate != Fate::Unknown {
            self.otherwise.push(rec.no);
            if !anyway {
                self.at_write = Some(rec.no);
                return Err(io::Error::other(self.gives_up().unwrap_or_default()));
            }
        }
        let taken = told.lost || now < 400 || then >= 400 && (now < 500 || then >= 500) || rec.fate == Fate::Unknown;
        if rec.writes && taken && !told.lost && !told.out.diffs.is_empty() {
            self.otherwise.push(rec.no);
        }
        if rec.writes && !taken {
            if !anyway {
                let (name, no, r) = (&self.name, rec.no, &rec.request);
                let said = String::from_utf8_lossy(&told.res.body[..told.res.body.len().min(200)]).trim().to_string();
                return Err(io::Error::other(format!(
                    "{name} did not take request {no}, {} {}: it said {} {said:?}. Nothing is undone, and undo goes on \
                     from there when it is asked again. With --anyway such writes are passed over",
                    r.method, r.target, told.res.status
                )));
            }
            self.missed.push(rec.no);
        }
        if !told.out.diffs.is_empty() {
            let change = self.change(rec, told.out.diffs, told.res);
            self.changed.insert(rec.no, change);
        }
        Ok(())
    }

    /// Every answer of this machine that was other than what visitors were told, in the names that visitors know. One that
    /// says nothing of the application is not among them, nor one that there was no room for.
    pub fn retold(&self) -> Vec<(u64, Response)> {
        let names = self.own_names();
        let known = |c: &&Change| !matches!(c.status.1, 502..=504);
        let of =
            |(no, c): (&u64, &Change)| Some((*no, renamed(Some(c).filter(known)?.response.as_ref()?, &names.theirs())));
        self.changed.iter().filter_map(of).collect()
    }

    /// When a machine that requests are passed on to does not answer a write: nobody knows whether it has done it, so it
    /// must not get it once more, and somebody has to be told.
    pub fn gives_up(&mut self) -> Option<String> {
        let (no, name) = (self.at_write.take()?, &self.name);
        self.next = no + 1;
        Some(format!(
            "{name} did not say whether it took request {no}. Look whether it did, for it does not get it again: nothing \
             is undone, and undo goes on behind it when it is asked again. With --anyway it does not stop at such a write"
        ))
    }

    /// Whether the witness told something too early, asked by itself and in the right second: then it was not done
    /// with what a write had set off, and from now on all are given a breath after one.
    fn was_hasty(&self, rec: &Record, first: &[Diff], later: &[Diff]) {
        if self.role != "control" || self.late.breathes() {
            return;
        }
        let page = report::kind(&rec.request.target);
        let real = |diffs: &[Diff]| -> Vec<Diff> {
            diffs.iter().filter(|d| !self.makes_anew(Some(&page), d)).cloned().collect()
        };
        let gone = self.cleared.left_of_gone(&rec.request.target, &real(first), &real(later));
        if let Some(d) = gone.changed.first() {
            self.late.note(&self.name, rec, Some(d));
            self.late.hasty.store(true, Relaxed);
        }
    }

    /// Remembers what an answer told otherwise at first, and not any more when it was asked for again.
    fn wrong_at_first(&mut self, rec: &Record, told: &Told, raw: Vec<Diff>, diffs: Vec<Diff>, res: Response) {
        let (target, page) = (&rec.request.target, report::kind(&rec.request.target));
        let real = |diffs: &[Diff]| -> Vec<Diff> {
            diffs.iter().filter(|d| !self.makes_anew(Some(&page), d)).cloned().collect()
        };
        let (mut first, later) = (real(&raw), real(&told.raw));
        let mut gone = self.cleared.left_of_gone(target, &first, &later);
        if gone.is_empty() {
            return;
        }
        self.asked_again += u64::from(told.out.diffs.is_empty());
        // A page made as the second turned tells the second before or the one after, whoever made it.
        let turned = (rec.t1 - rec.t0).ceil().max(1.0);
        gone.changed.retain(|d| !compare::as_time_goes(d, turned));
        first.retain(|d| !compare::as_time_goes(d, turned));
        if self.role != "candidate" {
            // Where the one that was spared the attack goes on telling something else, the two pages may be held against
            // each other now in these parts and now in those. That is nobody's lateness.
            if self.role == "control" || told.out.diffs.is_empty() {
                self.learn_moments(&gone.changed);
            }
            return;
        }
        gone.changed.retain(|d| !self.momentary(d));
        if gone.is_empty() {
            return;
        }
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        let about = |d: &Diff| d.habit.as_ref().map_or_else(|| pair(d), |(label, shape)| (text(label), text(shape)));
        let like = (page, gone.changed.iter().map(about).collect());
        let alike = self.again.values().filter(|e| e.like.0 == like.0);
        if alike.clone().count() < EARLY && alike.clone().all(|e| e.like != like) {
            let change = self.change(rec, diffs, res);
            self.again.insert(rec.no, Early { change, first, later, like });
        }
    }

    fn change(&mut self, rec: &Record, diffs: Vec<Diff>, res: Response) -> Change {
        self.kept += res.body.len();
        Change {
            method: rec.request.method.clone(),
            target: rec.request.target.clone(),
            marks: marks(&rec.request),
            status: (rec.response.status, res.status),
            alike: match (rec.response.status, res.status) {
                (304, 200) => true,
                (then, now) => then == now && mostly_told(&rec.response, &res),
            },
            diffs,
            question: (!rec.writes).then(|| rec.request.clone()),
            response: (self.kept <= ROOM).then(|| Arc::new(res)),
            still: Vec::new(),
            turned: rec.turned(),
        }
    }

    /// Asks a read whose answer differs again in every second it may have been answered in, for the page may have been made
    /// right as a second or a minute turned. Gives the answer that comes closest, and where the clock was held for it.
    async fn at_its_second(&mut self, rec: &Record, window: &Window, mut told: Told) -> io::Result<(Told, f64)> {
        let mut at = self.held(rec);
        for moment in moments(rec.t0, rec.t1) {
            if moment == at || told.out.diffs.is_empty() {
                continue;
            }
            self.set_clock(moment).await?;
            let again = self.ask(rec, window).await;
            self.count(rec.no, &again);
            if much(&again) < much(&told) {
                (told, at) = (again, moment);
            }
        }
        Ok((told, at))
    }

    /// Asks a read whose answer differs again, for it may have differed only because the application was still at work on what an earlier request set off, or because it
    /// makes a part of the page anew every time, or puts its parts in another order. Of the answers it gives once it had
    /// its time, the one that comes closest to the original's counts: the twin can tell all of that.
    async fn once_more(&mut self, rec: &Record, window: &Window, told: Told, at: f64) -> io::Result<Told> {
        self.set_clock(at).await?;
        let page = report::kind(&rec.request.target);
        let first = (told.raw.clone(), told.out.diffs.clone(), told.res.clone());
        let always = told.out.diffs.iter().map(pair).collect();
        let mut best = Best { always, last: told.res.clone(), told, stale: false };
        // The clock may have been held in the second before, or the one after, when it was asked in company.
        let turned = (rec.t1 - rec.t0).ceil().max(1.0);
        let ways = |own: &Outcome| -> Vec<Diff> {
            ways::all(own).into_iter().filter(|d| !compare::as_time_goes(d, turned)).collect()
        };
        // Before it is given any time: this finds another order, and no value is learned from it yet.
        let mut steps: Vec<Vec<Diff>> = Vec::new();
        for _ in 0..IN_A_ROW {
            if self.settled(rec, &best) || self.in_vain >= TIRED {
                break;
            }
            steps.push(ways(&self.try_again(rec, window, &mut best).await));
        }
        // No time passed, and it told something else. Is that the application's way, or the patch's doing? Whatever this
        // twin learned of its own ways counts for nothing here.
        let mut wavered = first.0.clone();
        wavered.retain(|d| {
            !best.told.raw.contains(d) && !self.makes_anew(Some(&page), d) && !compare::as_time_goes(d, turned)
        });
        if wavered.iter().any(|d| !self.wavering.contains(&pair(d))) {
            for _ in 0..STAYS {
                let again = self.ask(rec, window).await;
                self.count(rec.no, &again);
                steps.push(ways(&compare::answers(&best.last, &again.res, window)));
                best.last = again.res;
            }
            self.wavering.extend(wavered.iter().map(pair));
            let change = self.change(rec, first.1.clone(), first.2.clone());
            self.wavered.insert(rec.no, (change, steps.clone()));
        }
        if self.settled(rec, &best) || self.in_vain >= TIRED {
            return Ok(best.told);
        }
        for (step, pause) in SETTLING.into_iter().enumerate() {
            if self.settled(rec, &best) {
                return Ok(best.told);
            }
            let rarely = self.in_vain < RARELY;
            let unlikely = match self.late.seen() {
                true => step >= USUAL && !rarely,
                false => step >= if rarely { USUAL } else { SOON },
            };
            if self.in_vain >= IN_VAIN || unlikely {
                break;
            }
            tokio::time::sleep(pause).await;
            // What it told before may have been right by chance, while it was still at work.
            best.stale = true;
            self.try_again(rec, window, &mut best).await;
            if best.told.out.diffs.is_empty() {
                self.late.note(&self.name, rec, first.1.first());
                self.late.seen.store(true, Relaxed);
                self.late.unpatched.fetch_or(self.role != "candidate", Relaxed);
            }
        }
        // It had its time. What still differs from one answer to the next now is made anew for each.
        let mut often: HashMap<Habit, usize> = HashMap::new();
        for step in steps {
            Unrest::of(step)
                .changed
                .into_iter()
                .filter_map(|d| d.habit)
                .for_each(|h| *often.entry(h).or_default() += 1);
        }
        self.try_again(rec, window, &mut best).await;
        for _ in 1..IN_A_ROW {
            if best.told.out.diffs.is_empty() {
                break;
            }
            let own = self.try_again(rec, window, &mut best).await;
            let mut own = Unrest::of(own.diffs).changed;
            own.iter().filter_map(|d| d.habit.clone()).for_each(|h| *often.entry(h).or_default() += 1);
            // One that changed only once was the last of the work it still had to do.
            if own.iter().all(|d| d.habit.as_ref().is_some_and(|h| often[h] > 1)) {
                own.retain(|d| !self.makes_anew(Some(&page), d));
                if !own.is_empty() {
                    // The patched twin has to show that an unpatched one does the same. It goes on doing so.
                    let change = self.change(rec, first.1.clone(), first.2.clone());
                    let steps = &mut self.wavered.entry(rec.no).or_insert((change, Vec::new())).1;
                    steps.extend(std::iter::repeat_n(own.clone(), ways::OFTEN));
                }
                for habit in own.into_iter().filter_map(|d| d.habit) {
                    self.restless.entry(habit).or_default().insert(page.clone());
                }
                self.leave_out(Some(&page), &mut best.told.out.diffs);
            }
        }
        if !best.told.out.diffs.is_empty() {
            self.in_vain += 1;
            let stubborn: Vec<Part> =
                best.told.out.diffs.iter().map(part).filter(|(p, _)| best.always.contains(p)).collect();
            self.stubborn_on.extend(stubborn.iter().map(|p| (page.clone(), p.clone())));
            let sorts: HashSet<Pair> =
                best.told.out.diffs.iter().filter(|d| best.always.contains(&pair(d))).map(sort).collect();
            sorts.into_iter().for_each(|s| *self.stubborn_sorts.entry((page.clone(), s)).or_default() += 1);
            self.stubborn.extend(stubborn);
        }
        Ok(best.told)
    }

    /// Whether nothing differs but what somebody expects of the patch.
    fn as_expected(&self, rec: &Record, diffs: &[Diff]) -> bool {
        if diffs.is_empty() || self.expected.is_empty() {
            return diffs.is_empty();
        }
        let marks = marks(&rec.request);
        diffs.iter().all(|d| self.expected.iter().any(|r| r.covers(rec.no, &rec.request.target, &marks, d)))
    }

    /// Whether every difference left is one that somebody expects, or that was there before, however often and long after
    /// it was asked for.
    fn settled(&self, rec: &Record, best: &Best) -> bool {
        let marks = if self.expected.is_empty() { Vec::new() } else { marks(&rec.request) };
        let expected = |d: &Diff| self.expected.iter().any(|r| r.covers(rec.no, &rec.request.target, &marks, d));
        best.told.out.diffs.iter().all(|d| self.stubborn.contains(&part(d)) || expected(d))
    }

    /// Asks once more, and keeps the answer if none before came closer. Gives how it differs from the one before.
    async fn try_again(&mut self, rec: &Record, window: &Window, best: &mut Best) -> compare::Outcome {
        let again = self.ask(rec, window).await;
        self.count(rec.no, &again);
        let now: HashSet<Pair> = again.out.diffs.iter().map(pair).collect();
        best.always.retain(|p| now.contains(p));
        let own = compare::answers(&best.last, &again.res, window);
        self.learn_moves(&report::kind(&rec.request.target), &own);
        best.last = again.res.clone();
        if said_once(&best.told, &again) {
            best.stale = false;
        } else if best.stale || much(&again) <= much(&best.told) {
            (best.told, best.stale) = (again, false);
        }
        own
    }

    /// What this twin tells now one way and then another, asked the same again and again: alone, and in the company of
    /// others, for some faults show only there.
    pub async fn wavers(&self, question: &Request, window: &Window) -> Vec<Vec<Diff>> {
        if let Some((wrote, _)) = self.wrote {
            tokio::time::sleep(DEEP_BREATH.saturating_sub(wrote.elapsed())).await;
        }
        let (began, mut answers) = (Instant::now(), vec![self.send(question).await]);
        for _ in 1..CALM {
            answers.push(self.send(question).await);
        }
        for _ in 0..CROWDS {
            answers.extend(join_all((0..CROWD).map(|_| self.send(question))).await);
        }
        // Its clock went on in the meantime.
        let passed = began.elapsed().as_secs_f64().ceil();
        let steps = answers.windows(2).map(|two| ways::all(&compare::answers(&two[0], &two[1], window)));
        steps.map(|step| step.into_iter().filter(|d| !compare::as_time_goes(d, passed)).collect()).collect()
    }

    /// Asks this twin the same again and again, and adds what differs between its own answers to `sways`, until `still`
    /// finds nothing any more that it does not explain. Gives what is left.
    pub async fn sways(
        &self,
        question: &Request,
        sways: &Slot<Sways>,
        window: &Window,
        still: impl Fn(&Sways) -> Unrest,
    ) -> Unrest {
        let (page, mut last) = (report::kind(&question.target), None);
        for ask in 0..=ORDERS {
            let mut left = still(&sways.lock().unwrap_or_else(|e| e.into_inner()));
            left.changed.retain(|d| !self.makes_anew(Some(&page), d));
            if left.is_empty() || ask == ORDERS || ask >= SWAYS && !left.changed.is_empty() {
                return left;
            }
            let answer = self.send(question).await;
            if let Some(last) = last.replace(answer.clone()) {
                let own = compare::answers(&last, &answer, window);
                sways.lock().unwrap_or_else(|e| e.into_inner()).learn(&question.target, &own);
            }
        }
        Unrest::default()
    }

    /// Lets the witness draw a few codes that nobody asked for, by asking for a page that is not there. Some programs
    /// draw them from memory, and every copy of a running one would draw the same: then nothing would show which codes
    /// are drawn, and which are told.
    async fn draw_apart(&self, like: &Request) {
        let nothing = no_page(like);
        for _ in 0..DRAWS {
            self.send(&nothing).await;
        }
    }

    /// Replays one turn: a write alone, or reads side by side with the clock held where the first of them came in. A
    /// read whose answer differs in company is asked once more alone, and only that answer counts, unless nothing differs
    /// but what somebody expects, or what such a page went on telling however often it was asked for.
    async fn replay(&mut self, turn: &[Record], window: &Window) -> io::Result<()> {
        let began = Instant::now();
        if self.strict
            && self.replayed == 0
            && self.shown.is_some()
            && let Some(first) = turn.first()
        {
            self.set_clock(first.t0).await?;
            self.draw_apart(&first.request).await;
        }
        match turn {
            [only] if only.writes || !self.looks && only.beside.is_none() || self.passes_on.is_some() => {
                self.breathe(only).await;
                self.alone(only, window, None).await?;
                if only.writes {
                    self.wrote = Some((Instant::now(), only.t1));
                }
                self.listen(only).await?;
            }
            _ if self.passes_on.is_some() => self.pass_all_on(turn, window).await?,
            _ => self.side_by_side(turn, window).await?,
        }
        self.spent.original += turn.iter().map(|r| r.t1 - r.t0).sum::<f64>();
        self.replayed += turn.len() as u64;
        self.busy += began.elapsed();
        Ok(())
    }

    /// Passes reads on side by side. One that tells codes, and may have run beside a write, is passed on by itself once
    /// more, for only then is it known which of them this twin has other ones for.
    async fn pass_all_on(&mut self, turn: &[Record], window: &Window) -> io::Result<()> {
        for (rec, told) in turn.iter().zip(self.ask_all(turn.iter().collect(), window).await?) {
            match told.names.is_empty() {
                true => self.pass_on(rec, told, true)?,
                false => self.alone(rec, window, None).await?,
            }
        }
        Ok(())
    }

    async fn side_by_side(&mut self, turn: &[Record], window: &Window) -> io::Result<()> {
        if self.looks {
            let open = self.open_here();
            // Whoever comes back with a name that an earlier answer gave has to wait until that is sure.
            let come_back: HashSet<Vec<&[u8]>> = turn.iter().map(|r| visitor(&r.request)).collect();
            if self.leads() && open.iter().any(|o| come_back.contains(&visitor(&o.rec.request))) {
                self.ask_here(open, window).await?;
            } else {
                return self.these_and(open, turn, window).await;
            }
        }
        self.these_and(Vec::new(), turn, window).await
    }

    async fn these_and(&mut self, mut now: Vec<Open>, turn: &[Record], window: &Window) -> io::Result<()> {
        for rec in turn {
            let one = Open { rec: rec.clone(), said: Vec::new() };
            match self.stand(rec) {
                Stand::Later => _ = self.open.insert(rec.no, one),
                _ => now.push(one),
            }
        }
        self.ask_here(now, window).await
    }

    /// Tells the others how far the witness is.
    fn showed(&self) {
        if let Some(shown) = self.shown.as_ref().filter(|_| self.role == "candidate") {
            shown.patched.store(self.next, SeqCst);
        }
        if let Some(shown) = self.shown.as_ref().filter(|_| self.strict) {
            shown.open.store(self.open.keys().next().copied().unwrap_or(u64::MAX), SeqCst);
            shown.seen.store(self.next, SeqCst);
        }
    }

    /// What comes before the write `no`: the reads that were let in before it was answered are asked while its work is
    /// not there yet. The others wait until the witness knows where all of these stood, and those that come before the
    /// next write, and is some requests ahead.
    async fn before(&mut self, no: u64, tail: &Mutex<Tail>, window: &Window, whole: u64) -> io::Result<()> {
        if self.role == "candidate" && !self.up.load(SeqCst) {
            self.knock(no, tail).await?;
        }
        let (beside, last) = match self.passes_on {
            Some(_) => (Vec::new(), None),
            None => {
                let tail = tail.lock().await;
                let next = tail.next_write(no + 1, whole).and_then(|next| tail.numbers_beside(next).next_back());
                (tail.beside(no)?, next.max(tail.numbers_beside(no).next_back()))
            }
        };
        let (until, began) = (last.max(self.open.keys().next_back().copied()).map_or(0, |no| no + 1), Instant::now());
        let ahead = |w: &Shown| w.seen.load(SeqCst) >= whole.min(self.next + AHEAD) && w.placed(until, whole);
        while !self.believes().is_none_or(ahead) && began.elapsed() < gate::ANSWER * 2 {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        // The witness has told more by now.
        self.looks |= !self.open.is_empty();
        self.beside(beside, window).await?;
        if self.looks {
            let open = self.open_here();
            self.ask_here(open, window).await?;
        }
        self.do_what_is_due(window).await
    }

    /// Asks the reads that were let in before a write was answered, but for those that were asked with others already.
    async fn beside(&mut self, mut reads: Vec<Record>, window: &Window) -> io::Result<()> {
        reads.retain(|r| self.ahead.insert(r.no));
        let reads = self.unspared(reads);
        if !reads.is_empty() {
            self.replay(&reads, window).await?;
        }
        Ok(())
    }

    /// Replays every request the journal holds that this machine has not seen, as far as `whole`, where a replay may stop
    /// ([`Tail::cut`]). A request whose answer never reaches the journal ends it after 10 s instead of waiting for ever.
    pub async fn catch_up(&mut self, tail: &Mutex<Tail>, whole: u64) -> io::Result<()> {
        let window = {
            let tail = tail.lock().await;
            self.written_before = tail.written.clone();
            tail.window.clone()
        };
        let (mut since, mut behind) = (Instant::now(), Instant::now());
        while self.next < whole {
            // Never past the witness: what it told at a request says what may differ there.
            let until = self.believes().map_or(whole, |w| w.seen.load(SeqCst).min(whole));
            if self.next >= until {
                if behind.elapsed() > gate::ANSWER * 2 {
                    let why = format!("the witness does not get past request {until}");
                    return Err(io::Error::new(io::ErrorKind::TimedOut, why));
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
                since = Instant::now();
                continue;
            }
            behind = Instant::now();
            if self.idle.contains(&self.next) {
                self.next += 1;
                since = behind;
                continue;
            }
            let until = self.idle.range(self.next..).next().map_or(until, |idle| until.min(*idle));
            let turn = {
                let mut t = tail.lock().await;
                t.poll()?;
                t.turn(self.next, until, if self.at_once > 1 { LONGEST_TURN } else { 1 })?
            };
            if let Some(first) = turn.first() {
                let (numbers, no) = (turn.len() as u64, first.no);
                let gone = first.fate == Fate::Never || self.left_out.contains(&no);
                let first_writes = first.writes;
                if first_writes {
                    self.before(no, tail, &window, whole).await?;
                }
                let mut turn: Vec<Record> = turn.into_iter().filter(|r| !self.ahead.remove(&r.no)).collect();
                if !first_writes && !gone && self.passes_on.is_none() {
                    // Those that ran beside the next write see the same as these, so they are asked along with them.
                    let tail = tail.lock().await;
                    let next = no + numbers;
                    let known = |to: u64| self.believes().is_none_or(|w| w.placed(to + 1, whole));
                    if next < whole && tail.is_write(next) && tail.numbers_beside(next).next_back().is_some_and(known) {
                        turn.extend(tail.beside(next)?.into_iter().filter(|r| self.ahead.insert(r.no)));
                    }
                }
                let turn = if gone { Vec::new() } else { self.unspared(turn) };
                self.never += u64::from(gone);
                if !turn.is_empty() {
                    self.replay(&turn, &window).await?;
                }
                self.next = no + numbers;
                if self.behind < self.next && tail.lock().await.is_write(no) {
                    self.behind = self.next;
                    self.looks = !self.open.is_empty();
                    self.leave_traces(no, tail).await?;
                }
                self.showed();
                if self.lost() {
                    self.settle();
                }
                if self.lost() && !self.looked_ahead {
                    self.look_ahead(tail, &window).await?;
                    self.settle();
                }
                if self.lost() {
                    let first = self.changed.iter().next().map(|(no, c)| {
                        let (was, now) = c.diffs.first().map(pair).unwrap_or_default();
                        format!(", first at request {no}, {} {}: {was:?} became {now:?}", c.method, c.target)
                    });
                    let (name, next, first) = (&self.name, self.next, first.unwrap_or_default());
                    return Err(io::Error::other(format!(
                        "{name} answered too much otherwise by request {next}{first}"
                    )));
                }
                since = Instant::now();
            } else if since.elapsed() > Duration::from_secs(10) {
                let why = format!("request {} is not whole in the journal after 10 s", self.next);
                return Err(io::Error::new(io::ErrorKind::TimedOut, why));
            } else {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
        if self.looks {
            let open = self.open_here();
            self.ask_here(open, &window).await?;
        }
        self.do_what_is_due(&window).await?;
        // Nobody else is left: every write that a read ran beside is behind this twin.
        self.showed();
        self.settle();
        Ok(())
    }

    /// The machine as the gate's upstream, with the tokens it gave in place of the earlier machine's.
    pub fn upstream(&self) -> Arc<Upstream> {
        let clock = self.clock.again(4);
        let up = Upstream::new(self.name.clone(), self.id.clone(), self.addr, clock);
        *up.tokens.lock().unwrap_or_else(|e| e.into_inner()) = self.tokens();
        Arc::new(up)
    }

    pub fn summary(&self) -> Value {
        let changed: Vec<Value> = self
            .changed
            .iter()
            .take(50)
            .map(|(no, c)| {
                json!({"no": no, "method": c.method, "target": c.target.chars().take(120).collect::<String>(),
                       "status": [c.status.0, c.status.1], "first": c.diffs.first().map(|d| json!([d.was, d.now])),
                       "differences": c.diffs.len(),
                       "still": c.still.iter().take(8).map(|d| json!([d.was, d.now])).collect::<Vec<_>>(),
                       "told": c.diffs.iter().take(8).map(|d| json!([d.was, d.now])).collect::<Vec<_>>()})
            })
            .collect();
        let text = String::from_utf8_lossy;
        let mut anew: Vec<String> =
            self.restless.keys().map(|(label, shape)| format!("{} {}", text(label), text(shape))).collect();
        anew.extend(self.units.iter().map(|unit| format!("every number of {unit}")));
        anew.sort();
        json!({"role": self.role, "machine": self.name, "replayed": self.replayed, "changed": self.changed.len(),
               "unknown": self.unknown, "unanswered": self.unanswered, "never_arrived": self.never, "spared": self.spared.len(),
               "timestamps_explained": self.times, "made_anew": anew, "asked_again": self.asked_again, "asked_behind": self.asked_behind, "moments": self.moments, "agreed": self.agreed, "at_once": self.at_once,
               "side_by_side": self.side_by_side, "replay_seconds": self.busy.as_secs_f64(),
               "slowest_ms": self.slowest.0.as_secs_f64() * 1e3, "slowest_no": self.slowest.1,
               "clock_seconds": self.spent.clock.as_secs_f64(), "answer_seconds": self.spent.answer.as_secs_f64(),
               "compare_seconds": self.spent.compare.as_secs_f64(), "original_seconds": self.spent.original,
               "groups": report::groups(&self.changed), "changes": changed})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        gate::Gate,
        http1::{Reader, Request},
        journal::Journal,
    };
    use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        net::TcpListener,
    };

    fn ticket(rng: &mut u64) -> String {
        (0..20)
            .map(|i| {
                *rng ^= *rng << 13;
                *rng ^= *rng >> 7;
                *rng ^= *rng << 17;
                let pick = (*rng % 36) as u8;
                match i {
                    0 => (b'a' + pick % 26) as char,
                    1 => (b'0' + pick % 10) as char,
                    _ => b"abcdefghijklmnopqrstuvwxyz0123456789"[pick as usize] as char,
                }
            })
            .collect()
    }

    /// A tiny shop. POST /add sells one more and gives a fresh random ticket, GET /n tells how many were sold, GET
    /// /t/TICKET tells whether a ticket is real. Two shops opened alike answer alike but for their tickets; a patched
    /// shop tells the count in other words.
    async fn shop(seed: u64, patched: bool) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let state = Arc::new(std::sync::Mutex::new((0u64, Vec::<String>::new(), seed)));
        tokio::spawn(async move {
            while let Ok((s, _)) = listener.accept().await {
                let state = state.clone();
                tokio::spawn(async move {
                    let (rd, mut wr) = s.into_split();
                    let mut rd = Reader::new(rd);
                    let Ok(Some(head)) = rd.request_head().await else { return };
                    let Ok(req) = rd.request_body(head, 1 << 20).await else { return };
                    let (status, cookie, body) = {
                        let mut st = state.lock().unwrap();
                        let (sold, tickets, rng) = &mut *st;
                        let real = |t: &str| t.strip_prefix("/t/").is_some_and(|t| tickets.iter().any(|k| k == t));
                        match (req.method.as_str(), req.target.as_str()) {
                            ("POST", "/add") => {
                                *sold += 1;
                                let t = ticket(rng);
                                tickets.push(t.clone());
                                (200, format!("Set-Cookie: ticket={t}\r\n"), format!("sold {sold}, ticket {t}"))
                            }
                            ("GET", "/n") if patched => (200, String::new(), format!("{sold} sold")),
                            ("GET", "/n") => (200, String::new(), format!("sold {sold}")),
                            ("GET", t) if real(t) => (200, String::new(), "a real ticket".to_string()),
                            _ => (404, String::new(), "no such thing".to_string()),
                        }
                    };
                    let reason = if status == 200 { "OK" } else { "Not Found" };
                    let answer =
                        format!("HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\n{cookie}\r\n{body}", body.len());
                    let _ = wr.write_all(answer.as_bytes()).await;
                });
            }
        });
        addr
    }

    /// A clock helper that answers as the one in a machine does, and counts how often it was set.
    async fn clock_helper(sets: Arc<AtomicU64>) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((s, _)) = listener.accept().await {
                let sets = sets.clone();
                tokio::spawn(async move {
                    let (rd, mut wr) = s.into_split();
                    let mut lines = BufReader::new(rd).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        let answer = if line.starts_with("B ") {
                            "1767225600.000000\n"
                        } else {
                            sets.fetch_add(1, SeqCst);
                            "ok\n"
                        };
                        let _ = wr.write_all(answer.as_bytes()).await;
                    }
                });
            }
        });
        addr
    }

    fn ask(method: &str, target: &str) -> Request {
        Request {
            method: method.into(),
            target: target.into(),
            version: 1,
            headers: vec![("Host".into(), b"shop".to_vec())],
            body: Vec::new(),
            framed: method == "POST",
        }
    }

    /// Five requests through a gate in front of a shop: the journal to replay, and the ticket the shop gave first.
    async fn sold_through_a_gate(name: &str, clock: SocketAddr) -> (Arc<Gate>, String) {
        let dir = std::env::temp_dir().join(format!("uchron-twin-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let original = shop(1, false).await;
        let up = Upstream::new(name.into(), String::new(), original, Clock::new(clock, 2));
        let (journal, _) = Journal::open(&dir, name, &up.is(), &original.to_string()).unwrap();
        let gate = Arc::new(Gate::new(up, journal, 0, 1 << 20));
        let sold = gate.pass(&ask("POST", "/add")).await;
        let ticket = String::from_utf8(sold.body).unwrap().rsplit(' ').next().unwrap().to_string();
        assert_eq!(gate.pass(&ask("GET", &format!("/t/{ticket}"))).await.status, 200);
        assert_eq!(gate.pass(&ask("GET", "/n")).await.body, b"sold 1");
        gate.pass(&ask("POST", "/add")).await;
        assert_eq!(gate.pass(&ask("GET", "/t/nonsense")).await.status, 404);
        (gate, ticket)
    }

    async fn replayed(gate: &Gate, into: SocketAddr, clock: SocketAddr) -> Twin {
        let tail = Mutex::new(Tail::open(gate.journal_path()).unwrap());
        let until = {
            let mut t = tail.lock().await;
            t.poll().unwrap();
            t.complete
        };
        assert_eq!(until, gate.requests(), "every request is whole in the journal");
        let mut twin = Twin::new("twin", "twin".into(), String::new(), into, clock.port(), 0);
        twin.catch_up(&tail, until).await.unwrap();
        twin
    }

    #[tokio::test]
    async fn a_twin_replays_the_journal_and_is_given_its_own_tickets_in_place_of_the_originals() {
        let sets = Arc::new(AtomicU64::new(0));
        let clock = clock_helper(sets.clone()).await;
        let (gate, ticket) = sold_through_a_gate("same", clock).await;
        let twin = replayed(&gate, shop(2, false).await, clock).await;
        assert_eq!((twin.replayed, twin.next, twin.changed.len()), (5, 5, 0));
        let tokens = twin.tokens();
        let theirs = tokens.get(ticket.as_bytes()).expect("the original's ticket has a twin");
        assert_ne!(theirs, ticket.as_bytes());
        assert_eq!(sets.load(SeqCst), 5, "the twin's clock was set before every request");
    }

    #[tokio::test]
    async fn a_patched_twin_differs_exactly_where_the_patch_changed_an_answer() {
        let clock = clock_helper(Arc::new(AtomicU64::new(0))).await;
        let (gate, _) = sold_through_a_gate("patched", clock).await;
        let twin = replayed(&gate, shop(3, true).await, clock).await;
        assert_eq!(twin.changed.keys().copied().collect::<Vec<u64>>(), vec![2]);
        let change = &twin.changed[&2];
        assert_eq!((change.target.as_str(), change.status), ("/n", (200, 200)));
        assert_eq!(twin.upstream().tokens.lock().unwrap().len(), twin.tokens().len(), "a swap carries the tickets on");
    }

    #[tokio::test]
    async fn a_twin_that_is_spared_a_request_lives_as_if_it_never_came() {
        let clock = clock_helper(Arc::new(AtomicU64::new(0))).await;
        let (gate, _) = sold_through_a_gate("spared", clock).await;
        let tail = Mutex::new(Tail::open(gate.journal_path()).unwrap());
        tail.lock().await.poll().unwrap();
        let into = shop(2, false).await;
        let spare = Rule::parse("0,4").unwrap();
        let mut twin = Twin::new("without", "t".into(), String::new(), into, clock.port(), 0).at_once(4).sparing(spare);
        twin.catch_up(&tail, 5).await.unwrap();
        assert_eq!((twin.next, twin.replayed), (5, 3));
        assert_eq!(twin.spared.keys().copied().collect::<Vec<_>>(), [0, 4]);
        // The first sale never was: its ticket is unknown, and nothing is sold when somebody asks.
        assert_eq!(twin.changed.keys().copied().collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!((twin.changed[&2].diffs[0].was.as_str(), twin.changed[&2].diffs[0].now.as_str()), ("1", "0"));
    }

    /// What a slow server saw: every request with the moments it came in and was answered.
    type Seen = Arc<std::sync::Mutex<Vec<(String, Instant, Instant)>>>;

    /// A server that takes 30 ms for every answer and notes who was inside together.
    async fn slow_server(seen: Seen) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((s, _)) = listener.accept().await {
                let seen = seen.clone();
                tokio::spawn(async move {
                    let came = Instant::now();
                    let (rd, mut wr) = s.into_split();
                    let mut rd = Reader::new(rd);
                    let Ok(Some(head)) = rd.request_head().await else { return };
                    let Ok(req) = rd.request_body(head, 1 << 20).await else { return };
                    tokio::time::sleep(Duration::from_millis(30)).await;
                    seen.lock().unwrap().push((format!("{} {}", req.method, req.target), came, Instant::now()));
                    let _ = wr.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").await;
                });
            }
        });
        addr
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn reads_run_side_by_side_but_a_write_runs_alone_and_a_visitor_keeps_the_order() {
        let clock = clock_helper(Arc::new(AtomicU64::new(0))).await;
        let dir = std::env::temp_dir().join(format!("uchron-twin-test-{}-side", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let original = slow_server(Seen::default()).await;
        let up = Upstream::new("side".into(), String::new(), original, Clock::new(clock, 2));
        let (journal, _) = Journal::open(&dir, "side", &up.is(), &original.to_string()).unwrap();
        let gate = Arc::new(Gate::new(up, journal, 0, 1 << 20));
        let by = |who: &str, method: &str, target: &str| {
            let mut req = ask(method, target);
            req.headers.push(("Cookie".into(), who.as_bytes().to_vec()));
            req
        };
        for req in [
            by("ana", "GET", "/ana1"),
            by("ana", "GET", "/ana2"),
            by("budi", "GET", "/budi"),
            ask("GET", "/nobody"),
            by("ana", "POST", "/write"),
            by("budi", "GET", "/after1"),
            ask("GET", "/after2"),
        ] {
            gate.pass(&req).await;
        }
        let (seen, tail) = (Seen::default(), Mutex::new(Tail::open(gate.journal_path()).unwrap()));
        tail.lock().await.poll().unwrap();
        let into = slow_server(seen.clone()).await;
        let mut twin = Twin::new("twin", "twin".into(), String::new(), into, clock.port(), 0).at_once(4);
        twin.catch_up(&tail, 7).await.unwrap();
        assert_eq!((twin.replayed, twin.next, twin.changed.len(), twin.side_by_side), (7, 7, 0, 6));
        let seen = seen.lock().unwrap();
        let span = |what: &str| seen.iter().find(|s| s.0 == what).map(|s| (s.1, s.2)).unwrap();
        let together = |a: &str, b: &str| span(a).0 < span(b).1 && span(b).0 < span(a).1;
        assert!(together("GET /ana1", "GET /budi") && together("GET /budi", "GET /nobody"), "reads run side by side");
        assert!(span("GET /ana1").1 <= span("GET /ana2").0, "one visitor's reads keep their order");
        for other in seen.iter().filter(|s| s.0 != "POST /write") {
            assert!(!together("POST /write", &other.0), "{} ran beside the write", other.0);
        }
        assert!(together("GET /after1", "GET /after2"));
    }

    /// A server that takes every request and hangs up without a word.
    async fn rude_server() -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((s, _)) = listener.accept().await {
                let mut rd = Reader::new(s);
                let _ = rd.request_head().await;
            }
        });
        addr
    }

    /// A page tells how long it took, other at every answer, and how many were sold, some of it only a while later:
    /// `GET /page/LATE` counts what was sold more than LATE ms ago. A patched one counts one too many.
    async fn slow_books(seed: u64, patched: bool) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut rng, mut sold) = (seed, Vec::new());
            while let Ok((s, _)) = listener.accept().await {
                let (rd, mut wr) = s.into_split();
                let mut rd = Reader::new(rd);
                let Ok(Some(head)) = rd.request_head().await else { continue };
                let Ok(req) = rd.request_body(head, 1 << 20).await else { continue };
                ticket(&mut rng);
                let body = match req.target.strip_prefix("/page/") {
                    None if req.method == "GET" => "no such page".to_string(),
                    None => {
                        sold.push(Instant::now());
                        "sold".to_string()
                    }
                    Some(late) => {
                        let late = Duration::from_millis(late.parse().unwrap());
                        let n = sold.iter().filter(|at| at.elapsed() >= late).count() + usize::from(patched);
                        format!("<p>Sold: <b>{n}</b></p><p>Page: <b>{}ms</b></p>", 10 + rng % 90)
                    }
                };
                let answer = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len());
                let _ = wr.write_all(answer.as_bytes()).await;
            }
        });
        addr
    }

    #[tokio::test]
    async fn what_is_made_anew_or_comes_late_is_no_change_but_the_value_beside_it_is() {
        let clock = clock_helper(Arc::new(AtomicU64::new(0))).await;
        let dir = std::env::temp_dir().join(format!("uchron-twin-test-{}-anew", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let original = slow_books(1, false).await;
        let up = Upstream::new("anew".into(), String::new(), original, Clock::new(clock, 2));
        let (journal, _) = Journal::open(&dir, "anew", &up.is(), &original.to_string()).unwrap();
        let gate = Arc::new(Gate::new(up, journal, 0, 1 << 20));
        gate.pass(&ask("POST", "/sell")).await;
        tokio::time::sleep(Duration::from_millis(200)).await; // the visitor thinks, and the shop finishes its books
        gate.pass(&ask("GET", "/page/150")).await;
        gate.pass(&ask("GET", "/page/0")).await;
        let same = replayed(&gate, slow_books(2, false).await, clock).await;
        assert_eq!((same.replayed, same.changed.len()), (3, 0), "{:?}", same.summary());
        assert_eq!(same.summary()["made_anew"], json!(["Page: #ms"]));
        let patched = replayed(&gate, slow_books(3, true).await, clock).await;
        assert_eq!(patched.changed.keys().copied().collect::<Vec<_>>(), [1, 2]);
        let diffs = &patched.changed[&2].diffs;
        assert_eq!((diffs.len(), diffs[0].was.as_str(), diffs[0].now.as_str()), (1, "1", "2"));
    }

    /// `GET /N` tells who has how many boxes, in an order drawn anew for every answer.
    async fn shuffled(seed: u64, version: &'static str, bobs: u64) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let mut rng = seed;
            while let Ok((s, _)) = listener.accept().await {
                let (rd, mut wr) = s.into_split();
                let Ok(Some(_)) = Reader::new(rd).request_head().await else { continue };
                ticket(&mut rng);
                let mut rows = ["<li>ana: 3 boxes</li>".to_string(), format!("<li>bob: {bobs} boxes</li>")];
                rows.rotate_left((rng >> 40) as usize % 2);
                let body = format!("<ul>{}</ul><p>shop {version}</p><p>{} KiB</p>", rows.concat(), 18 + seed);
                let answer = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len());
                let _ = wr.write_all(answer.as_bytes()).await;
            }
        });
        addr
    }

    #[tokio::test]
    async fn an_order_drawn_anew_for_every_answer_is_no_change_but_a_number_that_changed_in_it_is() {
        let clock = clock_helper(Arc::new(AtomicU64::new(0))).await;
        let dir = std::env::temp_dir().join(format!("uchron-twin-test-{}-order", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let original = shuffled(1, "1.0", 5).await;
        let up = Upstream::new("order".into(), String::new(), original, Clock::new(clock, 2));
        let (journal, _) = Journal::open(&dir, "order", &up.is(), &original.to_string()).unwrap();
        let gate = Arc::new(Gate::new(up, journal, 0, 1 << 20));
        for n in 0..12 {
            gate.pass(&ask("GET", &format!("/{n}"))).await;
        }
        let tail = Mutex::new(Tail::open(gate.journal_path()).unwrap());
        tail.lock().await.poll().unwrap();
        for (version, bobs, told) in
            [("1.0", 5, vec![]), ("1.1", 5, vec![("1.0", "1.1")]), ("1.1", 6, vec![("5", "6"), ("1.0", "1.1")])]
        {
            let into = shuffled(2, version, bobs).await;
            let mut twin = Twin::new("twin", "twin".into(), String::new(), into, clock.port(), 0)
                .not_counting(&["KiB".to_string()]);
            twin.catch_up(&tail, 12).await.unwrap();
            assert_eq!(twin.changed.len(), if told.is_empty() { 0 } else { 12 }, "{:?}", twin.summary());
            for c in twin.changed.values() {
                let diffs: Vec<(&str, &str)> = c.diffs.iter().map(|d| (d.was.as_str(), d.now.as_str())).collect();
                assert_eq!(diffs, told);
            }
            assert_eq!(twin.summary()["made_anew"], json!(["every number of KiB"]), "whose number it is was a guess");
        }
    }

    #[tokio::test]
    async fn services_that_are_started_again_in_two_twins_are_so_at_one_moment() {
        // Each helper tells its own time until it is told one, and what it was told is written down.
        let helper = |now: f64, told: Arc<std::sync::Mutex<Vec<String>>>| async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            tokio::spawn(async move {
                let (rd, mut wr) = listener.accept().await.unwrap().0.into_split();
                let mut lines = BufReader::new(rd).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let answer = if line == "B 0" { format!("{now}\n") } else { "ok\n".into() };
                    told.lock().unwrap().extend((line != "B 0").then_some(line));
                    wr.write_all(answer.as_bytes()).await.unwrap();
                }
            });
            addr
        };
        for (now, at) in [(100.93, "T 100.500000"), (100.2, "T 100.200000")] {
            let told = [Arc::default(), Arc::default()];
            let twins = [
                helper(now, Arc::clone(&told[0])).await,
                helper(now + 0.09, Arc::clone(&told[1])).await, // it was looked at a moment later, and a second further
            ]
            .map(|clock| Twin::new("candidate", "c".into(), String::new(), clock, clock.port(), 0));
            twins[0].stand_still(&twins[1]).await.unwrap();
            assert_eq!(told.map(|t| t.lock().unwrap().clone()), [[at], [at]]);
        }
    }

    #[test]
    fn a_clock_is_never_held_where_a_second_ends() {
        assert_eq!(held(16.5, 17.2), 16.5);
        assert_eq!(held(16.992, 17.582), 17.0, "it was answered in the next one, and so written then");
        assert_eq!(held(16.992, 16.999), 16.9);
    }

    /// A page of version `version` that tells which second it was a week ago, by a clock that is held.
    async fn a_week_ago(version: &'static str) -> (SocketAddr, SocketAddr) {
        by_the_clock(move |now| week_page(version, now)).await
    }

    /// An application whose page depends on nothing but the second it is made in, and the clock that is held for it.
    async fn by_the_clock(page_of: impl Fn(u64) -> String + Send + 'static) -> (SocketAddr, SocketAddr) {
        let (at, page) = (Arc::new(AtomicU64::new(0)), TcpListener::bind("127.0.0.1:0").await.unwrap());
        let (helper, wall) = (TcpListener::bind("127.0.0.1:0").await.unwrap(), at.clone());
        let addrs = (page.local_addr().unwrap(), helper.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((s, _)) = helper.accept().await {
                let wall = wall.clone();
                tokio::spawn(async move {
                    let (rd, mut wr) = s.into_split();
                    let mut lines = BufReader::new(rd).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        wall.store(line[2..].parse::<f64>().unwrap() as u64, SeqCst);
                        let _ = wr.write_all(b"ok\n").await;
                    }
                });
            }
        });
        tokio::spawn(async move {
            while let Ok((s, _)) = page.accept().await {
                let (rd, mut wr) = s.into_split();
                let Ok(Some(_)) = Reader::new(rd).request_head().await else { continue };
                let body = page_of(at.load(SeqCst));
                let answer = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len());
                let _ = wr.write_all(answer.as_bytes()).await;
            }
        });
        addrs
    }

    fn week_page(version: &str, now: u64) -> String {
        let week = jiff::Timestamp::from_second(now as i64 - 7 * 86400).unwrap();
        format!("<p>since <i title=\"{week}\">a week</i></p><p>shop {version}</p>")
    }

    #[test]
    fn a_code_is_of_no_second_only_when_every_write_before_it_was_tried_in_another() {
        // Each of them came in second 10 or 20, or 30, and was answered in the next.
        let over = |(no, at): &(u64, i64)| (*no, Over { at: *at, from: at / 10 * 10, until: at / 10 * 10 + 1 });
        let heard = |turned: &[(u64, i64)], now: &str| Heard {
            turned: turned.iter().map(over).collect(),
            codes: HashMap::from([(b"was".to_vec(), now.into())]),
            ..Heard::default()
        };
        let of_none = |before: &[Heard], turned: &[(u64, i64)]| {
            let (shown, target) = (Shown::after(0, before), "/".to_string());
            shown.turned().extend(turned.iter().map(over));
            let made =
                Made { now: b"now".to_vec(), label: vec![], no: 5, behind: 6, target, marks: vec![], by_both: true };
            shown.of_no_second(b"was", &made)
        };
        let (first, moved) = (heard(&[(1, 10), (3, 20)], "now"), heard(&[(1, 10), (3, 21)], "now"));
        assert!(!of_none(&[], &[(3, 20)]), "nothing was tried yet");
        assert!(of_none(&[heard(&[(3, 20), (9, 30)], "now")], &[(3, 21), (9, 30)]), "what comes later does not count");
        assert!(!of_none(std::slice::from_ref(&first), &[(1, 10), (3, 21)]), "the first may still be the reason");
        assert!(of_none(&[first.clone(), moved], &[(1, 11), (3, 20)]));
        assert!(!of_none(&[first, heard(&[(1, 10), (3, 21)], "other")], &[(1, 11), (3, 20)]), "it was another once");
        assert!(!of_none(&[heard(&[], "now")], &[]), "no write is the reason, so none can be ruled out");
    }

    #[test]
    fn a_code_was_drawn_when_two_copies_told_it_apart_once_and_no_second_gives_the_machines() {
        let over = |(no, at): &(u64, i64)| (*no, Over { at: *at, from: at / 10 * 10, until: at / 10 * 10 + 1 });
        let heard = |turned: &[(u64, i64)], alike: bool| Heard {
            turned: turned.iter().map(over).collect(),
            codes: alike.then(|| (b"was".to_vec(), b"then".to_vec())).into_iter().collect(),
            apart: (!alike).then(|| hash(b"was")).into_iter().collect(),
        };
        let told = |before: &[Heard], turned: &[(u64, i64)], apart: bool| {
            let (shown, target) = (Shown::after(0, before), "/".to_string());
            shown.turned().extend(turned.iter().map(over));
            let made =
                Made { now: b"now".to_vec(), label: vec![], no: 5, behind: 6, target, marks: vec![], by_both: true };
            shown.told_both_ways(b"was", &made, apart)
        };
        let drawn = |before: &[Heard], turned: &[(u64, i64)]| told(before, turned, false);
        assert!(drawn(&[heard(&[(3, 20)], false)], &[(3, 21)]));
        assert!(drawn(&[heard(&[(3, 20), (9, 30)], false)], &[(3, 21), (9, 30)]), "what comes later does not count");
        assert!(
            !drawn(&[heard(&[(3, 20)], true)], &[(3, 21)]),
            "they always told the same, so it may be of two seconds"
        );
        assert!(told(&[heard(&[(3, 20)], true)], &[(3, 21)], true), "the other way round it is the same");
        assert!(!told(&[heard(&[(3, 20)], false)], &[(3, 21)], true), "always apart is what the attack may do");
        assert!(!drawn(&[heard(&[(3, 20)], false)], &[(3, 20)]), "the other second was not tried");
        assert!(!drawn(&[Heard::default()], &[(3, 21)]), "nobody asked for it then");
        assert!(!drawn(&[heard(&[], false)], &[]), "no second turned");
        // Two writes fall into their seconds in four ways, and the machine's may be the one that is left.
        let (one, other, third) =
            (heard(&[(1, 10), (3, 20)], false), heard(&[(1, 11), (3, 20)], true), [(1, 10), (3, 21)]);
        assert!(!drawn(&[one.clone(), other.clone()], &third));
        assert!(drawn(&[one, other, heard(&[(1, 11), (3, 21)], true)], &third));
        let never =
            Heard { turned: BTreeMap::from([(3, Over { at: 20, from: 20, until: i64::MAX })]), ..heard(&[], false) };
        let shown = Shown::after(0, std::slice::from_ref(&never));
        shown.turned().extend(never.turned);
        let made = Made {
            now: b"now".to_vec(),
            label: vec![],
            no: 5,
            behind: 6,
            target: "/".into(),
            marks: vec![],
            by_both: true,
        };
        assert!(!shown.told_both_ways(b"was", &made, false), "nobody knows when it ended");
    }

    #[tokio::test]
    async fn a_page_made_as_the_second_turned_shows_only_what_the_patch_changed_on_it() {
        let (into, clock) = a_week_ago("1.1").await;
        let mut twin = Twin::new("candidate", "c".into(), String::new(), into, clock.port(), 0);
        let (t0, body) = (1_798_226_086.7, week_page("1.0", 1_798_226_087).into_bytes());
        let response = Response { status: 200, reason: "OK".into(), headers: vec![], body };
        let rec = Record {
            no: 0,
            t0,
            t1: t0 + 0.6,
            request: ask("GET", "/"),
            response,
            fate: Fate::Answered,
            writes: false,
            beside: None,
        };
        let window = Window::default();
        window.add(rec.t0, rec.t1);
        twin.replay(&[rec], &window).await.unwrap();
        let told: Vec<(&str, &str)> = twin.changed[&0].diffs.iter().map(|d| (d.was.as_str(), d.now.as_str())).collect();
        assert_eq!(told, [("1.0", "1.1")], "a week ago is told by the second as well");
        assert!(twin.again.is_empty(), "that a second turned is nobody's doing");
    }

    /// What a page tells of a cookie that is good for a day and of one that is good for a month: each is settled in a
    /// second of its own, and for how long the second one is good is said last.
    fn cookies(day: u64, month: u64, said: u64, seats: u8) -> String {
        let until =
            |secs: u64| jiff::Timestamp::from_second(secs as i64).unwrap().strftime("%a, %d %b %Y %H:%M:%S GMT");
        let (d, m) = (until(day + 86_400), until(month + 2_592_000));
        let left = month + 2_592_000 - said;
        format!("a=1; expires={d}; path=/\nb=2; expires={m}; Max-Age={left}; path=/\n<p>{seats} seats</p>")
    }

    /// What is held against a twin whose page is `cookies`, all of one second, when the original's was `body`.
    async fn held_against(method: &str, body: String, t0: f64, t1: f64) -> Vec<(String, String)> {
        let (into, clock) = by_the_clock(|now| cookies(now, now, now, 4)).await;
        let mut twin = Twin::new("control", "c".into(), String::new(), into, clock.port(), 0);
        let response = Response { status: 200, reason: "OK".into(), headers: vec![], body: body.into_bytes() };
        let (request, writes) = (ask(method, "/"), method == "POST");
        let rec = Record { no: 0, t0, t1, request, response, fate: Fate::Answered, writes, beside: None };
        let window = Window::default();
        window.add(rec.t0, rec.t1);
        twin.replay(&[rec], &window).await.unwrap();
        twin.changed.get(&0).map_or(vec![], |c| c.diffs.iter().map(|d| (d.was.clone(), d.now.clone())).collect())
    }

    #[tokio::test]
    async fn a_page_in_the_middle_of_which_the_second_turned_is_like_no_page_of_one_second_and_still_right() {
        let s = 1_798_226_086;
        let (t0, t1) = (s as f64 + 0.98, s as f64 + 1.05);
        let nothing: Vec<(String, String)> = vec![];
        assert_eq!(
            held_against("GET", cookies(s, s + 1, s + 1, 4), t0, t1).await,
            nothing,
            "one cookie in each second"
        );
        assert_eq!(
            held_against("GET", cookies(s, s, s + 1, 4), t0, t1).await,
            nothing,
            "a second lost before it was said"
        );
        let told = held_against("GET", cookies(s, s + 1, s + 1, 3), t0, t1).await;
        assert_eq!(told, [("3".to_string(), "4".to_string())], "what is no time is held against it as ever");
    }

    #[tokio::test]
    async fn a_time_that_is_off_is_no_turn_of_a_second_where_none_turned() {
        let s = 1_798_226_086;
        let (t0, t1) = (s as f64 + 0.3, s as f64 + 0.6);
        assert_eq!(held_against("GET", cookies(s, s, s, 4), t0, t1).await.len(), 0);
        assert_eq!(
            held_against("GET", cookies(s, s + 1, s + 1, 4), t0, t1).await.len(),
            1,
            "the cookie of the next second"
        );
        assert_eq!(held_against("GET", cookies(s, s, s + 1, 4), t0, t1).await.len(), 1, "a month that lacks a second");
        // And where one did, a time that neither of the two seconds gives.
        assert_eq!(held_against("GET", cookies(s, s + 3, s + 3, 4), t0, s as f64 + 1.1).await.len(), 1);
    }

    /// One twin was asked in the second before, and the other in the one after. Both are right.
    #[tokio::test]
    async fn two_twins_that_were_asked_in_different_seconds_of_one_request_do_not_differ() {
        let (s, window) = (1_798_226_086, Window::default());
        let at = "127.0.0.1:1".parse().unwrap();
        let twin = Twin::new("candidate", "c".into(), String::new(), at, 1, 0);
        let page = |now: u64, seats: u8| Response::own(200, "OK", &cookies(now, now, now, seats));
        let apart = |mine: &Response, turned: f64| {
            twin.apart(Some("/"), &page(s, 4), &Tokens::new(), mine, &window, turned, &[]).len()
        };
        assert_eq!((apart(&page(s + 1, 4), 1.0), apart(&page(s + 1, 4), 0.0)), (0, 2));
        assert_eq!((apart(&page(s + 1, 3), 1.0), apart(&page(s + 2, 4), 1.0)), (1, 2), "seats, and a second too many");
    }

    #[tokio::test]
    async fn what_is_written_as_the_second_turned_is_asked_once_and_right_all_the_same() {
        let s = 1_798_226_086;
        let (t0, t1) = (s as f64 + 0.98, s as f64 + 1.03);
        let nothing: Vec<(String, String)> = vec![];
        assert_eq!(
            held_against("POST", cookies(s, s + 1, s + 1, 4), t0, t1).await,
            nothing,
            "one cookie in each second"
        );
        assert_eq!(
            held_against("POST", cookies(s, s, s + 1, 4), t0, t1).await,
            nothing,
            "a second lost before it was said"
        );
        assert_eq!(held_against("POST", cookies(s, s, s + 1, 3), t0, t1).await.len(), 1, "the seats are no time");
        assert_eq!(
            held_against("POST", cookies(s, s, s + 1, 4), t0 - 0.5, t1 - 0.5).await.len(),
            1,
            "no second turned"
        );
    }

    #[tokio::test]
    async fn a_clock_that_goes_on_while_a_page_is_asked_again_and_again_is_no_wavering() {
        let (into, clock) = a_week_ago("1.0").await;
        let twin = Twin::new("candidate", "c".into(), String::new(), into, clock.port(), 0);
        twin.clock.set(1_798_226_086.0, true).await.unwrap();
        let goes_on = async {
            tokio::time::sleep(Duration::from_millis(1)).await;
            twin.clock.set(1_798_226_087.0, true).await.unwrap();
        };
        let (question, window) = (ask("GET", "/"), Window::default());
        let (steps, ()) = tokio::join!(twin.wavers(&question, &window), goes_on);
        assert!(steps.iter().all(Vec::is_empty), "{steps:?}");
    }

    #[tokio::test]
    async fn a_page_made_before_the_second_turned_is_no_difference_to_a_machine_that_is_put_back() {
        let (into, clock) = a_week_ago("1.0").await;
        let mut twin = Twin::new("old", "o".into(), String::new(), into, clock.port(), 0).passing_on(false);
        let (t0, body) = (1_798_226_086.95, week_page("1.0", 1_798_226_086).into_bytes());
        let response = Response { status: 200, reason: "OK".into(), headers: vec![], body };
        let request = ask("GET", "/");
        let rec =
            Record { no: 0, t0, t1: t0 + 0.1, request, response, fate: Fate::Answered, writes: false, beside: None };
        assert_eq!(held(t0, t0 + 0.1), 1_798_226_087.0, "most of what is answered in the next second is made there");
        let window = Window::default();
        twin.replay(&[rec], &window).await.unwrap();
        assert!(twin.changed.is_empty(), "{:?}", twin.changed[&0].diffs);
    }

    #[test]
    fn a_second_that_turned_is_not_held_against_a_page_whose_order_changed_as_well() {
        let mut twin = Twin::new("candidate", "c".into(), String::new(), "127.0.0.1:9".parse().unwrap(), 9, 0);
        let page = |body: &str| Response { status: 200, reason: "OK".into(), headers: vec![], body: body.into() };
        let (was, first) = (
            page("<p>2026-12-19T19:08:48Z</p><i>star</i><i>box</i>"),
            page("<p>2026-12-19T19:08:47Z</p><i>box</i><i>star</i>"),
        );
        let (t0, request) = (1_798_226_087.99, ask("GET", "/count"));
        let rec = Record {
            no: 0,
            t0,
            t1: t0 + 0.1,
            request,
            response: was,
            fate: Fate::Answered,
            writes: false,
            beside: None,
        };
        let told = |res: &Response| {
            let out = compare::answers(&rec.response, res, &Window::default());
            let took = Duration::ZERO;
            Told {
                raw: out.diffs.clone(),
                early: 0,
                out,
                names: vec![],
                res: res.clone(),
                lost: false,
                answer: took,
                compare: took,
            }
        };
        let (wrong, right) = (told(&first), told(&rec.response));
        twin.wrong_at_first(&rec, &right, wrong.raw.clone(), wrong.out.diffs, wrong.res);
        let left: Vec<&str> = twin.again[&0].first.iter().flat_map(|d| [d.was.as_str(), d.now.as_str()]).collect();
        assert!(left.iter().any(|w| w.contains("star")), "that another order is looked into: {left:?}");
        assert!(!left.iter().any(|w| w.contains("2026")), "and not the time of day: {left:?}");
    }

    #[tokio::test]
    async fn what_a_page_says_only_once_is_not_missed_when_it_is_asked_again() {
        let clock = clock_helper(Arc::new(AtomicU64::new(0))).await;
        let page = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let into = page.local_addr().unwrap();
        tokio::spawn(async move {
            let mut said = false;
            while let Ok((s, _)) = page.accept().await {
                let (rd, mut wr) = s.into_split();
                let Ok(Some(_)) = Reader::new(rd).request_head().await else { continue };
                let saved = if std::mem::replace(&mut said, true) { "" } else { "<b>saved</b>" };
                let body = format!("<p>{saved}</p><p>shop 1.1</p>");
                let answer = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len());
                let _ = wr.write_all(answer.as_bytes()).await;
            }
        });
        let rec = |no, body: &str| Record {
            no,
            t0: 1_798_226_086.1,
            t1: 1_798_226_086.2,
            request: ask("GET", "/list"),
            response: Response { status: 200, reason: "OK".into(), headers: vec![], body: body.into() },
            fate: Fate::Answered,
            writes: false,
            beside: None,
        };
        let turn = [rec(0, "<p><b>saved</b></p><p>shop 1.0</p>"), rec(1, "<p></p><p>shop 1.0</p>")];
        let mut twin = Twin::new("candidate", "c".into(), String::new(), into, clock.port(), 0).at_once(4);
        twin.replay(&turn, &Window::default()).await.unwrap();
        assert_eq!(twin.changed.len(), 2);
        for c in twin.changed.values() {
            assert_eq!(c.diffs.iter().map(pair).collect::<Vec<_>>(), [("1.0".to_string(), "1.1".to_string())]);
        }
        assert!(twin.again.is_empty() && twin.wavered.is_empty(), "nobody has to look into it");
    }

    #[test]
    fn a_moment_that_only_the_unpatched_twin_told_is_not_held_against_the_patched_one() {
        let addr = "127.0.0.1:9".parse().unwrap();
        let mut twin = Twin::new("candidate", "c".into(), String::new(), addr, 9, 0);
        let told = |body: &str, diffs: &[(&str, &str)]| {
            let mut c = crate::judge::tests::change("/", &[], (200, 200), diffs);
            let response = Response { status: 200, reason: String::new(), headers: vec![], body: body.into() };
            c.response = Some(Arc::new(response));
            c
        };
        // The machine told no news and version 1.0.
        let unpatched = told("<p>news <b>1</b></p><p>shop 1.0</p>", &[("0", "1")]);
        for (body, diffs, left) in [
            ("<p>news <b>0</b></p><p>shop 1.1</p>", vec![("1.0", "1.1")], vec![("1.0", "1.1")]),
            ("<p>news <b>1</b></p><p>shop 1.1</p>", vec![("0", "1"), ("1.0", "1.1")], vec![("1.0", "1.1")]),
            ("<p>news <b>2</b></p><p>shop 1.0</p>", vec![("0", "2")], vec![("1", "2")]),
        ] {
            twin.changed = BTreeMap::from([(4, told(body, &diffs))]);
            twin.forgive(&[(4, unpatched.clone())], &Tokens::new(), &Window::default());
            let is: Vec<(&str, &str)> =
                twin.changed[&4].diffs.iter().map(|d| (d.was.as_str(), d.now.as_str())).collect();
            assert_eq!(is, left, "{body}");
        }
    }

    #[tokio::test]
    async fn an_answer_given_before_the_work_was_done_is_told_from_one_that_stays_different() {
        let clock = clock_helper(Arc::new(AtomicU64::new(0))).await;
        let dir = std::env::temp_dir().join(format!("uchron-twin-test-{}-moment", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let original = slow_books(1, false).await;
        let up = |clock| Upstream::new("moment".into(), String::new(), original, Clock::new(clock, 2));
        let (journal, _) = Journal::open(&dir, "moment", &up(clock).is(), &original.to_string()).unwrap();
        let gate = Arc::new(Gate::new(up(clock), journal, 0, 1 << 20));
        gate.pass(&ask("POST", "/sell")).await;
        assert!(gate.pass(&ask("GET", "/page/300")).await.body.starts_with(b"<p>Sold: <b>0<"), "not in its books yet");
        let tail = Mutex::new(Tail::open(gate.journal_path()).unwrap());
        tail.lock().await.poll().unwrap();
        let window = tail.lock().await.window.clone();
        let mut agreed: Vec<(u64, Change)> = Vec::new();
        for patched in [false, true] {
            let into = slow_books(2, patched).await;
            let mut twin = Twin::new("twin", "twin".into(), String::new(), into, clock.port(), 0);
            twin.catch_up(&tail, 1).await.unwrap();
            tokio::time::sleep(Duration::from_millis(350)).await; // the twin is done before it is asked
            twin.catch_up(&tail, 2).await.unwrap();
            assert_eq!(twin.changed.keys().copied().collect::<Vec<_>>(), [1]);
            let same = twin.ask_both(&up(clock), None, &window, &Sways::default()).await.unwrap();
            assert_eq!((twin.changed.len(), twin.moments), if patched { (1, 0) } else { (0, 1) });
            assert_eq!(
                twin.agreed.iter().map(|a| a["no"].as_u64()).collect::<Vec<_>>(),
                if patched { vec![] } else { vec![Some(1)] }
            );
            if patched {
                twin.forgive(&agreed, &Tokens::new(), &window);
                assert_eq!(twin.changed[&1].diffs[0].was, "1", "the unpatched twin told 1, the patched one 2");
                twin.changed = agreed.iter().cloned().collect();
                twin.forgive(&agreed, &Tokens::new(), &window);
                assert!(twin.changed.is_empty(), "what both twins tell alike is not the patch's doing");
            } else {
                agreed = same;
            }
        }
        let mut writer = Twin::new("twin", "twin".into(), String::new(), original, clock.port(), 0);
        writer.changed.insert(0, crate::judge::tests::change("/sell", &[], (200, 200), &[("a", "b")]));
        assert!(!writer.askable(), "a write is never asked again");
    }

    #[tokio::test]
    async fn another_unpatched_twin_given_time_tells_whether_a_change_is_the_patchs_doing() {
        let clock = clock_helper(Arc::new(AtomicU64::new(0))).await;
        let dir = std::env::temp_dir().join(format!("uchron-twin-test-{}-second", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let original = slow_books(1, false).await;
        let up = Upstream::new("second".into(), String::new(), original, Clock::new(clock, 2));
        let (journal, _) = Journal::open(&dir, "second", &up.is(), &original.to_string()).unwrap();
        let gate = Arc::new(Gate::new(up, journal, 0, 1 << 20));
        gate.pass(&ask("POST", "/sell")).await;
        gate.pass(&ask("GET", "/page/300")).await; // not in its books yet
        let tail = Mutex::new(Tail::open(gate.journal_path()).unwrap());
        tail.lock().await.poll().unwrap();
        for (patched, heard) in [(false, true), (true, false)] {
            let into = slow_books(2, patched).await;
            let mut candidate = Twin::new("candidate", "c".into(), String::new(), into, clock.port(), 0);
            candidate.catch_up(&tail, 1).await.unwrap();
            tokio::time::sleep(Duration::from_millis(350)).await; // this one is done before it is asked
            candidate.catch_up(&tail, 2).await.unwrap();
            let told = BTreeMap::from([(1, candidate.changed.get(&1).cloned())]);
            assert_eq!(told[&1].as_ref().unwrap().diffs[0].now, if patched { "2" } else { "1" });
            let into = slow_books(3, false).await;
            let mut second = Twin::new("second", "s".into(), String::new(), into, clock.port(), 0).hearing(
                Hearing::of(&candidate, told.clone(), &[], tail.lock().await.window.clone(), Sways::default()),
            );
            second.restless.insert((b"Page:".to_vec(), b"#ms".to_vec()), HashSet::from(["/page/#".to_string()])); // as the witness found out
            second.catch_up(&tail, 2).await.unwrap();
            assert_eq!(second.heard().contains(&1), heard, "patched: {patched}");
            candidate.keep_expected(1, &[]);
            assert!(candidate.changed.is_empty());
        }
    }

    #[tokio::test]
    async fn an_application_that_works_on_after_it_answered_is_given_time_after_a_write() {
        let clock = clock_helper(Arc::new(AtomicU64::new(0))).await;
        let dir = std::env::temp_dir().join(format!("uchron-twin-test-{}-breath", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let original = slow_books(1, false).await;
        let (journal, _) = Journal::open(&dir, "breath", "mch", "ip").unwrap();
        // The answers of an original whose visitor read one page at once, and the other after a quarter of a second.
        let from = Upstream::new("breath".into(), String::new(), original, Clock::new(clock, 2));
        let visit = [("/sell", 0.0), ("/page/0", 0.02), ("/page/40", 0.25)];
        for (no, (target, after)) in visit.into_iter().chain(visit).enumerate() {
            let method = if target == "/sell" { "POST" } else { "GET" };
            let (req, at) = (ask(method, target), 1767225600.0 + (no / 3) as f64 + after);
            journal.request(no as u64, Some(at), 0.0, method == "POST", &req, "breath").unwrap();
            let res = gate::forward(from.addr, &req, 1 << 20).await.unwrap();
            journal.answer(no as u64, Some(at + 0.01), 0.0, &res, None);
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
        let tail = Mutex::new(Tail::open(journal.path()).unwrap());
        tail.lock().await.poll().unwrap();
        let into = slow_books(2, false).await;
        let mut twin = Twin::new("twin", "t".into(), String::new(), into, clock.port(), 0).at_once(4);
        twin.restless.insert((b"Page:".to_vec(), b"#ms".to_vec()), HashSet::from(["/page/#".to_string()])); // so that only what comes late differs
        twin.catch_up(&tail, 6).await.unwrap();
        assert_eq!(
            (twin.changed.len(), twin.asked_again),
            (0, 1),
            "asked again after the first write, and not the second"
        );
        assert!(twin.late.seen());
        let twin = twin.sharing(&Arc::default(), 3);
        assert_eq!([2, 3].map(|no| twin.breath(no)), [DEEP_BREATH, BREATH], "in step as far as it was in haste before");
    }

    /// A shop that tells twice on its page how much it sold, or one more than that when it is patched.
    async fn counts_twice(patched: u64) -> SocketAddr {
        let (page, sold) = (TcpListener::bind("127.0.0.1:0").await.unwrap(), Arc::new(AtomicU64::new(0)));
        let addr = page.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((s, _)) = page.accept().await {
                let (rd, mut wr) = s.into_split();
                let mut rd = Reader::new(rd);
                let Ok(Some(head)) = rd.request_head().await else { continue };
                let Ok(req) = rd.request_body(head, 1 << 20).await else { continue };
                let n = patched + if req.method == "POST" { sold.fetch_add(1, SeqCst) } else { sold.load(SeqCst) };
                let answer = String::from_utf8(twice(n, n).encode(false, true)).unwrap();
                let _ = wr.write_all(answer.as_bytes()).await;
            }
        });
        addr
    }

    fn twice(first: u64, then: u64) -> Response {
        let body = format!("<p>sold: <b>{first}</b></p><p>in all: <b>{then}</b></p>").into_bytes();
        Response { status: 200, reason: "OK".into(), headers: vec![], body }
    }

    #[tokio::test]
    async fn a_write_that_took_seconds_may_have_been_done_in_any_of_them() {
        let clock = clock_helper(Arc::new(AtomicU64::new(0))).await;
        let shop = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let into = shop.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((s, _)) = shop.accept().await {
                let (rd, mut wr) = s.into_split();
                let mut rd = Reader::new(rd);
                let Ok(Some(head)) = rd.request_head().await else { continue };
                let _ = rd.request_body(head, 1 << 20).await;
                let _ =
                    wr.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 29\r\n\r\nSun, 27 Dec 2026 19:55:06 GMT").await;
            }
        });
        // It runs out an hour after it was made, and that was between 18:55:06 and 18:55:10.
        let t0 = 1_798_397_706.4;
        for (told, t1, differs) in [("10", t0 + 4.0, false), ("11", t0 + 4.0, true), ("07", t0 + 0.2, true)] {
            let body = format!("Sun, 27 Dec 2026 19:55:{told} GMT").into_bytes();
            let response = Response { status: 200, reason: "OK".into(), headers: vec![], body };
            let request = ask("POST", "/cart");
            let rec = Record { no: 0, t0, t1, request, response, fate: Fate::Answered, writes: true, beside: None };
            let mut twin = Twin::new("control", "c".into(), String::new(), into, clock.port(), 0);
            twin.replay(&[rec], &Window::default()).await.unwrap();
            assert_eq!(!twin.changed.is_empty(), differs, "{told} {:?}", twin.summary());
        }
    }

    #[tokio::test]
    async fn a_page_read_beside_a_write_is_held_against_every_place_it_may_have_had() {
        let clock = clock_helper(Arc::new(AtomicU64::new(0))).await;
        let dir = std::env::temp_dir().join(format!("uchron-twin-test-{}-beside", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (journal, _) = Journal::open(&dir, "beside", "mch", "ip").unwrap();
        // Two are sold. While the second one is, four people look: one sees nothing of it, one sees it, one sees it on
        // half of the page, and one sees what never was.
        let seen = [(0, 0), (1, 1), (1, 1), (2, 2), (1, 2), (1, 9)];
        for (no, _) in seen.iter().enumerate() {
            let (method, at) = (if no < 2 { "POST" } else { "GET" }, 1_798_226_086.1 + no as f64 / 1000.0);
            journal.request(no as u64, Some(at), 0.0, no < 2, &ask(method, &format!("/{no}")), "beside").unwrap();
        }
        for (no, (first, then)) in seen.into_iter().enumerate() {
            let beside = [None, Some((2, 6))].get(no).copied().unwrap_or(Some((1, 2)));
            journal.answer(no as u64, Some(1_798_226_086.2), 0.0, &twice(first, then), beside);
        }
        let (tail, shown) = (Mutex::new(Tail::open(journal.path()).unwrap()), Shown::from(0));
        tail.lock().await.poll().unwrap();
        assert_eq!(tail.lock().await.clean, 6);
        let twin = async |role, patched| {
            let into = counts_twice(patched).await;
            let twin = Twin::new(role, "t".into(), String::new(), into, clock.port(), 0).at_once(4).going_by(&shown);
            let mut twin = if role == "control" { twin.strict() } else { twin };
            twin.catch_up(&tail, 6).await.unwrap();
            twin
        };
        let witness = twin("control", 0).await;
        assert_eq!(witness.changed.keys().copied().collect::<Vec<_>>(), [5], "{}", witness.summary());
        let places = [Place::Behind(1), Place::Behind(2), Place::Between, Place::Between];
        assert_eq!([2, 3, 4, 5].map(|no| shown.place(no)), places.map(Some));
        let patched = twin("candidate", 1).await;
        assert_eq!(patched.changed.keys().copied().collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5], "{}", patched.summary());
        assert_eq!(patched.changed[&3].diffs[0].now, "3", "that it told 2 before the second was sold is no excuse");
        let same = twin("without", 0).await;
        assert!(same.changed.is_empty(), "it tells what the witness tells: {}", same.summary());
    }

    /// Two things change names while somebody looks, and they are shown the page from behind that. Before it the page holds the
    /// same words in another order, and whoever is asked for it there blames no patch that keeps the names as they were.
    #[tokio::test]
    async fn a_page_stood_where_it_was_told_word_for_word_and_not_where_two_names_stand_the_other_way() {
        let clock = clock_helper(Arc::new(AtomicU64::new(0))).await;
        let dir = std::env::temp_dir().join(format!("uchron-twin-test-{}-names", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let list = |changed: bool| {
            let (one, two) = if changed { ("birch", "alder") } else { ("alder", "birch") };
            let body = format!("<li>{one}, by person 0</li><li>{two}, by person 1</li>").into_bytes();
            Response { status: 200, reason: "OK".into(), headers: vec![], body }
        };
        let shop = async |changes: bool| {
            let (door, changed) = (TcpListener::bind("127.0.0.1:0").await.unwrap(), Arc::new(AtomicU64::new(0)));
            let addr = door.local_addr().unwrap();
            tokio::spawn(async move {
                while let Ok((s, _)) = door.accept().await {
                    let (rd, mut wr) = s.into_split();
                    let mut rd = Reader::new(rd);
                    let Ok(Some(head)) = rd.request_head().await else { continue };
                    let Ok(req) = rd.request_body(head, 1 << 20).await else { continue };
                    let told = match req.method == "POST" {
                        true => {
                            Response { body: b"done".to_vec(), ..list(changed.fetch_max(changes.into(), SeqCst) > 9) }
                        }
                        false => list(changed.load(SeqCst) > 0),
                    };
                    let _ = wr.write_all(&told.encode(false, true)).await;
                }
            });
            addr
        };
        let (journal, _) = Journal::open(&dir, "names", "mch", "ip").unwrap();
        for (no, method) in ["POST", "GET"].into_iter().enumerate() {
            let at = 1_798_226_086.1 + no as f64 / 1000.0;
            journal.request(no as u64, Some(at), 0.0, no == 0, &ask(method, &format!("/{no}")), "names").unwrap();
        }
        journal.answer(0, Some(1_798_226_086.2), 0.0, &Response { body: b"done".to_vec(), ..list(false) }, None);
        journal.answer(1, Some(1_798_226_086.2), 0.0, &list(true), Some((0, 1)));
        let (tail, shown) = (Mutex::new(Tail::open(journal.path()).unwrap()), Shown::from(0));
        tail.lock().await.poll().unwrap();
        let twin = async |role, changes| {
            let twin =
                Twin::new(role, "t".into(), String::new(), shop(changes).await, clock.port(), 0).going_by(&shown);
            let mut twin = if role == "control" { twin.strict() } else { twin };
            twin.catch_up(&tail, 2).await.unwrap();
            twin.changed.keys().copied().collect::<Vec<_>>()
        };
        assert!(twin("control", true).await.is_empty());
        assert_eq!(
            shown.place(1),
            Some(Place::Behind(1)),
            "behind the write, where the page is the one that was shown"
        );
        assert_eq!(twin("candidate", false).await, [1], "it kept the names as they were");
        assert!(twin("without", true).await.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn no_replay_stops_where_somebody_read_across() {
        let clock = clock_helper(Arc::new(AtomicU64::new(0))).await;
        let dir = std::env::temp_dir().join(format!("uchron-twin-test-{}-across", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (journal, _) = Journal::open(&dir, "across", "mch", "ip").unwrap();
        for (no, method) in ["POST", "GET", "POST"].into_iter().enumerate() {
            let at = 1_798_226_086.1 + no as f64 / 1000.0;
            journal.request(no as u64, Some(at), 0.0, no != 1, &ask(method, &format!("/{no}")), "across").unwrap();
        }
        let answer = |no, sold, beside| journal.answer(no, Some(1_798_226_086.2), 0.0, &twice(sold, sold), beside);
        // Somebody looks while the second one is sold, and is answered first.
        answer(0, 0, None);
        answer(1, 1, Some((1, 3)));
        let (tail, shown) = (Mutex::new(Tail::open(journal.path()).unwrap()), Shown::from(0));
        tail.lock().await.poll().unwrap();
        let twin = async |role| {
            Twin::new(role, "t".into(), String::new(), counts_twice(0).await, clock.port(), 0).going_by(&shown)
        };
        let (mut witness, mut other) = (twin("control").await.strict(), twin("without").await);
        for (whole, comes) in [(1, true), (3, false)] {
            let clean = tail.lock().await.clean;
            assert_eq!(clean, whole);
            for twin in [&mut witness, &mut other] {
                let went = tokio::time::timeout(Duration::from_secs(5), twin.catch_up(&tail, clean)).await;
                went.expect("it waits for what nobody will tell it").unwrap();
                assert!(twin.next == whole && twin.changed.is_empty(), "{}", twin.summary());
            }
            if comes {
                answer(2, 1, None);
                tail.lock().await.poll().unwrap();
            }
        }
    }

    #[tokio::test]
    async fn a_twin_reads_answers_as_large_as_the_gate_lets_through() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let _ = tokio::io::AsyncReadExt::read(&mut s, &mut [0; 2048]).await;
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 70000\r\n\r\n").await;
                let _ = s.write_all(&[b'x'; 70_000]).await;
            }
        });
        let twin = || Twin::new("control", "t".into(), String::new(), addr, 9, 0);
        let (target, headers) = ("/film".to_string(), vec![("Host".to_string(), b"t".to_vec())]);
        let film = Request { method: "GET".into(), target, version: 1, headers, body: Vec::new(), framed: false };
        assert_eq!(twin().reading(70_000).send(&film).await.body.len(), 70_000);
        assert_eq!(twin().reading(69_999).send(&film).await.status, 502);
    }

    #[tokio::test]
    async fn requests_nobody_answered_do_not_spoil_the_journal() {
        let clock = clock_helper(Arc::new(AtomicU64::new(0))).await;
        let (gate, _) = sold_through_a_gate("outage", clock).await;
        let up = |addr| Arc::new(Upstream::new("outage".into(), String::new(), addr, Clock::new(clock, 2)));
        let nobody = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap(); // closed again at once
        let shop = gate.set_upstream(up(nobody));
        assert_eq!(gate.pass(&ask("POST", "/add")).await.status, 502);
        gate.set_upstream(up(rude_server().await));
        assert_eq!(gate.pass(&ask("GET", "/n")).await.status, 502);
        gate.set_upstream(shop);
        assert_eq!(gate.pass(&ask("GET", "/n")).await.body, b"sold 2");
        let tail = Mutex::new(Tail::open(gate.journal_path()).unwrap());
        tail.lock().await.poll().unwrap();
        assert_eq!(tail.lock().await.complete, 8);
        let mut twin = Twin::new("twin", "twin".into(), String::new(), self::shop(2, false).await, clock.port(), 0);
        twin.catch_up(&tail, 8).await.unwrap();
        assert_eq!((twin.next, twin.replayed, twin.unknown, twin.never, twin.changed.len()), (8, 7, 1, 1, 0));
    }

    #[tokio::test]
    async fn a_write_that_never_reached_the_machine_is_told_by_what_came_after_it() {
        let clock = clock_helper(Arc::new(AtomicU64::new(0))).await;
        let (gate, _) = sold_through_a_gate("cut-off", clock).await;
        let up = |addr| Arc::new(Upstream::new("cut-off".into(), String::new(), addr, Clock::new(clock, 2)));
        let shop = gate.set_upstream(up(rude_server().await)); // takes the request and hangs up
        assert_eq!(gate.pass(&ask("POST", "/add")).await.status, 502);
        gate.set_upstream(shop);
        assert_eq!(gate.pass(&ask("GET", "/n")).await.body, b"sold 2");
        let tail = Mutex::new(Tail::open(gate.journal_path()).unwrap());
        tail.lock().await.poll().unwrap();
        let open = tail.lock().await.doubtful(0, 100);
        assert_eq!(open.len(), 1);
        let whole = tail.lock().await.complete;
        let twin = async |left: &[u64]| {
            let into = self::shop(2, false).await;
            let mut twin = Twin::new("twin", "twin".into(), String::new(), into, clock.port(), 0)
                .leaving_out(&Arc::new(left.iter().copied().collect()));
            twin.catch_up(&tail, whole).await.unwrap();
            (twin.changed.into_keys().collect::<Vec<_>>(), twin.never)
        };
        assert_eq!(twin(&[]).await, (vec![open[0] + 1], 0), "it sold what the shop never did");
        assert_eq!(twin(&open).await, (vec![], 1));
    }

    #[tokio::test]
    async fn side_by_side_finds_the_same_change_as_one_at_a_time() {
        let clock = clock_helper(Arc::new(AtomicU64::new(0))).await;
        let (gate, _) = sold_through_a_gate("side-patched", clock).await;
        let tail = Mutex::new(Tail::open(gate.journal_path()).unwrap());
        tail.lock().await.poll().unwrap();
        let into = shop(3, true).await;
        let mut twin = Twin::new("twin", "twin".into(), String::new(), into, clock.port(), 0).at_once(4);
        twin.catch_up(&tail, 5).await.unwrap();
        assert_eq!(twin.changed.keys().copied().collect::<Vec<u64>>(), vec![2]);
    }

    #[test]
    fn a_late_value_is_known_though_unrelated_words_changed_places_before_it() {
        let page = |icons: &str, middle: &str| {
            Response::own(200, "OK", &format!("<h1>shop 1.0</h1><p>{icons}</p><ul><li>{middle}</li></ul>"))
        };
        let (normal, flipped) =
            ("<i class=star>* 3</i><i class=box># 12</i>", "<i class=box># 12</i><i class=star>* 3</i>");
        let diff = |a: &Response, b: &Response| compare::answers(a, b, &Window::default()).diffs;
        for (name, said) in [
            ("flipped_right_before_change", vec![page(normal, "0 new"), page(flipped, "0 new"), page(normal, "5 new")]),
            (
                "flipped_on_both_sides_of_change",
                vec![page(normal, "0 new"), page(flipped, "0 new"), page(flipped, "5 new"), page(normal, "5 new")],
            ),
        ] {
            let shown = Shown::from(0);
            let mut second =
                Twin::new("second", "s".into(), String::new(), "127.0.0.1:9".parse().unwrap(), 9, 0).going_by(&shown);
            second.hearing.said.push((37, "/news".into(), page(normal, "5 new"), 0.0, said));
            second.heard();
            let late_diff = diff(&page(normal, "5 new"), &page(normal, "4 new"));
            assert_eq!(late_diff.len(), 1);
            assert!(second.momentary(&late_diff[0]), "{name}: missed {:?}", late_diff[0].habit);
            // A different label, unit, or status must stay unknown.
            let other_label =
                diff(&Response::own(200, "OK", "<p>sold 5 new</p>"), &Response::own(200, "OK", "<p>sold 4 new</p>"));
            let other_unit = diff(&page(normal, "5 things"), &page(normal, "4 things"));
            let other_status =
                compare::answers(&Response::own(200, "OK", "ok"), &Response::own(500, "No", "no"), &Window::default())
                    .diffs;
            assert!(!second.momentary(&other_label[0]), "{name}: excused another label");
            assert!(!second.momentary(&other_unit[0]), "{name}: excused another unit");
            assert!(!second.momentary(&other_status[0]), "{name}: excused a status change");
            // Nor do the words that changed places become numbers that come late.
            for (was, now) in [("* 3", "* 4"), ("# 12", "# 13"), ("shop 1.0", "shop 1.1")] {
                for icons in [normal, flipped] {
                    let was_page = page(icons, "5 new");
                    let mut now_page = was_page.clone();
                    now_page.body = String::from_utf8(was_page.body.clone()).unwrap().replace(was, now).into_bytes();
                    for d in diff(&was_page, &now_page) {
                        assert!(!second.momentary(&d), "{name}: excused {was} to {now}: {:?}", d.habit);
                    }
                }
            }
        }
    }

    /// Pages of small numbers behind signs, words or numbers that change places, and numbers that come late: one, two together, or one
    /// of those that change places. Only these may pass for late. They are known on most pages.
    #[test]
    fn no_other_number_passes_for_a_late_one_where_words_changed_places() {
        let mut dice = 0x9e37_79b9_7f4a_7c15u64;
        let mut roll = move |sides: u64| {
            dice ^= dice << 13;
            dice ^= dice >> 7;
            dice ^= dice << 17;
            (dice >> 20) % sides
        };
        for (kind, least) in [
            ("one", 65),
            ("beside words", 65),
            ("two", 65),
            ("two that follow", 65),
            ("a sign's", 40),
            ("numbered", 65),
            ("in front of words", 65),
        ] {
            let (mut pages, mut known) = (0, 0);
            for _ in 0..600 {
                let most = [5, 12][roll(2) as usize];
                let values: Vec<u64> = (0..2 + roll(3)).map(|_| roll(most)).collect();
                let (late, right) = (roll(most), roll(most));
                let (late, right) = if kind == "two that follow" { (late, late + 1) } else { (late, right) };
                let (late_all, right_all) =
                    if kind == "two" { (roll(most), roll(most)) } else { (late + 1, right + 1) };
                if late == right || late_all == right_all {
                    continue;
                }
                let page = |order: &[usize], values: &[u64], is_late: bool| {
                    let (news, all) = if is_late { (late, late_all) } else { (right, right_all) };
                    let icon = |i: &usize| {
                        let signs = if kind == "beside words" {
                            ["stars", "boxes", "carts", "likes", "mails"]
                        } else {
                            ["*", "#", "+", "@", "!"]
                        };
                        let n = values.get(*i).unwrap_or(&news);
                        match kind {
                            "numbered" => format!("<i>{}: {n} new</i>", 1042 + 7 * i),
                            "in front of words" => format!("<i><b>{n}</b> new for {}</i>", 1042 + 7 * i),
                            _ => format!("<i>{} {n}</i>", signs[*i]),
                        }
                    };
                    let below = match kind {
                        "one" | "beside words" => format!("<li>{news} new</li>"),
                        "numbered" | "in front of words" => format!("<li>now {news} new</li>"),
                        "a sign's" => String::new(),
                        _ => format!("<li>{news} new</li><li>{all} in all</li>"),
                    };
                    let icons: String = order.iter().map(icon).collect();
                    Response::own(200, "OK", &format!("<h1>shop</h1><p>{icons}</p><ul>{below}</ul>"))
                };
                let plain: Vec<usize> = (0..values.len() + usize::from(kind == "a sign's")).collect();
                let (mut order, steps) = (plain.clone(), 3 + roll(3));
                let (turns, mut said) = (1 + roll(steps - 1), Vec::new());
                for step in 0..steps {
                    if step > 0 && roll(2) == 0 {
                        order.swap(roll(plain.len() as u64) as usize, roll(plain.len() as u64) as usize);
                    }
                    said.push(page(&order, &values, step < turns));
                }
                let shown = Shown::from(0);
                let mut second = Twin::new("second", "s".into(), String::new(), "127.0.0.1:9".parse().unwrap(), 9, 0)
                    .going_by(&shown);
                second.hearing.said.push((37, "/news".into(), Response::own(200, "OK", "another"), 0.0, said));
                second.heard();
                let good = page(&plain, &values, false);
                let excused = |now: &Response| {
                    let diffs = compare::answers(&good, now, &Window::default()).diffs;
                    !diffs.is_empty() && diffs.iter().all(|d| second.momentary(d))
                };
                pages += 1;
                known += u32::from(excused(&page(&plain, &values, true)));
                for i in 0..values.len() {
                    for wrong in [values[i] + 1, values[i] + 7, 0] {
                        let mut other = values.clone();
                        other[i] = wrong;
                        let bad = page(&plain, &other, false);
                        assert!(!excused(&bad), "{kind}: {values:?} with {wrong} at {i}, {late} to {right}");
                    }
                }
            }
            assert!(known * 100 >= pages * least, "{kind}: {known} of {pages}");
        }
    }
}
