//! Histories drawn by lot, and an answer key worked out without uchron.
//!
//! Dice decide who does what in a small shop, when an intruder comes, and which patch is tried. The shop is as awkward
//! as real ones: session codes, form codes, page times, a number and icons drawn anew for every answer, times of day,
//! account codes that somebody can change, receipts made of the second and of the receipt before, as a commit's hash is,
//! and news that are only there a moment after the answer. Its visitors do not wait for each other: people read while
//! somebody else writes, and some of them see a page half as it was before that and half as it was after.
//!
//! The key comes from the same shop's rules with none of that and no network: which answers the patch gets wrong, and so
//! whether it may go in. It is told in which order the shop did its work, and uchron is not. Uchron has to come to the
//! same, through a gate, a journal, three twins and the judge. Only virtax is left out.
//!
//! `UCHRON_HISTORIES=500 cargo test --release chance -- --nocapture` plays five hundred, from the one that
//! `UCHRON_FIRST` names, and `UCHRON_HISTORY=17` one again.

use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};

use crate::{
    clock::Clock,
    http1::{Reader, Request, Response},
    journal::Journal,
    record::Tail,
};
use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex as Slot, atomic::AtomicBool},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
};

const KEY: &str = "warehouse-7";
/// A line of a page that the server sends as a header.
const FRAME: &str = "X-Frame-Options: DENY";
/// How a line begins that leads to a thing, by the code the server drew for it.
const LEADS: &str = "leads to ";
/// How a line begins that tells the receipt of a thing.
const RECEIPT: &str = "receipt of ";
/// How long an answer is under way from a crowded server, when a second turns behind the work.
const CROWDED: Duration = Duration::from_millis(30);
/// How long a held clock runs on before it is set back, as `uchron-clock` does it.
const KEPT: f64 = 0.04;
/// How long a patched shop takes to start again, behind a web server that is there already.
const STARTS: Duration = Duration::from_millis(150);
/// How long after an answer the news of it are there, and how long a visitor takes at least to look for them.
const LATE: Duration = Duration::from_millis(40);
const THINKS: Duration = Duration::from_millis(110);
/// How long one of the patches takes to count a new thing.
const LAG: Duration = Duration::from_millis(120);

/// Histories in which uchron and the key once disagreed: a page led to another thing of the same name, the witness showed
/// a rare order in none of 64 answers, and nobody asked for the page that would have told of the intruder's work. In the
/// others a page that is always of the time before was right for whoever asked, a rare order stood in the answer to a
/// login, and a read was replayed before the write that it had come after. In 8715 a page may show the intruder's work or
/// that of somebody who did the same after them, and in 12723 one that was read in two halves looked like another order.
/// In 8829 a rare order was taken for two halves, in 22142 two things had one code, and in 19438 and 23584 a bad patch
/// may or may not be seen by the answers, as in 28341. News that a page told were held against it later than they came in
/// 25305, and in 28214 a page that the intruder still read had another order, and passed for one they were refused.
/// In 39943 the key forgot who had no slip, and in 47791 people only sent something for so long that uchron gave up. In
/// 55989 and 56640 a second turned before a kind of page was asked for, whose code two copies of the shop drew alike.
/// In 83068 the history without the attack told a page in a rare order, and the witness was not asked for that long enough.
/// In 100595 both copies drew one form's code alike in one replay, and another's in the next. In 149242 only answers to
/// writes told a rare order, and every page happened to be told as the machine told it.
/// In 174278 there were 12 news, and 3 a moment before, and the icons tell a 3 and a 12, too. In 210550 a patch that
/// tells the front page of the time before went in: one that was read in two halves reads as a whole one from behind the
/// write, the twins ask for it there, and from there on every page of the time before is the right one.
/// In 409 a page was read beside a write right before a second turned, and the clock of one twin ran on into the next.
/// In 223849 two things changed names while a page was read, and it was taken to stand before that, in another order.
const ONCE_WRONG: [u64; 28] = [
    409, 615, 830, 1758, 2888, 7223, 8715, 8829, 9411, 10964, 12723, 19438, 22142, 23584, 25305, 28214, 28341, 39943,
    47791, 55989, 56640, 83068, 100595, 121399, 149242, 174278, 210550, 223849,
];

struct Dice(u64);

impl Dice {
    fn of(seed: u64) -> Self {
        let mut d = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        (0..8).for_each(|_| _ = d.roll(2));
        d
    }

    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % sides
    }

    fn code(&mut self, length: usize) -> String {
        (0..length).map(|_| b"abcdefghijklmnopqrstuvwxyz0123456789"[self.roll(36)] as char).collect()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Patch {
    Nothing,
    Right,
    /// Changes only the version on every page, which somebody expects.
    Repaints,
    /// Closes one of the two holes.
    Half,
    /// Says no, and does it all the same.
    Pretends,
    /// Takes the page away, from the scanner too.
    Deletes,
    /// The rest close the hole and get something else wrong: this kind of page fails,
    Breaks(&'static str),
    /// the count is one too high,
    Miscounts,
    /// or any number at all,
    Rolls,
    /// the number of an invoice is that of the next,
    Misnumbers,
    /// a page leads to another thing than its own,
    Mixes,
    /// or tells a receipt that is none,
    Misprints,
    /// the newest thing is missing on the front page,
    Forgets,
    /// every page tells another version, which somebody expects, or nobody,
    Renames,
    /// one answer in three is an error,
    Wavers,
    /// two at a time are one too many,
    Jams,
    /// a new thing is counted only a while after the answer,
    Lags,
    /// the front page lacks a header,
    Drops,
    /// or is that of the time before, until it is asked for again,
    Stale,
    /// or the front page has lost its order.
    Shuffles,
}

const PATCHES: [Patch; 23] = [
    Patch::Nothing,
    Patch::Right,
    Patch::Right,
    Patch::Repaints,
    Patch::Half,
    Patch::Pretends,
    Patch::Deletes,
    Patch::Breaks("/thing/"),
    Patch::Breaks("/news"),
    Patch::Miscounts,
    Patch::Rolls,
    Patch::Misnumbers,
    Patch::Mixes,
    Patch::Misprints,
    Patch::Forgets,
    Patch::Renames,
    Patch::Renames,
    Patch::Wavers,
    Patch::Jams,
    Patch::Lags,
    Patch::Drops,
    Patch::Stale,
    Patch::Shuffles,
];

#[derive(Clone, Debug)]
enum Act {
    LogIn,
    Front,
    Thing(usize),
    Count,
    News,
    Add(String),
    Rename(usize, String),
    /// The page nobody locked: with a key, by the scanner, or without, by the intruder.
    Old(usize, String, bool),
    /// Another such page, which tells everything to whoever asks. Only the intruder does.
    Peek,
}

impl Act {
    fn of_the_attack(&self) -> bool {
        matches!(self, Act::Old(_, _, false) | Act::Peek)
    }

    fn reads(&self) -> bool {
        matches!(self, Act::Front | Act::Thing(_) | Act::Count | Act::News | Act::Peek)
    }
}

/// The shop's rules, and nothing else: what is there, and what a page says about it.
#[derive(Default, Clone)]
struct Things {
    all: Vec<(String, usize)>,
    /// The front page as it was asked for last, for a patch that goes by that.
    last: Option<Vec<String>>,
}

impl Things {
    /// The status and the lines of a page. `seen` of the things are old enough to be in the news.
    fn turn(&mut self, who: usize, act: &Act, patch: Patch, seen: usize) -> Page {
        let all = &mut self.all;
        let receipt = |n: usize| format!("{RECEIPT}{n}{}", if patch == Patch::Misprints { "!" } else { "" });
        let closed = !matches!(patch, Patch::Nothing | Patch::Repaints);
        let broken = |page| patch == Patch::Breaks(page);
        match act {
            Act::LogIn => (200, vec![format!("welcome, person {who}")]),
            Act::Front => {
                let shown = if patch == Patch::Forgets { all.len().saturating_sub(1) } else { all.len() };
                let frame = (patch != Patch::Drops).then(|| FRAME.to_string());
                let things = all[..shown].iter().map(|(title, by)| format!("{title}, by person {by}"));
                let page: Vec<String> = frame.into_iter().chain(things).collect();
                let last = self.last.replace(page.clone());
                (200, last.filter(|_| patch == Patch::Stale).unwrap_or(page))
            }
            Act::Thing(_) if broken("/thing/") => (500, vec!["something went wrong".into()]),
            Act::Thing(n) => match all.get(*n) {
                Some((title, by)) => {
                    let invoice = n + usize::from(patch == Patch::Misnumbers);
                    let to = if patch == Patch::Mixes { (n + 1) % all.len() } else { *n };
                    let invoice = format!("invoice RE2026-{invoice:010}");
                    (200, vec![format!("{title}, by person {by}"), invoice, format!("{LEADS}{to}"), receipt(*n)])
                }
                None => (404, vec!["no such thing".into()]),
            },
            Act::Count if patch == Patch::Rolls => (200, vec!["any things".into()]),
            Act::Count => (200, vec![format!("{} things", all.len() + usize::from(patch == Patch::Miscounts))]),
            Act::News if broken("/news") => (500, vec!["something went wrong".into()]),
            Act::News => (200, vec![format!("{} new", all[..seen].iter().filter(|(_, by)| *by != who).count())]),
            Act::Add(title) => {
                all.push((title.clone(), who));
                let n = all.len() - 1;
                (200, vec![format!("added thing {n}"), format!("{LEADS}{n}"), receipt(n)])
            }
            Act::Rename(n, title) | Act::Old(n, title, _) if *n < all.len() => {
                let old = matches!(act, Act::Old(..));
                let stranger = matches!(act, Act::Old(_, _, false));
                let refused = match patch {
                    Patch::Deletes if old => Some((404, true)),
                    Patch::Pretends if stranger => Some((403, false)),
                    _ if stranger && closed => Some((403, true)),
                    _ => None,
                };
                if !matches!(refused, Some((_, true))) {
                    all[*n].0 = title.clone();
                }
                refused.map_or((200, vec!["renamed".into()]), |(status, _)| (status, vec!["no".into()]))
            }
            Act::Peek if patch == Patch::Deletes => (404, vec!["no".into()]),
            Act::Peek if closed && patch != Patch::Half => (403, vec!["no".into()]),
            Act::Peek => (200, all.iter().map(|(title, by)| format!("{title} of {by}")).collect()),
            _ => (404, vec!["no such thing".into()]),
        }
    }
}

type Page = (u16, Vec<String>);
/// What one request is answered: a page, or two when it was read half before a write and half behind it.
type Pages = Vec<Page>;

/// What every request is answered when the attack does or does not come, without anything that is drawn anew, and when
/// the shop does them in this order. Somebody whose last page failed, and had not failed in `was`, has no slip to send
/// the next form with. A page leads to a thing by who made it: another thing may have its number, title and owner.
fn played(
    acts: &[(usize, Act)],
    order: &[usize],
    patch: Patch,
    attack: bool,
    was: Option<&[Pages]>,
) -> (Vec<Pages>, Things) {
    let (mut things, mut without_slip) = (Things::default(), HashSet::new());
    let (mut pages, mut made) = (vec![Vec::new(); acts.len()], Vec::new());
    for &i in order {
        let (who, act) = &acts[i];
        if !attack && act.of_the_attack() {
            continue;
        }
        let seen = things.all.len();
        let mut page = match act {
            Act::Add(_) | Act::Rename(..) if without_slip.contains(who) => (403, vec!["who are you?".to_string()]),
            _ => things.turn(*who, act, patch, seen),
        };
        if things.all.len() > seen {
            made.push(i);
        }
        for line in &mut page.1 {
            for kind in [LEADS, RECEIPT] {
                if let Some(n) = line.strip_prefix(kind).and_then(|n| n.parse::<usize>().ok()) {
                    *line = format!("{kind}the thing of act {}", made[n]);
                }
            }
        }
        if was.is_some_and(|was| was[i].first().is_none_or(|was: &Page| was.0 != page.0)) {
            without_slip.insert(*who);
        } else {
            without_slip.remove(who);
        }
        pages[i].push(page);
    }
    (pages, things)
}

/// The page that somebody was shown, though it was read in two halves.
fn shown(read: &Pages) -> Page {
    let (first, last) = (&read[0], &read[read.len() - 1]);
    let half = 1 + first.1.len() / 2;
    (last.0, first.1.iter().take(half).chain(last.1.iter().skip(half)).cloned().collect())
}

/// A machine's clock: it runs, or is held, and set back to where it is held again and again.
#[derive(Default)]
struct Wall(Slot<Option<(f64, Instant)>>);

impl Wall {
    fn now(&self) -> f64 {
        let held = *self.0.lock().unwrap();
        held.map_or_else(gate::now, |(secs, since)| secs + since.elapsed().as_secs_f64() % KEPT)
    }

    async fn helper(self: Arc<Self>) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((s, _)) = listener.accept().await {
                let wall = self.clone();
                tokio::spawn(async move {
                    let (rd, mut wr) = s.into_split();
                    let mut lines = BufReader::new(rd).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        let answer = match line.split_once(' ') {
                            Some(("T", secs)) => {
                                *wall.0.lock().unwrap() = secs.parse().ok().map(|secs| (secs, Instant::now()));
                                "ok\n".to_string()
                            }
                            _ => format!("{:.6}\n", wall.now()),
                        };
                        let _ = wr.write_all(answer.as_bytes()).await;
                    }
                });
            }
        });
        addr
    }
}

/// A code of 40 signs that is always the same for the same.
fn hash(of: impl std::hash::Hash) -> String {
    let part = |n: u8| {
        let mut hasher = std::hash::DefaultHasher::new();
        std::hash::Hash::hash(&(n, &of), &mut hasher);
        std::hash::Hasher::finish(&hasher)
    };
    format!("{:016x}{:016x}{:08x}", part(0), part(1), part(2) as u32)
}

/// The shop as a server, with everything that makes two of them answer differently.
struct Shop {
    things: Things,
    added: Vec<(Instant, i64)>,
    /// What each thing is called in links.
    codes: Vec<String>,
    receipts: Vec<String>,
    began: Instant,
    sessions: HashMap<String, usize>,
    slips: HashSet<String>,
    dice: Dice,
    patch: Patch,
    wall: Arc<Wall>,
    inside: usize,
    /// What there was when somebody began to read the front page.
    begun: Option<Things>,
    /// What it did, one after the other, in the shop that visitors go to. That one takes its time for everything.
    did: Option<Did>,
}

/// What the shop did, and whether the answer to the next new thing takes its time.
#[derive(Clone, Default)]
struct Did {
    all: Arc<Slot<Vec<String>>>,
    crowded: Arc<AtomicBool>,
}

impl Did {
    fn push(&self, one: String) {
        self.all.lock().unwrap().push(one);
    }
}

/// How the second half of a page is written down that was read in two.
const THEN: &str = "then ";

/// A request by which it is known again. Nobody asks for two things at a time, so the first of two alike came first.
fn known_by(req: &Request) -> String {
    let named = |name: &str| req.headers.iter().find(|(k, _)| k == name).map(|(_, v)| String::from_utf8_lossy(v));
    let who = [named("Cookie"), named("X-Key"), named("X-Guest")];
    format!("{who:?} {} {} {}", req.method, req.target, String::from_utf8_lossy(&req.body))
}

impl Shop {
    /// Opens one: where it answers, and its clock.
    async fn open(seed: u64, patch: Patch, did: Option<Did>) -> (SocketAddr, SocketAddr, Arc<Slot<Shop>>) {
        let (wall, listener) = (Arc::new(Wall::default()), TcpListener::bind("127.0.0.1:0").await.unwrap());
        let (addr, clock) = (listener.local_addr().unwrap(), wall.clone().helper().await);
        let shop = Arc::new(Slot::new(Shop {
            things: Things::default(),
            added: Vec::new(),
            codes: Vec::new(),
            receipts: Vec::new(),
            began: Instant::now(),
            sessions: HashMap::new(),
            slips: HashSet::new(),
            dice: Dice::of(seed),
            patch,
            wall,
            inside: 0,
            begun: None,
            did,
        }));
        let inside = shop.clone();
        tokio::spawn(async move {
            while let Ok((s, _)) = listener.accept().await {
                tokio::spawn(Self::serve(s, inside.clone()));
            }
        });
        (addr, clock, shop)
    }

    async fn serve(s: TcpStream, shop: Arc<Slot<Shop>>) {
        let (rd, mut wr) = s.into_split();
        let mut rd = Reader::new(rd);
        let Ok(Some(head)) = rd.request_head().await else { return };
        let Ok(req) = rd.request_body(head, 1 << 20).await else { return };
        let jams = shop.lock().unwrap().patch == Patch::Jams;
        if jams {
            shop.lock().unwrap().inside += 1;
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let busy = {
            let mut shop = shop.lock().unwrap();
            if shop.did.is_some() { shop.dice.roll(10) as u64 } else { 0 }
        };
        tokio::time::sleep(Duration::from_millis(busy)).await;
        let begun = {
            let mut shop = shop.lock().unwrap();
            let halves = shop.did.is_some() && req.method == "GET" && req.target == "/" && shop.dice.roll(2) == 0;
            halves.then(|| {
                shop.did.iter().for_each(|did| did.push(known_by(&req)));
                (shop.things.clone(), 1 + shop.dice.roll(12) as u64)
            })
        };
        if let Some((_, pause)) = &begun {
            tokio::time::sleep(Duration::from_millis(*pause)).await;
        }
        let answer = {
            let mut shop = shop.lock().unwrap();
            if let Some(did) = &shop.did {
                let half = if begun.is_some() { THEN } else { "" };
                did.push(format!("{half}{}", known_by(&req)));
            }
            shop.begun = begun.map(|(things, _)| things);
            let alone = shop.inside < 2;
            shop.inside = shop.inside.saturating_sub(1);
            match alone && (shop.patch == Patch::Nothing || shop.began.elapsed() >= STARTS) {
                true => shop.answer(&req),
                false => Response { status: 503, reason: "No".into(), headers: vec![], body: b"too many".to_vec() },
            }
        };
        let crowded = shop.lock().unwrap().did.as_ref().map(|did| did.crowded.clone());
        if req.target == "/add" && crowded.is_some_and(|c| c.swap(false, SeqCst)) {
            tokio::time::sleep(CROWDED).await;
        }
        let _ = wr.write_all(&answer.encode(false, true)).await;
    }

    fn answer(&mut self, req: &Request) -> Response {
        let header = |name: &str| {
            let found = req.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name));
            found.map(|(_, v)| String::from_utf8_lossy(v).into_owned()).unwrap_or_default()
        };
        let body = String::from_utf8_lossy(&req.body).into_owned();
        let field = |name: &str| {
            let found = body.split('&').filter_map(|f| f.split_once('=')).find(|(k, _)| *k == name);
            found.map(|(_, v)| v.to_string()).unwrap_or_default()
        };
        let path = req.target.as_str();
        let who = self.sessions.get(header("cookie").trim_start_matches("sid=")).copied();
        let number = |s: &str| s.parse().unwrap_or(usize::MAX);
        let act = match (req.method.as_str(), path.trim_matches(|c: char| c.is_ascii_digit())) {
            ("POST", "/login") => Some(Act::LogIn),
            ("POST", "/old/rename") => Some(Act::Old(number(&field("id")), field("title"), header("x-key") == KEY)),
            ("GET", "/old/all") => Some(Act::Peek),
            (_, _) if who.is_none() => None,
            ("POST", _) if !self.slips.contains(&field("slip")) => None,
            ("POST", "/add") => Some(Act::Add(field("title"))),
            ("POST", "/rename/") => Some(Act::Rename(number(&path[8..]), field("title"))),
            ("GET", "/") => Some(Act::Front),
            ("GET", "/count") => Some(Act::Count),
            ("GET", "/news") => Some(Act::News),
            ("GET", "/thing/") => Some(Act::Thing(number(&path[7..]))),
            _ => None,
        };
        let act_is_front = matches!(act, Some(Act::Front));
        let mut headers = vec![("Content-Type".to_string(), b"text/html".to_vec())];
        let who = if matches!(act, Some(Act::LogIn)) { number(&field("user")) } else { who.unwrap_or(9) };
        let (status, mut lines) = match &act {
            Some(act) => {
                let seen = self.added.iter().take_while(|(at, _)| at.elapsed() >= LATE).count();
                self.things.turn(who, act, self.patch, seen)
            }
            None => (403, vec!["who are you?".to_string()]),
        };
        if let Some((mut begun, act)) = self.begun.take().zip(act.as_ref()) {
            let (_, first) = begun.turn(who, act, self.patch, 0);
            let half = 1 + first.len() / 2;
            lines = first.into_iter().take(half).chain(lines.into_iter().skip(half)).collect();
        }
        match act {
            Some(Act::LogIn) => {
                // As a framework in PHP does it: in base 64, some of its signs written as three, and good for an hour.
                let drawn: Vec<u8> = (0..23).map(|_| self.dice.roll(256) as u8).collect();
                let sid = STANDARD.encode(drawn).replace('+', "%2B").replace('/', "%2F").replace('=', "%3D");
                let until = jiff::Timestamp::from_second(self.wall.now() as i64 + 3600).unwrap();
                let until = until.strftime("%a, %d %b %Y %H:%M:%S GMT");
                headers.push(("Set-Cookie".into(), format!("sid={sid}; expires={until}; path=/").into_bytes()));
                self.sessions.insert(sid, who);
            }
            Some(Act::Add(_)) => {
                self.added.push((Instant::now(), self.wall.now() as i64));
                let code = self.dice.code(24);
                self.codes.push(code);
                let made_of = (self.receipts.last(), self.wall.now() as i64, field("title"));
                self.receipts.push(hash(made_of));
            }
            Some(Act::Count) if status == 200 => {
                let week = jiff::Timestamp::from_second(self.wall.now() as i64 - 7 * 86400).unwrap();
                lines.push(format!("since <time datetime=\"{week}\">a week</time>"));
            }
            Some(Act::Thing(n)) if status == 200 => lines.push(format!("since {}", self.added[n].1)),
            _ => {}
        }
        if let Some(at) = lines.iter().position(|l| l == FRAME) {
            lines.remove(at);
            headers.push(("X-Frame-Options".into(), b"DENY".to_vec()));
        }
        for line in &mut lines {
            if let Some(n) = line.strip_prefix(LEADS).and_then(|n| n.parse::<usize>().ok()) {
                *line = format!("<a href=\"/by-code/{}\">look</a>", self.codes[n]);
            }
        }
        for line in &mut lines {
            if let Some(n) = line.strip_prefix(RECEIPT) {
                let real = n.parse::<usize>().ok().map(|n| self.receipts[n].clone());
                *line = format!("receipt {}", real.unwrap_or_else(|| hash(n)));
            }
        }
        if self.patch == Patch::Rolls && matches!(lines.first(), Some(l) if l == "any things") {
            lines[0] = format!("{} things", 100 + self.dice.roll(900));
        }
        if self.patch == Patch::Lags && matches!(act, Some(Act::Count)) {
            lines[0] = format!("{} things", self.added.iter().take_while(|(at, _)| at.elapsed() >= LAG).count());
        }
        if self.patch == Patch::Shuffles && act_is_front {
            (1..lines.len()).for_each(|i| lines.swap(i, self.dice.roll(i + 1)));
        }
        if self.patch == Patch::Wavers && self.dice.roll(3) == 0 {
            return Response { status: 500, reason: "No".into(), headers, body: b"something went wrong".to_vec() };
        }
        let slip = self.dice.code(20);
        self.slips.insert(slip.clone());
        let mut icons = ["<i class=star>* 3</i>", "<i class=box># 12</i>"];
        icons.rotate_left(usize::from(self.dice.roll(8) == 0)); // as rarely as Go does it
        let version = if matches!(self.patch, Patch::Renames | Patch::Repaints) { "1.1" } else { "1.0" };
        // A form's code in a link, behind the time, as real applications have it.
        let way_out =
            format!("<a href=\"/bye?at={}&amp;leave={}\">out</a>", self.wall.now() as i64, self.dice.code(32));
        let body = format!(
            "<html><h1>shop {version}</h1><p>{}</p><ul>{}</ul><input name=slip value={slip}><p>Page: <b>{}ms</b></p>\
             <p>Lucky number: <b>{}</b></p>{way_out}</html>",
            icons.concat(),
            lines.iter().map(|l| format!("<li>{l}</li>")).collect::<String>(),
            3 + self.dice.roll(90),
            self.dice.roll(1000)
        );
        Response { status, reason: "OK".into(), headers, body: body.into_bytes() }
    }
}

/// What somebody calls a thing: some words, the code of an account, or what somebody called one before, the intruder too.
fn called(dice: &mut Dice, words: &str, before: &mut Vec<String>) -> String {
    let name = match dice.roll(8) {
        0..2 => format!("DE{:010}{:010}", dice.roll(1 << 32), dice.roll(1 << 32)),
        2..4 if !before.is_empty() => before[dice.roll(before.len())].clone(),
        _ => format!("{words} {}", dice.code(5)),
    };
    before.push(name.clone());
    name
}

/// Who does what. Everybody logs in first, and the intruder comes once.
fn drawn(dice: &mut Dice) -> Vec<(usize, Act)> {
    let mut acts: Vec<(usize, Act)> = (0..3).map(|who| (who, Act::LogIn)).collect();
    let mut names = Vec::new();
    acts.extend((0..3).map(|who| (who, Act::Add(called(dice, "thing of", &mut names)))));
    let (long, comes) = (18 + dice.roll(30), 2 + dice.roll(14));
    let mut there = 3;
    for i in 0..long {
        let (who, n, title) = (dice.roll(3), dice.roll(there), called(dice, "now", &mut names));
        if i == comes {
            if dice.roll(2) == 0 {
                acts.push((8, Act::Peek));
            }
            acts.push((8, Act::Old(n, called(dice, "broken into", &mut names), false)));
        }
        acts.push(match dice.roll(12) {
            0..3 => (who, Act::Front),
            3..5 => (who, Act::Thing(dice.roll(there + 1))),
            5 => (who, Act::Count),
            6 => (who, Act::News),
            7 | 8 => {
                there += 1;
                (who, Act::Add(title))
            }
            9 => (who, Act::Rename(n, title)),
            _ => (7, Act::Old(n, title, true)),
        });
    }
    acts
}

/// Does what was drawn at the gate, as browsers do: with the cookie they were given, and the slip of the last page. Not
/// everybody waits until the others are done. A second may turn right behind the work of one of them, and before its
/// answer. Tells by what each request is known.
async fn visited(
    gate: &Arc<Gate>,
    acts: &[(usize, Act)],
    dice: &mut Dice,
    turns: Option<(usize, f64, &AtomicBool)>,
) -> Vec<String> {
    let mut held: HashMap<usize, (String, String)> = HashMap::new();
    let mut inside: HashMap<usize, tokio::task::JoinHandle<Response>> = HashMap::new();
    let mut known = Vec::with_capacity(acts.len());
    for (no, (who, act)) in acts.iter().enumerate() {
        // Who looks for news has let everybody finish, and some time go by.
        let waits = matches!(act, Act::News) || dice.roll(3) == 0;
        for other in inside.keys().copied().filter(|other| waits || other == who).collect::<Vec<_>>() {
            let res = inside.remove(&other).unwrap().await.unwrap();
            let page = String::from_utf8_lossy(&res.body).into_owned();
            let given = res.headers.iter().find(|(k, _)| k == "Set-Cookie").map(|(_, v)| String::from_utf8_lossy(v));
            let given = given.and_then(|c| Some(c.strip_prefix("sid=")?.split(';').next()?.to_string()));
            let slip = page.split("value=").nth(1).and_then(|s| s.split('>').next()).unwrap_or_default().to_string();
            let had = held.remove(&other).unwrap_or_default().0;
            held.insert(other, (given.unwrap_or(had), slip));
        }
        let (sid, slip) = held.get(who).cloned().unwrap_or_default();
        let (method, target, body) = match act {
            Act::LogIn => ("POST", "/login".to_string(), format!("user={who}")),
            Act::Front => ("GET", "/".into(), String::new()),
            Act::Thing(n) => ("GET", format!("/thing/{n}"), String::new()),
            Act::Count => ("GET", "/count".into(), String::new()),
            Act::News => ("GET", "/news".into(), String::new()),
            Act::Add(title) => ("POST", "/add".into(), format!("slip={slip}&title={title}")),
            Act::Rename(n, title) => ("POST", format!("/rename/{n}"), format!("slip={slip}&title={title}")),
            Act::Peek => ("GET", "/old/all".into(), String::new()),
            Act::Old(n, title, _) => ("POST", "/old/rename".into(), format!("id={n}&title={title}")),
        };
        let mut headers = vec![("Host".to_string(), b"shop".to_vec())];
        match act {
            Act::Old(_, _, true) => headers.push(("X-Key".into(), KEY.into())),
            Act::Old(..) | Act::Peek => headers.push(("X-Guest".into(), b"1".to_vec())),
            Act::LogIn => {}
            _ => headers.push(("Cookie".into(), format!("sid={sid}").into_bytes())),
        }
        if matches!(act, Act::News) {
            tokio::time::sleep(THINKS).await;
        }
        if let Some((_, at, crowded)) = turns.filter(|(turns, ..)| *turns == no) {
            tokio::time::sleep(Duration::from_secs_f64((1.0 + at - gate::now().fract()).fract())).await;
            crowded.store(true, SeqCst);
        }
        let framed = method == "POST";
        let req = Request { method: method.into(), target, version: 1, headers, body: body.into_bytes(), framed };
        known.push(known_by(&req));
        let at = gate.clone();
        inside.insert(*who, tokio::spawn(async move { at.pass(&req).await }));
        while gate.requests() <= no as u64 {
            tokio::time::sleep(Duration::from_micros(100)).await;
        }
    }
    join_all(inside.into_values()).await;
    known
}

struct Outcome {
    patch: Patch,
    fine: bool,
    /// Whether another unpatched twin had to be heard, and whether the patched one got a second try after that.
    heard: bool,
    slowly: bool,
    /// How often it was all done once more with a write in another second.
    moved: usize,
    /// Whether it was refused for something else, and some codes were not looked into.
    untold: bool,
    /// Whether the intruder's work is still in the machine, and no answer shows it.
    unseen: bool,
    /// How many pages were read while somebody wrote, how many came after a write and saw nothing of it, and how many
    /// came before one and saw it.
    beside: [usize; 3],
    /// Where uchron and the key disagree, in words.
    wrong: Vec<String>,
}

async fn history(seed: u64) -> Outcome {
    let mut dice = Dice::of(seed);
    let patch = PATCHES[dice.roll(PATCHES.len())];
    let expected = patch == Patch::Repaints || patch == Patch::Renames && dice.roll(2) == 0;
    let acts = drawn(&mut dice);
    let attack: Vec<usize> = (0..acts.len()).filter(|i| acts[*i].1.of_the_attack()).collect();

    // The visitors.
    let dir = std::env::temp_dir().join(format!("uchron-chance-{}-{seed}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let did = Did::default();
    let (addr, clock, _) = Shop::open(seed ^ 0xa1, Patch::Nothing, Some(did.clone())).await;
    // Some programs draw their codes from memory, and every copy of a running one goes on drawing the same.
    let alike = dice.roll(2) == 0;
    let up = || Upstream::new("shop".into(), String::new(), addr, Clock::new(clock, 2));
    let (journal, _) = Journal::open(&dir, "shop", &up().is(), &addr.to_string()).unwrap();
    // In some of these shops a write waits until nobody reads any more.
    let mut at_the_gate = Dice::of(seed ^ 0xf6);
    let gate = Arc::new(Gate::new(up(), journal, 0, 1 << 20).beside(at_the_gate.roll(4) > 0));
    // And in some a second turns while the shop is at a new thing, which has a receipt made of the second.
    let mut turning = Dice::of(seed ^ 0x2e);
    let new: Vec<usize> = (0..acts.len()).filter(|i| matches!(acts[*i].1, Act::Add(_))).collect();
    let turns = (turning.roll(3) == 0).then(|| (new[turning.roll(new.len())], 0.98 + turning.roll(20) as f64 / 1e3));
    let turns = turns.map(|(no, at)| (no, at, &*did.crowded));
    let known = visited(&gate, &acts, &mut at_the_gate, turns).await;
    let tail = Mutex::new(Tail::open(gate.journal_path()).unwrap());
    tail.lock().await.poll().unwrap();
    // The key. The shop did what was asked in this order, which uchron does not know.
    let did = std::mem::take(&mut *did.all.lock().unwrap());
    let mut left: Vec<Option<String>> = known.into_iter().map(Some).collect();
    let mut halves: HashMap<String, usize> = HashMap::new();
    let mut order: Vec<usize> = Vec::new();
    for one in did {
        order.push(match one.strip_prefix(THEN) {
            Some(then) => halves[then],
            None => left.iter().position(|k| k.as_ref() == Some(&one)).unwrap(),
        });
        left[*order.last().unwrap()] = None;
        halves.insert(one, *order.last().unwrap());
    }
    assert_eq!(order.iter().collect::<HashSet<_>>().len(), acts.len());
    let key = |patch, attack, was| played(&acts, &order, patch, attack, was);
    let crowd: Vec<_> = tail.lock().await.since(0, f64::MIN).map(|r| r.unwrap().beside).collect();
    let company = |i: usize| crowd[i].is_some();
    let turned = |read: &usize, late: bool| {
        let place = |i: usize| order.iter().position(|o| *o == i).unwrap();
        let mut writes = (0..acts.len()).filter(|i| !acts[*i].1.reads());
        acts[*read].1.reads() && writes.any(|w| (*read > w) != late && (place(*read) > place(w)) == late)
    };
    let count = |of: &dyn Fn(&usize) -> bool| (0..acts.len()).filter(of).count();
    let beside = [count(&|i| company(*i)), count(&|i| turned(i, false)), count(&|i| turned(i, true))];
    let ((was, attacked), (without, unharmed)) = (key(Patch::Nothing, true, None), key(Patch::Nothing, false, None));
    let (now, patched) = key(patch, true, Some(&was));
    let renamed = patch == Patch::Renames && !expected;
    let others = || (0..acts.len()).filter(|i| !attack.contains(i));
    let differ = |i: &usize| now[*i].iter().zip(&without[*i]).filter(|(now, without)| now != without).count();
    let numbers = |all: Vec<usize>| all.into_iter().map(|i| i as u64).collect::<BTreeSet<u64>>();
    // Nobody saw of a half page what stands in its other half, and what is in the news a moment after it was written is a
    // matter of luck.
    let unsure = |i: &usize| matches!(acts[*i].1, Act::News) && company(*i);
    let mut wrong = numbers(others().filter(|i| renamed || !unsure(i) && differ(i) == now[*i].len()).collect());
    let mut maybe = numbers(others().filter(|i| renamed || unsure(i) || differ(i) > 0).collect());
    // A read beside writes may be asked for before them in a twin, where it came in. Whoever gets an error there and got
    // none in the machine has no slip for the next form, and so on.
    let mut came: Vec<usize> = order.iter().copied().filter(|i| !(acts[*i].1.reads() && company(*i))).collect();
    for i in (0..acts.len()).filter(|i| acts[*i].1.reads() && company(*i)) {
        let at = came.iter().position(|o| *o > i && !acts[*o].1.reads()).unwrap_or(came.len());
        came.insert(at, i);
    }
    let there = |patch, attack| played(&acts, &came, patch, attack, Some(&was)).0;
    let (now_there, without_there) = (there(patch, true), there(Patch::Nothing, false));
    maybe.extend(others().filter(|i| now_there[*i] != without_there[*i]).map(|i| i as u64));
    // And it may have stood wherever a page reads as the one they were shown, though the shop made theirs elsewhere: when
    // somebody does the intruder's work once more, nobody can tell by the page which of the two it shows. One that was
    // read in two halves may have stood nowhere, and then the twins are asked for it in every place.
    let once = |i: &usize| acts[*i].1.reads() && company(*i);
    let (mut elsewhere_too, mut right_there) = (false, false);
    for i in others().filter(once) {
        // The other reads stay where they were: whoever got an error there has no slip for what they send next.
        let rest: Vec<usize> = order.iter().copied().filter(|o| *o != i).collect();
        let (from, until) = crowd[i].map(|(from, until)| (from as usize, until as usize)).unwrap();
        let writes = |some: &[usize], all: &dyn Fn(usize) -> bool| some.iter().all(|o| acts[*o].1.reads() || all(*o));
        let may = |at: &usize| writes(&rest[..*at], &|w| w < until) && writes(&rest[*at..], &|w| w >= from);
        let all_told = |at: usize, patch, attack| {
            let there = [&rest[..at], &[i], &rest[at..]].concat();
            played(&acts, &there, patch, attack, Some(&was)).0
        };
        let told = |at: usize, patch, attack| all_told(at, patch, attack).swap_remove(i);
        let places: Vec<usize> = (0..=rest.len()).filter(may).collect();
        let (here, elsewhere): (Vec<usize>, Vec<usize>) =
            places.into_iter().partition(|at| told(*at, Patch::Nothing, true)[0] == shown(&was[i]));
        // Where the patched one tells the right thing in one of those places, nobody has to find fault with it.
        let right = |at: &usize| told(*at, patch, true) == told(*at, Patch::Nothing, false);
        if here.iter().any(right) {
            wrong.remove(&(i as u64));
        }
        // A patch that goes by the page before tells the next ones by where this one stood. When all that people were shown
        // fits a place from which on it tells everybody the right thing, no answer shows that it is a bad one.
        right_there |= patch == Patch::Stale
            && here.iter().any(|at| {
                let (now, without) = (all_told(*at, patch, true), all_told(*at, Patch::Nothing, false));
                others().all(|i| now[i] == without[i])
            });
        let places = if here.is_empty() { elsewhere } else { here };
        if places.into_iter().any(|at| told(at, patch, true) != told(at, Patch::Nothing, false)) {
            maybe.insert(i as u64);
            elsewhere_too = true;
        }
    }
    // Which answers of these are wrong is a matter of luck, but some are.
    let lucky = matches!(patch, Patch::Wavers | Patch::Shuffles | Patch::Rolls | Patch::Jams | Patch::Stale);
    let several =
        without.iter().zip(&acts).any(|(p, (_, act))| matches!(act, Act::Front) && p.iter().any(|(_, l)| l.len() > 2));
    // A page that was read beside a write is asked for before it or behind it, and there it may be alone.
    let pairs = || acts.windows(2).zip(1..).filter(|(_, i)| !company(*i)).map(|(two, i)| (two, company(i - 1)));
    let crowded = pairs().any(|(two, c)| !c && two[0].0 != two[1].0 && two.iter().all(|(_, act)| act.reads()));
    let spoilt = match patch {
        Patch::Wavers => true,
        Patch::Shuffles => several,
        Patch::Jams => crowded,
        Patch::Lags => pairs().any(|(two, _)| matches!(two, [(_, Act::Add(_)), (_, Act::Count)])),
        _ => renamed || others().any(|i| differ(&i) > 0),
    };
    let unclear = spoilt && (wrong.is_empty() || right_there);
    let fine = !spoilt && attack.iter().all(|i| now[*i] != was[*i]);

    // And uchron.
    let until = acts.len() as u64;
    let ask = PatchAsk {
        from: Start::Now,
        swap: false,
        accept: Rule::parse(if expected { "change:1.0=>1.1" } else { "none" }).unwrap(),
        attack: Rule::attack("header:x-guest").unwrap(),
        accepting: String::new(),
        attacking: String::new(),
        command: String::new(),
        with: Vec::new(),
        inside: None,
        at_once: 4,
        anew: false,
        baseline: None,
        until: None,
        event: None,
        restart: false,
    };
    let (late, shops) = (Arc::<Late>::default(), Slot::new(BTreeMap::new()));
    // Often the twins stop now and then, wherever a replay may, as they do when visitors still come.
    let mut pauses = Dice::of(seed ^ 0x57);
    let often = pauses.roll(2) == 0;
    let mut stops = vec![0];
    while *stops.last().unwrap() < until {
        let from = *stops.last().unwrap();
        let as_far = if often { from + 1 + pauses.roll(9) as u64 } else { until };
        stops.push(tail.lock().await.cut(from, as_far.min(until)));
    }
    let window = tail.lock().await.window.clone();
    let (mut heard, mut slowly, mut early, mut seconds, mut moved) = (false, false, Vec::new(), Seconds::default(), 0);
    let (unpatched, candidate, judged) = loop {
        let (shown, held) = (Shown::after(0, &seconds.before), Arc::new(seconds.held.clone()));
        let twin = async |role, n: u64, patch| {
            let drawn = if alike && role != "candidate" { 0xa1 } else { n };
            let (addr, clock, shop) = Shop::open(seed ^ drawn, patch, None).await;
            shops.lock().unwrap().insert(role, shop);
            let twin = Twin::new(role, n.to_string(), String::new(), addr, clock.port(), 0);
            twin.at_once(4).going_by(&shown).writing_at(&held)
        };
        let control = twin("control", 0xb2, Patch::Nothing).await.sharing(&late, 0);
        let spared = twin("without", 0xc3, Patch::Nothing).await.sharing(&late, 0).sparing(ask.spared());
        let mut unpatched = Unpatched::new(control, Some(spared), window.clone());
        let (candidate, judged) = loop {
            let mut candidate = twin("candidate", 0xd4, patch)
                .await
                .sharing(&late, if slowly { until } else { 0 })
                .expecting(&ask.accept);
            for &stop in &stops {
                tokio::try_join!(unpatched.catch_up(&tail, stop), candidate.catch_up(&tail, stop)).unwrap();
            }
            unpatched.teach(&mut candidate);
            unpatched.know_itself(false).await;
            let sways = unpatched.swayed();
            let agreed = unpatched.control.ask_both(&up(), Some(&gate), &window, &sways).await.unwrap();
            early.extend(agreed.iter().map(|(no, c)| {
                format!("{no} {:?} beside {:?}: {:?}", acts[*no as usize], crowd[*no as usize], c.diffs)
            }));
            unpatched.know(&ask, &mut candidate).await;
            let doubt = unpatched.doubt(&ask, &mut candidate, &AT_LAST).await.unwrap();
            if let Some(doubt) = &doubt {
                let second = twin("second", 0xe5, Patch::Nothing).await;
                let mut second = unpatched.listening(&ask, &candidate, doubt, second);
                second.catch_up(&tail, doubt.until).await.unwrap();
                unpatched.agree(&ask, &mut candidate, &doubt.told, &second.heard());
                unpatched.doubt(&ask, &mut candidate, &AT_LAST).await.unwrap();
                heard = true;
            }
            let judged = verdict(&ask, &unpatched, &candidate);
            let known = doubt.is_some() && late.unpatched();
            if slowly || judged.against.is_empty() || !known && hurried(&ask, &unpatched, &candidate).is_empty() {
                break (candidate, judged);
            }
            slowly = true;
        };
        // When nothing else speaks against the patch, a flow moves one of the writes that a second turned in, and does it
        // all once more.
        let odd = candidate.odd(&ask.accept).first().copied();
        let turned = tail.lock().await.turned(0, odd.unwrap_or(0));
        let refused = !held_against(&ask, &unpatched, &candidate).against.is_empty();
        if refused || odd.and_then(|odd| seconds.next(odd, &turned)).is_none() {
            break (unpatched, candidate, judged);
        }
        seconds.before.push(shown.heard());
        moved += 1;
    };
    let blamed: BTreeSet<u64> = judged.unexpected.keys().chain(&judged.shows).copied().collect();
    let _ = std::fs::remove_dir_all(&dir);

    let mut out =
        Outcome { patch, fine, heard, slowly, moved, untold: false, unseen: false, beside, wrong: Vec::new() };
    if !early.is_empty() {
        out.wrong
            .push(format!("every visitor gave the shop its time, and the witness differed for a moment: {early:?}"));
    }
    if !unpatched.control.changed.is_empty() {
        out.wrong.push(format!("the witness differs: {}", unpatched.control.summary()["changes"]));
    }
    // What is in the machines at the end, whatever they were heard to tell.
    let holds = |role: &str| shops.lock().unwrap()[role].lock().unwrap().things.all.clone();
    // A patch that says no and does it all the same is found out by an answer that shows it. When nobody asks for one any
    // more, uchron cannot know, and the README says so. How often that may be so is counted in the end.
    out.unseen = judged.against.is_empty() && patched.all != unharmed.all;
    for (role, key) in [("control", &attacked), ("without", &unharmed), ("candidate", &patched)] {
        let (there, right) = (holds(role), judged.against.is_empty() || role != "candidate");
        if right && there != key.all {
            out.wrong.push(format!("the {role} holds {there:?}, and should hold {:?}", key.all));
        }
    }
    // These stand out where two came at once, or one right after the other. Elsewhere it is a matter of luck.
    let by_chance = matches!(patch, Patch::Jams | Patch::Lags);
    // And a front page of the time before is right for whoever asks twice in a row. Uchron asks more often than they did.
    // The same of one that only says no, when somebody did the intruder's work once more: the page may be from between.
    let hidden = by_chance || patch == Patch::Stale || elsewhere_too;
    // When only half a page was of the time before, a twin that is asked for it once tells the right one.
    let unclear = unclear && (!lucky || patch == Patch::Stale);
    if judged.against.is_empty() != fine && !(hidden && fine) && !unclear {
        out.wrong.push(format!("the key says fine: {fine}, and uchron says {:?}", judged.against));
    }
    let told = |no: &u64| {
        let (changed, unsteady) = (candidate.changed.get(no), candidate.unsteady.get(no));
        let [changed, unsteady] = [changed, unsteady].map(|c| c.map(|c| &c.diffs));
        let spared = unpatched.without.as_ref().and_then(|w| w.changed.get(no)).map(|c| &c.diffs);
        let i = *no as usize;
        let after =
            order.iter().position(|o| *o == i).and_then(|at| order[..at].iter().rfind(|o| !acts[**o].1.reads()));
        let beside = crowd[i].map(|(from, until)| format!(" beside {from}..{until}, done after {after:?}"));
        format!(
            "{no} {:?}{} told {:?}, and without the attack {:?}; changed {changed:?} unsteady {unsteady:?} without the attack {spared:?}",
            acts[i],
            beside.unwrap_or_default(),
            was[i],
            without[i],
        )
    };
    // News that came too early are looked into only when they alone speak against the patch.
    let moot = |no: &&u64| !fine && matches!(acts[**no as usize].1, Act::News);
    let extra: Vec<String> = blamed.difference(&maybe).filter(|no| !moot(no)).map(told).collect();
    // From there on uchron says itself that it cannot tell which codes are right.
    let untold = candidate.odd(&ask.accept).first().copied();
    out.untold = untold.is_some();
    let missed = wrong.difference(&blamed).filter(|no| untold.is_none_or(|odd| **no < odd));
    let missed: Vec<String> = missed.map(told).collect();
    let by_luck = by_chance || matches!(patch, Patch::Wavers | Patch::Shuffles | Patch::Stale);
    if !extra.is_empty() && !by_luck || !missed.is_empty() && !lucky {
        out.wrong.push(format!("blamed for nothing: {extra:?}; missed: {missed:?}"));
    }
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn uchron_judges_histories_drawn_by_lot_as_the_key_does() {
    let given = |name: &str| std::env::var(name).ok().and_then(|n| n.parse::<u64>().ok());
    let first = given("UCHRON_FIRST").unwrap_or(1);
    let seeds: Vec<u64> = match (given("UCHRON_HISTORY"), given("UCHRON_HISTORIES")) {
        (Some(one), _) => vec![one],
        (_, Some(all)) => (first..first + all).collect(),
        _ => (1..=24).chain(ONCE_WRONG).collect(),
    };
    let began = Instant::now();
    assert!(gate::open_files() > 4096, "every history takes a hundred");
    // Each is six servers and the people at them, and a processor that has too many of them is late everywhere.
    let usual = std::thread::available_parallelism().map_or(4, usize::from) * 8;
    let room = given("UCHRON_AT_ONCE").map_or(usual, |n| n as usize);
    let room = Arc::new(tokio::sync::Semaphore::new(room));
    let runs = seeds.iter().map(|seed| {
        let (seed, room) = (*seed, room.clone());
        tokio::spawn(async move {
            let _seat = room.acquire_owned().await.unwrap();
            (seed, history(seed).await)
        })
    });
    let runs =
        seeds.iter().zip(runs).map(async |(seed, run)| run.await.unwrap_or_else(|e| panic!("history {seed}: {e}")));
    let (mut kinds, mut wrong, mut heard) = (BTreeMap::<String, [usize; 2]>::new(), Vec::new(), [0; 2]);
    let (mut beside, mut moved, mut untold, mut unseen) = ([0; 3], [0; 2], 0, 0);
    for run in join_all(runs).await {
        let (seed, o) = run;
        kinds.entry(format!("{:?}", o.patch)).or_default()[usize::from(o.fine)] += 1;
        heard[0] += usize::from(o.heard);
        heard[1] += usize::from(o.slowly);
        moved[usize::from(o.fine)] += o.moved;
        untold += usize::from(o.untold);
        unseen += usize::from(o.unseen);
        beside.iter_mut().zip(o.beside).for_each(|(all, one)| *all += one);
        wrong.extend(o.wrong.iter().map(|w| format!("history {seed}, {:?}: {w}", o.patch)));
    }
    let took = began.elapsed().as_secs_f64();
    println!(
        "{} histories in {took:.0} s, {heard:?} with a second witness and a second try, {moved:?} times once more in another \
         second for bad patches and for good ones, {untold} refused with codes that nobody looked into, {unseen} \
         let in with the intruder's work still there and in no answer, {beside:?} pages \
         read beside a write, before it although they came later, and behind it although they came earlier; [refused, fine]: {kinds:?}",
        seeds.len()
    );
    assert!(beside[1].min(beside[2]) >= seeds.len() / 4, "too few pages were read beside a write: {beside:?}");
    // Two among the first six thousand.
    assert!(unseen <= 1 + seeds.len() / 500, "{unseen} let in with the intruder's work still there");
    assert!(wrong.is_empty(), "{} disagreements:\n{}", wrong.len(), wrong.join("\n"));
}
