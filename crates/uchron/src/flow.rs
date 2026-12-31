//! The whole flow, run inside `uchron watch`, because only the gate can be held: take a point, give birth to twins
//! from it, patch one, replay the journal into all of them, compare, and swap the patched twin in. Or swap back.
//!
//! The control twin is the honest witness. It is never patched, so it must answer exactly as the original did. If it
//! does not, the replay itself cannot be trusted, and uchron refuses to swap whatever the candidate says. When the
//! operator tells which requests were the attack, a third twin lives through the history in which they never came.

mod bench;
mod blame;
#[cfg(test)]
mod chance;
mod doubts;
mod exam;
pub mod inside;
mod needed;
mod reboot;
mod rehearse;
#[cfg(test)]
mod review;
pub mod room;
mod seconds;
mod sitting;
pub mod stolen;

pub use bench::Bench;
pub use blame::{BlameAsk, Page, Sign};
pub use exam::Exam;
pub use sitting::Sitting;

use crate::{
    Res,
    compare::{Diff, Window},
    gate::{self, AIR, Gate, Held, PATIENCE, Shut, TRIES, Upstream},
    http1::Request,
    judge::{Judged, Without, judge, numbers},
    names::Tokens,
    points::{self, Plan},
    record::{Point, Record, Tail},
    report,
    rules::Rule,
    serving::{Owed, Serving},
    twin::{self, AT_LAST, Change, Early, Hearing, Late, QUESTIONS, Shown, Twin, marks},
    virt::{self, Born, Virt, WaysOut, for_twins, shut},
    ways::{self, Sways, Unrest},
};
use doubts::Doubts;
use futures_util::future::join_all;
use seconds::Seconds;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    io,
    net::SocketAddr,
    ops::RangeInclusive,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};
use tokio::sync::{Mutex, MutexGuard, Notify, mpsc, oneshot};

/// How many requests a twin may lag behind live traffic when the flow decides; the rest is replayed while the gate is
/// held.
const CAUGHT_UP: u64 = 2;
/// On how many pages somebody looks for an order that only the answer to a write told.
const ELSEWHERE: usize = 3;
/// At a busy machine new ones come faster than that. There it is enough that every twin got through the last of them in
/// no more than this.
const LAP: Duration = Duration::from_millis(400);
/// How many requests the witness goes on at a time while others follow it.
const STRIDE: u64 = 500;
const LONGEST: Duration = Duration::from_secs(900);
/// How often the keeper of points looks whether one is due.
const LOOK: Duration = Duration::from_secs(1);
/// How long virtax may be silent when the gate asks whether it can have a first point before it opens.
const SILENT: Duration = Duration::from_secs(3);
/// How often virtax is asked once more to shut in the machine that a swap replaced.
const SHUT_IN: usize = 3;
/// And how soon again after that, for as long as it takes.
const OPEN: Duration = Duration::from_secs(10);
/// How soon it looks again after something was wrong that may be over by then.
const AGAIN: Duration = Duration::from_secs(60);
/// How long it waits for the requests inside to finish, with every new one waiting behind it: hardly at all while it can
/// as well look again SOON, and when it has done so SHY times in vain, longer, for without points there is no way back.
const QUIET: [Duration; 2] = [Duration::from_millis(400), Duration::from_secs(3)];
const SOON: Duration = Duration::from_secs(5);
const SHY: u32 = 5;
/// How long visitors wait for a point before it gives way to them: a busy store's took three seconds. virtax may be
/// writing out an earlier one, or the machine wrote a lot since. That is done with the gate open then, and the next point
/// is a small one. When that did not help twice, everybody waits longer, for without points there is no way back.
const HASTY: Duration = Duration::from_secs(4);
const PATIENT: Duration = Duration::from_secs(30);
const YIELDS: u32 = 2;
/// Where the files of `--with` are put inside the patched twin, and where the command then runs.
const PATCH_FOLDER: &str = "/root/uchron-patch";
/// What a twin can be.
const ROLES: [&str; 10] = [
    "control",
    "without",
    "workbench",
    "candidate",
    "second",
    "search",
    "bench",
    "room",
    reboot::PATCHED,
    reboot::WITNESS,
];
const BUSY: &str = "another flow is running";
/// How often the last moment comes, when the requests since the last one raise a doubt.
const LAST_MOMENTS: usize = 6;
const AGAIN_SLOWLY: &str = "this application works on after it answered, and a twin was asked too early: once more, with \
     more time after each write";
/// How long every visitor may wait at the last moment, while the last requests are replayed and judged.
const LAST_LOOK: Duration = Duration::from_secs(20);
const AGAIN_IN_STEP: &str = "this application works on after it answered, and the twins had hurried it: once more, with \
     as much time after each write as visitors had left";
const NOT_UNDONE: &str =
    "the last requests took too long while visitors waited: nothing undone, and undo can be asked again";
const TOO_LONG: &str = "the last requests took too long while visitors waited: nothing swapped";
fn undo_identity_matches(expected: Option<(&str, &str)>, current: &str, previous: &str) -> bool {
    expected.is_none_or(|(a, b)| !a.is_empty() && !b.is_empty() && a == current && b == previous)
}
const UNTRUSTED: &str =
    "the control twin answered differently from the machine, so the replay cannot be trusted: nothing swapped";
/// How much of what a patch says is kept: the end of it.
const SAID: usize = 800;
/// How much of the journal must have become useless before it is let go of.
const WORTH: u64 = 64 << 20;
/// How little room on the journal's disk is worth a warning.
const CROWDED: u128 = 1 << 30;
const JOURNALS_DISK: &str = "the disk the journal is on";
/// How many requests `uchron requests` lists at most, the newest of them.
const LISTED: usize = 1000;
/// How many reads a twin replays at once unless told otherwise.
pub const AT_ONCE: usize = 4;

/// How many of the places are kept in which an attack is answered otherwise: whoever has to say whether that is a no has
/// to see it.
const TOLD: usize = 4;
/// Of how many such requests both answers are kept.
const LOOKED_AT: usize = 20;

/// What a flow says on the way: passed on to the client as it comes, and kept with its time for the report.
pub struct Say {
    to: mpsc::UnboundedSender<String>,
    started: Instant,
    steps: std::sync::Mutex<Vec<Value>>,
}

impl Say {
    pub fn new(to: mpsc::UnboundedSender<String>) -> Self {
        Say { to, started: Instant::now(), steps: std::sync::Mutex::new(Vec::new()) }
    }

    fn steps(&self) -> Value {
        Value::Array(self.steps.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }
}

fn say(to: &Say, what: String) {
    let at = (to.started.elapsed().as_secs_f64() * 1e3).round() / 1e3;
    to.steps.lock().unwrap_or_else(|e| e.into_inner()).push(json!([at, what]));
    let _ = to.to.send(what); // nobody listening is no reason to stop
}

/// How often a long replay says how far it is.
const TELLS: Duration = Duration::from_secs(10);

/// Whether nothing at all speaks for the patch: no request was replayed and compared, and the operator did not say
/// that is fine.
fn unseen(twin: &Twin, rules: &[Rule]) -> bool {
    twin.replayed == twin.unknown && !rules.iter().any(|r| matches!(r, Rule::All))
}

/// What is said of a point that is not one of the machine that answers.
pub const FROM_BEFORE: &str = "is from before another machine took the place";

/// Which point the twins are born from.
pub enum Start {
    /// One taken for this patch.
    Now,
    Id(String),
    /// The newest from before this time, in seconds since the epoch.
    Before(f64),
}

pub struct PatchAsk {
    pub from: Start,
    pub swap: bool,
    pub accept: Vec<Rule>,
    /// The requests that were the attack, each rule with the words it was written in.
    pub attack: Vec<(String, Rule)>,
    /// The rules as the operator wrote them, for the report.
    pub accepting: String,
    pub attacking: String,
    pub command: String,
    /// Files the command needs: a twin has no way out, so it cannot fetch them.
    pub with: Vec<PathBuf>,
    /// How many reads a twin replays at once.
    pub at_once: usize,
    /// The machine it runs in, of those that belong together: the one that visitors reach, unless said.
    pub inside: Option<String>,
    /// The command does everything again that earlier patches did, so the point may be from before them.
    pub anew: bool,
    /// What the twin runs that is spared the attack, or, without an attack, one more unpatched twin: starting services
    /// again, say. What comes of that alone is not the patch's doing.
    pub baseline: Option<String>,
    /// A rehearsal sees no request from this number on, although there are more by now: so one can be held against another.
    pub until: Option<u64>,
    /// A number that whoever asks made up beforehand. It stands in the report, so what became of it can be looked up there
    /// when the answer was lost.
    pub event: Option<String>,
    /// Whether the patch has to survive that its server is started again.
    pub restart: bool,
}

impl PatchAsk {
    /// How far to replay when so many requests are there. Only a rehearsal ends early: a swap must know them all.
    fn enough(&self, ahead: u64) -> u64 {
        self.until.filter(|_| !self.swap).map_or(ahead, |until| ahead.min(until))
    }

    /// The requests a twin is spared that lives through the history without the attack.
    fn spared(&self) -> Vec<Rule> {
        self.attack.iter().map(|(_, r)| r.clone()).collect()
    }
}

/// A point that was not taken: why, and whether it was only given too little time.
struct Untaken {
    why: Box<dyn std::error::Error + Send + Sync>,
    hurried: bool,
}

/// How often in a row the keeper of points did not get one: because the gate would not close, and because the point gave
/// way to visitors.
#[derive(Default)]
struct Tries {
    noisy: u32,
    gave_way: u32,
    /// What is left of the last one.
    unfinished: Option<String>,
}

/// The machine a swap replaced, kept running for undo.
pub struct Kept {
    pub old: Arc<Upstream>,
    /// The first request it did not see. Not known when the journal of the gate that swapped was set aside: undo then
    /// cannot replay what the machine missed.
    pub from: Option<u64>,
    /// What it could send out before the swap: while it waits it may send nothing.
    pub ways: WaysOut,
    /// What an undo that broke off left undone. The machine that answers now holds it, and must not be cleared away.
    pub owed: Owed,
    /// The number that whoever asked for this swap gave it, so it can be told from any other.
    pub event: Option<String>,
    /// Why it may still send something out, as long as virtax did not shut it in. Whoever broke into it may be there.
    pub open: Option<String>,
}

/// The twins nobody patches: the witness, which gets every request, and the one that is spared the attack.
struct Unpatched {
    control: Twin,
    without: Option<Twin>,
    window: Window,
    /// What the witness tells now one way and then another when it is asked the same again and again.
    sways: std::sync::Mutex<Sways>,
    /// The one that was heard last. When the last requests raise the next doubt, it goes on from where it is.
    second: Mutex<Option<Twin>>,
    /// Where the witness was asked already whether it wavers.
    looked: BTreeSet<u64>,
    /// The words that an answer to a write told in another order, and for which it was asked pages already: some of them,
    /// or while visitors waited, one.
    sought: std::sync::Mutex<HashMap<BTreeSet<Vec<u8>>, bool>>,
    /// What became of the patch when its server was started again, if that was tried.
    restart: Value,
}

impl Unpatched {
    fn new(control: Twin, without: Option<Twin>, window: Window) -> Self {
        Unpatched {
            control: control.strict(),
            without,
            window,
            sways: Default::default(),
            second: Mutex::new(None),
            looked: BTreeSet::new(),
            sought: Default::default(),
            restart: Value::Null,
        }
    }

    fn swayed(&self) -> Sways {
        self.sways.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    async fn ready(&self) -> io::Result<()> {
        self.control.ready().await?;
        if let Some(w) = &self.without { w.ready().await } else { Ok(()) }
    }

    async fn catch_up(&mut self, tail: &Mutex<Tail>, until: u64) -> io::Result<()> {
        match &mut self.without {
            Some(w) => tokio::try_join!(self.control.catch_up(tail, until), w.catch_up(tail, until)).map(drop),
            None => self.control.catch_up(tail, until).await,
        }
    }

    /// The first request one of them has not seen.
    fn next(&self) -> u64 {
        self.without.as_ref().map_or(self.control.next, |w| w.next.min(self.control.next))
    }

    /// The first request none of them has seen.
    fn last(&self) -> u64 {
        self.without.as_ref().map_or(self.control.next, |w| w.next.max(self.control.next))
    }

    /// What an unpatched twin makes anew for every answer, the others may as well.
    fn teach(&mut self, candidate: &mut Twin) {
        self.teach_each_other();
        candidate.learn_from(&self.control);
    }

    /// Everything that can be learned of a candidate without another twin.
    async fn know(&self, ask: &PatchAsk, candidate: &mut Twin) {
        candidate.learn_from(&self.control);
        self.steady(candidate).await;
        self.know_its_ways(ask, candidate).await;
        candidate.cleared = self.swayed();
        candidate.all_its_ways();
    }

    /// What the witness does not explain when it is asked the same again and again.
    async fn unlike(&self, question: &Request, still: impl Fn(&Sways) -> Unrest) -> Unrest {
        self.control.sways(question, &self.sways, &self.window, still).await
    }

    /// Holds against the patch what the patched twin told now one way and then another, where the witness does not. An
    /// answer that came right when it was asked for again may only have been given too early: that is no fault when it
    /// stays right, and an unpatched twin told the same too early. When none did, the first answer stands against the
    /// patch until another unpatched twin gives the same ([`Flow::hear_another`]).
    async fn steady(&self, candidate: &mut Twin) {
        let mut calm = BTreeSet::new();
        for (no, (change, mut steps)) in std::mem::take(&mut candidate.wavered) {
            let Some(question) = change.question.clone() else { continue };
            let known = calm.contains(&report::kind(&change.target))
                && self.swayed().left_within(&change.target, &steps).changed.is_empty();
            if !known {
                steps.extend(candidate.wavers(&question, &self.window).await);
            }
            self.hold_against(candidate, no, change, &question, &steps, &mut calm).await;
        }
        for (no, Early { change, first, later, .. }) in std::mem::take(&mut candidate.again) {
            let Some(question) = change.question.clone() else { continue };
            if !calm.contains(&report::kind(&change.target)) {
                let steps = candidate.wavers(&question, &self.window).await;
                if !self.hold_against(candidate, no, change.clone(), &question, &steps, &mut calm).await {
                    continue;
                }
            }
            let still = |sways: &Sways| {
                let mut left = sways.left_of_gone(&change.target, &first, &later);
                left.changed.retain(|d| !self.control.momentary(d));
                left
            };
            if !self.unlike(&question, still).await.is_empty() {
                candidate.changed.insert(no, change);
            }
        }
    }

    /// Gives whether this kind of page is calm: whether the witness shows all of that unrest as well.
    async fn hold_against(
        &self,
        candidate: &mut Twin,
        no: u64,
        mut change: Change,
        question: &Request,
        steps: &[Vec<Diff>],
        calm: &mut BTreeSet<String>,
    ) -> bool {
        let left = self.unlike(question, |sways| sways.left_within(&change.target, steps)).await;
        if left.is_empty() {
            calm.insert(report::kind(&change.target));
            return true;
        }
        // An order that is lost shows in the answer, and every other unrest in itself.
        if !left.changed.is_empty() {
            change.diffs = left.changed;
        }
        candidate.unsteady.insert(no, change);
        false
    }

    /// What is left of these differences between two whole pages.
    async fn left(&self, question: &Request, diffs: &[Diff]) -> Vec<Diff> {
        self.unlike(question, |s| s.left_apart(&question.target, diffs)).await;
        self.swayed().left(&question.target, diffs.to_vec())
    }

    /// Finds out whether the words that an answer to a write told in another order change places on a page as well. The
    /// write cannot be asked for again, and when every page happened to be told as the machine told it, nobody has asked
    /// the witness for any of them twice. While visitors wait, `held`, it is asked for one page at most. Gives whether
    /// anybody looked, if only for such a page.
    ///
    /// Only what the witness itself told is looked for. A patched twin that tells another order in such an answer may have
    /// given one thing the price of another, and the more pages are asked, the more of that would pass for an order.
    async fn seek_order(&self, diffs: &[Diff], held: bool) -> bool {
        let moved = self.swayed().moved_unasked(diffs);
        {
            let (mut sought, words) = (self.sought.lock().unwrap_or_else(|e| e.into_inner()), moved.iter().cloned());
            let (words, all) = (words.collect::<BTreeSet<_>>(), sought.len() == QUESTIONS);
            let known = sought.get(&words).map_or(all, |only_one| held || !only_one);
            if moved.is_empty() || known {
                return false;
            }
            sought.insert(words, held);
        }
        for question in self.control.pages_with(&moved, if held { 1 } else { ELSEWHERE }).await {
            let still = |s: &Sways| Unrest { moved: s.moved_unasked(diffs), ..Unrest::default() };
            if self.unlike(&question, still).await.is_empty() {
                break;
            }
        }
        true
    }

    /// Looks whether the witness wavers where it told something else than the machine: then so did the machine. A write
    /// cannot be asked for again. But where it differs in an order alone, and other pages of the application tell the same
    /// words now in one order and then in another, that is no difference either.
    ///
    /// Only the witness is asked, and what the gate does is nothing to it. So while visitors wait, `held`, it is not asked
    /// once more what it was asked a moment before.
    async fn know_itself(&mut self, held: bool) {
        if self.control.changed.values().filter(|c| c.question.is_some()).count() > QUESTIONS {
            return;
        }
        let (asked, unasked): (BTreeMap<_, _>, BTreeMap<_, _>) =
            std::mem::take(&mut self.control.changed).into_iter().partition(|(_, c)| c.question.is_some());
        let mut sought = false;
        for (no, mut change) in asked.into_iter().chain(unasked) {
            change.diffs = match &change.question {
                Some(question) if held && self.looked.contains(&no) => {
                    self.swayed().left(&question.target, change.diffs)
                }
                Some(question) => {
                    self.looked.insert(no);
                    self.left(question, &change.diffs).await
                }
                None => {
                    // Visitors wait for one such search, not for one after another.
                    if !(held && sought) {
                        sought |= self.seek_order(&change.diffs, held).await;
                    }
                    self.swayed().left_unasked(change.diffs)
                }
            };
            if !change.diffs.is_empty() {
                self.control.changed.insert(no, change);
            }
        }
    }

    /// The same for what speaks against the patch, once for each kind of page, and once more where that is an order alone.
    async fn know_its_ways(&self, ask: &PatchAsk, candidate: &Twin) {
        let only_order = |diffs: &[Diff]| ways::but_for_order(diffs.to_vec(), |_| true).is_empty();
        let mut asked = BTreeSet::new();
        while asked.len() < QUESTIONS {
            let judged = verdict(ask, self, candidate);
            // Of a page that shows the attack's work only what the patched twin tells otherwise than the history without it.
            // What both of them put right would be asked for in vain, and a rare order beside it not often enough.
            let shows = judged.shows.iter().filter_map(|no| {
                let c = self.without.as_ref()?.changed.get(no)?;
                Some((c, judged.still.get(no).unwrap_or(&c.diffs)))
            });
            let mut next: Vec<(&Request, &[Diff])> = Vec::new();
            for (c, diffs) in judged.unexpected.values().map(|c| (c, &c.diffs)).chain(shows) {
                if let Some(question) = &c.question
                    && asked.insert((report::kind(&c.target), only_order(diffs)))
                {
                    next.push((question, diffs));
                }
            }
            if next.is_empty() {
                break;
            }
            for (question, diffs) in next {
                self.left(question, diffs).await;
            }
        }
        // An attack whose answer tells the same in another order may have been answered as it was then. It is put to the
        // witness after everything else, and only then: whoever does something by it, does it to the witness as well.
        let judged = verdict(ask, self, candidate);
        for c in judged.fended.values().filter(|c| only_order(&c.diffs)).take(QUESTIONS) {
            if let Some(question) = &c.question {
                self.left(question, &c.diffs).await;
            }
        }
    }

    /// The answers that speak against the patch, when it could be a matter of moments: they are few, nothing else speaks
    /// against it, and the patched twin tells what an unpatched one does when it is asked now. Those that differ only in
    /// what unpatched twins are known to tell at another moment are taken back at once, and the rest are given.
    async fn doubt(&self, ask: &PatchAsk, candidate: &mut Twin, pauses: &[Duration]) -> Res<Option<Doubt>> {
        if !candidate.unsteady.is_empty() {
            return Ok(None); // another moment would tell another thing once more
        }
        let judged = verdict(ask, self, candidate);
        let doubtful: BTreeSet<u64> = judged.unexpected.keys().chain(&judged.shows).copied().collect();
        let other_reasons =
            judged.against.len() > usize::from(!judged.unexpected.is_empty()) + usize::from(!judged.shows.is_empty());
        let other = self.without.as_ref().unwrap_or(&self.control);
        let question = |no: &u64| Some((*no, candidate.question(*no).or_else(|| other.question(*no))?));
        let Some(questions) = doubtful.iter().map(question).collect::<Option<Vec<_>>>() else { return Ok(None) };
        if questions.is_empty() || questions.len() > QUESTIONS || other_reasons {
            return Ok(None);
        }
        let (up, names, sways) = (other.upstream(), other.theirs(), self.swayed());
        let same = candidate.same_now(pauses, &up, None, &names, &questions, &self.window, &ask.accept, &sways).await?;
        if same.len() < questions.len() {
            return Ok(None); // it still answers otherwise, and an unpatched machine does not
        }
        let told: BTreeMap<u64, Option<Change>> =
            doubtful.iter().map(|no| (*no, candidate.changed.get(no).cloned())).collect();
        let known = |no: u64, c: &Change| self.beyond(ask, no, c, &sways).iter().all(|d| self.control.momentary(d));
        let (known, rest): (BTreeMap<_, _>, BTreeMap<_, _>) =
            told.into_iter().partition(|(no, c)| c.as_ref().is_some_and(|c| known(*no, c)));
        self.agree(ask, candidate, &known, &known.keys().copied().collect());
        let until = rest.keys().last().map_or(0, |no| no + 1);
        Ok((!rest.is_empty()).then_some(Doubt { told: rest, until }))
    }

    /// What of a change nobody expects, and is none of the application's ways.
    fn beyond(&self, ask: &PatchAsk, no: u64, c: &Change, sways: &Sways) -> Vec<Diff> {
        let expected = |d: &&Diff| ask.accept.iter().any(|r| r.covers(no, &c.target, &c.marks, d));
        sways.left(&c.target, c.diffs.iter().filter(|d| !expected(d)).cloned().collect())
    }

    /// A newborn unpatched twin that will listen at those requests for what the patched one told.
    fn listening(&self, ask: &PatchAsk, candidate: &Twin, doubt: &Doubt, mut second: Twin) -> Twin {
        second.learn_from(&self.control);
        let hearing = Hearing::of(candidate, doubt.told.clone(), &ask.accept, self.window.clone(), self.swayed());
        second.sparing(ask.spared()).hearing(hearing)
    }

    /// Takes back what it told as well.
    fn agree(&self, ask: &PatchAsk, candidate: &mut Twin, told: &BTreeMap<u64, Option<Change>>, heard: &BTreeSet<u64>) {
        let sways = self.swayed();
        for no in heard {
            candidate.moments += 1;
            if let Some(c) = candidate.changed.get(no) {
                self.control.learn_moments(&self.beyond(ask, *no, c, &sways));
            }
            match &self.without {
                Some(_) => drop(candidate.explained.insert(*no, told.get(no).cloned().flatten())),
                None => candidate.keep_expected(*no, &ask.accept),
            }
        }
    }

    fn teach_each_other(&mut self) {
        if let Some(w) = &mut self.without {
            self.control.learn_from(w);
            w.learn_from(&self.control);
        }
    }
}

/// Answers that may speak against a patch only because of the moment they were given: what the patched twin told there,
/// or none where that was what the machine told, and the first request after the last of them.
struct Doubt {
    told: BTreeMap<u64, Option<Change>>,
    until: u64,
}

/// What every twin of one flow is born with.
#[derive(Clone)]
struct Birth {
    point: String,
    /// When the point was taken, and the first request it does not hold.
    at: f64,
    next: u64,
    up: Arc<Upstream>,
    tokens: Arc<Tokens>,
    at_once: usize,
    late: Arc<Late>,
    /// What the operator does not count, on no machine: that is not the patch's doing.
    units: Vec<String>,
    /// The changes somebody expects of the patched one.
    accept: Vec<Rule>,
    /// What the witness shows the others.
    shown: Arc<Shown>,
    /// How far an earlier replay got that went too fast for the application: as far as that, twins go in step with the
    /// visitors.
    in_step: u64,
    /// The largest body of an answer.
    largest: usize,
    /// Writes that are taken never to have reached the machine.
    left_out: Arc<BTreeSet<u64>>,
    /// Where the clock is held for writes in the middle of which a second turned.
    seconds: Arc<BTreeMap<u64, f64>>,
    /// What a look inside the machines found.
    seen: Arc<inside::Seen>,
}

impl Birth {
    fn twin(&self, role: &'static str, name: String, born: Born) -> Twin {
        let addr = SocketAddr::new(born.ip, self.up.addr.port());
        let twin = Twin::new(role, name, born.id, addr, 0, self.next)
            .timed_by(self.up.clock.like(born.ip, &born.others, 1))
            .without_those_at(born.gone)
            .knowing(&self.tokens)
            .at_once(self.at_once)
            .reading(self.largest)
            .leaving_out(&self.left_out)
            .writing_at(&self.seconds)
            .not_counting(&self.units);
        if role == "search" {
            return twin.sharing(&self.late, self.in_step); // it is alone, and nobody shows it anything
        }
        let twin = twin.going_by(&self.shown);
        match role {
            // One that shall answer as early as the patched one did is given no more time than that had at first.
            "second" => twin,
            "candidate" => twin.sharing(&self.late, self.in_step).expecting(&self.accept),
            _ => twin.sharing(&self.late, self.in_step),
        }
    }
}

/// The few answers that speak against a patch, when they may come from the haste of the replay. A twin replays as fast as
/// it can. An application that puts work off for a moment may then find it undone where the machine had long done it, and
/// what comes of that can stay. This is believed only of an application that was late without the patch as well, and only
/// where a page told something else, not where it failed.
fn hurried(ask: &PatchAsk, unpatched: &Unpatched, candidate: &Twin) -> Vec<u64> {
    let late = unpatched.control.had_moments() || unpatched.without.as_ref().is_some_and(Twin::had_moments);
    let judged = verdict(ask, unpatched, candidate);
    let pages = judged.unexpected.values().all(|c| c.question.is_some() && c.status.0 == c.status.1);
    let few = (1..=QUESTIONS).contains(&judged.unexpected.len());
    match late && few && pages && judged.against.len() == 1 && candidate.unsteady.is_empty() {
        true => judged.unexpected.into_keys().collect(),
        false => Vec::new(),
    }
}

fn verdict(ask: &PatchAsk, unpatched: &Unpatched, candidate: &Twin) -> Judged {
    let (mut judged, odd) = (held_against(ask, unpatched, candidate), candidate.odd(&ask.accept));
    if !odd.is_empty() {
        judged.against.push(format!(
            "the patched twin made another code than both unpatched ones in the answer to {}. The machine told a third, for a \
             second turned while it was at a write, so nobody can tell which is right. If that does no harm, --accept it by \
             its number",
            numbers(&odd)
        ));
    }
    judged
}

fn held_against(ask: &PatchAsk, unpatched: &Unpatched, candidate: &Twin) -> Judged {
    let sways = unpatched.swayed();
    // What the witness tells one way as well as another says nothing, whoever told it.
    let still = |all: &BTreeMap<u64, Change>| -> BTreeMap<u64, Change> {
        let all: Vec<(&u64, &Change)> = all.iter().collect();
        let left = twin::at_once(&all, |(no, c)| {
            let diffs = match &c.question {
                Some(_) => sways.left(&c.target, c.diffs.clone()),
                None => sways.left_unasked(c.diffs.clone()),
            };
            (!diffs.is_empty()).then(|| (**no, Change { diffs, ..Change::clone(c) }))
        });
        left.into_iter().flatten().collect()
    };
    // What the patched twin tells now one way and then another stands against the patch, whatever else it told there.
    let unsteady = |changed: &mut BTreeMap<u64, Change>, apart: &mut BTreeMap<u64, Vec<Diff>>| {
        for (no, c) in &candidate.unsteady {
            changed
                .entry(*no)
                .or_insert_with(|| Change { diffs: Vec::new(), ..c.clone() })
                .diffs
                .extend(c.diffs.clone());
            if let Some(apart) = apart.get_mut(no) {
                apart.extend(c.diffs.clone());
            }
        }
    };
    let mut changed = still(&candidate.changed);
    let Some(w) = &unpatched.without else {
        unsteady(&mut changed, &mut BTreeMap::new());
        return judge(&changed, None, &ask.attack, &ask.accept);
    };
    let mut clean = still(&w.changed);
    for (no, told) in &candidate.explained {
        match told {
            Some(c) => drop(clean.insert(*no, c.clone())),
            None => drop(clean.remove(no)),
        }
    }
    let mut apart = BTreeMap::new();
    let mut found = candidate.as_spared.lock().unwrap_or_else(|e| e.into_inner());
    let mut open = Vec::new();
    for (no, c) in &changed {
        if candidate.explained.contains_key(no) {
            apart.insert(*no, Vec::new());
        } else if let Some(theirs) = clean.get(no).and_then(|w| w.response.as_ref())
            && let Some(mine) = &c.response
        {
            let two = (Arc::downgrade(theirs), Arc::downgrade(mine));
            match found.get(no).filter(|((a, b), _)| a.ptr_eq(&two.0) && b.ptr_eq(&two.1)) {
                Some((_, left)) => drop(apart.insert(*no, left.clone())),
                None => open.push((*no, c, theirs, mine, two)),
            }
        }
    }
    let (own, others) = (candidate.own_names(), w.own_names());
    let left = twin::at_once(&open, |(_, c, theirs, mine, _)| {
        let (page, window) = (c.page(), &unpatched.window);
        let diffs =
            candidate.apart_by(&own, page.as_deref(), theirs, &others.theirs(), mine, window, c.turned, &c.diffs);
        sways.left(&c.target, diffs)
    });
    drop((own, others));
    for ((no, c, .., two), left) in open.into_iter().zip(left) {
        if left.iter().all(|d| ask.accept.iter().any(|r| r.covers(no, &c.target, &c.marks, d))) {
            found.insert(no, (two, left.clone()));
        }
        apart.insert(no, left);
    }
    unsteady(&mut changed, &mut apart);
    let without = Without { changed: &clean, spared: &w.spared, apart };
    judge(&changed, Some(without), &ask.attack, &ask.accept)
}

struct Verdict {
    /// Whether only answers speak against the patch that came right when they were asked for again. A twin that has
    /// more time tells whether it was just asked too early.
    hurried: bool,
    patch: Value,
    /// Whether nothing speaks against the patch.
    clear: bool,
    swapped: bool,
    why: String,
    held: Option<Held>,
}

/// How the last moment before a swap ended.
enum Last {
    In,
    /// The last few requests raise a doubt that can still be looked into.
    Doubt,
    No(String),
}

fn refused(patch: Value, why: impl Into<String>) -> Res<Verdict> {
    Ok(Verdict { hurried: false, patch, clear: false, swapped: false, why: why.into(), held: None })
}

/// The verdict on a patch that could not even be put in.
/// The lanes of a race.
const WITNESS: usize = 0;
const SPARED: usize = 1;
const PATCHED: usize = 2;

/// How far each twin is, and how long the last lap took it.
struct Race {
    /// Whether visitors have to be overtaken. If not, it ends at a request.
    live: bool,
    end: AtomicU64,
    at: [AtomicU64; 3],
    lap: [AtomicU64; 3],
    /// Whether everybody is on the way, and since when. The patched twin is not before the patch is in.
    on: AtomicBool,
    since: std::sync::OnceLock<Instant>,
    over: AtomicBool,
}

impl Race {
    fn of(live: bool, end: u64, at: &[u64; 3]) -> Self {
        // A lane nobody runs in is as good as at the end.
        let lap = at.map(|at| AtomicU64::new(if at == u64::MAX { 0 } else { u64::MAX }));
        Race {
            live,
            end: AtomicU64::new(end),
            at: at.map(AtomicU64::new),
            lap,
            on: AtomicBool::new(false),
            since: std::sync::OnceLock::new(),
            over: AtomicBool::new(false),
        }
    }

    fn set(&self, lane: usize, next: u64, lap: Duration) {
        self.at[lane].store(next, SeqCst);
        self.lap[lane].store(lap.as_millis() as u64, SeqCst);
    }

    fn go(&self) {
        let _ = self.since.set(Instant::now());
        self.on.store(true, SeqCst);
    }

    /// Whether they are on the way for longer than that. A patch may take its time before.
    fn longer_than(&self, limit: Duration) -> bool {
        self.since.get().is_some_and(|since| since.elapsed() > limit)
    }

    /// Whether the last of them has come as far as visitors have, or as good as. Then none goes on.
    fn over(&self, live: u64) -> bool {
        let least = self.at.iter().map(|at| at.load(SeqCst)).min().unwrap_or(live);
        let quick = self.lap.iter().all(|lap| lap.load(SeqCst) <= LAP.as_millis() as u64);
        let behind = live.saturating_sub(least);
        let near = behind <= if self.live { CAUGHT_UP } else { 0 } || self.live && quick && behind < STRIDE;
        if near && self.on.load(SeqCst) {
            self.over.store(true, SeqCst);
        }
        self.over.load(SeqCst)
    }
}

/// Why a replay ends before anything is weighed.
enum Stop {
    Broken(Value),
    Failed(Box<dyn std::error::Error + Send + Sync>),
}

/// What a swap came to. The machine it replaced may be one that somebody broke into, so whether that can still send
/// something out is the first thing to know.
fn swapped(new: &str, old: &str, open: Option<String>) -> String {
    match open {
        None => format!("swapped: {new} answers now; {old} is kept for undo"),
        Some(e) => format!(
            "swapped: {new} answers now, but {old}, kept for undo, CAN STILL SEND SOMETHING OUT, for virtax did not shut it \
             in ({e}). Do that by hand, or run uchron keep when undo is not needed"
        ),
    }
}

fn broken(patch: Value) -> Res<Verdict> {
    let why = format!("the patch failed inside the candidate (exit {}), nothing swapped", patch["exit"]);
    refused(patch, why)
}

fn gave_way(held: &Held) -> String {
    let waited = held.whole().as_secs_f64();
    format!("a point gave way to visitors after {waited:.1} s: they go on while virtax writes out memory")
}

fn ms(held: &Option<Held>) -> Value {
    held.as_ref().map_or(Value::Null, |h| json!(h.whole().as_secs_f64() * 1e3))
}

fn last_chars(text: &str, n: usize) -> String {
    let skip = text.chars().count().saturating_sub(n);
    text.chars().skip(skip).collect()
}

pub struct Flow {
    /// The name `uchron watch` was given. Twins and points are named after it, whichever machine answers by now.
    name: String,
    gate: Arc<Gate>,
    virt: Virt,
    tail: Mutex<Tail>,
    reports: PathBuf,
    /// Whether the application was seen to work on after it answered: it does so in the next flow, too.
    late: Arc<Late>,
    serving: Serving,
    one: Arc<Mutex<()>>,
    /// How the flow that has the turn hears that somebody else wants it, when it is one that gives way.
    gives_way: std::sync::Mutex<Option<Arc<Notify>>>,
    /// How an exam hears that it has to end.
    sits: std::sync::Mutex<Option<Arc<sitting::End>>>,
    /// Held by whatever needs the points to stay as they are, and by the keeper of points for as long as it is at them.
    points: Mutex<()>,
    /// The machine whose memory was written out before its first point, or of which that was tried.
    warm: Mutex<Option<String>>,
    kept: Mutex<Option<Kept>>,
    /// The point an exam is held from, which must not be let go of.
    in_use: std::sync::Mutex<Option<String>>,
    /// Writes nobody knew the fate of, and that a witness showed never to have reached the machine.
    left_out: std::sync::Mutex<BTreeSet<u64>>,
    runs: AtomicU64,
    /// The last number that was given to a point.
    stamp: std::sync::Mutex<u64>,
    /// What keeps points from being taken or let go of without being asked for, when something does.
    trouble: std::sync::Mutex<Option<String>>,
}

/// What the old machine calls the things that visitors know by the names of the one that answers now. That had them in the
/// place of the old one's.
fn names_for_undo(up: &Upstream, current: &Upstream) -> Tokens {
    let mut learned = up.tokens.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let since = current.tokens.lock().unwrap_or_else(|e| e.into_inner()).clone();
    for (first, now) in since {
        let old = learned.get(&first).cloned().unwrap_or(first);
        learned.entry(now).or_insert(old);
    }
    learned
}

impl Flow {
    /// `kept` is the machine that a swap of an earlier gate replaced, when it still waits.
    pub fn new(name: String, gate: Arc<Gate>, virt: Virt, tail: Tail, dir: &Path, kept: Option<Kept>) -> Self {
        let reports = dir.join("reports");
        Flow {
            name,
            gate,
            virt,
            tail: Mutex::new(tail),
            late: Arc::default(),
            serving: Serving::at(dir),
            one: Arc::new(Mutex::new(())),
            gives_way: std::sync::Mutex::new(None),
            sits: std::sync::Mutex::default(),
            points: Mutex::new(()),
            warm: Mutex::new(None),
            trouble: std::sync::Mutex::new(None),
            in_use: std::sync::Mutex::new(None),
            left_out: std::sync::Mutex::default(),
            kept: Mutex::new(kept),
            runs: AtomicU64::new(report::last_run(&reports)),
            stamp: std::sync::Mutex::new(0),
            reports,
        }
    }

    /// What the machine is called that it watches, and the folder with everything about it.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn dir(&self) -> &Path {
        self.reports.parent().unwrap_or(&self.reports)
    }

    /// How many requests are whole in the journal, counted from the first without a gap, up to where a replay may stop.
    async fn complete(&self) -> Res<u64> {
        let mut t = self.tail.lock().await;
        t.poll()?;
        Ok(t.clean)
    }

    /// How many requests came by now, whole or not: whoever is as far as [`Flow::complete`] may still be far behind them.
    async fn numbered(&self) -> Res<u64> {
        let mut t = self.tail.lock().await;
        t.poll()?;
        Ok(t.next)
    }

    /// The turn of a flow: one at a time, and the points stay as they are until it is over. The keeper of points is
    /// done with them as soon as the gate is open again, so a flow waits for it.
    async fn turn(&self) -> Res<(MutexGuard<'_, ()>, MutexGuard<'_, ()>)> {
        let one = match self.one.try_lock() {
            Ok(one) => one,
            Err(_) => self.after_who_gives_way(self.one.lock()).await?,
        };
        self.count_on().await?;
        Ok((one, self.points.lock().await))
    }

    /// Goes on counting runs after every twin there is, the one that answers visitors since a swap too. The reports may
    /// be gone, and no name shall be given twice.
    async fn count_on(&self) -> Res<()> {
        let there = self.virt.named(|name| self.run_of(name).is_some()).await?;
        let here = [self.gate.upstream().name.clone()];
        let last = there.iter().map(|(_, name)| name).chain(&here).filter_map(|name| self.run_of(name)).max();
        self.runs.fetch_max(last.unwrap_or(0), SeqCst);
        Ok(())
    }

    /// Clears away the twins that nobody needs any more and nobody cleared away, because the gate broke off or stops now.
    /// Only those are touched that were written down as such when they were born. No number of theirs is given again, so
    /// what is born meanwhile is safe.
    pub fn clear_leftovers(self: &Arc<Self>) -> impl Future<Output = ()> + Send + 'static {
        let (flow, names) = (self.clone(), self.virt.leftovers());
        self.runs.fetch_max(names.iter().filter_map(|n| self.run_of(n)).max().unwrap_or(0), SeqCst);
        async move {
            if names.is_empty() {
                return;
            }
            let there = match flow.virt.named(|name| names.contains(name)).await {
                Ok(there) => there,
                Err(e) => return eprintln!("uchron: the twins an earlier flow left behind are not cleared away: {e}"),
            };
            let why = join_all(there.iter().map(|(id, _)| flow.remove(id))).await;
            for ((_, name), why) in there.iter().zip(why) {
                match why {
                    None => eprintln!("uchron: {name}, which an earlier flow left behind, is cleared away"),
                    Some(why) => eprintln!("uchron: {name}, which an earlier flow left behind, is still there: {why}"),
                }
            }
            // One that was written down in the journal when the gate broke off is somebody's way back.
            let known = {
                let mut t = flow.tail.lock().await;
                match t.poll() {
                    Ok(_) => t.points.iter().flat_map(|p| virt::each(&p.id)).map(str::to_string).collect(),
                    Err(_) => return,
                }
            };
            flow.virt.clear_points(&names, &known).await;
            flow.virt.clear_networks(names.iter().filter(|name| !there.iter().any(|(_, n)| n == *name))).await;
        }
    }

    /// The run a twin was born in, by its name.
    fn run_of(&self, name: &str) -> Option<u64> {
        let (role, run) = name.strip_prefix(self.name.as_str())?.strip_prefix('-')?.rsplit_once('-')?;
        run.parse().ok().filter(|_| ROLES.contains(&role))
    }

    /// Clears a machine away, unless it answers visitors or waits for undo.
    async fn remove(&self, id: &str) -> Option<String> {
        // Where two belong together and one is gone, the other goes by its own id, and is needed all the same.
        let among = |all: &str| virt::each(all).any(|one| virt::each(id).any(|this| this == one));
        let waits = self.kept.lock().await.as_ref().is_some_and(|k| among(&k.old.id));
        if waits || among(&self.gate.upstream().id) {
            return Some(format!("{id} is needed, and stays"));
        }
        self.virt.remove(id).await
    }

    /// Takes a point while the gate is held, and waits until it is ready before opening again, so that the point
    /// holds exactly the requests numbered below the one it names. `own` tells that nobody asked to keep it.
    pub async fn point(&self, own: bool, to: &Say) -> Res<Value> {
        self.warm_up().await;
        let name = self.name_for("point")?;
        let (mut taken, mut held) = self.gate.hold(|| self.take(&name, own, HASTY)).await;
        if self.settled(&name, &taken).await {
            say(to, gave_way(&held));
            if self.write_out(&self.gate.upstream(), virt::UNHURRIED).await.is_ok() {
                let name = self.name_for("point")?;
                let (again, for_it) = self.gate.hold(|| self.take(&name, own, PATIENT)).await;
                self.settled(&name, &again).await;
                (taken, held) = (again, if for_it.whole() > held.whole() { for_it } else { held });
            }
        }
        let (p, held_ms) = (taken.map_err(|t| t.why)?, held.whole().as_secs_f64() * 1e3);
        say(to, format!("point {} holds every request below {}; visitors waited {held_ms:.0} ms for it", p.id, p.next));
        Ok(json!({"point": p.id, "next": p.next, "at": p.at, "held_ms": held_ms}))
    }

    /// A name that nothing in virtax ever had, written down until it is known what becomes of it.
    fn name_for(&self, what: &str) -> Res<String> {
        let name = {
            let mut last = self.stamp.lock().unwrap_or_else(|e| e.into_inner());
            *last = (*last + 1).max((gate::now() * 1e3) as u64);
            format!("{}-{what}-{last}", self.name)
        };
        self.virt.passes(&name)?;
        Ok(name)
    }

    /// Called when the gate is open again: a point that is in the journal stays, and what is left of one that was not
    /// taken goes. Gives whether that one was only given too little time.
    async fn settled(&self, name: &str, taken: &Result<Point, Untaken>) -> bool {
        match taken {
            Ok(_) => _ = self.virt.keep(name),
            Err(_) => self.virt.discard(name).await,
        }
        taken.as_ref().is_err_and(|untaken| untaken.hurried)
    }

    /// Has virtax write out all that is not in its pool yet of a machine's memory. Nobody waits for it.
    async fn write_out(&self, up: &Upstream, limit: Duration) -> Res<()> {
        self.virt.warm_up(limit, &up.id, &self.name_for("warming")?).await
    }

    /// Whether there is none of these points of a machine, and it was not swapped in either: a twin is born from one.
    fn pointless(&self, up: &Upstream, points: &[Point]) -> bool {
        !points.iter().any(|p| p.of == Some(up.is())) && self.run_of(&up.name).is_none()
    }

    /// Whether the gate has to wait for the first point of its machine. A virtax that is silent now keeps nobody out, and
    /// is not even asked when the journal knows a point.
    async fn has_to_wait(&self, up: &Upstream) -> bool {
        let known = {
            let mut t = self.tail.lock().await;
            t.poll().is_err() || !self.pointless(up, &t.points)
        };
        !known && matches!(tokio::time::timeout(SILENT, self.virt.points()).await, Ok(Ok(_)))
    }

    /// Before the first point of a machine: has virtax write out all of its memory while the gate does not wait for that.
    /// Then nobody waits for more than what the machine wrote since. One that was swapped in began with a point's memory,
    /// but the patch and the look inside it wrote a lot of their own.
    async fn warm_up(&self) {
        let (up, mut warm) = (self.gate.upstream(), self.warm.lock().await);
        if warm.as_ref() == Some(&up.id) {
            return;
        }
        let Ok(points) = self.points().await else { return }; // whoever takes the point will say why
        if !matches!(self.full().await, Ok(None)) {
            return;
        }
        if !points.iter().any(|p| p.of == Some(up.is())) {
            // An undo waits for this, so what a twin wrote gets no longer than a point that visitors wait for.
            let limit = if self.run_of(&up.name).is_some() { PATIENT } else { virt::UNHURRIED };
            let began = Instant::now();
            match self.write_out(&up, limit).await {
                Ok(()) => eprintln!(
                    "uchron: the memory of {} was written out for its first point, in {:.1} s",
                    up.name,
                    began.elapsed().as_secs_f64()
                ),
                Err(e) => eprintln!("uchron: visitors may have to wait for the first point of {}: {e}", up.name),
            }
        }
        *warm = Some(up.id.clone());
    }

    /// Called only while the gate is held, for no longer than `limit`.
    async fn take(&self, name: &str, own: bool, limit: Duration) -> Result<Point, Untaken> {
        // Asked only now: a swap may have put another machine there while the gate was still open.
        let (up, next, began) = (self.gate.upstream(), self.gate.next_number(), Instant::now());
        let told = up.clock.read_at_once().await;
        let at = told.unwrap_or_else(gate::now);
        if told.is_some() {
            up.clock.point_at_once(true).await;
        }
        let id = self.virt.capture(limit, &up.id, name).await;
        if told.is_some() {
            up.clock.point_at_once(false).await;
        }
        let hurried = limit < PATIENT && began.elapsed() >= limit;
        let id = match id {
            Ok(id) => id,
            Err(why) => return Err(Untaken { why, hurried }),
        };
        if let Err(e) = self.gate.journal().point(&id, next, at, own) {
            // Nobody could ever tell what it holds.
            return Err(Untaken { why: format!("the point could not be written down: {e}").into(), hurried: false });
        }
        let tokens = Arc::new(up.tokens.lock().unwrap_or_else(|e| e.into_inner()).clone());
        Ok(Point { id, next, at, own, of: Some(up.is()), tokens, ..Default::default() })
    }

    /// Why nothing new should go into virtax's pool, when it is nearly full.
    async fn full(&self) -> Res<Option<String>> {
        let (size, used, reserve) = self.virt.room().await?;
        let gib = |n: u128| n as f64 / f64::from(1 << 30);
        Ok(points::cramped(size, used, reserve).then(|| {
            format!(
                "virtax's pool has {:.1} GiB free, and at {:.1} GiB the writes of every machine wait. Make room, or keep \
                 fewer points (--keep-all, --keep-daily)",
                gib(size.saturating_sub(used)),
                gib(reserve)
            )
        }))
    }

    /// Why the journal may soon turn visitors away: a request that cannot be written down is not let in.
    fn crowded(&self) -> Option<String> {
        let on = rustix::fs::statvfs(self.gate.journal_path()).ok()?;
        let free = u128::from(on.f_bavail) * u128::from(on.f_frsize);
        (free < CROWDED).then(|| {
            format!(
                "{JOURNALS_DISK} has {} MiB free. Once it is full, visitors are turned away with a 503, for \
                 what is not in the journal can never be replayed. Make room, or keep fewer points (--keep-all, \
                 --keep-daily)",
                free >> 20
            )
        })
    }

    /// The points of the journal that virtax still has, in the order they were taken.
    async fn points(&self) -> Res<Vec<Point>> {
        let there = self.virt.points().await?;
        let mut t = self.tail.lock().await;
        t.poll()?;
        Ok(t.points.iter().filter(|p| virt::there(&there, &p.id)).cloned().collect())
    }

    async fn find_point(&self, from: &Start, to: &Say) -> Res<Point> {
        let id = match from {
            Start::Now => self.point(true, to).await?["point"].as_str().unwrap_or_default().to_string(),
            Start::Id(id) => id.clone(),
            Start::Before(at) => {
                let p = points::before(&self.points().await?, *at)?.clone();
                say(
                    to,
                    format!(
                        "the newest point from before {} is {}, from {}",
                        points::shown(*at),
                        p.id,
                        points::shown(p.at)
                    ),
                );
                return Ok(p);
            }
        };
        let mut t = self.tail.lock().await;
        t.poll()?;
        Ok(t.point(&id).ok_or_else(|| points::unknown(&id))?.clone())
    }

    /// Every point a patch can start from, for `uchron points`.
    pub async fn list(&self) -> Res<Value> {
        let here = Some(self.gate.upstream().is());
        let all = self.points().await?;
        let one = |p: &Point| json!({"point": p.id, "at": p.at, "next": p.next, "own": p.own, "here": p.of == here});
        let points: Vec<Value> = all.iter().map(one).collect();
        Ok(json!({"points": points, "next": self.gate.requests(), "trouble": self.trouble()}))
    }

    /// The requests of the journal since a time that one of the rules names, or all of them: to find the attack.
    pub async fn asked(&self, since: f64, only: &[(String, Rule)]) -> Res<Value> {
        let mut t = self.tail.lock().await;
        t.poll()?;
        let named = |r: &Record| {
            only.is_empty() || only.iter().any(|(_, o)| o.names(r.no, &r.request.target, &marks(&r.request)))
        };
        let (mut newest, mut older) = (VecDeque::new(), 0);
        for r in t.since(0, since) {
            let r = r?;
            if named(&r) {
                newest.push_back(json!({"no": r.no, "at": r.t0, "method": r.request.method,
                        "target": r.request.target, "status": r.response.status, "headers": marks(&r.request)}));
            }
            if newest.len() > LISTED {
                newest.pop_front();
                older += 1;
            }
        }
        Ok(json!({"requests": newest, "older": older}))
    }

    /// What keeps points from being taken or let go of without being asked for, when something does.
    pub fn trouble(&self) -> Option<String> {
        self.trouble.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Says what is wrong with the points, once, or that nothing is any more.
    fn troubled(&self, why: Option<String>) {
        let mut now = self.trouble.lock().unwrap_or_else(|e| e.into_inner());
        if *now != why {
            match &why {
                Some(why) => eprintln!("uchron: {why}"),
                None => eprintln!("uchron: points are taken and let go of again"),
            }
        }
        *now = why;
    }

    /// For as long as the gate runs: takes a point when one is due, and lets go of those that have had their time.
    /// Visitors wait while a point is taken, up to half a minute when it fails, so a failed one is not tried again
    /// before the next is due. One that gave way to them is, as soon as virtax has written out what it had to. No flow has
    /// to wait for that either.
    ///
    /// The gate opens when `first` is let go of: as soon as a machine that had no point has one, or cannot have it. Then no
    /// request is older than the first point, and nobody waits for that one.
    pub async fn keep_points(&self, plan: Plan, first: oneshot::Sender<()>) {
        let up = self.gate.upstream();
        let mut first = Some(first);
        if plan.every.is_some() && self.has_to_wait(&up).await {
            eprintln!("uchron: the gate opens when the first point of {} is there", up.name);
        } else {
            drop(first.take());
        }
        let every = plan.every.unwrap_or(AGAIN);
        let mut tick = tokio::time::interval(every.min(LOOK));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut last: Option<(String, Instant)> = None;
        let (mut tries, mut not_before) = (Tries::default(), Instant::now());
        loop {
            tick.tick().await;
            if Instant::now() < not_before {
                continue;
            }
            let Ok(still) = self.points.try_lock() else { continue }; // a flow needs them as they are
            if plan.every.is_some() {
                self.warm_up().await;
            }
            let (noisy, gave) = (tries.noisy, tries.gave_way);
            let looked = self.tend(&plan, &mut last, &mut tries).await;
            drop(still);
            if tries.gave_way <= gave && first.take().is_some() {
                eprintln!("uchron: the gate is open");
            }
            if let Some(name) = tries.unfinished.take() {
                self.virt.discard(&name).await;
                if tries.gave_way > gave {
                    let _ = self.write_out(&self.gate.upstream(), virt::UNHURRIED).await;
                }
            }
            let (why, pause) = match looked {
                Ok(None) if tries.noisy > noisy => (None, every.min(SOON)),
                Ok(None) => (None, Duration::ZERO),
                Ok(why) => (why, every.min(AGAIN)),
                Err(e) => (Some(format!("no point is taken: {e}")), every),
            };
            not_before = Instant::now() + pause;
            self.troubled(why);
        }
    }

    /// One look at the points. What it gives is what is wrong with them.
    async fn tend(&self, plan: &Plan, last: &mut Option<(String, Instant)>, tries: &mut Tries) -> Res<Option<String>> {
        let (points, asked) = {
            let mut t = self.tail.lock().await;
            t.poll()?;
            (t.points.clone(), self.gate.next_number())
        };
        let mut stays = None;
        let in_use = self.in_use.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let old = points::outlived(&points, gate::now(), plan).into_iter().map(|p| &p.id);
        for id in old.filter(|id| in_use.as_ref() != Some(*id)) {
            // First in virtax: a point that only the journal knows is never offered, one that only virtax knows stays.
            if let Err(e) = self.virt.forget(id).await {
                stays = Some(format!("{id} has had its time, but virtax does not let go of it: {e}"));
                break; // the next would take as long to fail, and a point may be due
            }
            self.gate.journal().gone(id)?;
        }
        if let Err(e) = self.forget().await {
            stays = Some(format!("the journal cannot give back the room of what no point needs any more: {e}"));
        }
        let stays = stays.or_else(|| self.crowded());
        let Some(every) = plan.every else { return Ok(stays) };
        let here = Some(self.gate.upstream().is());
        // A point of the machine that a swap replaced still has the hole, so the new machine gets one at once.
        let newest = points.iter().rev().find(|p| p.of == here);
        if let Some(p) = newest
            && last.as_ref().is_none_or(|(id, _)| *id != p.id)
        {
            // By our steady clock from here on: a wall clock can be set back.
            let age = Duration::try_from_secs_f64(gate::now() - p.at).unwrap_or_default().min(every);
            *last = Some((p.id.clone(), Instant::now().checked_sub(age).unwrap_or_else(Instant::now)));
        }
        let due = match (newest, &last) {
            (Some(p), Some((_, at))) => asked > p.next && at.elapsed() >= every,
            _ => true,
        };
        if !due {
            return Ok(stays.or_else(|| self.trouble().filter(|why| !why.starts_with(JOURNALS_DISK))));
        }
        if let Some(full) = self.full().await? {
            return Ok(Some(format!("no point is taken: {full}")));
        }
        let patience = QUIET[usize::from(tries.noisy >= SHY)];
        let limit = if tries.gave_way < YIELDS { HASTY } else { PATIENT };
        let name = self.name_for("point")?;
        let Some((taken, held)) = self.gate.hold_if_quiet(patience, || self.take(&name, true, limit)).await else {
            let _ = self.virt.keep(&name); // there is no such point
            tries.noisy += 1;
            let long = "no point is taken: a request that takes long keeps the gate from closing for it";
            return Ok(stays.or_else(|| (tries.noisy > SHY).then(|| long.into())));
        };
        tries.noisy = 0;
        let p = match taken {
            Ok(p) => p,
            Err(untaken) => {
                tries.unfinished = Some(name);
                if untaken.hurried {
                    tries.gave_way += 1;
                    eprintln!("uchron: {}", gave_way(&held));
                    return Ok(stays);
                }
                tries.gave_way = 0;
                return Err(untaken.why);
            }
        };
        tries.gave_way = 0;
        let _ = self.virt.keep(&name);
        let held_ms = held.whole().as_secs_f64() * 1e3;
        eprintln!("uchron: point {} of {}; visitors waited {held_ms:.0} ms", p.id, points::shown(p.at));
        Ok(stays)
    }

    /// Lets the journal go of what neither a point nor undo needs any more.
    async fn forget(&self) -> Res<()> {
        let undo = self.kept.lock().await.as_ref().and_then(|k| k.from);
        let mut t = self.tail.lock().await;
        t.poll()?;
        let gone = t.forget(self.gate.journal_path(), undo.unwrap_or(u64::MAX), WORTH)?;
        if gone > 0 {
            eprintln!("uchron: the journal let go of {} MiB that no point needs any more", gone >> 20);
        }
        Ok(())
    }

    /// Two twins from a point, one patched, the journal replayed into both, and with `swap` the candidate in the
    /// machine's place when the control answered exactly as the machine did and every change is one the operator
    /// expects. Whatever happens, a report is written and the twins that are not needed are cleared away.
    pub async fn patch(self: &Arc<Self>, ask: PatchAsk, to: &Say) -> Res<Value> {
        let _turn = self.turn().await?;
        self.patched(ask, true, to).await
    }

    /// [`Flow::patch`] for whoever has the turn, and the points. `theft` tells whether the attack is one: an audit names
    /// requests only to be spared them.
    async fn patched(self: &Arc<Self>, mut ask: PatchAsk, theft: bool, to: &Say) -> Res<Value> {
        if ask.swap && self.kept.lock().await.is_some() {
            return Err("the last swap still waits: run uchron undo or uchron keep first".into());
        }
        self.virt.one_of(&self.gate.upstream().id, ask.inside.as_deref())?;
        reboot::possible(&ask, &self.virt)?;
        let (started, first) = (Instant::now(), self.runs.load(SeqCst) + 1);
        let (mut in_step, mut left_behind): (u64, Vec<String>) = (0, Vec::new());
        let (mut doubts, mut seconds, mut in_haste) = (self.doubts(), Seconds::default(), Vec::new());
        let (birth, unpatched, candidate, ran, run) = loop {
            let birth = self.prepare(&ask, in_step, &doubts, &seconds, to).await?;
            if !theft {
                let _ = birth.seen.spared.set(());
            }
            let run = self.next_run();
            let mut roles = vec!["control", "candidate"];
            if !ask.attack.is_empty() || ask.baseline.is_some() {
                roles.push("without");
            }
            say(to, format!("{} twins are born from {}, each shut in by itself", roles.len(), birth.point));
            let mut twins = self.bear(&birth, run, &roles).await?.into_iter();
            let (Some(control), Some(mut candidate)) = (twins.next(), twins.next()) else {
                return Err("a twin was not born".into());
            };
            let window = self.tail.lock().await.window.clone();
            let mut unpatched = Unpatched::new(control, twins.next().map(|w| w.sparing(ask.spared())), window);
            let ran = match self.run(&ask, &birth, &mut unpatched, &mut candidate, to).await {
                Err(e) if unpatched.control.lost() => refused(Value::Null, format!("{UNTRUSTED} ({e})")),
                ran => ran,
            };
            let untrusted = matches!(&ran, Ok(v) if v.why.starts_with(UNTRUSTED));
            let early = match &ran {
                Ok(_) if untrusted => birth.late.seen(),
                Ok(v) => v.hurried && birth.late.unpatched(),
                Err(_) => false,
            };
            let without = match untrusted {
                true => self.doubt_arrival(&mut doubts, &birth, &unpatched.control).await,
                false => None,
            };
            let turned = match &ran {
                Ok(v) if !untrusted && !v.swapped && held_against(&ask, &unpatched, &candidate).against.is_empty() => {
                    let odd = candidate.odd(&ask.accept).first().copied();
                    self.other_second(&mut seconds, &birth, odd).await
                }
                _ => None,
            };
            let mut again = without.or(turned).or_else(|| (in_step == 0 && early).then(|| AGAIN_SLOWLY.to_string()));
            if again.is_none() && in_step == 0 && matches!(&ran, Ok(v) if !untrusted && !v.clear && !v.swapped) {
                in_haste = hurried(&ask, &unpatched, &candidate);
                again = (!in_haste.is_empty()).then(|| AGAIN_IN_STEP.to_string());
            }
            if !untrusted && ran.is_ok() {
                self.settle(&doubts);
            }
            if let Some(why) = again {
                if why == AGAIN_SLOWLY || why == AGAIN_IN_STEP {
                    in_step = unpatched.last().max(candidate.next);
                }
                say(to, why);
                ask.from = Start::Id(birth.point);
                let second = unpatched.second.get_mut().take();
                let twins = [&unpatched.control, &candidate].into_iter().chain(&unpatched.without).chain(&second);
                let gone = twins.map(|twin| self.remove(&twin.id));
                left_behind.extend(join_all(gone).await.into_iter().flatten());
                continue;
            }
            break (birth, unpatched, candidate, ran, run);
        };
        let second = unpatched.second.lock().await.take();
        let mut gone = vec![&unpatched.control.id];
        gone.extend(unpatched.without.iter().chain(&second).map(|w| &w.id));
        if !matches!(&ran, Ok(v) if v.swapped) {
            gone.push(&candidate.id);
        }
        left_behind.extend(join_all(gone.iter().map(|id| self.remove(id))).await.into_iter().flatten());
        if ran.is_err() {
            // One that was only being born when it broke off is in nobody's hands.
            self.clear_behind(first).await;
        }
        say(to, "the twins that are not needed are cleared away".to_string());
        let mut stolen = if theft { self.stolen(&ask, birth.next).await } else { Default::default() };
        let ran = stolen.hushed(ran);
        let mut report = self.write_up(&ask, &birth, &unpatched, &candidate, &ran, to).await;
        report["run"] = json!(run);
        report["left_behind"] = json!(left_behind);
        report["in_haste"] = json!(in_haste);
        report["seconds"] = json!(started.elapsed().as_secs_f64());
        let mut report = stolen::told_in(&Arc::new(stolen.into()), report).await;
        self.file(&mut report)?;
        ran.map(|_| report)
    }

    /// What earlier flows found out about writes whose answer never came.
    fn doubts(&self) -> Doubts {
        Doubts::from(self.left_out.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }

    /// The witness agreed with the machine without these.
    fn settle(&self, doubts: &Doubts) {
        self.left_out.lock().unwrap_or_else(|e| e.into_inner()).clone_from(&doubts.left);
    }

    /// Why it may be worth to replay once more, when the witness told something else than the machine after a write that
    /// nobody knows the fate of.
    async fn doubt_arrival(&self, doubts: &mut Doubts, birth: &Birth, witness: &Twin) -> Option<String> {
        let wrong = *witness.changed.keys().next()?;
        let open = self.tail.lock().await.doubtful(birth.next, wrong);
        let no = doubts.next(wrong, &open)?;
        Some(format!(
            "the answer to request {no} never came, so nobody knows whether {} got it, and with it the witness tells \
             another story: once more, without it",
            birth.up.name
        ))
    }

    /// Why it may be worth to replay once more, when the unpatched twins agree on a code at request `odd`, and it is not
    /// the machine's: a second turned while that was at a write, and they did it in the wrong one.
    async fn other_second(&self, seconds: &mut Seconds, birth: &Birth, odd: Option<u64>) -> Option<String> {
        let turned = self.tail.lock().await.turned(birth.next, odd?);
        let no = seconds.next(odd?, &turned)?;
        seconds.before.push(birth.shown.heard());
        Some(format!(
            "a second turned while {} was at request {no}, and a code in the answer to request {} shows that the twins did it \
             in the wrong one: once more, in the other",
            birth.up.name, odd?
        ))
    }

    /// What a machine is called that is born for this part of a flow now.
    fn next_name(&self, role: &str) -> String {
        format!("{}-{role}-{}", self.name, self.next_run())
    }

    fn next_run(&self) -> u64 {
        self.runs.fetch_add(1, SeqCst) + 1
    }

    /// Clears away every twin of an exam, by the number of its first run. When it was broken off, looks again a little
    /// later for one that was only being born.
    pub async fn clear(&self, first: u64, broken_off: bool) {
        *self.in_use.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.sweep(first..=self.runs.load(SeqCst), if broken_off { &[0, 3, 10] } else { &[0] }).await;
    }

    /// Clears away every twin of these runs, once after each pause.
    async fn sweep(&self, runs: RangeInclusive<u64>, pauses: &[u64]) {
        for pause in pauses {
            tokio::time::sleep(Duration::from_secs(*pause)).await;
            let ours = |name: &str| self.run_of(name).is_some_and(|run| runs.contains(&run));
            let there = self.virt.named(ours).await.unwrap_or_default();
            join_all(there.iter().map(|(id, _)| self.remove(id))).await;
        }
    }

    /// Everything that must hold before a twin is born for a patch, and what the twins are born with.
    async fn prepare(&self, ask: &PatchAsk, in_step: u64, doubts: &Doubts, seconds: &Seconds, to: &Say) -> Res<Birth> {
        let up = self.gate.upstream();
        // Visitors may still carry tokens from the machine before the one the point holds.
        let Point { id: point, next, at, of, tokens, .. } = self.find_point(&ask.from, to).await?;
        if of.as_ref() != Some(&up.is()) {
            let gap =
                format!("{point} {FROM_BEFORE} of the one it holds, so the twins have no patch that went in since");
            if ask.swap && !ask.anew {
                return Err(format!(
                    "{gap}. Swapped in, the patched one would open those holes again. Give a point from after that, or \
                     say --anew when the command puts in all of them"
                )
                .into());
            }
            say(to, gap);
        }
        self.came(next, &ask.attack).await?;
        if let Some(full) = self.full().await? {
            return Err(format!("no twin is born: {full}").into());
        }
        let units = ask.accept.iter().filter_map(Rule::unit).collect();
        self.tail.lock().await.window.overlook(ask.accept.iter().filter_map(Rule::line));
        let (accept, shown) = (ask.accept.clone(), Shown::after(next, &seconds.before));
        let (at_once, late) = (ask.at_once, self.late.clone());
        let (largest, left_out) = (self.gate.max_body(), Arc::new(doubts.left.clone()));
        let seconds = Arc::new(seconds.held.clone());
        Ok(Birth {
            point,
            at,
            next,
            up,
            tokens,
            at_once,
            late,
            units,
            accept,
            shown,
            in_step,
            largest,
            left_out,
            seconds,
            seen: Arc::default(),
        })
    }

    /// What is told of a patch, whatever came of it.
    async fn write_up(
        &self,
        ask: &PatchAsk,
        birth: &Birth,
        unpatched: &Unpatched,
        candidate: &Twin,
        ran: &Res<Verdict>,
        to: &Say,
    ) -> Value {
        let judged = match candidate.replayed {
            0 => Judged::default(), // it told nothing that could be judged
            _ => verdict(ask, unpatched, candidate),
        };
        let without = unpatched.without.as_ref().map(Twin::summary);
        let mut report = json!({
            "machine": birth.up.name, "point": birth.point, "point_at": birth.at, "late": birth.late.at(), "replayed_from": birth.next,
            "replayed_until": candidate.next,
            "accept": ask.accepting, "swap_asked": ask.swap, "control": unpatched.control.summary(),
            "candidate": candidate.summary(), "without": without, "against": judged.against,
            "left_out": birth.left_out.range(birth.next..candidate.next.max(birth.next)).collect::<Vec<_>>(),
            "other_second": birth.seconds.keys().collect::<Vec<_>>(),
        });
        report["candidate"]["groups"] = json!(report::judged(&judged));
        if ask.restart {
            reboot::write_up(&mut report, &unpatched.restart);
        }
        if ask.baseline.is_some() {
            report["baseline"] = json!({"command": ask.baseline, "as_well": judged.undone});
        }
        if !ask.attack.is_empty() {
            let became = |(no, c): (&u64, &Change)| {
                let places = c.diffs.iter().filter(|d| !(d.was.trim().is_empty() && d.now.trim().is_empty()));
                let all: Vec<Value> = places.map(|d| json!([d.was, d.now])).collect();
                let told = &all[..all.len().min(TOLD)];
                json!({"no": no, "status": [c.status.0, c.status.1], "example": told.first(), "told": told,
                       "more": all.len() - told.len()})
            };
            let mut became: Vec<Value> = judged.fended.iter().map(became).collect();
            // Whoever has to say whether that is a no needs what is the same as well: a page that says no first and goes on
            // as before has only that to tell it by.
            let waits = |b: &Value| b["no"].as_u64().is_some_and(|no| judged.unsure.contains(&no));
            became.sort_by_key(|b| !waits(b));
            for b in became.iter_mut().filter(|b| report::to_look_at(b)).take(LOOKED_AT.max(judged.unsure.len())) {
                let no = b["no"].as_u64().unwrap_or(0);
                let then = self.tail.lock().await.record(no).ok().flatten();
                let now = judged.fended.get(&no).and_then(|c| c.response.clone());
                if let Some((then, now)) = then.zip(now) {
                    b["both"] = report::both(&then.response, &now);
                }
            }
            became.sort_by_key(|b| b["no"].as_u64());
            report["attack"] = json!({"named": ask.attacking, "requests": judged.attack,
                "fended": judged.fended.keys().collect::<Vec<_>>(), "silent": judged.silent, "unsure": judged.unsure,
                "became": became,
                "undone": judged.undone.len(), "healed": judged.undone, "shows": judged.shows});
        }
        match ran {
            Ok(v) => {
                say(to, v.why.clone());
                report["patch"] = v.patch.clone();
                report["swapped"] = json!(v.swapped);
                if v.swapped {
                    report["swap_identity"] = json!({"current": candidate.id, "previous": birth.up.id});
                }
                report["why"] = json!(v.why);
                report["visitors_waited_ms"] = ms(&v.held);
                // What the command's exit code tells a script: the patch is in, or a rehearsal found nothing against it.
                report["fine"] = json!(if ask.swap { v.swapped } else { v.clear });
            }
            Err(e) => {
                report["swapped"] = json!(false);
                report["fine"] = json!(false);
                report["error"] = json!(e.to_string());
            }
        }
        if let Some(event) = &ask.event {
            report["event"] = json!(event);
        }
        if let Some(inside) = birth.seen.told.get() {
            report["inside"] = inside.clone();
        }
        report["steps"] = to.steps();
        report
    }

    /// Keeps a report beside the journal, under the number of its run.
    fn file(&self, report: &mut Value) -> Res<()> {
        std::fs::create_dir_all(&self.reports)?;
        let file = self.reports.join(format!("run-{}.json", report["run"]));
        std::fs::write(&file, serde_json::to_vec_pretty(report)?)?;
        report["report"] = json!(file.display().to_string());
        Ok(())
    }

    /// Whether every rule of `--attack` names a request that came since the point, before anything is born for it.
    async fn came(&self, next: u64, attack: &[(String, Rule)]) -> Res<()> {
        let mut t = self.tail.lock().await;
        t.poll()?;
        let mut missing: Vec<&(String, Rule)> = attack.iter().collect();
        let mut records = t.since(next, 0.0);
        while !missing.is_empty()
            && let Some(r) = records.next().transpose()?
        {
            let marks = marks(&r.request);
            missing.retain(|(_, rule)| !rule.names(r.no, &r.request.target, &marks));
        }
        match missing.first() {
            Some((word, _)) => Err(format!("no request since the point is one that --attack {word} names").into()),
            None => Ok(()),
        }
    }

    /// Twins of a machine, one for each role, all born at once from the same point. When one is not born, or could send
    /// anything out, none is left.
    async fn bear(&self, birth: &Birth, run: u64, roles: &[&'static str]) -> Res<Vec<Twin>> {
        let names: Vec<String> = roles.iter().map(|role| format!("{}-{role}-{run}", self.name)).collect();
        let born = join_all(names.iter().map(|name| self.virt.twin(&birth.point, name))).await;
        let (alive, dead): (Vec<_>, Vec<_>) = born.into_iter().partition(Result::is_ok);
        let alive: Vec<Born> = alive.into_iter().flatten().collect();
        let why = match dead.into_iter().find_map(Result::err) {
            None if alive.iter().all(|b| b.shut_in) => {
                let twins = roles.iter().zip(names).zip(alive);
                return Ok(twins.map(|((role, name), b)| birth.twin(role, name, b)).collect());
            }
            None => "virtax reads back a way out for a twin, so nothing is replayed".into(),
            Some(e) => e,
        };
        join_all(alive.iter().map(|b| self.remove(&b.id))).await;
        Err(why)
    }

    /// Carries the patch into a twin and runs it there: what it was, how it ended, and what it said.
    async fn put_in(&self, ask: &PatchAsk, twin: &Twin) -> Res<Value> {
        let mut patch = self.carry_in(ask, &ask.command, &ask.with, twin).await?;
        patch["said"] = json!(last_chars(patch["said"].as_str().unwrap_or(""), SAID));
        Ok(patch)
    }

    async fn carry_in(&self, ask: &PatchAsk, command: &str, with: &[PathBuf], twin: &Twin) -> Res<Value> {
        let machine = self.virt.one_of(&twin.id, ask.inside.as_deref())?;
        for file in with {
            let name = file.file_name().and_then(|n| n.to_str()).ok_or("--with needs the name of a file")?;
            let bytes = tokio::fs::read(file).await.map_err(|e| format!("{}: {e}", file.display()))?;
            self.virt.put(machine, PATCH_FOLDER, name, &bytes).await?;
        }
        let folder = (!with.is_empty()).then_some(PATCH_FOLDER);
        let (code, said) = tokio::time::timeout(LONGEST, self.virt.exec(machine, command, folder))
            .await
            .map_err(|_| "the patch did not end within 15 minutes; it cannot be asked anything while it runs")??;
        Ok(json!({"command": command, "in": ask.inside, "exit": code, "said": said}))
    }

    async fn run(
        &self,
        ask: &PatchAsk,
        birth: &Birth,
        unpatched: &mut Unpatched,
        candidate: &mut Twin,
        to: &Say,
    ) -> Res<Verdict> {
        tokio::try_join!(unpatched.ready(), candidate.ready())?;
        say(to, format!("all twins answer; the patch runs in {}", candidate.name));
        let last = AtomicBool::new(false);
        let work = async {
            let mut v = self.examine(ask, birth, unpatched, candidate, to).await?;
            if v.patch["exit"] == 0 && !v.why.starts_with(UNTRUSTED) {
                self.look_inside(ask, birth, unpatched, candidate, to).await;
            }
            if v.clear && ask.restart {
                v = self.after_a_restart(ask, unpatched, candidate, v, to).await;
            }
            if !v.clear || !ask.swap {
                return Ok(v);
            }
            self.swap_in(ask, birth, unpatched, candidate, v, &last, to).await
        };
        tokio::select! {
            verdict = sitting::but_for(work, &last, || self.overflow()) => verdict,
            never = self.tell_how_far(birth, to) => match never {},
        }
    }

    /// Says how far the witness and the patched twin are, for as long as they get any further.
    async fn tell_how_far(&self, birth: &Birth, to: &Say) -> std::convert::Infallible {
        let mut told = (birth.next, birth.next);
        loop {
            tokio::time::sleep(TELLS).await;
            let (far, all) = (birth.shown.how_far(), self.gate.requests() - birth.next);
            if far != told {
                let [seen, patched] = [far.0, far.1].map(|no| no.saturating_sub(birth.next));
                say(
                    to,
                    format!("of {all} requests since the point, {seen} are replayed, and {patched} with the patch"),
                );
                told = far;
            }
        }
    }

    /// Runs in the third twin what is not the patch, but comes with it.
    async fn run_baseline(&self, ask: &PatchAsk, unpatched: &Unpatched) -> Res<()> {
        let (Some(command), Some(twin)) = (&ask.baseline, &unpatched.without) else { return Ok(()) };
        let done = self.carry_in(ask, command, &ask.with, twin).await?;
        if done["exit"] != 0 {
            let said = last_chars(done["said"].as_str().unwrap_or(""), SAID);
            return Err(format!("without the patch, {command:?} ended with {}: {said}", done["exit"]).into());
        }
        Ok(twin.ready().await?)
    }

    /// Patches the candidate, replays into every twin, and holds the candidate's answers against the unpatched ones'.
    async fn examine(
        &self,
        ask: &PatchAsk,
        birth: &Birth,
        unpatched: &mut Unpatched,
        candidate: &mut Twin,
        to: &Say,
    ) -> Res<Verdict> {
        // Nobody waits for another: the unpatched twins set out at once, and the patched one follows them as soon as the
        // patch is in. When that breaks, the others need not go on. A rehearsal has seen enough with what had come when
        // the patch was in. Only a swap must overtake visitors.
        let enough = |ahead: u64| ask.enough(ahead);
        let ahead = enough(self.complete().await?);
        let race = Race::of(ask.swap, ahead, &[unpatched.next(), unpatched.next(), candidate.next]);
        if let (Some(_), Some(twin)) = (&ask.baseline, &unpatched.without) {
            candidate.stand_still(twin).await?;
        }
        let patched = async {
            // What the machine that answers holds by now, the twins get to see: they replay as far as this, and further.
            let (patch, ()) = tokio::join!(self.put_in(ask, candidate), self.look_at_the_live_one(birth));
            let patch = patch.map_err(Stop::Failed)?;
            if patch["exit"] != 0 {
                return Err(Stop::Broken(patch));
            }
            candidate.ready().await.map_err(|e| Stop::Failed(e.into()))?;
            say(to, format!("{} is patched and replays from request {}", candidate.name, candidate.next));
            race.end.store(enough(self.complete().await.map_err(Stop::Failed)?), SeqCst);
            race.go();
            self.keep_up(candidate, &race, PATCHED).await.map_err(Stop::Failed)?;
            Ok(patch)
        };
        let others = async {
            self.run_baseline(ask, unpatched).await.map_err(Stop::Failed)?;
            self.both_keep_up(unpatched, &race).await.map_err(Stop::Failed)
        };
        let patch = match tokio::try_join!(patched, others) {
            Ok((patch, ())) => patch,
            Err(Stop::Broken(patch)) => return broken(patch),
            Err(Stop::Failed(e)) => return Err(e),
        };
        let end = unpatched.last().max(candidate.next);
        self.all_to(end, unpatched, Some(candidate)).await?;
        unpatched.teach(candidate);
        let (doubt, held) = self.trust(&birth.up, unpatched, Some(candidate)).await?;
        if let Some(why) = doubt {
            return Ok(Verdict { hurried: false, patch, clear: false, swapped: false, why, held });
        }
        let end = unpatched.last().max(candidate.next);
        self.all_to(end, unpatched, Some(candidate)).await?;
        let weighed = self.weigh(ask, birth, unpatched, candidate, patch, to).await?;
        Ok(Verdict { held, ..weighed })
    }

    /// The verdict on a candidate that has seen the same requests as the unpatched twins, which are known to be right.
    async fn weigh(
        &self,
        ask: &PatchAsk,
        birth: &Birth,
        unpatched: &Unpatched,
        candidate: &mut Twin,
        patch: Value,
        to: &Say,
    ) -> Res<Verdict> {
        unpatched.know(ask, candidate).await;
        let without = match &unpatched.without {
            Some(w) if ask.attack.is_empty() => format!(", and without the patch {} are other too", w.changed.len()),
            Some(w) => format!(", and without the attack {} are other", w.changed.len()),
            None => String::new(),
        };
        let (n, name, changed) = (candidate.replayed, &candidate.name, candidate.changed.len());
        say(to, format!("{n} requests replayed: {changed} answers of {name} are other than the machine's{without}"));
        if unseen(candidate, &ask.accept) {
            let why = "no request since the point was replayed, so nothing shows what the patch changes: nothing swapped. \
                       Give --from an earlier point, or accept all";
            return refused(patch, why);
        }
        let moments = self.hear_another(ask, birth, unpatched, candidate, to).await?;
        let judged = verdict(ask, unpatched, candidate);
        let clear = judged.against.is_empty();
        let why = match clear {
            true => "nothing speaks against the patch; not asked to swap it in".to_string(),
            false => format!("{}: nothing swapped", judged.against.join("; ")),
        };
        Ok(Verdict { hurried: moments && !clear, patch, clear, swapped: false, why, held: None })
    }

    /// Why the replay cannot be trusted, if it cannot. A few answers in which the witness differs are looked into while
    /// the gate is held, once the twins are up to date with live traffic.
    async fn trust(
        &self,
        up: &Upstream,
        unpatched: &mut Unpatched,
        mut candidate: Option<&mut Twin>,
    ) -> Res<(Option<String>, Option<Held>)> {
        let mut held = None;
        unpatched.know_itself(false).await;
        if !unpatched.control.changed.is_empty() && unpatched.control.askable() {
            self.look_meanwhile(up, unpatched, candidate.as_deref_mut()).await?;
        }
        if !unpatched.control.changed.is_empty() && unpatched.control.askable() {
            let closed = self.shut_behind(unpatched, candidate.as_deref_mut()).await?;
            let (looked, for_it) = self.gate.held(closed, || self.last_look(up, unpatched, candidate)).await;
            held = Some(for_it);
            if let Err(why) = looked? {
                return Ok((Some(why), held));
            }
        }
        Ok(((!unpatched.control.changed.is_empty()).then(|| UNTRUSTED.to_string()), held))
    }

    /// Puts the patched twin in the machine's place, when nothing speaks against it at the last moment either. A doubt
    /// that the last few requests raise is looked into with the gate open, and then the last moment comes once more.
    #[allow(clippy::too_many_arguments)]
    async fn swap_in(
        &self,
        ask: &PatchAsk,
        birth: &Birth,
        unpatched: &mut Unpatched,
        candidate: &mut Twin,
        examined: Verdict,
        // Set for as long as the twin may be put in, and nothing may come in between.
        last: &AtomicBool,
        to: &Say,
    ) -> Res<Verdict> {
        let (up, patch, mut longest) = (&birth.up, examined.patch, examined.held);
        // The new machine is let out like the machine it replaces, or it could not reach what the application needs.
        let ways = self.virt.ways_out(&up.id).await?;
        let mut hurried = false;
        let mut why =
            "every time the gate was shut, the last requests raised another doubt: nothing swapped. Try again \
                       when fewer people are at work"
                .to_string();
        for _ in 0..LAST_MOMENTS {
            // While the patch was weighed, and another twin heard, people went on.
            self.look_meanwhile(up, unpatched, Some(candidate)).await?;
            let closed = self.shut_behind(unpatched, Some(candidate)).await?;
            let (c, k, kept) = (&mut *unpatched, &mut *candidate, ways.clone());
            last.store(true, SeqCst);
            let (came, held) = self.gate.held(closed, || self.last_moment(ask, up, c, k, kept)).await;
            if longest.as_ref().is_none_or(|l| l.whole() < held.whole()) {
                longest = Some(held);
            }
            match came? {
                Last::In => {
                    // It gets no more visitors, but whoever broke into it may still be there.
                    let mut shut_in = self.virt.let_out(&up.id, shut(&ways)).await;
                    for _ in 0..SHUT_IN {
                        if shut_in.is_ok() {
                            break;
                        }
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        shut_in = self.virt.let_out(&up.id, shut(&ways)).await;
                    }
                    if shut_in.is_ok() {
                        say(to, format!("{} may send nothing out while it waits", up.name));
                    }
                    let open = shut_in.err().map(|e| e.to_string());
                    if let Some(kept) = self.kept.lock().await.as_mut() {
                        kept.open = open.clone();
                    }
                    why = swapped(&candidate.name, &up.name, open);
                    return Ok(Verdict { hurried, patch, clear: true, swapped: true, why, held: longest });
                }
                Last::No(no) => {
                    why = no;
                    break;
                }
                Last::Doubt => {
                    last.store(false, SeqCst);
                    say(to, "the last requests raise a doubt: the gate is open while it is looked into".to_string());
                    let weighed = self.weigh(ask, birth, unpatched, candidate, Value::Null, to).await?;
                    if !weighed.clear {
                        (why, hurried) = (weighed.why, weighed.hurried);
                        break;
                    }
                }
            }
        }
        Ok(Verdict { hurried, patch, clear: false, swapped: false, why, held: longest })
    }

    /// The last moment, while the gate is held. A doubt is looked into with the gate open again: it takes a while, and
    /// everybody would wait.
    async fn last_moment(
        &self,
        ask: &PatchAsk,
        up: &Arc<Upstream>,
        unpatched: &mut Unpatched,
        candidate: &mut Twin,
        ways: WaysOut,
    ) -> Res<Last> {
        let began = Instant::now();
        let until = match self.last_look(up, unpatched, Some(&mut *candidate)).await? {
            Ok(until) => until,
            Err(why) => return Ok(Last::No(why)),
        };
        if !unpatched.control.changed.is_empty() {
            return Ok(Last::No(UNTRUSTED.to_string()));
        }
        let mut judged = verdict(ask, unpatched, candidate);
        if !judged.against.is_empty() && candidate.again.is_empty() && candidate.wavered.is_empty() {
            // A machine that does not answer now must not keep everybody waiting.
            let left = LAST_LOOK.saturating_sub(began.elapsed());
            match tokio::time::timeout(left, unpatched.doubt(ask, candidate, &AT_LAST[..2])).await {
                Ok(doubt) => drop(doubt?),
                Err(_) => return Ok(Last::No(TOO_LONG.to_string())),
            }
            judged = verdict(ask, unpatched, candidate);
        }
        match judged.against.is_empty() && candidate.again.is_empty() && candidate.wavered.is_empty() {
            true => candidate.all_its_ways(),
            false => return Ok(Last::Doubt),
        }
        if began.elapsed() > LAST_LOOK {
            return Ok(Last::No(TOO_LONG.to_string()));
        }
        candidate.clock.set(up.clock.read().await?, false).await?;
        self.virt.let_out(&candidate.id, for_twins(&ways)).await?;
        let new = candidate.upstream();
        self.virt.keep(&candidate.name)?;
        let written = self.serving.write(&new, Some((up, Some(until), &Owed::default(), ask.event.as_deref())));
        written.map_err(|e| format!("the swap could not be written down: {e}"))?;
        let old = self.gate.set_upstream(new);
        *self.kept.lock().await =
            Some(Kept { old, from: Some(until), ways, owed: Owed::default(), event: ask.event.clone(), open: None });
        Ok(Last::In)
    }

    /// Shuts the gate as soon as the twins have caught up with live traffic. It is opened again while a request inside takes
    /// long, as in `Gate::hold`, and the twins go on with the others then.
    async fn shut_behind(&self, unpatched: &mut Unpatched, mut candidate: Option<&mut Twin>) -> Res<Shut<'_>> {
        for _ in 0..TRIES {
            self.overtake(unpatched, candidate.as_deref_mut()).await?;
            if let Some(shut) = self.gate.shut_within(PATIENCE).await {
                return Ok(shut);
            }
            tokio::time::sleep(AIR).await;
        }
        self.overtake(unpatched, candidate).await?;
        Ok(self.gate.shut().await)
    }

    /// Replays until the twins are as good as up to date with live traffic.
    async fn overtake(&self, unpatched: &mut Unpatched, candidate: Option<&mut Twin>) -> Res<()> {
        let patched = candidate.as_ref().map_or(u64::MAX, |c| c.next);
        let race = Race::of(true, 0, &[unpatched.next(), unpatched.next(), patched]);
        race.go();
        match candidate {
            Some(c) => tokio::try_join!(self.both_keep_up(unpatched, &race), self.keep_up(c, &race, PATCHED)).map(drop),
            None => self.both_keep_up(unpatched, &race).await,
        }
    }

    async fn both_keep_up(&self, unpatched: &mut Unpatched, race: &Race) -> Res<()> {
        let control = self.keep_up(&mut unpatched.control, race, WITNESS);
        match &mut unpatched.without {
            Some(w) => tokio::try_join!(control, self.keep_up(w, race, SPARED)).map(drop),
            None => {
                race.set(SPARED, u64::MAX, Duration::ZERO);
                control.await
            }
        }
    }

    async fn end_of(&self, race: &Race) -> Res<u64> {
        if race.live { self.complete().await } else { Ok(race.end.load(SeqCst)) }
    }

    async fn is_over(&self, race: &Race) -> Res<bool> {
        Ok(race.over(if race.live { self.numbered().await? } else { race.end.load(SeqCst) }))
    }

    /// Replays into one twin until all of them have caught up. The witness goes as far as visitors do, a stride at a
    /// time, and the others as far as the witness.
    async fn keep_up(&self, twin: &mut Twin, race: &Race, lane: usize) -> Res<()> {
        loop {
            let live = self.end_of(race).await?;
            let until = match lane {
                // At the end it waits for the others: the next cut would be one behind it.
                WITNESS if twin.next >= live => twin.next,
                WITNESS => self.tail.lock().await.cut(twin.next, live.min(twin.next + STRIDE)),
                _ => race.at[WITNESS].load(SeqCst),
            };
            let began = Instant::now();
            if twin.next < until {
                twin.catch_up(&self.tail, until).await?;
                race.set(lane, twin.next, began.elapsed());
            } else {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            if self.is_over(race).await? {
                return Ok(());
            }
            if race.longer_than(LONGEST) {
                return Err("the twins did not catch up with live traffic within 15 minutes".into());
            }
        }
    }

    async fn all_to(&self, until: u64, unpatched: &mut Unpatched, candidate: Option<&mut Twin>) -> io::Result<()> {
        match candidate {
            Some(c) => tokio::try_join!(unpatched.catch_up(&self.tail, until), c.catch_up(&self.tail, until)).map(drop),
            None => unpatched.catch_up(&self.tail, until).await,
        }
    }

    /// Before the patch is blamed for a few answers that were other then and are not now: an application that works on
    /// after it answered may tell a thing a moment earlier or later, patched or not. So another unpatched twin lives
    /// through the same history, and is given time at each of those requests. What it tells there as the patched one
    /// did is not the patch's doing. Gives whether it was such a matter of moments.
    async fn hear_another(
        &self,
        ask: &PatchAsk,
        birth: &Birth,
        unpatched: &Unpatched,
        candidate: &mut Twin,
        to: &Say,
    ) -> Res<bool> {
        let Some(doubt) = unpatched.doubt(ask, candidate, &AT_LAST).await? else { return Ok(false) };
        let n = doubt.told.len();
        say(to, format!("the patched twin answers {n} requests otherwise no more: another unpatched one is heard"));
        let first = doubt.told.keys().next().copied().unwrap_or_default();
        let there = unpatched.second.lock().await.take();
        let second = match there {
            Some(second) if second.next <= first => second,
            passed => {
                if let Some(passed) = passed {
                    self.remove(&passed.id).await;
                }
                if let Some(full) = self.full().await? {
                    return Err(full.into());
                }
                self.bear(birth, self.next_run(), &["second"]).await?.pop().ok_or("a twin was not born")?
            }
        };
        let mut second = unpatched.listening(ask, candidate, &doubt, second);
        let lived = async {
            second.ready().await?;
            second.catch_up(&self.tail, doubt.until).await
        }
        .await;
        let heard = second.heard();
        // Only a swap comes to another last moment.
        match ask.swap && lived.is_ok() {
            true => *unpatched.second.lock().await = Some(second),
            false => drop(self.remove(&second.id).await),
        }
        lived?;
        say(to, format!("it answered {} of them just as the patched one did", heard.len()));
        unpatched.agree(ask, candidate, &doubt.told, &heard);
        // What it told at one request may explain what the patched one told at another.
        Ok(heard.is_empty() || unpatched.doubt(ask, candidate, &AT_LAST).await?.is_some())
    }

    /// Called only while the gate is held, so that every request there will be until it opens is in the journal. The
    /// twins get the last of them, and where the witness still tells something else than the machine told, both are
    /// asked the same now. Gives the number of the next request, or why nothing can be said.
    async fn last_look(
        &self,
        up: &Upstream,
        unpatched: &mut Unpatched,
        candidate: Option<&mut Twin>,
    ) -> Res<Result<u64, String>> {
        let looked = tokio::time::timeout(LAST_LOOK, self.look_at_last(up, unpatched, candidate)).await;
        looked.unwrap_or_else(|_| Ok(Err(TOO_LONG.to_string())))
    }

    async fn look_at_last(
        &self,
        up: &Upstream,
        unpatched: &mut Unpatched,
        mut candidate: Option<&mut Twin>,
    ) -> Res<Result<u64, String>> {
        let until = self.complete().await?;
        self.all_to(until, unpatched, candidate.as_deref_mut()).await?;
        unpatched.teach_each_other();
        if let Some(candidate) = candidate.as_deref_mut() {
            unpatched.teach(candidate);
        }
        if until != self.gate.next_number() {
            return Ok(Err(format!("request {until} is not whole in the journal, nothing swapped")));
        }
        unpatched.know_itself(true).await;
        self.ask_the_machine(up, None, unpatched, candidate).await?;
        Ok(Ok(until))
    }

    /// Looks into what the witness told otherwise than the machine while visitors still go on: that takes seconds, and they
    /// would all wait. The twins are only a few requests behind then. What the two do not agree on is left for the last look.
    async fn look_meanwhile(
        &self,
        up: &Upstream,
        unpatched: &mut Unpatched,
        mut candidate: Option<&mut Twin>,
    ) -> Res<()> {
        self.overtake(unpatched, candidate.as_deref_mut()).await?;
        unpatched.teach_each_other();
        if let Some(candidate) = candidate.as_deref_mut() {
            unpatched.teach(candidate);
        }
        unpatched.know_itself(false).await;
        self.ask_the_machine(up, Some(&self.gate), unpatched, candidate).await
    }

    /// Where the witness told something else than the machine, both are asked the same now. What they agree on is nobody's
    /// doing.
    async fn ask_the_machine(
        &self,
        up: &Upstream,
        gate: Option<&Gate>,
        unpatched: &mut Unpatched,
        candidate: Option<&mut Twin>,
    ) -> Res<()> {
        let window = self.tail.lock().await.window.clone();
        let sways = unpatched.swayed();
        let agreed = unpatched.control.ask_both(up, gate, &window, &sways).await?;
        for (_, c) in &agreed {
            unpatched.control.learn_moments(&sways.left(&c.target, c.diffs.clone()));
        }
        let names = unpatched.control.theirs();
        if let Some(candidate) = candidate {
            candidate.forgive(&agreed, &names, &window);
        }
        if let Some(w) = &mut unpatched.without {
            w.forgive(&agreed, &names, &window);
        }
        Ok(())
    }

    /// Puts back the machine the last swap replaced, after passing on to it every request it missed, once each. A write
    /// that it does not take stops the undo, with everything as it was: the machine that answers now holds what
    /// visitors wrote since the swap. With `anyway` such writes are passed over, and that machine is kept. When it fails
    /// halfway, undo can be asked again: it goes on from where it stopped.
    pub async fn undo(&self, anyway: bool, to: &Say) -> Res<Value> {
        self.undo_when(anyway, None, to).await
    }

    /// Conditionally undo only the exact swap named by the caller, checked while the flow has the turn.
    pub async fn undo_when(&self, anyway: bool, expected: Option<(&str, &str)>, to: &Say) -> Res<Value> {
        let _turn = self.turn_before_an_exam("somebody undoes a swap, and that goes first").await?;
        let current = self.gate.upstream();
        let (up, from, ways, owed, event) = match &*self.kept.lock().await {
            Some(Kept { old, from: Some(from), ways, owed, event, .. }) => {
                (old.clone(), *from, ways.clone(), owed.clone(), event.clone())
            }
            Some(Kept { old, from: None, .. }) => {
                return Err(format!(
                    "the journal since the swap is not at hand, so what {} missed cannot be replayed into it. It still \
                     runs; uchron keep clears it away",
                    old.name
                )
                .into());
            }
            None => return Err("nothing to undo: no swap waits".into()),
        };
        if !undo_identity_matches(expected, &current.id, &up.id) {
            return Err("the swap changed since this undo was requested: nothing undone".into());
        }
        let learned = names_for_undo(&up, &current);
        let mut old = Twin::new("old", up.name.clone(), up.id.clone(), up.addr, 0, from)
            .timed_by(up.clock.again(1))
            .knowing(&learned)
            .reading(self.gate.max_body())
            .passing_on(anyway);
        (old.missed, old.otherwise) = (owed.missed.clone(), owed.otherwise.clone());
        old.ready().await?;
        say(to, format!("passing on to {} what {} answered from request {from} on", old.name, current.name));
        // Should this gate break off now, the next one must not replay a second time what the machine gets here.
        self.serving.write(&current, Some((&up, None, &owed, event.as_deref())))?;
        let held = match self.bring_back(&mut old, &current, &ways).await {
            Ok(held) => held,
            Err(e) => {
                *up.tokens.lock().unwrap_or_else(|e| e.into_inner()) = old.tokens();
                let (from, owed) = (Some(old.next), Owed { missed: old.missed, otherwise: old.otherwise });
                let _ = self.serving.write(&current, Some((&up, from, &owed, event.as_deref())));
                // It waits again, and may have been let out for the moment in which it was to answer.
                let open = self.virt.let_out(&up.id, shut(&ways)).await.err().map(|e| e.to_string());
                *self.kept.lock().await = Some(Kept { old: up.clone(), from, ways, owed, event, open });
                return Err(e);
            }
        };
        *self.kept.lock().await = None;
        // Whoever replays this time once more is held against what this machine told, for that is where its data comes from.
        for (no, res) in old.retold() {
            self.gate.journal().retold(no, &res);
        }
        let (missed, otherwise) = (old.missed.clone(), old.otherwise.clone());
        let (removed, left) = match missed.is_empty() && otherwise.is_empty() {
            true => (Some(&current.name), self.remove(&current.id).await),
            false => {
                let shut_in = self.virt.let_out(&current.id, shut(&self.virt.ways_out(&current.id).await?)).await;
                for (all, how) in [(&missed, "did not take"), (&otherwise, "took, but answered otherwise,")] {
                    if !all.is_empty() {
                        say(to, format!("{} {how} {}", old.name, numbers(all)));
                    }
                }
                say(to, format!("{} holds what visitors were told of them, and is kept, shut in", current.name));
                (None, shut_in.err().map(|e| e.to_string()))
            }
        };
        say(to, format!("{} answers again", old.name));
        if !old.changed.is_empty() {
            let (which, name) = (numbers(old.changed.keys()), &old.name);
            say(to, format!("{name} answered {which} otherwise than visitors were told since the swap"));
        }
        Ok(json!({"undone": true, "machine": old.name, "removed": removed, "left_behind": left, "missed": missed,
                  "otherwise": otherwise,
                  "visitors_waited_ms": held.whole().as_secs_f64() * 1e3, "old": old.summary()}))
    }

    async fn bring_back(&self, old: &mut Twin, current: &Upstream, ways: &WaysOut) -> Res<Held> {
        let (deadline, mut tries) = (Instant::now() + LONGEST, 0);
        let closed = loop {
            let (until, began) = (self.complete().await?, Instant::now());
            old.catch_up(&self.tail, until).await?;
            let behind = self.numbered().await?.saturating_sub(old.next);
            if began.elapsed() <= LAP && behind < STRIDE || behind <= CAUGHT_UP {
                // As in `shut_behind`.
                match tries < TRIES {
                    true => match self.gate.shut_within(PATIENCE).await {
                        Some(closed) => break closed,
                        None => tokio::time::sleep(AIR).await,
                    },
                    false => break self.gate.shut().await,
                }
                tries += 1;
            }
            if Instant::now() > deadline {
                return Err("the old machine did not catch up with live traffic within 15 minutes".into());
            }
        };
        let (done, held) = self
            .gate
            .held(closed, || async move {
                let until = self.complete().await?;
                match tokio::time::timeout(LAST_LOOK, old.catch_up(&self.tail, until)).await {
                    Ok(done) => done?,
                    Err(_) => return Err(old.gives_up().unwrap_or_else(|| NOT_UNDONE.to_string()).into()),
                }
                if until != self.gate.next_number() {
                    return Err(format!("request {until} is not whole in the journal, nothing swapped").into());
                }
                old.answers().await?;
                old.clock.set(current.clock.read().await?, false).await?;
                if let Err(e) = self.virt.let_out(&old.id, ways.clone()).await {
                    // It waits for the next try as it did before, and that is shut in, all of it.
                    let _ = self.virt.let_out(&old.id, shut(ways)).await;
                    return Err(e);
                }
                let back = old.upstream();
                self.serving.write(&back, None)?;
                self.gate.set_upstream(back);
                Res::Ok(())
            })
            .await;
        done.map(|()| held)
    }

    /// Read a consistent swap identity without interrupting an operation already in progress.
    pub async fn identity_snapshot(&self) -> Res<Value> {
        let _one = self.one.try_lock().map_err(|_| "another operation is in progress")?;
        let kept = self.kept.lock().await;
        // A gate that went away in the middle of an undo leaves both machines, and nothing to go on with but keep.
        let undoable = kept.as_ref().is_some_and(|k| k.from.is_some());
        let previous = kept.as_ref().map(|k| k.old.id.clone());
        Ok(json!({"current": self.gate.upstream().id, "previous": previous, "undoable": undoable,
                  "event": kept.as_ref().and_then(|k| k.event.clone()),
                  "shut_in": kept.as_ref().is_none_or(|k| k.open.is_none())}))
    }

    /// As long as the machine that waits for undo may send something out, asks virtax again and again to shut it in.
    pub async fn keep_shut(self: Arc<Self>) {
        loop {
            tokio::time::sleep(OPEN).await;
            self.shut_in_again().await;
        }
    }

    async fn shut_in_again(&self) {
        // An undo lets it out again, so nobody may be at that now.
        let Ok(_one) = self.one.try_lock() else { return };
        let (id, name, ways) = match &*self.kept.lock().await {
            Some(Kept { old, ways, open: Some(_), .. }) => (old.id.clone(), old.name.clone(), shut(ways)),
            _ => return,
        };
        let open = self.virt.let_out(&id, ways).await.err().map(|e| e.to_string());
        match &open {
            None => eprintln!("uchron: {name} is shut in now, and may send nothing out while it waits"),
            Some(e) => eprintln!("uchron: {name} MAY STILL HAVE A WAY OUT: {e}"),
        }
        if let Some(kept) = self.kept.lock().await.as_mut() {
            kept.open = open;
        }
    }

    /// Makes the last swap final: the machine it replaced is cleared away, and undo is no longer possible.
    pub async fn keep(&self, to: &Say) -> Res<Value> {
        self.keep_when(None, to).await
    }

    /// Finalize only the exact swap named by the caller, checked while the flow has the turn.
    pub async fn keep_when(&self, expected: Option<(&str, &str)>, to: &Say) -> Res<Value> {
        let _turn = self.turn().await?;
        let mut waits = self.kept.lock().await;
        if let Some(kept) = waits.as_ref()
            && !undo_identity_matches(expected, &self.gate.upstream().id, &kept.old.id)
        {
            return Err("the swap changed since finalization was requested: nothing finalized".into());
        }
        if waits.is_some() {
            self.serving.write(&self.gate.upstream(), None)?;
        }
        let kept = waits.take().ok_or("nothing to keep: no swap waits")?;
        // It waits no more, and may go.
        let left = self.virt.remove(&kept.old.id).await;
        say(to, keep_notice(&kept.old.name, left.is_some()));
        Ok(json!({"kept": self.gate.upstream().name, "removed": kept.old.name, "left_behind": left}))
    }
}

fn keep_notice(name: &str, cleanup_failed: bool) -> String {
    if cleanup_failed {
        format!("the swap is final, but {name} could not be cleared away")
    } else {
        format!("{name} is cleared away; the swap is final")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_notice_reports_failed_cleanup() {
        assert!(keep_notice("old", true).contains("could not"));
        assert!(!keep_notice("old", true).contains("is cleared away"));
        assert!(keep_notice("old", false).contains("cleared away"));
    }

    #[tokio::test]
    async fn identity_snapshot_refuses_when_another_flow_has_the_turn() {
        let dir = std::env::temp_dir().join(format!("uchron-identity-busy-{}", std::process::id()));
        let shop = review::closed().await;
        let (_gate, flow) = review::watched(&shop, &dir).await;
        let guard = flow.one.lock().await;
        assert!(flow.identity_snapshot().await.is_err());
        drop(guard);
        let snapshot = flow.identity_snapshot().await.unwrap();
        assert!(snapshot["current"].is_string());
        assert!(snapshot["previous"].is_null());
        assert_eq!(snapshot["undoable"], false, "there is nothing to undo");
        for from in [Some(7), None] {
            let old = flow.gate.upstream();
            *flow.kept.lock().await =
                Some(Kept { old, from, ways: Vec::new(), owed: Owed::default(), event: Some("n1".into()), open: None });
            let snapshot = flow.identity_snapshot().await.unwrap();
            assert!(snapshot["previous"].is_string());
            assert_eq!(snapshot["event"], "n1");
            assert_eq!(snapshot["undoable"], from.is_some(), "undo needs to know what the machine missed");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_race_is_over_when_the_last_twin_is_near_and_none_ends_it_before_the_patch_is_in() {
        let race = Race::of(true, 0, &[100, 100, 100]);
        assert!(!race.over(100), "nobody came since the point, but the patch is not in yet");
        assert!(!race.longer_than(Duration::ZERO), "and the time it takes to put it in does not count");
        race.go();
        assert!(race.longer_than(Duration::ZERO));
        race.set(WITNESS, 900, Duration::from_millis(100));
        race.set(SPARED, 880, Duration::from_millis(100));
        assert!(!race.over(900), "the patched one has not set out");
        race.set(PATCHED, 700, Duration::from_millis(1900));
        assert!(!race.over(900), "it needed long for the last lap, and visitors would wait as long");
        race.set(PATCHED, 860, Duration::from_millis(200));
        assert!(race.over(900) && race.over(5000), "and once it is over none goes on");
        let rehearsal = Race::of(false, 900, &[100, u64::MAX, 100]);
        rehearsal.go();
        rehearsal.set(WITNESS, 900, Duration::from_millis(100));
        rehearsal.set(PATCHED, 899, Duration::from_millis(100));
        assert!(!rehearsal.over(900), "a rehearsal is to see all of them");
        rehearsal.set(PATCHED, 900, Duration::from_millis(100));
        assert!(rehearsal.over(900));
    }

    #[test]
    fn a_replay_of_nothing_proves_nothing() {
        let mut t = Twin::new("candidate", "t".into(), String::new(), "127.0.0.1:1".parse().unwrap(), 9, 0);
        assert!(unseen(&t, &[]) && unseen(&t, &Rule::parse("path:/").unwrap()));
        assert!(!unseen(&t, &Rule::parse("all").unwrap()));
        t.replayed = 1;
        assert!(!unseen(&t, &[]));
    }

    #[test]
    fn undo_identity_must_match_both_machines() {
        assert!(undo_identity_matches(Some(("new-1", "old-1")), "new-1", "old-1"));
        assert!(!undo_identity_matches(Some(("new-1", "old-1")), "new-2", "old-1"));
        assert!(!undo_identity_matches(Some(("new-1", "old-1")), "new-1", "old-2"));
        assert!(!undo_identity_matches(Some(("", "")), "", ""));
        assert!(undo_identity_matches(None, "new-1", "old-1"));
    }

    /// virtax does not shut in what waits. Whoever asks is told so until it does, and it is not left at that.
    #[tokio::test]
    async fn a_machine_that_could_not_be_shut_in_is_told_of_until_it_is() {
        let dir = std::env::temp_dir().join(format!("uchron-not-shut-in-{}", std::process::id()));
        let shop = review::closed().await;
        let (gate, mut flow) = review::watched(&shop, &dir).await;
        let refuses = ("virtax refuses".to_string(), String::new());
        let there = Arc::new(std::sync::Mutex::new(vec![refuses]));
        flow.virt.pretended = Some(there.clone());
        let told = async |flow: &Flow| flow.identity_snapshot().await.unwrap()["shut_in"].clone();
        assert_eq!(told(&flow).await, true, "nothing waits");
        let (old, open) = (gate.upstream(), Some("no answer".to_string()));
        *flow.kept.lock().await =
            Some(Kept { old, from: Some(0), ways: Vec::new(), owed: Owed::default(), event: None, open });
        assert_eq!(told(&flow).await, false);
        flow.shut_in_again().await;
        assert_eq!(told(&flow).await, false, "it was asked for, and refused");
        there.lock().unwrap().clear();
        let turn = flow.one.clone().lock_owned().await;
        flow.shut_in_again().await;
        drop(turn);
        assert_eq!(told(&flow).await, false, "somebody may be at an undo, which lets it out");
        flow.shut_in_again().await;
        assert_eq!(told(&flow).await, true);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The old shop's database is gone, and the shop itself is found under its own id alone. It is no leftover: somebody
    /// decides what becomes of it, and then it goes.
    #[tokio::test]
    async fn what_is_left_of_a_pair_that_waits_is_only_cleared_away_with_keep() {
        let dir = std::env::temp_dir().join(format!("uchron-half-a-pair-{}", std::process::id()));
        let shop = review::closed().await;
        let (gate, mut flow) = review::watched(&shop, &dir).await;
        let of = |id: &str| (id.to_string(), id.to_string());
        let there = Arc::new(std::sync::Mutex::new(vec![of("new-shop"), of("new-db"), of("old-shop"), of("twin")]));
        flow.virt.pretended = Some(there.clone());
        let addr = gate.upstream().addr;
        let machine = |id: &str| Arc::new(Upstream::new(id.into(), id.into(), addr, crate::clock::Clock::new(addr, 1)));
        gate.set_upstream(machine("new-shop+new-db"));
        let (old, event) = (machine("old-shop+old-db"), Some("n1".to_string()));
        *flow.kept.lock().await =
            Some(Kept { old, from: None, ways: Vec::new(), owed: Owed::default(), event, open: None });
        for needed in ["old-shop", "old-db", "old-shop+old-db", "new-db", "new-shop+new-db"] {
            assert!(flow.remove(needed).await.is_some_and(|why| why.contains("is needed")), "{needed}");
        }
        assert_eq!(flow.remove("twin").await, None);
        let left = || there.lock().unwrap().iter().map(|(id, _)| id.clone()).collect::<Vec<_>>();
        assert_eq!(left(), ["new-shop", "new-db", "old-shop"]);
        assert_eq!(flow.identity_snapshot().await.unwrap()["previous"], "old-shop+old-db");
        let (tx, _rx) = mpsc::unbounded_channel();
        let kept = flow.keep_when(Some(("new-shop+new-db", "old-shop+old-db")), &Say::new(tx)).await.unwrap();
        assert_eq!((left(), &kept["left_behind"]), (vec!["new-shop".into(), "new-db".into()], &Value::Null));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn guarded_undo_checks_identity_after_waiting_for_its_turn() {
        let dir = std::env::temp_dir().join(format!("uchron-undo-guard-race-{}", std::process::id()));
        let shop = review::closed().await;
        let (gate, mut flow) = review::watched(&shop, &dir).await;
        flow.virt.pretended = Some(Arc::new(std::sync::Mutex::new(Vec::new())));
        let addr = gate.upstream().addr;
        let machine = |name: &str, id: &str| {
            Arc::new(Upstream::new(name.into(), id.into(), addr, crate::clock::Clock::new(addr, 1)))
        };
        gate.set_upstream(machine("first", "new-1"));
        *flow.kept.lock().await = Some(Kept {
            old: machine("old", "old-1"),
            from: Some(0),
            ways: Vec::new(),
            owed: Owed::default(),
            event: None,
            open: None,
        });
        let flow = Arc::new(flow);
        let turn = flow.one.lock().await;
        *flow.gives_way.lock().unwrap() = Some(Arc::new(Notify::new()));
        let running = {
            let flow = flow.clone();
            tokio::spawn(async move {
                let (tx, _rx) = mpsc::unbounded_channel();
                flow.undo_when(false, Some(("new-1", "old-1")), &Say::new(tx)).await.map_err(|e| e.to_string())
            })
        };
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(!running.is_finished());
        gate.set_upstream(machine("second", "new-2"));
        *flow.kept.lock().await = Some(Kept {
            old: machine("other", "old-2"),
            from: Some(0),
            ways: Vec::new(),
            owed: Owed::default(),
            event: None,
            open: None,
        });
        drop(turn);
        let error = tokio::time::timeout(Duration::from_secs(2), running)
            .await
            .expect("guard did not reject the changed swap")
            .unwrap()
            .unwrap_err();
        assert!(error.contains("swap changed"), "{error}");
        assert_eq!(gate.upstream().id, "new-2");
        assert_eq!(flow.kept.lock().await.as_ref().unwrap().old.id, "old-2");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn guarded_keep_checks_identity_after_waiting_for_its_turn() {
        let dir = std::env::temp_dir().join(format!("uchron-keep-guard-race-{}", std::process::id()));
        let shop = review::closed().await;
        let (gate, mut flow) = review::watched(&shop, &dir).await;
        flow.virt.pretended = Some(Arc::new(std::sync::Mutex::new(Vec::new())));
        let addr = gate.upstream().addr;
        let machine = |name: &str, id: &str| {
            Arc::new(Upstream::new(name.into(), id.into(), addr, crate::clock::Clock::new(addr, 1)))
        };
        gate.set_upstream(machine("first", "new-1"));
        *flow.kept.lock().await = Some(Kept {
            old: machine("old", "old-1"),
            from: Some(0),
            ways: Vec::new(),
            owed: Owed::default(),
            event: None,
            open: None,
        });
        let flow = Arc::new(flow);
        let turn = flow.one.lock().await;
        *flow.gives_way.lock().unwrap() = Some(Arc::new(Notify::new()));
        let running = {
            let flow = flow.clone();
            tokio::spawn(async move {
                let (tx, _rx) = mpsc::unbounded_channel();
                flow.keep_when(Some(("new-1", "old-1")), &Say::new(tx)).await.map_err(|e| e.to_string())
            })
        };
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(!running.is_finished());
        gate.set_upstream(machine("second", "new-2"));
        *flow.kept.lock().await = Some(Kept {
            old: machine("other", "old-2"),
            from: Some(0),
            ways: Vec::new(),
            owed: Owed::default(),
            event: None,
            open: None,
        });
        drop(turn);
        let result = tokio::time::timeout(Duration::from_secs(2), running)
            .await
            .expect("guard did not stop the changed swap")
            .unwrap();
        assert!(result.unwrap_err().contains("swap changed"));
        assert_eq!(gate.upstream().id, "new-2");
        assert_eq!(flow.kept.lock().await.as_ref().unwrap().old.id, "old-2");
        let _ = std::fs::remove_dir_all(dir);
    }
}
