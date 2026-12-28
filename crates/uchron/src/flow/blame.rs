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
/// How often one twin is asked on its way for the page of a later day, and how often another one goes the same way to look
/// closer.
const LOOKS: usize = 60;
const CLOSER: usize = 4;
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
    }
}

pub(super) struct Found {
    pub(super) blamed: BTreeSet<u64>,
    /// Whether there may be still others.
    pub(super) more: bool,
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
        Ok(self.tail.lock().await.record(no)?.ok_or_else(|| format!("request {no} is not in the journal"))?)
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
            if let Some((blamed, more)) = proven {
                let Path { point, from, idle, .. } = path;
                let put_away = blamed.first().is_some_and(|no| *no < from);
                let mut got = self.tail.lock().await.numbers(point.next, from);
                got.retain(|no| !idle.contains(no));
                let (alone, way, idle) = (way.alone, got, idle.len());
                return Ok(Found { blamed, more, put_away, point, from, alone, way, idle });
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
    async fn prove(&mut self, path: &Path, mut walked: Walked) -> Res<(BTreeSet<u64>, bool)> {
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
                Walked::Never => return Ok((without, false)),
                // It is there without that request, too, and only stands behind an older page.
                Walked::Later => return Ok(self.put_away(path).await?.unwrap_or((without, false))),
                Walked::Silent(status) => {
                    return Err(self.silenced(no, status).into());
                }
                _ => {}
            }
            // Then there is another one that does it, or this one came right behind the one that did.
            let first = if sure { no } else { self.least(path, &blamed, no + 1).await? };
            if first == no {
                blamed = without;
                if blamed.len() == MANY {
                    return Ok((blamed, true));
                }
            } else {
                walked = Walked::Since(first);
            }
        }
    }

    /// Who did it, when others still got a page from before it, and it came to light only behind somebody who did nothing
    /// but have that page made anew. So a twin is asked on its way for the page of a day later, when no old one is left. It
    /// is that far behind the last page without the sign already, and looks there first. Then all since the point are
    /// suspects. Nobody, when the day alone would have brought it.
    async fn put_away(&mut self, path: &Path) -> Res<Option<(BTreeSet<u64>, bool)>> {
        say(
            self.to,
            format!("the page {} only later, for an older one was still told: who came before that?", self.sign),
        );
        self.later = true;
        if let Some(found) = self.turned(path).await? {
            return Ok(Some(found));
        }
        self.forget_halfway().await;
        // Now with every read, for one of them may have done it, or taken back what somebody honest did.
        let whole = Path { from: path.point.next, idle: Arc::default(), ..path.clone() };
        let more = path.from > whole.from || !path.idle.is_empty();
        if let Some(found) = if more { self.turned(&whole).await? } else { None } {
            return Ok(Some(found));
        }
        // To be asked for other days may have led the twin astray. These are asked in the end only.
        self.before_that(&whole).await
    }

    /// Those behind whom the page of a later day has the sign to stay, and whether there may be still others. A twin that
    /// is spared them has to be without it in the end.
    async fn turned(&mut self, path: &Path) -> Res<Option<(BTreeSet<u64>, bool)>> {
        let mut blamed = BTreeSet::new();
        while let Some(no) = self.turning(path, &blamed).await? {
            blamed.insert(no);
            say(self.to, format!("a day later the page {} since request {no}: now without it", self.sign));
            match self.walk(path, &blamed, false).await? {
                Walked::Never => return Ok(Some((blamed, false))),
                Walked::Silent(status) => return Err(self.silenced(no, status).into()),
                _ if blamed.len() == MANY => return Ok(Some((blamed, true))),
                _ => {}
            }
        }
        Ok(None)
    }

    /// The last request behind which the page of a later day came to have the sign, and kept it. Nobody, when it had it all
    /// along or does not have it in the end.
    async fn turning(&mut self, path: &Path, spared: &BTreeSet<u64>) -> Res<Option<u64>> {
        let (writes, mut all) = {
            let tail = self.tail.lock().await;
            (tail.writes(path.from, self.seen.to), tail.numbers(path.from, self.seen.to))
        };
        all.retain(|no| !spared.contains(no));
        // Right before each write and right behind it, for in between somebody may have read more than a page.
        let mut suspects: Vec<u64> = writes.into_iter().filter(|no| !spared.contains(no)).collect();
        for _ in 0..CLOSER {
            let ends = all.first().copied().into_iter().chain([self.seen.to]);
            let looks: BTreeSet<u64> = suspects.iter().flat_map(|no| [*no, no + 1]).chain(ends).collect();
            let looks = thinned(looks.into_iter().collect(), LOOKS);
            let told = self.walk_and_look(path, spared, &looks).await?;
            let Some(at) = turns(&told) else { return Ok(None) };
            let (without, with) = (looks[at], looks[at + 1]);
            suspects = all.iter().copied().filter(|no| (without..with).contains(no)).collect();
            if suspects.len() < 2 {
                return Ok(suspects.pop());
            }
        }
        Ok(None)
    }

    /// What a twin tells of the page of a later day right before each of these requests. Each time it is another day, for
    /// what it tells may be put away as well.
    async fn walk_and_look(&mut self, path: &Path, spared: &BTreeSet<u64>, looks: &[u64]) -> Res<Vec<Option<bool>>> {
        self.twins += 1;
        let point = self.halfway.as_ref().unwrap_or(&path.point).clone();
        let spare = spared.iter().map(|no| Rule::No(*no)).collect();
        let mut twin = self.cradle.twin(&point).await?.sparing(spare).passing_on(true).without(&path.idle);
        let told = async {
            twin.ready().await?;
            let last = self.record(self.seen.no).await?;
            let mut told = Vec::new();
            for (n, no) in (1..).zip(looks) {
                twin.catch_up(self.tail, *no).await?;
                let at = last.t0 + LATER * f64::from(n);
                let later = Record { t0: at, t1: at, ..last.clone() };
                told.push(self.sign.on(&twin.tells(&path.question, &later, false).await?));
            }
            Ok(told)
        }
        .await;
        self.cradle.clear(&twin).await;
        told
    }

    /// Why nobody is blamed when a twin gives no page without this request.
    fn silenced(&self, no: u64, status: u16) -> String {
        format!(
            "the page {} after request {no}, but without that a twin gives no page, only a {status}. So {no} is what lets that \
             visitor see it, and what did it may have come before: nobody is blamed",
            self.sign
        )
    }

    async fn before_that(&mut self, path: &Path) -> Res<Option<(BTreeSet<u64>, bool)>> {
        let (writes, all) = {
            let tail = self.tail.lock().await;
            (tail.writes(path.from, self.seen.to), tail.numbers(path.from, self.seen.to))
        };
        for suspects in [writes, all] {
            let mut blamed = BTreeSet::new();
            while let Some(no) = self.first_side_by_side(path, &suspects, &blamed).await? {
                blamed.insert(no);
                let walked = self.walk(path, &blamed, false).await?;
                let more = self.has(walked);
                if !more || blamed.len() == MANY {
                    return Ok(Some((blamed, more)));
                }
            }
        }
        Ok(None)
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
                let (none, sign) = ("without any of the requests that may have done it", self.sign);
                return Err(format!(
                    "{none} a twin gives no page that {sign} or not, only a {status}: nobody is blamed"
                )
                .into());
            }
            if not.is_none() && walked[0] != Walked::Never {
                return Ok(None); // it takes none of them
            }
            enough = many.iter().zip(&walked).find(|(_, w)| self.has(**w)).map_or(enough, |(many, _)| *many);
            not = many.into_iter().take_while(|many| *many < enough).last().or(not);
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

/// So many of them at most, spread evenly, with the first and the last.
fn thinned(all: Vec<u64>, most: usize) -> Vec<u64> {
    if all.len() <= most {
        return all;
    }
    (0..most).map(|i| all[i * (all.len() - 1) / (most - 1)]).collect()
}

/// The last look at a page without the sign, when there is one behind it and the page kept it from there on.
fn turns(told: &[Option<bool>]) -> Option<usize> {
    let last = told.iter().rposition(|sign| *sign != Some(true))?;
    (last + 1 < told.len()).then_some(last)
}

#[test]
fn a_twin_is_looked_at_so_often_and_the_last_turn_counts() {
    assert_eq!(thinned((0..5).collect(), 60), [0, 1, 2, 3, 4]);
    assert_eq!(thinned((0..1000).collect(), 4), [0, 333, 666, 999]);
    let (no, yes) = (Some(false), Some(true));
    assert_eq!(turns(&[no, yes, no, None, yes, yes]), Some(3));
    assert_eq!((turns(&[yes, yes]), turns(&[no, yes, no]), turns(&[no]), turns(&[])), (None, None, None, None));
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
                let that = tail.record(*no)?.ok_or_else(|| format!("request {no} is not in the journal"))?;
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
            let r = self.tail.lock().await.record(no)?.ok_or_else(|| format!("request {no} is gone"))?;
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
            "clean": clean, "blamed": blamed, "more": found.more, "alone": found.alone, "suspects": suspects, "put_away": found.put_away,
            "from": found.from, "way": found.way, "idle": found.idle,
            "point": found.point.id, "point_at": found.point.at, "twins": twins, "left_behind": left_behind,
            "read_seconds": read, "seconds": started.elapsed().as_secs_f64(), "steps": to.steps(),
        }))
    }
}
