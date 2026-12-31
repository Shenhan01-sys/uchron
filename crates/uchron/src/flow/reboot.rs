//! Whether a patch survives that its server is started again. One that only changed what is in memory closes the hole
//! today, is gone after the next restart, and nobody hears of it.
//!
//! Nothing is started again that is needed later. The disks of the patched twin and of the witness are copied, and two
//! machines start from nothing on the copies, each shut in by itself. The one from the witness tells what a restart alone
//! does to this application, such as forgetting who was logged in: that must not count against the patch.

use super::{Flow, PatchAsk, Say, Unpatched, Verdict, say, verdict};
use crate::{
    Res,
    compare::{self, CODE, Diff},
    gate::{self, Upstream},
    http1::{Request, Response},
    judge::{Judged, numbers},
    record::Fate,
    report,
    twin::{Twin, marks, tells_things},
    virt::{Cold, Passes, Virt},
};
use futures_util::future::join_all;
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap},
    net::SocketAddr,
    time::{Duration, Instant},
};

/// What the two machines are that start from nothing: on the disk of the patched twin, and on that of the witness.
pub const PATCHED: &str = "restarted";
pub const WITNESS: &str = "restarted-control";
/// How long all of it may take, how long a server may take from nothing until it answers, and how long a page may fail
/// after that, for many a server says that it is there before it is ready.
const LONGEST: Duration = Duration::from_secs(480);
const COMES_UP: Duration = Duration::from_secs(120);
const READY: Duration = Duration::from_secs(30);
/// How long one answer is waited for, and how long nobody asks again.
const PATIENCE: Duration = Duration::from_secs(20);
const PAUSE: Duration = Duration::from_millis(500);
/// How many known pages are asked for, and among how many of the last requests they are looked for.
const PAGES: usize = 5;
const BACK: u64 = 500;
/// How many requests of the attack are sent again at most.
const BLOWS: usize = 10;
/// How much of what an answer told has to be told again for it to be the same answer. Work goes on between the two.
const AS_THEN: f64 = 0.8;

/// Whether this can be asked for here, before anything is born for it.
pub fn possible(ask: &PatchAsk, virt: &Virt) -> Res<()> {
    match ask.restart && virt.has_others() {
        true => {
            Err("--restart starts one machine again, and this gate watches several that belong together (--with): \
                     leave it out, and try by hand whether the patch survives a restart"
                .into())
        }
        false => Ok(()),
    }
}

/// Puts into the report what became of it. What speaks against the patch stands with everything else that does.
pub fn write_up(report: &mut Value, told: &Value) {
    report["restart"] = match told {
        Value::Null => json!({"outcome": "not tried", "why": "not tried, for the patch came to nothing before that"}),
        told => told.clone(),
    };
    if let (Some(why), Some(against)) = (speaks_against(told), report["against"].as_array_mut()) {
        against.push(json!(why));
    }
}

fn speaks_against(told: &Value) -> Option<&str> {
    let bad = [Outcome::Gone, Outcome::Down].iter().any(|bad| told["outcome"] == bad.name());
    told["why"].as_str().filter(|_| bad)
}

/// The verdict on a patch that nothing spoke against, now that this is known.
fn weighed(v: Verdict, told: &Value) -> Verdict {
    match speaks_against(told) {
        Some(why) => Verdict { clear: false, why: format!("{why}: nothing swapped"), ..v },
        None => v,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Outcome {
    Survives,
    Gone,
    /// The server does not come up with this patch.
    Down,
    /// That is no word against the patch.
    Unknown,
}

impl Outcome {
    fn name(self) -> &'static str {
        match self {
            Outcome::Survives => "survives",
            Outcome::Gone => "gone",
            Outcome::Down => "does not come up",
            Outcome::Unknown => "cannot tell",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum About {
    /// A page that people asked for, to see whether the server is there.
    Page,
    /// The attack.
    Attack,
    /// A page that the patch changed, as somebody expects.
    Change,
}

/// A request of the journal, with what the machine answered then and what the patched twin did in the replay.
struct Question {
    no: u64,
    about: About,
    request: Request,
    then: Response,
    /// The status of the patched twin's answer, and what it told otherwise.
    now: u16,
    diffs: Vec<Diff>,
}

/// What both cold machines answered to it: the patched one, and the other. Nothing when no answer came.
struct Asked {
    q: Question,
    patched: Option<Response>,
    witness: Option<Response>,
}

/// After how many seconds each of them answered at all, and what they were asked.
struct Came {
    patched: Option<f64>,
    witness: Option<f64>,
    asked: Vec<Asked>,
}

/// A cold machine, and the twin whose disk it has: it knows visitors' tokens by the names that the twin gave them.
struct Server<'a> {
    id: &'a str,
    addr: SocketAddr,
    twin: &'a Upstream,
    largest: usize,
}

/// What two answers to one request show of the patch.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shows {
    There,
    Gone,
    Nothing,
}

type Words<'a> = Vec<&'a [u8]>;

/// Everything an answer tells, its headers too.
fn whole(r: &Response) -> Vec<u8> {
    let headers = r.headers.iter().flat_map(|(k, v)| [k.to_ascii_lowercase().as_bytes(), b": ", v, b"\n"].concat());
    headers.chain(r.plain().iter().copied()).collect()
}

/// Whether these words stand somewhere in there in a row. Of a text that was cut off its beginning is looked for.
fn tells(words: &Words, text: &str) -> bool {
    let whole = compare::words(text.trim().as_bytes());
    let cut = text.rsplit_once('…').filter(|(_, mark)| mark.len() == 8).map(|(begins, _)| begins.trim());
    let mut looked_for = cut.map_or(whole, |begins| compare::words(begins.as_bytes()));
    if cut.is_some() {
        looked_for.pop(); // half a word
    }
    !looked_for.is_empty() && words.windows(looked_for.len()).any(|some| some == looked_for)
}

/// How much of the text of one answer is in the other, but for numbers and codes. An answer without a word is only told
/// again by another without one.
fn still_told(then: &Response, now: &Response) -> f64 {
    let (then, now) = (report::read_as(then), report::read_as(now));
    let words = |text| {
        compare::words(text).into_iter().filter(|w: &&[u8]| w.len() < CODE && w.iter().any(u8::is_ascii_alphabetic))
    };
    let mut there: HashMap<&[u8], usize> = HashMap::new();
    words(now.as_bytes()).for_each(|w| *there.entry(w).or_default() += 1);
    if words(then.as_bytes()).next().is_none() {
        return if there.is_empty() { 1.0 } else { 0.0 };
    }
    let (mut all, mut told) = (0.0, 0.0);
    for w in words(then.as_bytes()) {
        all += 1.0;
        if let Some(n) = there.get_mut(w).filter(|n| **n > 0) {
            *n -= 1;
            told += 1.0;
        }
    }
    told / all
}

impl Asked {
    /// Whether what the patch did to this answer is there after a restart. Only an answer that is the one of then says that it
    /// is gone. That both machines answer alike does not: when a restart ends every login, both send everybody to the login.
    fn shows(&self) -> Shows {
        let (Some(patched), Some(witness)) = (&self.patched, &self.witness) else { return Shows::Nothing };
        let (then, now) = (&self.q.then, self.q.now);
        // Many a restart sends everybody to the login, and an attack that worked may have been answered with a redirect, too.
        let redirect = (300..400).contains(&then.status);
        let as_then = !redirect && patched.status == then.status && still_told(then, patched) >= AS_THEN;
        if then.status != now {
            return match patched.status == now && witness.status != now {
                true => Shows::There,
                false if as_then => Shows::Gone,
                false => Shows::Nothing,
            };
        }
        // The status is the same with the patch and without, so it goes by the places that the patch changed.
        let (mine, theirs) = (whole(patched), whole(witness));
        let (mine, theirs) = (compare::words(&mine), compare::words(&theirs));
        let has = |words: &Words, d: &Diff| match (d.was.trim().is_empty(), d.now.trim().is_empty()) {
            (true, true) => Shows::Nothing,
            (true, false) if tells(words, &d.now) => Shows::There,
            (true, false) => Shows::Gone,
            _ => match (tells(words, &d.was), tells(words, &d.now)) {
                (true, false) => Shows::Gone,
                (false, true) => Shows::There,
                _ => Shows::Nothing,
            },
        };
        let (mut there, mut gone) = (0, 0);
        for d in &self.q.diffs {
            match (has(&mine, d), has(&theirs, d)) {
                (Shows::There, Shows::Gone | Shows::Nothing) if patched.status == now => there += 1,
                (Shows::Gone, Shows::Gone) if as_then => gone += 1,
                _ => {}
            }
        }
        match (there, gone) {
            (1.., 0) => Shows::There,
            (0, 1..) => Shows::Gone,
            _ => Shows::Nothing,
        }
    }

    /// Whether the patched machine asks who is there for a page that the other one gives as ever. That is no failure: a patch
    /// may want a login for a page that had been open, and a restart may have ended all of them.
    fn asks_who(&self) -> bool {
        self.instead(|p| matches!(p.status, 401 | 403))
    }

    /// Whether the patched machine fails a page that the other one gives as ever.
    fn fails(&self) -> bool {
        self.patched.is_none() && self.instead(|_| true) || self.instead(|p| p.status >= 400) && !self.asks_who()
    }

    /// Whether the patched machine gave such an answer, or none, for a page that the other one gives as ever.
    fn instead(&self, such: impl Fn(&Response) -> bool) -> bool {
        let fine = self.witness.as_ref().is_some_and(|w| w.status == self.q.then.status && w.status < 400);
        self.q.about == About::Page && fine && self.q.now < 400 && self.patched.as_ref().is_none_or(such)
    }

    fn told(&self) -> Value {
        let status = |r: &Option<Response>| r.as_ref().map(|r| r.status);
        let what = match self.q.about {
            About::Page => "page",
            About::Attack => "attack",
            About::Change => "change",
        };
        json!({"no": self.q.no, "what": what, "method": self.q.request.method,
               "target": self.q.request.target.chars().take(120).collect::<String>(), "then": self.q.then.status,
               "replayed": self.q.now, "patched": status(&self.patched), "unpatched": status(&self.witness)})
    }
}

/// What it comes to, and why, for somebody who has to decide by it. A server that turns everybody away turns the attack away
/// as well, so pages that it does not give any more are told.
fn judge(came: &Came) -> (Outcome, String) {
    let (outcome, why) = weighed_up(came);
    let shut: Vec<u64> = came.asked.iter().filter(|a| a.asks_who()).map(|a| a.q.no).collect();
    if shut.is_empty() || !matches!(outcome, Outcome::Survives | Outcome::Unknown) {
        return (outcome, why);
    }
    let but = format!(
        "{why}. But it says 401 or 403 to {}, which the unpatched one answers as ever: look whether the patch means that",
        numbers(&shut)
    );
    (outcome, but)
}

fn weighed_up(came: &Came) -> (Outcome, String) {
    let Some(up) = came.witness else {
        let and = if came.patched.is_some() { ", though the patched one does" } else { "" };
        let why = format!(
            "whether the patch survives a restart cannot be told: the unpatched machine does not come up from nothing \
             within {} seconds{and}. Perhaps something outside of it starts the application",
            COMES_UP.as_secs()
        );
        return (Outcome::Unknown, why);
    };
    if came.patched.is_none() {
        let why = format!(
            "the server does not come up with this patch: started from nothing, it answers nobody within {} seconds, and \
             the unpatched one does within {}",
            COMES_UP.as_secs(),
            up.ceil()
        );
        return (Outcome::Down, why);
    }
    let fails: Vec<u64> = came.asked.iter().filter(|a| a.fails()).map(|a| a.q.no).collect();
    if !fails.is_empty() {
        let why = format!(
            "the server does not come up with this patch: started from nothing, it fails {}, and the unpatched one does not",
            numbers(&fails)
        );
        return (Outcome::Down, why);
    }
    let of = |about: About, shows: Shows| -> Vec<u64> {
        came.asked.iter().filter(|a| a.q.about == about && a.shows() == shows).map(|a| a.q.no).collect()
    };
    let (open, shut) = (of(About::Attack, Shows::Gone), of(About::Attack, Shows::There));
    let (lost, kept) = (of(About::Change, Shows::Gone), of(About::Change, Shows::There));
    let attacked = came.asked.iter().any(|a| a.q.about == About::Attack);
    match (attacked, open.is_empty(), shut.is_empty()) {
        (_, false, _) => {
            let why = format!(
                "the patch is gone after a restart: started from nothing on its disk, the server answers the attack as it \
                 was answered then, and the hole is open again: {}",
                numbers(&open)
            );
            (Outcome::Gone, why)
        }
        (_, _, false) => {
            let why = format!(
                "the patch survives a restart: started from nothing on its disk, the server turns the attack away as \
                 before, and the unpatched one does not: {}",
                numbers(&shut)
            );
            (Outcome::Survives, why)
        }
        _ if !lost.is_empty() && kept.is_empty() => {
            let why = format!(
                "the patch is gone after a restart: started from nothing on its disk, the server answers as the unpatched \
                 one does where the patch had changed something: {}",
                numbers(&lost)
            );
            (Outcome::Gone, why)
        }
        (false, ..) if !kept.is_empty() && lost.is_empty() => {
            let why = format!(
                "the patch survives a restart: started from nothing on its disk, the server still answers as the patch \
                 has it, and the unpatched one does not: {}",
                numbers(&kept)
            );
            (Outcome::Survives, why)
        }
        (attacked, ..) => {
            let because = match attacked {
                true => {
                    "no answer to the attack is the one of then or that of the patched twin, as when a restart ends \
                         every login"
                }
                false => {
                    "no answer to an attack, and no page that the patch changed, tells the patched one from the other"
                }
            };
            let why = format!(
                "the server comes up with this patch, but whether the patch survives cannot be told: {because}"
            );
            (Outcome::Unknown, why)
        }
    }
}

impl Server<'_> {
    async fn ask(&self, request: &Request) -> Option<Response> {
        let request = self.twin.translate(request).unwrap_or_else(|| request.clone());
        tokio::time::timeout(PATIENCE, gate::forward(self.addr, &request, self.largest)).await.ok()?.ok()
    }

    /// Whether anybody in there answers: any page, and where none is known, a connection. A web server that has nobody
    /// behind it yet says so with a 502 or a 503.
    async fn is_there(&self, pages: &[&Request]) -> bool {
        if pages.is_empty() {
            let knock = tokio::time::timeout(PATIENCE, tokio::net::TcpStream::connect(self.addr));
            return matches!(knock.await, Ok(Ok(_)));
        }
        for page in pages {
            if self.ask(page).await.is_some_and(|r| r.status < 500) {
                return true;
            }
        }
        false
    }

    /// Waits until it answers, and gives how many seconds that took. One that stopped by itself is waited for no longer.
    async fn comes_up(&self, virt: &Virt, pages: &[&Request], limit: Duration) -> Option<f64> {
        let began = Instant::now();
        let up = async {
            while !self.is_there(pages).await {
                tokio::time::sleep(PAUSE).await;
            }
        };
        let ends = async {
            while self.id.is_empty() || !virt.has_stopped(self.id).await {
                tokio::time::sleep(PAUSE * 4).await;
            }
        };
        tokio::select! {
            up = tokio::time::timeout(limit, up) => up.ok().map(|()| began.elapsed().as_secs_f64()),
            () = ends => None,
        }
    }
}

/// Waits for both machines, and asks them the same: first the pages, then the attack, which may do anything to them.
async fn ask_both(virt: &Virt, [patched, witness]: [Server<'_>; 2], all: Vec<Question>, limit: Duration) -> Came {
    let pages: Vec<&Request> = all.iter().filter(|q| q.about == About::Page).map(|q| &q.request).collect();
    let up = tokio::join!(patched.comes_up(virt, &pages, limit), witness.comes_up(virt, &pages, limit));
    let mut came = Came { patched: up.0, witness: up.1, asked: Vec::new() };
    if came.patched.is_none() || came.witness.is_none() {
        return came;
    }
    let (until, mut all) = (Instant::now() + READY.min(limit), all);
    all.sort_by_key(|q| (q.about != About::Page, q.about == About::Attack, q.no));
    for q in all {
        let (mine, theirs) = tokio::join!(patched.ask(&q.request), witness.ask(&q.request));
        let mut asked = Asked { patched: mine, witness: theirs, q };
        while asked.fails() && Instant::now() < until {
            tokio::time::sleep(PAUSE).await;
            asked.patched = patched.ask(&asked.q.request).await;
        }
        came.asked.push(asked);
    }
    came
}

impl Flow {
    /// Tries whether the patch survives that its server is started again, and gives the verdict with that in it. The gate is
    /// open all the while, and whatever happens nothing is left of the two machines.
    pub(super) async fn after_a_restart(
        &self,
        ask: &PatchAsk,
        unpatched: &mut Unpatched,
        candidate: &Twin,
        v: Verdict,
        to: &Say,
    ) -> Verdict {
        let began = Instant::now();
        say(
            to,
            "is the patch there after a restart? Two machines start from nothing on copies of the disks".to_string(),
        );
        let judged = verdict(ask, unpatched, candidate);
        let (tried, left) = Box::pin(self.start_again(ask, unpatched, candidate, &judged)).await;
        let (outcome, why, came) = match tried {
            Ok(came) => {
                let (outcome, why) = judge(&came);
                (outcome, why, Some(came))
            }
            // Of that the patch can do nothing.
            Err(e) => (Outcome::Unknown, format!("whether the patch survives a restart cannot be told: {e}"), None),
        };
        let mut told = json!({"outcome": outcome.name(), "why": why, "seconds": began.elapsed().as_secs_f64(),
            "asked": came.iter().flat_map(|c| &c.asked).map(Asked::told).collect::<Vec<_>>()});
        if let Some(came) = came {
            told["came_up"] = json!({"patched": came.patched, "unpatched": came.witness});
        }
        if !left.is_empty() {
            told["left_behind"] = json!(left);
        }
        say(to, why);
        let v = weighed(v, &told);
        unpatched.restart = told;
        v
    }

    /// What two machines answer that start from nothing on the disks of these twins, and what of them could not be cleared
    /// away again.
    async fn start_again(
        &self,
        ask: &PatchAsk,
        unpatched: &Unpatched,
        candidate: &Twin,
        judged: &Judged,
    ) -> (Res<Came>, Vec<String>) {
        // Written down before they are born, so that the next gate clears them away if this one breaks off.
        let names = [PATCHED, WITNESS].map(|role| self.next_name(role));
        let held = names.iter().map(|name| self.virt.passing_by(name)).collect::<Result<Vec<Passes>, _>>();
        let held = match held {
            Ok(held) => held,
            Err(e) => return (Err(e.into()), Vec::new()),
        };
        let tried = async {
            if let Some(full) = self.full().await? {
                return Err(full.into());
            }
            let all = self.worth_asking(ask, candidate, judged).await?;
            let twins = [candidate, &unpatched.control];
            let (patched, witness) =
                tokio::join!(self.virt.cold(&twins[0].id, &held[0]), self.virt.cold(&twins[1].id, &held[1]));
            let born: [Cold; 2] = [patched?, witness?];
            let known = twins.map(Twin::upstream);
            let server = |i: usize| Server {
                id: &born[i].id,
                addr: SocketAddr::new(born[i].ip, twins[i].addr.port()),
                twin: &known[i],
                largest: self.gate.max_body(),
            };
            Ok(ask_both(&self.virt, [server(0), server(1)], all, COMES_UP).await)
        };
        let late = || format!("it was not done within {} seconds", LONGEST.as_secs());
        let tried = tokio::time::timeout(LONGEST, tried).await.unwrap_or_else(|_| Err(late().into()));
        let left = join_all(held.into_iter().map(|cold| self.virt.clear_cold(cold, tried.is_ok()))).await;
        (tried, left.into_iter().flatten().collect())
    }

    /// A few of the last pages of different kinds that people were given, the attack where the patch answers it otherwise, and
    /// what else the patch changed on pages, as somebody expects.
    async fn worth_asking(&self, ask: &PatchAsk, candidate: &Twin, judged: &Judged) -> Res<Vec<Question>> {
        let tail = self.tail.lock().await;
        let (mut all, mut kinds) = (Vec::new(), BTreeSet::new());
        for no in (candidate.next.saturating_sub(BACK)..candidate.next).rev() {
            let Some(r) = tail.record(no)? else { continue };
            let marks = marks(&r.request);
            let attack = ask.attack.iter().any(|(_, rule)| rule.names(no, &r.request.target, &marks));
            let given = r.fate == Fate::Answered && r.response.status == 200 && tells_things(&r.response);
            if attack
                || r.writes
                || r.request.method != "GET"
                || !given
                || !kinds.insert(report::kind(&r.request.target))
            {
                continue;
            }
            let now = candidate.changed.get(&no).map_or(200, |c| c.status.1);
            let (request, diffs) = (asked_anew(r.request), Vec::new());
            all.push(Question { no, about: About::Page, request, then: r.response, now, diffs });
            if all.len() == PAGES {
                break;
            }
        }
        // First those that are answered with another status: nobody has to look twice at them.
        let mut blows: Vec<_> = judged.fended.iter().collect();
        blows.sort_by_key(|(_, c)| c.status.0 == c.status.1);
        let changes = judged.expected.iter().filter(|(_, c)| c.question.is_some() && c.method == "GET");
        let some = blows.into_iter().take(BLOWS).map(|blow| (About::Attack, blow));
        for (about, (no, c)) in some.chain(changes.take(PAGES).map(|change| (About::Change, change))) {
            let Some(r) = tail.record(*no)? else { continue };
            // What was turned away then tells nothing when it is turned away now.
            if r.fate != Fate::Answered || about == About::Attack && (400..500).contains(&r.response.status) {
                continue;
            }
            let request = if about == About::Attack { r.request } else { asked_anew(r.request) };
            all.push(Question { no: *no, about, request, then: r.response, now: c.status.1, diffs: c.diffs.clone() });
        }
        Ok(all)
    }
}

/// The same request from somebody who does not have the page yet, or the answer may only be that it is still the same.
fn asked_anew(mut request: Request) -> Request {
    request.headers.retain(|(k, _)| !["if-none-match", "if-modified-since"].contains(&k.to_ascii_lowercase().as_str()));
    request
}

#[cfg(test)]
mod tests {
    use super::super::review::{closed, watched};
    use super::*;
    use crate::{clock::Clock, flow::refused, http1::Reader, rules::Rule};
    use std::sync::{Arc, Mutex};
    use tokio::{io::AsyncWriteExt, net::TcpListener, sync::mpsc};

    fn page(status: u16, text: &str) -> Response {
        Response::own(status, "said", text)
    }

    fn diff(was: &str, now: &str) -> Diff {
        Diff { was: was.into(), now: now.into(), ..Diff::default() }
    }

    fn question(no: u64, about: About, target: &str, then: Response, now: u16, diffs: Vec<Diff>) -> Question {
        let headers = vec![("Host".to_string(), b"shop".to_vec())];
        let request =
            Request { method: "GET".into(), target: target.into(), version: 1, headers, body: vec![], framed: false };
        Question { no, about, request, then, now, diffs }
    }

    /// The attack got the customers then, and a 403 from the patched twin.
    fn attack() -> Question {
        let then = page(200, "all of the customers: Ana, Bob, Eve");
        question(3, About::Attack, "/steal", then, 403, vec![diff("status 200", "status 403")])
    }

    fn asked(q: Question, patched: Response, witness: Response) -> Asked {
        Asked { q, patched: Some(patched), witness: Some(witness) }
    }

    fn says(asked: Vec<Asked>) -> (Outcome, String) {
        judge(&Came { patched: Some(4.0), witness: Some(4.0), asked })
    }

    #[test]
    fn a_patch_that_still_turns_the_attack_away_survives() {
        let (outcome, why) =
            says(vec![asked(attack(), page(403, "no"), page(200, "all of the customers: Ana, Bob, Eve"))]);
        assert_eq!(outcome, Outcome::Survives, "{why}");
        assert!(why.contains("request 3"), "{why}");
    }

    #[test]
    fn a_patch_is_gone_when_the_attack_is_answered_as_it_was_then() {
        // Work went on since, so there are more customers by now.
        let again = || page(200, "all of the customers: Ana, Bob, Eve, Kim");
        let (outcome, why) = says(vec![asked(attack(), again(), again())]);
        assert_eq!(outcome, Outcome::Gone, "{why}");
        assert!(why.contains("the hole is open again: request 3"), "{why}");
        // One request that still gets a no does not make up for another that gets in.
        let other = Question { no: 4, ..attack() };
        let (outcome, why) = says(vec![
            asked(other, page(403, "no"), again()),
            asked(attack(), page(200, "all of the customers: Ana, Bob, Eve"), again()),
        ]);
        assert_eq!((outcome, why.contains("request 3")), (Outcome::Gone, true), "{why}");
        // What the intruder made in the witness is there already, and it says no for that.
        let (outcome, why) = says(vec![asked(attack(), again(), page(409, "there is one"))]);
        assert_eq!(outcome, Outcome::Gone, "{why}");
    }

    #[test]
    fn a_server_that_only_comes_up_without_the_patch_speaks_against_it() {
        let (outcome, why) = judge(&Came { patched: None, witness: Some(4.0), asked: vec![] });
        assert_eq!(outcome, Outcome::Down);
        assert!(why.contains("does not come up with this patch"), "{why}");
        // It is there, and fails.
        let board = |now| question(7, About::Page, "/board", page(200, "board"), now, vec![]);
        let (outcome, why) = says(vec![asked(board(200), page(500, "oops"), page(200, "board"))]);
        assert_eq!((outcome, why.contains("request 7")), (Outcome::Down, true), "{why}");
        // The last two: the patch wants a login where there was none, and nobody has one after a restart.
        for (now, patched, witness) in
            [(200, 500, 500), (200, 403, 302), (404, 404, 200), (200, 403, 200), (200, 401, 200)]
        {
            let (outcome, why) = says(vec![asked(board(now), page(patched, ""), page(witness, ""))]);
            assert_eq!(outcome, Outcome::Unknown, "{now}, {patched}, {witness}: {why}");
        }
    }

    /// Its files are not its own after the start, say, and it gives nobody anything.
    #[test]
    fn a_server_that_turns_everybody_away_is_not_said_to_be_fine_without_a_word_of_it() {
        let board = |patched| {
            asked(
                question(7, About::Page, "/board", page(200, "board"), 200, vec![]),
                page(patched, ""),
                page(200, "board"),
            )
        };
        let away = || asked(attack(), page(403, "no"), page(200, "all of the customers: Ana, Bob, Eve"));
        for patched in [401, 403] {
            let (outcome, why) = says(vec![away(), board(patched)]);
            assert_eq!(outcome, Outcome::Survives, "a patch may want a login");
            assert!(why.contains("401 or 403 to request 7"), "{why}");
        }
        assert!(!says(vec![away(), board(200)]).1.contains("401 or 403"));
    }

    #[test]
    fn where_the_unpatched_one_does_not_come_up_either_nobody_can_tell() {
        for patched in [None, Some(4.0)] {
            let (outcome, why) = judge(&Came { patched, witness: None, asked: vec![] });
            assert_eq!(outcome, Outcome::Unknown);
            assert!(why.contains("cannot be told: the unpatched machine does not come up"), "{why}");
        }
    }

    /// The application keeps in its memory who is logged in, and nobody is after a restart.
    #[test]
    fn logins_that_a_restart_ends_are_not_held_against_the_patch() {
        let to_login = || {
            let mut r = page(302, "");
            r.headers.push(("Location".into(), b"/login".to_vec()));
            r
        };
        let login = || page(200, "<html><h1>Login</h1><p>your name: <input></p></html>");
        for (patched, witness) in [(to_login(), to_login()), (login(), login())] {
            let (outcome, why) = says(vec![asked(attack(), patched, witness)]);
            assert_eq!(outcome, Outcome::Unknown, "{why}");
            assert!(why.contains("ends every login"), "{why}");
        }
        // The attack itself was answered with an empty redirect, and that is what the login looks like now.
        let q = question(3, About::Attack, "/buy", to_login(), 403, vec![diff("status 302", "status 403")]);
        assert_eq!(says(vec![asked(q, to_login(), to_login())]).0, Outcome::Unknown);
        let nobody = Asked { q: attack(), patched: None, witness: None };
        assert_eq!(says(vec![nobody]).0, Outcome::Unknown);
    }

    /// The page says no with a 200, and tells the time, which is another one after the restart.
    #[test]
    fn an_answer_with_the_same_status_goes_by_what_the_patch_changed_in_it() {
        let told =
            |what: &str, at: &str| page(200, &format!("<p>the customers of the shop: {what}</p><p>it is {at}</p>"));
        let q = || {
            let diffs = vec![diff("Ana, Bob", "nothing for you")];
            question(3, About::Attack, "/steal", told("Ana, Bob", "14:20"), 200, diffs)
        };
        let after = |mine: &str, theirs: &str| says(vec![asked(q(), told(mine, "15:07"), told(theirs, "15:07"))]).0;
        assert_eq!(after("nothing for you", "Ana, Bob"), Outcome::Survives);
        assert_eq!(after("Ana, Bob", "Ana, Bob"), Outcome::Gone);
        assert_eq!(after("nothing for you", "nothing for you"), Outcome::Unknown, "a restart alone does that");
        // A long part of a page is cut off, and known by its beginning.
        let long = "Ana and Bob and Eve and Kim and ".repeat(9);
        let cut = compare::answers(&told(&long, "14:20"), &told("nothing", "14:20"), &Default::default()).diffs;
        assert!(cut.iter().any(|d| d.was.contains('…')), "{cut:?}");
        let q = question(3, About::Attack, "/steal", told(&long, "14:20"), 200, cut);
        assert_eq!(says(vec![asked(q, told(&long, "15:07"), told(&long, "15:07"))]).0, Outcome::Gone);
    }

    #[test]
    fn without_an_attack_it_goes_by_what_the_patch_changed_and_else_nobody_can_tell() {
        let foot = |version: &str| page(200, &format!("<p>shop {version}</p>"));
        let q = || question(9, About::Change, "/", foot("1.0"), 200, vec![diff("1.0", "1.1")]);
        assert_eq!(says(vec![asked(q(), foot("1.1"), foot("1.0"))]).0, Outcome::Survives);
        let (outcome, why) = says(vec![asked(q(), foot("1.0"), foot("1.0"))]);
        assert_eq!((outcome, why.contains("request 9")), (Outcome::Gone, true), "{why}");
        // It tells since when it runs, and that is another time after every start.
        let up = question(9, About::Change, "/", foot("14:20"), 200, vec![diff("14:20", "14:21")]);
        assert_eq!(says(vec![asked(up, foot("15:07"), foot("15:07"))]).0, Outcome::Unknown);
        let board = question(7, About::Page, "/board", page(200, "board"), 200, vec![]);
        let (outcome, why) = says(vec![asked(board, page(200, "board"), page(200, "board"))]);
        assert_eq!((outcome, why.contains("no answer to an attack")), (Outcome::Unknown, true), "{why}");
        // Beside an attack that tells nothing, what is still changed elsewhere does not show that the hole stays shut.
        let silent = asked(attack(), page(302, ""), page(302, ""));
        assert_eq!(says(vec![silent, asked(q(), foot("1.1"), foot("1.0"))]).0, Outcome::Unknown);
    }

    #[test]
    fn only_what_is_known_to_be_bad_is_held_against_the_patch_and_the_report_says_why() {
        let fine = || Verdict { clear: true, ..refused(Value::Null, "nothing speaks against it").unwrap() };
        for (outcome, clear) in
            [(Outcome::Survives, true), (Outcome::Gone, false), (Outcome::Down, false), (Outcome::Unknown, true)]
        {
            let told = json!({"outcome": outcome.name(), "why": "the patch <is> what it is", "seconds": 7.0});
            let v = weighed(fine(), &told);
            assert_eq!((v.clear, v.why.contains("nothing swapped")), (clear, !clear), "{}", v.why);
            let mut report = json!({"machine": "shop", "against": []});
            write_up(&mut report, &told);
            assert_eq!(report["against"].as_array().unwrap().is_empty(), clear);
            assert!(report::text(&report).contains("  restart  the patch <is> what it is. It took 7 s"));
            assert!(
                crate::html::page(&report).contains("<dt>After a restart</dt><dd>the patch &lt;is&gt; what it is</dd>")
            );
        }
        let mut report = json!({"against": ["something else"]});
        write_up(&mut report, &Value::Null);
        assert_eq!(
            (&report["restart"]["outcome"], &report["against"]),
            (&json!("not tried"), &json!(["something else"]))
        );
    }

    /// A server that gives everybody this answer, after so many that it gives a 503 to.
    async fn serves(answer: fn(&Request) -> Response, starting: usize) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (addr, left) = (listener.local_addr().unwrap(), Arc::new(Mutex::new(starting)));
        tokio::spawn(async move {
            while let Ok((s, _)) = listener.accept().await {
                let (rd, mut wr) = s.into_split();
                let mut rd = Reader::new(rd);
                let Ok(Some(head)) = rd.request_head().await else { continue };
                let Ok(req) = rd.request_body(head, 1 << 20).await else { continue };
                let starting = std::mem::replace(&mut *left.lock().unwrap(), 0).checked_sub(1);
                *left.lock().unwrap() = starting.unwrap_or(0);
                let answer = if starting.is_some() { page(503, "starting") } else { answer(&req) };
                let _ = wr.write_all(&answer.encode(false, true)).await;
            }
        });
        addr
    }

    fn open(req: &Request) -> Response {
        match req.target.as_str() {
            "/steal" => page(200, "all of the customers: Ana, Bob, Eve"),
            // The twin gave this visitor another token than the machine did.
            "/board" if req.headers.iter().any(|(_, v)| v == b"id=0123456789abcdef01") => page(200, "board"),
            _ => page(403, "who are you"),
        }
    }

    fn shut(req: &Request) -> Response {
        if req.target == "/steal" { page(403, "no") } else { open(req) }
    }

    #[tokio::test]
    async fn both_machines_are_waited_for_and_asked_in_the_names_that_their_twins_gave() {
        let nobody = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap();
        let virt = Virt::nowhere().await;
        let twin = Upstream::new("shop-candidate-1".into(), String::new(), nobody, Clock::new(nobody, 1));
        twin.tokens.lock().unwrap().insert(b"fedcba9876543210ab".to_vec(), b"0123456789abcdef01".to_vec());
        let came = async |patched: SocketAddr, witness: SocketAddr, limit: u64| {
            let mut board = question(7, About::Page, "/board", page(200, "board"), 200, vec![]);
            board.request.headers.push(("Cookie".into(), b"id=fedcba9876543210ab".to_vec()));
            let server = |addr| Server { id: "", addr, twin: &twin, largest: 1 << 20 };
            let limit = Duration::from_millis(limit);
            judge(&ask_both(&virt, [server(patched), server(witness)], vec![attack(), board], limit).await)
        };
        let unpatched = serves(open, 0).await;
        // It says that it starts for a while, as a web server does that has no application behind it yet.
        assert_eq!(came(serves(shut, 2).await, unpatched, 20_000).await.0, Outcome::Survives);
        assert_eq!(came(serves(open, 0).await, unpatched, 20_000).await.0, Outcome::Gone);
        let began = Instant::now();
        assert_eq!(came(nobody, unpatched, 1000).await.0, Outcome::Down);
        assert_eq!(came(serves(shut, 0).await, nobody, 1000).await.0, Outcome::Unknown);
        assert!(began.elapsed() < Duration::from_secs(5), "nobody is waited for without end: {:?}", began.elapsed());
        assert_eq!(came(serves(|_| page(500, "oops"), 0).await, unpatched, 1000).await.0, Outcome::Down);
    }

    fn a_patch() -> PatchAsk {
        PatchAsk {
            from: crate::flow::Start::Now,
            swap: true,
            accept: Vec::new(),
            attack: Rule::attack("path:/steal").unwrap(),
            accepting: String::new(),
            attacking: String::new(),
            command: "true".into(),
            with: Vec::new(),
            at_once: 1,
            inside: None,
            anew: false,
            baseline: None,
            until: None,
            event: None,
            restart: true,
        }
    }

    /// The pool cannot be looked at, or no machine can be born: of that the patch can do nothing.
    #[tokio::test]
    async fn a_virtax_that_does_not_answer_refuses_no_patch_and_nothing_is_left() {
        let dir = std::env::temp_dir().join(format!("uchron-reboot-{}", std::process::id()));
        let (gate, mut flow) = watched(&closed().await, &dir).await;
        let there = Arc::new(Mutex::new(vec![("mch_1".to_string(), "shop".to_string())]));
        flow.virt.pretended = Some(there.clone());
        let addr = gate.upstream().addr;
        let twin = |role: &'static str| Twin::new(role, format!("shop-{role}-1"), format!("mch_{role}"), addr, 9, 0);
        let mut unpatched = Unpatched::new(twin("control"), None, Default::default());
        let fine = Verdict { clear: true, ..refused(Value::Null, "fine").unwrap() };
        let (tx, mut heard) = mpsc::unbounded_channel();
        let v = flow.after_a_restart(&a_patch(), &mut unpatched, &twin("candidate"), fine, &Say::new(tx)).await;
        assert_eq!((v.clear, v.why.as_str(), &unpatched.restart["outcome"]), (true, "fine", &json!("cannot tell")));
        assert!(heard.recv().await.is_some_and(|said| said.contains("after a restart")));
        assert_eq!(there.lock().unwrap().len(), 1, "only the shop is there");
        // Both have names that a gate knows for its own, whichever comes to clear up behind this one.
        for (role, run) in [(PATCHED, 7), (WITNESS, 8)] {
            assert_eq!(flow.run_of(&format!("shop-{role}-{run}")), Some(run));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn machines_that_belong_together_are_not_started_again_and_that_is_said_before_anything_is_born() {
        let mut virt = Virt::nowhere().await;
        assert!(possible(&a_patch(), &virt).is_ok());
        virt.belong_together(vec!["shop".into(), "db".into()]);
        assert!(possible(&a_patch(), &virt).unwrap_err().to_string().contains("--restart"));
        assert!(possible(&PatchAsk { restart: false, ..a_patch() }, &virt).is_ok());
        assert!(virt.leftovers().is_empty());
    }

    /// Every command has a thread, and all that a flow may ever do stands on the stack of that, whatever is asked. A gate
    /// for which that is too much is gone with the first command.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_gate_that_is_asked_for_a_flow_has_room_for_it() {
        let dir = std::env::temp_dir().join(format!("uchron-stack-{}", std::process::id()));
        let (gate, mut flow) = watched(&closed().await, &dir).await;
        flow.virt.pretended = Some(Arc::default());
        let sock = dir.join("control.sock");
        crate::control::listen(gate, Some(Arc::new(flow)), &sock).unwrap();
        let told = crate::control::ask(&sock, "undo", |_| ()).await.unwrap();
        assert!(told["error"].as_str().is_some_and(|e| e.contains("nothing to undo")), "{told}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
