//! Which request is to blame for what a page shows. The journal holds every answer that anybody was given, so when the
//! page told it first, and when it did not yet, is read there, and no twin is needed for that. A twin then lives through
//! the few writes in between, and is asked for the page after each of them. What it finds is believed only when another
//! twin, which is spared that request, does not come to show it.
//!
//! The gate stays open all the while, one twin lives at a time, or a few where a page was put away, and nothing here can
//! swap. On the way from the point to the
//! first of those writes a twin gets the writes, and of the reads only those that somebody needed later. When that way is
//! long all the same, the first twin becomes a point itself there, and the others are born from that.

use super::{Birth, Flow, PatchAsk, Say, Seconds, Start, needed, say};
use crate::{
    Res,
    http1::{Request, Response},
    record::{Point, Record, Tail},
    rules::Rule,
    twin::{self, Shown, Twin},
};
use futures_util::future::join_all;
use memchr::memmem::Finder;
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap},
    io,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

/// How many answers are read behind the first one that has the sign.
const FURTHER: usize = 5_000;
/// How many requests that each do it by themselves are looked for.
pub(super) const MANY: usize = 5;
/// How long a twin that does not have the sign in the end is given before it is asked once more.
const AGAIN: Duration = Duration::from_millis(100);
/// How much later a twin is asked that does not have the sign: by then no page is left that was put away before.
const LATER: f64 = 86_400.0;
/// Around how many writes one twin is asked on its way what the page will be like, how much later each time, how many twins
/// share a longer way, and how many of the places that this points at are looked into.
const ASKED: usize = 60;
const APART: f64 = 7_200.0;
const PARTS: usize = 3;
const HINTS: usize = 3;
/// How many twins look side by side for who came before a page that was put away: each has the whole way to go.
const SIDE_BY_SIDE: usize = 3;
/// How long the first twin's way to the first write in question may be before it is worth a point.
const LONG: Duration = Duration::from_secs(2);

/// What somebody sees that should not be there, or misses.
pub struct Sign {
    shows: bool,
    text: String,
    spelt: Vec<Finder<'static>>,
}

impl Sign {
    pub fn new(shows: bool, text: &str) -> Self {
        let spelt = spellings(text).iter().map(|s| Finder::new(s).into_owned()).collect();
        Sign { shows, text: text.to_string(), spelt }
    }

    /// Whether an answer has it. Of one that is no page and does not have the text, nobody can say.
    pub(super) fn on(&self, res: &Response) -> Option<bool> {
        if !twin::tells_things(res) {
            return None;
        }
        let page = res.plain();
        let there = self.spelt.iter().any(|text| text.find(&page).is_some());
        (there || res.status == 200).then_some(there == self.shows)
    }
}

impl std::fmt::Display for Sign {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {:?}", if self.shows { "shows" } else { "lacks" }, self.text)
    }
}

/// A text as it is, and as pages write it: every program spells the quotes in its own way.
fn spellings(text: &str) -> BTreeSet<Vec<u8>> {
    let html = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let mut all = BTreeSet::from([text.as_bytes().to_vec(), html.as_bytes().to_vec()]);
    for (double, single) in [("&quot;", "&#039;"), ("&quot;", "&#39;"), ("&quot;", "&apos;"), ("&#34;", "&#39;")] {
        all.insert(html.replace('"', double).replace('\'', single).into_bytes());
    }
    let quoted = Value::from(text).to_string();
    all.insert(quoted.as_bytes()[1..quoted.len() - 1].to_vec());
    all.insert(quoted[1..quoted.len() - 1].replace('/', "\\/").into_bytes());
    all
}

/// Which page it is about.
#[derive(Clone, Debug, PartialEq)]
pub enum Page {
    /// Whichever came to have the sign first.
    Any,
    Target(String),
    /// What this request was answered, and nobody else.
    Of(u64),
}

pub struct BlameAsk {
    pub sign: Sign,
    pub page: Page,
    /// Only answers given since then count.
    pub since: f64,
    pub at_once: usize,
}

/// A read that somebody was answered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Look {
    pub(super) no: u64,
    /// The first write it may not have seen, and the first that it has not.
    pub(super) from: u64,
    pub(super) to: u64,
}

impl Look {
    fn of(r: &Record) -> Self {
        let (from, to) = r.beside.unwrap_or((r.no, r.no));
        Look { no: r.no, from: from.min(r.no), to: to.max(r.no) }
    }
}

/// An answer that has the sign, and what is known from before it.
#[derive(Debug, PartialEq)]
pub(super) struct Gap {
    pub(super) seen: Look,
    /// The last answer to anybody that did not have it yet, and the last one to the same visitor.
    pub(super) clean: Option<Look>,
    pub(super) own: Option<Look>,
}

/// One way to look for it: whose question is asked, and from which write on.
struct Way {
    question: u64,
    from: Option<u64>,
    /// Whether nobody saw the page without the sign and with it, so that it may be on this visitor's page alone.
    alone: bool,
}

impl Gap {
    /// How many requests a twin has to live through between the two.
    fn wide(&self) -> u64 {
        self.seen.to - self.clean.map_or(0, |clean| clean.from)
    }

    /// Whoever saw both is asked for. When nobody did, the one who saw it last without: of somebody who came later, the
    /// login would seem to have done it.
    fn ways(&self) -> Vec<Way> {
        let seen = |from, alone| Way { question: self.seen.no, from, alone };
        match (&self.own, &self.clean) {
            (Some(_), Some(last)) => vec![seen(Some(last.from), false)],
            (None, Some(last)) => {
                vec![Way { question: last.no, from: Some(last.from), alone: false }, seen(Some(last.from), true)]
            }
            _ => vec![seen(None, true)],
        }
    }
}

/// Reads in the journal where a page came to have the sign, the first time or the last: that stretch, and before it a
/// shorter one when there is any. A page that had the sign from its first answer on counts only when there is no other.
///
/// The page that had it first may be one that hardly anybody opens, and then nobody knows since when. Another one, that was
/// still without it shortly before that and had it later, says more.
pub(super) fn gaps(
    reads: impl Iterator<Item = io::Result<Record>>,
    sign: &Sign,
    last: bool,
    counts: impl Fn(&Record) -> bool,
) -> io::Result<Vec<Gap>> {
    let mut clean: HashMap<String, Look> = HashMap::new();
    let mut own: HashMap<(String, Vec<Vec<u8>>), Look> = HashMap::new();
    let (mut came, mut always, mut shorter, mut further): (Option<Gap>, _, Option<Gap>, _) = (None, None, None, 0);
    for r in reads {
        let r = r?;
        if r.request.method != "GET" || !counts(&r) {
            continue;
        }
        further += usize::from(came.is_some() && !last);
        if further > FURTHER {
            break;
        }
        let Some(has) = sign.on(&r.response) else { continue };
        let (page, look) = (r.request.target.clone(), Look::of(&r));
        let who = (page.clone(), twin::visitor(&r.request).into_iter().map(<[u8]>::to_vec).collect());
        if !has {
            clean.insert(page, look);
            own.insert(who, look);
            continue;
        }
        let found = Gap { seen: look, own: own.remove(&who), clean: clean.remove(&page) };
        let Some(without) = found.clean else {
            always.get_or_insert(found);
            continue;
        };
        let Some(first) = came.as_ref().filter(|_| !last) else {
            came = Some(found);
            continue;
        };
        if without.no < first.seen.no && found.wide() < shorter.as_ref().unwrap_or(first).wide() {
            shorter = Some(found);
        }
    }
    Ok(shorter.into_iter().chain(came.or(always)).collect())
}

/// What became of a twin that was asked for the page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Walked {
    /// It had the sign before the first of the writes.
    There,
    /// It has it since this write.
    Since(u64),
    /// It had it in the end, and was not asked before that or did not have it then.
    End,
    /// It did not have it, but would have had it a day later.
    Later,
    Never,
    /// It gave no page in the end, but this status.
    Silent(u16),
}

/// Where twins come from, and go to.
pub(super) trait Cradle {
    async fn twin(&mut self, point: &Point) -> Res<Twin>;
    async fn clear(&mut self, twin: &Twin);
    /// The twin as it is now, for others to be born from it, when that can be had.
    async fn halfway(&mut self, twin: &Twin, from: &Point, at: f64) -> Option<Point>;
    async fn forget(&mut self, halfway: Point);
}

struct Twins<'a> {
    flow: &'a Flow,
    to: &'a Say,
    at_once: usize,
    /// What a twin is born with, by the point it is born from.
    births: HashMap<String, Birth>,
    /// The twin that became a point.
    halfway: Option<String>,
    left_behind: Vec<String>,
}

impl Cradle for Twins<'_> {
    async fn twin(&mut self, point: &Point) -> Res<Twin> {
        if !self.births.contains_key(&point.id) {
            let ask = looking(point.id.clone(), self.at_once);
            let birth = self.flow.prepare(&ask, 0, &self.flow.doubts(), &Seconds::default(), self.to).await?;
            self.births.insert(point.id.clone(), birth);
        }
        let birth = self.births.get(&point.id).ok_or("no twin can be born")?;
        Ok(self.flow.bear(birth, self.flow.next_run(), &["search"]).await?.pop().ok_or("a twin was not born")?)
    }

    async fn clear(&mut self, twin: &Twin) {
        self.left_behind.extend(self.flow.remove(&twin.id).await);
    }

    async fn halfway(&mut self, twin: &Twin, from: &Point, at: f64) -> Option<Point> {
        let birth = self.births.get(&from.id)?;
        let taken = match self.flow.full().await {
            Ok(None) => self.flow.virt.halfway(&twin.id, &twin.name).await,
            Ok(Some(full)) => Err(full.into()),
            Err(e) => Err(e),
        };
        let id = match taken {
            Ok(id) => id,
            Err(e) => {
                say(self.to, format!("every twin has the whole way to go, for the first became no point: {e}"));
                return None;
            }
        };
        let (next, tokens) = (twin.next, Arc::new(twin.tokens()));
        let (point, shown) = (id.clone(), Shown::from(next));
        let birth = Birth { point, at, next, tokens: tokens.clone(), shown, ..birth.clone() };
        self.births.insert(id.clone(), birth);
        self.halfway = Some(twin.name.clone());
        Some(Point { id, next, at, own: true, tokens, ..Point::default() })
    }

    async fn forget(&mut self, halfway: Point) {
        let name = self.halfway.take().unwrap_or_default();
        self.left_behind.extend(self.flow.virt.forget_halfway(&halfway.id, &name).await.err().map(|e| e.to_string()));
    }
}

/// What a twin is born with that only looks.
fn looking(point: String, at_once: usize) -> PatchAsk {
    let none = || "none".to_string();
    PatchAsk {
        from: Start::Id(point),
        swap: false,
        accept: Vec::new(),
        attack: Vec::new(),
        accepting: none(),
        attacking: none(),
        command: String::new(),
        with: Vec::new(),
        inside: None,
        at_once,
        anew: false,
        baseline: None,
        until: None,
        event: None,
        restart: false,
    }
}

/// Whom the twins name.
struct Who {
    blamed: BTreeSet<u64>,
    /// Whether there may be still others.
    more: bool,
    /// Whether a twin without them came to the same a day later.
    anyway: bool,
}

pub(super) struct Found {
    pub(super) blamed: BTreeSet<u64>,
    pub(super) more: bool,
    pub(super) anyway: bool,
    /// Whether what they did showed only later, for until then others were given a page from before it.
    pub(super) put_away: bool,
    pub(super) point: Point,
    pub(super) from: u64,
    pub(super) alone: bool,
    /// The requests before that which the twins got, and how many reads they did not, for nobody needed them.
    pub(super) way: Vec<u64>,
    pub(super) idle: usize,
}

pub(super) struct Search<'a, C> {
    pub(super) tail: &'a Mutex<Tail>,
    pub(super) sign: &'a Sign,
    pub(super) seen: Look,
    pub(super) to: &'a Say,
    pub(super) cradle: C,
    pub(super) twins: usize,
    /// The first twin as it was before the first of the writes in question, when it had taken longer than this to get
    /// there.
    pub(super) halfway: Option<Point>,
    pub(super) long: Duration,
    /// Whether the twins get every read on the way, too, and how many they did not get the last time.
    pub(super) whole: bool,
    pub(super) idle: usize,
    /// Whether a twin that has the sign only a day later has it.
    pub(super) later: bool,
}

/// A history to live through again and again: from this point, with this question asked from this write on.
#[derive(Clone)]
struct Path {
    point: Point,
    question: Request,
    from: u64,
    /// The reads before that which nobody needs.
    idle: Arc<BTreeSet<u64>>,
}

impl<C: Cradle> Search<'_, C> {
    async fn record(&self, no: u64) -> Res<Record> {
        Ok(self.tail.lock().await.seen(no)?.ok_or_else(|| format!("request {no} is not in the journal"))?)
    }

    /// The writes that may have done it.
    async fn suspects(&self, from: u64) -> Vec<u64> {
        self.tail.lock().await.writes(from, self.seen.to)
    }

    /// Looks into one stretch after the other, of which the last is where the sign was first seen. Who did it later is not
    /// the one who brought it, though a page that was opened more often leads there.
    pub(super) async fn any_of<'g>(&mut self, gaps: &'g [Gap], points: &[Point]) -> Res<(&'g Gap, Found)> {
        let first_seen = gaps.last().map_or(0, |gap| gap.seen.no);
        let mut answer = Err("nothing was looked for".into());
        for gap in gaps {
            let (page, sign, seen) = (self.record(gap.seen.no).await?.request.target, self.sign, gap.seen.no);
            say(
                self.to,
                match &gap.clean {
                    Some(c) => format!("GET {page} {sign} in request {seen}, and in request {} not yet", c.no),
                    None => format!("GET {page} {sign} in the first answer that is known, request {seen}"),
                },
            );
            self.seen = gap.seen;
            answer = self.search(gap, points).await.map(|found| (gap, found));
            self.forget_halfway().await;
            if answer.as_ref().is_ok_and(|(_, found)| found.blamed.first().is_some_and(|no| *no < first_seen)) {
                break;
            }
        }
        answer
    }

    /// First the short way, on which the twins are not asked what nobody needs. When that leads nowhere it may be for that
    /// very reason, so only the whole way can tell that there is no answer.
    async fn search(&mut self, gap: &Gap, points: &[Point]) -> Res<Found> {
        self.whole = false;
        let found = self.look(gap, points).await;
        let Some(why) = found.as_ref().err().filter(|_| self.idle > 0) else { return found };
        say(self.to, format!("once more with the {} reads that were left out, for without them: {why}", self.idle));
        self.forget_halfway().await;
        self.whole = true;
        self.look(gap, points).await
    }

    async fn look(&mut self, gap: &Gap, points: &[Point]) -> Res<Found> {
        let mut last = None;
        for way in gap.ways() {
            self.later = false;
            let question = plainly(self.record(way.question).await?.request);
            let Some((path, walked)) = self.begin(&way, question, points).await? else {
                return Err(self.older(points).into());
            };
            let proven = match walked {
                Walked::Since(_) | Walked::End => Some(self.prove(&path, walked).await?),
                Walked::Later => self.put_away(&path).await?,
                _ => None,
            };
            if let Some(Who { blamed, more, anyway }) = proven {
                let Path { point, from, idle, .. } = path;
                let put_away = blamed.first().is_some_and(|no| *no < from);
                let mut got = self.tail.lock().await.numbers(point.next, from);
                got.retain(|no| !idle.contains(no));
                let (alone, way, idle) = (way.alone, got, idle.len());
                return Ok(Found { blamed, more, anyway, put_away, point, from, alone, way, idle });
            }
            last = (walked != Walked::Later).then_some(walked);
        }
        let (sign, seen) = (self.sign, self.seen.no);
        Err(match last {
            Some(Walked::Silent(status)) => {
                format!("a twin that got the same requests gave no page to look at, but a {status}: nobody is blamed")
            }
            _ => format!(
                "a twin that got every request up to {seen} never {sign}. So it did not come through the gate: look for a \
                 job that runs in the machine, or for somebody who has a shell there"
            ),
        }
        .into())
    }

    fn older(&self, points: &[Point]) -> String {
        match points.iter().filter(|p| p.next <= self.seen.to).min_by_key(|p| p.next) {
            Some(p) => format!(
                "the page already {} at {}, the oldest point that there is, from {}. Whatever did it came before that",
                self.sign,
                p.id,
                crate::points::shown(p.at)
            ),
            None => format!("no point is as old as request {}, so no twin can live through it", self.seen.no),
        }
    }

    /// The first twin, from the newest point that is old enough. Where the page has the sign from the start, a longer
    /// stretch is gone through, and then an older point. Nothing when there is none.
    async fn begin(&mut self, way: &Way, question: Request, points: &[Point]) -> Res<Option<(Path, Walked)>> {
        let mut points: Vec<&Point> = points.iter().filter(|p| p.next <= way.from.unwrap_or(self.seen.to)).collect();
        points.sort_by_key(|p| p.next);
        let (mut path, mut from) = (None, way.from);
        while let Some(point) = points.last() {
            let first = from.take().unwrap_or(point.next);
            let idle = match self.whole {
                true => BTreeSet::new(),
                false => needed::idle(&*self.tail.lock().await, point.next..first, self.seen.to, &question)?,
            };
            self.idle = idle.len();
            let (point, question) = (Point::clone(point), question.clone());
            say(self.to, format!("a twin from {} is asked for the page after each request that may write", point.id));
            if !idle.is_empty() {
                let way = first - point.next;
                say(
                    self.to,
                    format!(
                        "of the {way} requests up to there it gets {}: nobody needs the rest",
                        way - idle.len() as u64
                    ),
                );
            }
            let look = path.insert(Path { point, question, from: first, idle: Arc::new(idle) });
            self.forget_halfway().await;
            match self.walk(look, &BTreeSet::new(), true).await? {
                Walked::There if first > look.point.next => {} // the same point again, and every request since
                Walked::There => _ = points.pop(),
                walked => return Ok(path.map(|path| (path, walked))),
            }
        }
        Ok(None)
    }

    async fn forget_halfway(&mut self) {
        if let Some(halfway) = self.halfway.take() {
            self.cradle.forget(halfway).await;
        }
    }

    /// The requests without which the page is without the sign. A twin that is spared them has to say so, and each of them
    /// did it by itself: what came before it was not enough.
    async fn prove(&mut self, path: &Path, mut walked: Walked) -> Res<Who> {
        let mut blamed = BTreeSet::new();
        loop {
            let (no, sure) = match walked {
                Walked::Since(no) => (no, false),
                // It came late: an application may work on after it answered, or put pages away for a while.
                _ => (self.least(path, &blamed, self.seen.to).await?, true),
            };
            say(self.to, format!("the page {} after request {no}: now without it", self.sign));
            let without = blamed.iter().copied().chain([no]).collect();
            walked = self.walk(path, &without, true).await?;
            match walked {
                Walked::Never => return Ok(Who { blamed: without, more: false, anyway: false }),
                // It is there without that request, too, and only stands behind an older page.
                Walked::Later => {
                    let first_to_show = Who { blamed: without, more: false, anyway: true };
                    return Ok(self.put_away(path).await?.unwrap_or(first_to_show));
                }
                Walked::Silent(status) => {
                    return Err(format!(
                        "the page {} after request {no}, but without that a twin gives no page, only a {status}. So \
                         {no} is what lets that visitor see it, and what did it may have come before: nobody is blamed",
                        self.sign
                    )
                    .into());
                }
                _ => {}
            }
            // Then there is another one that does it, or this one came right behind the one that did.
            let first = if sure { no } else { self.least(path, &blamed, no + 1).await? };
            if first == no {
                blamed = without;
                if blamed.len() == MANY {
                    return Ok(Who { blamed, more: true, anyway: false });
                }
            } else {
                walked = Walked::Since(first);
            }
        }
    }

    /// Who did it, when others still got a page from before it, and it came to light only behind somebody who did nothing
    /// but have that page made anew. So all since the point are suspects, and every twin is asked a day later, too. Nobody,
    /// when the day alone would have brought it.
    ///
    /// Most of the time they came behind the last page that was still without the sign. The first twin became a point there,
    /// when it took long to get that far, and the others have only the rest of the way to go.
    async fn put_away(&mut self, path: &Path) -> Res<Option<Who>> {
        say(
            self.to,
            format!("the page {} only later, for an older one was still told: who came before that?", self.sign),
        );
        self.later = true;
        if let Some(point) = self.halfway.clone() {
            let rest = Path { point, idle: Arc::default(), ..path.clone() };
            if let Some(found) = self.before_that(rest, 0).await? {
                return Ok(Some(found));
            }
            self.forget_halfway().await;
        }
        self.before_that(Path { from: path.point.next, ..path.clone() }, path.from).await
    }

    /// Looks among all on this way. First one twin goes there and is asked, right before each write and right behind it, what
    /// the page will be like a day later. That is a hint and no more, for it is another machine from the first such question
    /// on: what ends by itself is over for it. So wherever it points is held against twins that are asked in the end only:
    /// with all up to there the page has the sign, and without what lies there it does not yet.
    ///
    /// When no hint holds, histories of all lengths are tried, which takes many twins the whole way.
    ///
    /// The reads from before `half` were left out all along, for that way is long. They come back for somebody from there,
    /// for one of them may have taken back what they did, and when no hint holds.
    async fn before_that(&mut self, mut path: Path, half: u64) -> Res<Option<Who>> {
        let (writes, all) = {
            let tail = self.tail.lock().await;
            (tail.writes(path.from, self.seen.to), tail.numbers(path.from, self.seen.to))
        };
        let mut blamed = BTreeSet::new();
        'more: loop {
            let Some(hints) = self.hints(&path, &writes, half, &blamed).await? else {
                if self.shows_without(&path, all.iter().copied().collect()).await? {
                    return Ok(None); // whoever did it came before all of these
                }
                break;
            };
            let left_out = !path.idle.is_empty();
            for (from, to) in hints {
                if from < half {
                    path.idle = Arc::default();
                }
                say(self.to, format!("a day later the page {} since request {from}: is that enough?", self.sign));
                let there: Vec<u64> = all.iter().copied().filter(|no| (from..to).contains(no)).collect();
                let since = |first: u64| -> BTreeSet<u64> {
                    let after = writes.iter().chain(&there).filter(|no| **no >= first);
                    after.chain(&blamed).copied().collect()
                };
                // One after the other: with every read, three at once took a minute and a half on some processors.
                if !self.shows_without(&path, since(to)).await? || self.shows_without(&path, since(from)).await? {
                    continue;
                }
                let no = if writes.binary_search(&from).is_ok() {
                    Some(from)
                } else {
                    // A read is a suspect only when it takes no write at all. Otherwise it brought out what was written before.
                    let only_read: BTreeSet<u64> = writes.iter().copied().chain(since(to)).collect();
                    if self.shows_without(&path, only_read.clone()).await? {
                        self.first_side_by_side(&path, &there, &only_read).await?
                    } else {
                        let before: Vec<u64> = writes.iter().copied().filter(|no| *no < from).collect();
                        self.first_side_by_side(&path, &before, &since(to)).await?
                    }
                };
                let Some(no) = no else { continue };
                blamed.insert(no);
                let more = self.shows_without(&path, blamed.clone()).await?;
                if !more || blamed.len() == MANY {
                    return Ok(Some(Who { blamed, more, anyway: false }));
                }
                continue 'more;
            }
            // With those reads the page may be another one all along, and then it is worth to ask once more.
            if !left_out || !path.idle.is_empty() {
                break;
            }
        }
        path.idle = Arc::default();
        say(self.to, "that does not tell who: histories of all lengths are tried".into());
        for suspects in [writes, all] {
            while let Some(no) = self.first_side_by_side(&path, &suspects, &blamed).await? {
                blamed.insert(no);
                let more = self.shows_without(&path, blamed.clone()).await?;
                if !more || blamed.len() == MANY {
                    return Ok(Some(Who { blamed, more, anyway: false }));
                }
            }
        }
        Ok(None)
    }

    /// The first places on the way where the page of a later day comes to have the sign: most of the time that is one write,
    /// and otherwise the reads between two. Nothing when it has it before all of these.
    ///
    /// Among many writes those from `half` on are asked about first, and the others only when the page has the sign there.
    async fn hints(
        &mut self,
        path: &Path,
        writes: &[u64],
        half: u64,
        spared: &BTreeSet<u64>,
    ) -> Res<Option<Vec<(u64, u64)>>> {
        let writes: Vec<u64> = writes.iter().copied().filter(|no| !spared.contains(no)).collect();
        if writes.len() > ASKED && half > path.from {
            let (before, behind) = writes.split_at(writes.partition_point(|no| *no < half));
            let turns = self.turns(path, half, behind, spared).await?;
            if turns.is_some() {
                return Ok(turns);
            }
            return self.turns(path, path.from, before, spared).await;
        }
        self.turns(path, path.from, &writes, spared).await
    }

    /// The same among these alone, from this request on. One twin is asked about so many of them, and then the next.
    async fn turns(
        &mut self,
        path: &Path,
        mut from: u64,
        writes: &[u64],
        spared: &BTreeSet<u64>,
    ) -> Res<Option<Vec<(u64, u64)>>> {
        for (n, part) in writes.chunks(ASKED).take(PARTS).enumerate() {
            let around = part.iter().flat_map(|no| [*no, no + 1]);
            let looks: Vec<u64> = around.chain([from]).collect::<BTreeSet<_>>().into_iter().collect();
            self.twins += 1;
            let spare = spared.iter().map(|no| Rule::No(*no)).collect();
            let mut twin = self.cradle.twin(&path.point).await?.sparing(spare).passing_on(true).without(&path.idle);
            let told = self.told_on_the_way(&mut twin, path, &looks).await;
            self.cradle.clear(&twin).await;
            let told = told?;
            if told[0] == Some(true) {
                return Ok((n > 0).then(Vec::new));
            }
            let turns = (1..looks.len()).filter(|i| told[*i] == Some(true) && told[i - 1] != Some(true));
            let turns: Vec<_> = turns.map(|i| (looks[i - 1], looks[i])).take(HINTS).collect();
            if !turns.is_empty() {
                return Ok(Some(turns));
            }
            from = looks[looks.len() - 1];
        }
        Ok(Some(Vec::new()))
    }

    /// Whether the page of a later day has the sign, right before each of these requests. Each time it is a little later,
    /// for what this tells may be put away as well.
    async fn told_on_the_way(&self, twin: &mut Twin, path: &Path, looks: &[u64]) -> Res<Vec<Option<bool>>> {
        twin.ready().await?;
        let last = self.record(self.seen.no).await?;
        let mut told = Vec::new();
        for (n, no) in (0..).zip(looks) {
            twin.catch_up(self.tail, *no).await?;
            let at = last.t0 + LATER + APART * f64::from(n);
            let later = Record { t0: at, t1: at, ..last.clone() };
            told.push(self.sign.on(&twin.tells(&path.question, &later, false).await?));
        }
        Ok(told)
    }

    /// Whether a twin that is spared these has the sign in the end, or a day later.
    async fn shows_without(&mut self, path: &Path, spared: BTreeSet<u64>) -> Res<bool> {
        match self.walk_side_by_side(path, vec![spared]).await?[0] {
            Walked::Silent(status) => Err(self.silenced(status).into()),
            walked => Ok(self.has(walked)),
        }
    }

    /// Why nobody is blamed when a twin that was spared some requests gives no page.
    fn silenced(&self, status: u16) -> String {
        format!(
            "the page {} only later, for an older one was still told, and a twin that is spared some of the requests before \
             that gives no page, only a {status}. So one of them is what lets that visitor see it, and nobody is blamed",
            self.sign
        )
    }

    fn has(&self, walked: Walked) -> bool {
        walked == Walked::End || self.later && walked == Walked::Later
    }

    /// The first of the suspects before `until` that is enough together with those before it: the page has the sign in the
    /// end, though nothing else was written.
    async fn least(&mut self, path: &Path, spared: &BTreeSet<u64>, until: u64) -> Res<u64> {
        let (writes, all) = {
            let tail = self.tail.lock().await;
            (tail.writes(path.from, self.seen.to), tail.numbers(path.from, self.seen.to))
        };
        if let Some(no) = self.first_of(path, writes, spared, until).await? {
            return Ok(no);
        }
        // Whoever breaks in does not keep to it that a read changes nothing.
        say(self.to, format!("the page {} though nothing was written: each request is a suspect now", self.sign));
        self.first_of(path, all, spared, until).await?.ok_or_else(|| {
            let (sign, seen) = (self.sign, self.seen.no);
            format!(
                "no request made the page what it is: a twin {sign} by request {seen} without any of them, only because time \
                 went on"
            )
            .into()
        })
    }

    /// The first of these that is enough together with those before it, or nothing when it takes none of them. Those before
    /// `until` are.
    async fn first_of(
        &mut self,
        path: &Path,
        mut all: Vec<u64>,
        spared: &BTreeSet<u64>,
        until: u64,
    ) -> Res<Option<u64>> {
        all.retain(|no| !spared.contains(no));
        // So many of them are not enough, and so many are. It is one of the last most of the time.
        let (mut not, mut enough, mut step) = (None, all.partition_point(|no| *no < until), 1);
        loop {
            let many = match not {
                Some(not) if not + 1 >= enough => return Ok(Some(all[enough - 1])),
                Some(not) => usize::midpoint(not, enough),
                None if enough == 0 => return Ok(None),
                None => enough.saturating_sub(step),
            };
            let without = all[many..].iter().chain(spared).copied().collect();
            let walked = self.walk(path, &without, false).await?;
            match self.has(walked) {
                true => (enough, step) = (many, step * 2),
                false => not = Some(many),
            }
        }
    }

    /// The same with a few twins at once, and nothing as well when the page has the sign without any of them.
    async fn first_side_by_side(&mut self, path: &Path, all: &[u64], spared: &BTreeSet<u64>) -> Res<Option<u64>> {
        let all: Vec<u64> = all.iter().copied().filter(|no| !spared.contains(no)).collect();
        // So many of them are not enough, and so many are.
        let (mut not, mut enough) = (None, all.len());
        loop {
            let from = not.map_or(0, |not| not + 1);
            if from >= enough {
                return Ok(all.get(enough.wrapping_sub(1)).copied().filter(|_| not.is_some()));
            }
            let (n, at_once) = (enough - from, SIDE_BY_SIDE.min(enough - from));
            // The first time one of them gets none at all.
            let many: BTreeSet<usize> = match not {
                None => (0..at_once).map(|i| from + i * n / at_once).collect(),
                Some(_) => (0..at_once).map(|i| from + (2 * i + 1) * n / (2 * at_once)).collect(),
            };
            let without = many.iter().map(|many| all[*many..].iter().chain(spared).copied().collect()).collect();
            let walked = self.walk_side_by_side(path, without).await?;
            if let (None, Walked::Silent(status)) = (not, walked[0]) {
                return Err(self.silenced(status).into());
            }
            if not.is_none() && walked[0] != Walked::Never {
                return Ok(None); // it takes none of them
            }
            enough = many.iter().zip(&walked).find(|(_, w)| self.has(**w)).map_or(enough, |(many, _)| *many);
            not = many.into_iter().take_while(|many| *many < enough).last().or(not);
            let left = enough - not.map_or(0, |not| not + 1) + 1;
            say(self.to, format!("{} twins say that it is one of {left}", walked.len()));
        }
    }

    /// Several twins go the whole way, each spared others, and are asked in the end.
    async fn walk_side_by_side(&mut self, path: &Path, spared: Vec<BTreeSet<u64>>) -> Res<Vec<Walked>> {
        let mut twins = Vec::new();
        let mut born = Ok(());
        for spared in &spared {
            self.twins += 1;
            let spare = spared.iter().map(|no| Rule::No(*no)).collect();
            match self.cradle.twin(&path.point).await {
                Ok(twin) => twins.push(twin.sparing(spare).passing_on(true).without(&path.idle)),
                Err(e) => {
                    born = Err(e);
                    break;
                }
            }
        }
        let walked = match &born {
            Ok(()) => join_all(twins.iter_mut().map(|twin| self.to_the_end(twin, path))).await,
            Err(_) => Vec::new(),
        };
        for twin in &twins {
            self.cradle.clear(twin).await;
        }
        born?;
        walked.into_iter().collect()
    }

    /// A twin lives through the requests up to the answer that had the sign, but for some, and is asked for the page:
    /// after every write from `from` on, or only in the end.
    async fn walk(&mut self, path: &Path, spared: &BTreeSet<u64>, every: bool) -> Res<Walked> {
        self.twins += 1;
        let point = self.halfway.as_ref().unwrap_or(&path.point).clone();
        let spare = spared.iter().map(|no| Rule::No(*no)).collect();
        // Nothing is held against what it answers on the way, whatever becomes of a write: nobody will ever visit it.
        let mut twin = self.cradle.twin(&point).await?.sparing(spare).passing_on(true).without(&path.idle);
        let walked = self.steps(&mut twin, &point, path, spared, every).await;
        self.cradle.clear(&twin).await;
        walked
    }

    async fn steps(
        &mut self,
        twin: &mut Twin,
        point: &Point,
        path: &Path,
        spared: &BTreeSet<u64>,
        every: bool,
    ) -> Res<Walked> {
        let Path { question, from, .. } = path;
        twin.ready().await?;
        let began = Instant::now();
        twin.catch_up(self.tail, *from).await?;
        if began.elapsed() >= self.long {
            say(self.to, format!("the twin is at request {from} after {} s", began.elapsed().as_secs()));
        }
        let at = if *from > point.next { self.record(from - 1).await?.t0 } else { point.at };
        if self.halfway.is_none() && began.elapsed() >= self.long {
            self.halfway = self.cradle.halfway(twin, point, at).await;
        }
        let last = self.record(self.seen.no).await?;
        if every {
            let before = Record { t0: at, t1: at, ..last.clone() };
            if self.sign.on(&twin.tells(question, &before, false).await?) == Some(true) {
                return Ok(Walked::There);
            }
            for no in self.suspects(*from).await.into_iter().filter(|no| !spared.contains(no)) {
                twin.catch_up(self.tail, no + 1).await?;
                let at = self.record(no).await?;
                if self.sign.on(&twin.tells(question, &at, false).await?) == Some(true) {
                    return Ok(Walked::Since(no));
                }
            }
        }
        self.to_the_end(twin, path).await
    }

    /// The rest of the way up to the answer that had the sign, and what the page is like there.
    async fn to_the_end(&self, twin: &mut Twin, path: &Path) -> Res<Walked> {
        twin.ready().await?;
        let (question, last) = (&path.question, self.record(self.seen.no).await?);
        twin.catch_up(self.tail, self.seen.to).await?;
        // Many a page is the one of the time before for the first who asks, and made anew behind their back.
        let mut answer = twin.tells(question, &last, true).await?;
        if self.sign.on(&answer) != Some(true) {
            tokio::time::sleep(AGAIN).await;
            answer = twin.tells(question, &last, true).await?;
        }
        let tomorrow = Record { t0: last.t0 + LATER, t1: last.t0 + LATER, ..last };
        Ok(match self.sign.on(&answer) {
            Some(true) => Walked::End,
            Some(false) if self.sign.on(&twin.tells(question, &tomorrow, false).await?) == Some(true) => Walked::Later,
            Some(false) => Walked::Never,
            None => Walked::Silent(answer.status),
        })
    }
}

/// The question without what a browser adds that has the page already: it wants to see it.
fn plainly(mut req: Request) -> Request {
    let has = ["if-none-match", "if-modified-since", "range", "if-range"];
    req.headers.retain(|(k, _)| !has.contains(&k.to_ascii_lowercase().as_str()));
    req
}

impl Flow {
    /// Reads in the journal where the sign came up: one stretch or two, of which the first is the shorter one.
    async fn came_up(&self, ask: &BlameAsk) -> Res<Vec<Gap>> {
        let (tail, sign) = (self.tail.lock().await, &ask.sign);
        let mut found = match &ask.page {
            Page::Any => gaps(tail.reads(ask.since, u64::MAX), sign, false, |_| true)?,
            Page::Target(page) => gaps(tail.reads(ask.since, u64::MAX), sign, false, |r| r.request.target == *page)?,
            Page::Of(no) => {
                let that = tail.seen(*no)?.ok_or_else(|| format!("request {no} is not in the journal"))?;
                if that.writes || sign.on(&that.response) != Some(true) {
                    return Err(format!("the answer to request {no} is no page that {sign}").into());
                }
                let same = |r: &Record| r.request.target == that.request.target;
                let own = |r: &Record| same(r) && twin::visitor(&r.request) == twin::visitor(&that.request);
                let found = gaps(tail.reads(ask.since, no + 1), sign, true, own)?;
                match found.iter().any(|g| g.clean.is_some()) {
                    true => found,
                    false => gaps(tail.reads(ask.since, no + 1), sign, true, same)?,
                }
            }
        };
        // Most pages lack most texts, so that one does from the first answer on tells nothing, unless somebody asks for it.
        found.retain(|g| g.clean.is_some() || ask.page != Page::Any || sign.shows);
        match (found.is_empty(), sign.shows) {
            (false, _) => Ok(found),
            (_, true) => {
                Err(format!("no answer in the journal shows {:?}: nobody was ever shown that", sign.text).into())
            }
            (_, false) => Err(format!("no page in the journal had {:?} first and lacked it later", sign.text).into()),
        }
    }

    /// Finds the requests that made a page show or lack something, each of them by itself.
    pub async fn blame(&self, ask: BlameAsk, to: &Say) -> Res<Value> {
        let _turn = self.turn().await?;
        let started = Instant::now();
        self.complete().await?;
        let gaps = self.came_up(&ask).await?;
        let read = started.elapsed().as_secs_f64();
        let points = self.points().await?;
        let one = async |no: u64| -> Res<(String, Value)> {
            let r = self.tail.lock().await.seen(no)?.ok_or_else(|| format!("request {no} is gone"))?;
            let told = json!({"no": no, "at": r.t0, "method": r.request.method, "target": r.request.target,
                              "status": r.response.status, "headers": twin::marks(&r.request)});
            Ok((r.request.target, told))
        };
        let (births, at_once) = (HashMap::new(), ask.at_once);
        let cradle = Twins { flow: self, to, at_once, births, halfway: None, left_behind: Vec::new() };
        let (tail, sign, seen) = (&self.tail, &ask.sign, gaps[0].seen);
        let mut search = Search {
            tail,
            sign,
            seen,
            to,
            cradle,
            twins: 0,
            halfway: None,
            long: LONG,
            whole: false,
            idle: 0,
            later: false,
        };
        let answer = search.any_of(&gaps, &points).await;
        let (twins, left_behind) = (search.twins, search.cradle.left_behind);
        let (gap, found) = answer?;
        let ((page, seen), mut clean) = (one(gap.seen.no).await?, Value::Null);
        if let Some(look) = &gap.clean {
            clean = one(look.no).await?.1;
        }
        let mut blamed = Vec::new();
        for no in &found.blamed {
            blamed.push(one(*no).await?.1);
        }
        let suspects = {
            let (tail, from) = (self.tail.lock().await, if found.put_away { found.point.next } else { found.from });
            match found.blamed.iter().all(|no| tail.is_write(*no)) {
                true => tail.writes(from, gap.seen.to).len(),
                false => tail.numbers(from, gap.seen.to).len(),
            }
        };
        say(to, format!("{twins} twins were asked, and all of them are cleared away"));
        Ok(json!({
            "machine": self.name, "sign": ask.sign.to_string(), "page": page, "seen": seen,
            "clean": clean, "blamed": blamed, "more": found.more, "anyway": found.anyway, "alone": found.alone, "suspects": suspects, "put_away": found.put_away,
            "from": found.from, "way": found.way, "idle": found.idle,
            "point": found.point.id, "point_at": found.point.at, "twins": twins, "left_behind": left_behind,
            "read_seconds": read, "seconds": started.elapsed().as_secs_f64(), "steps": to.steps(),
        }))
    }
}
