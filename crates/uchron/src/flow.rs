//! The whole flow, run inside `uchron watch`, because only the gate can be held: take a point, give birth to two
//! twins from it, patch one, replay the journal into both, compare, and swap the patched twin in. Or swap back.
//!
//! The control twin is the honest witness. It is never patched, so it must answer exactly as the original did. If it
//! does not, the replay itself cannot be trusted, and uchron refuses to swap whatever the candidate says.

use crate::{
    Res,
    gate::{self, Gate, Held, Upstream},
    points::{self, Plan},
    record::{Point, Tail},
    serving::Serving,
    twin::{Change, Twin},
    virt::{TWIN_NET, Virt, WaysOut, shut},
};
use serde_json::{Value, json};
use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};
use tokio::sync::{Mutex, MutexGuard, mpsc};

/// How many requests a twin may lag behind live traffic when the flow decides; the rest is replayed while the gate is
/// held.
const CAUGHT_UP: u64 = 2;
const LONGEST: Duration = Duration::from_secs(900);
/// How often the keeper of points looks whether one is due.
const LOOK: Duration = Duration::from_secs(1);
/// How soon it looks again after something was wrong that may be over by then.
const AGAIN: Duration = Duration::from_secs(60);
/// How long it waits for the requests inside to finish, with every new one waiting behind it.
const QUIET: Duration = Duration::from_secs(3);
/// Where the files of `--with` are put inside the patched twin, and where the command then runs.
const PATCH_FOLDER: &str = "/root/uchron-patch";
const UNTRUSTED: &str =
    "the control twin answered differently from the machine, so the replay cannot be trusted: nothing swapped";
/// How many reads a twin replays at once unless told otherwise.
pub const AT_ONCE: usize = 4;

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

/// A changed answer of the candidate that the operator expects from the patch.
pub enum Rule {
    All,
    No(u64),
    /// Requests that carry this header, in lower case.
    Header(String),
    /// Requests whose target starts so.
    Path(String),
}

impl Rule {
    /// `all`, `none`, request numbers, `header:NAME` and `path:/PREFIX`, separated by commas.
    pub fn parse(list: &str) -> Res<Vec<Rule>> {
        let mut rules = Vec::new();
        for r in list.split(',').map(str::trim).filter(|r| !r.is_empty() && *r != "none") {
            rules.push(match r.split_once(':') {
                None if r == "all" => Rule::All,
                Some(("header", name)) if !name.is_empty() => Rule::Header(name.to_ascii_lowercase()),
                Some(("path", prefix)) if prefix.starts_with('/') => Rule::Path(prefix.to_string()),
                _ => Rule::No(r.parse().map_err(|_| {
                    format!("--accept takes all, none, request numbers, header:NAME and path:/PREFIX, not {r:?}")
                })?),
            });
        }
        Ok(rules)
    }

    pub fn covers(&self, no: u64, c: &Change) -> bool {
        match self {
            Rule::All => true,
            Rule::No(n) => *n == no,
            Rule::Header(name) => c.marks.iter().any(|m| m == name),
            Rule::Path(prefix) => c.target.starts_with(prefix.as_str()),
        }
    }
}

/// Whether the operator expects every answer this twin changed.
fn expected(twin: &Twin, rules: &[Rule]) -> bool {
    twin.changed.iter().all(|(no, c)| rules.iter().any(|r| r.covers(*no, c)))
}

/// Whether nothing at all speaks for the patch: no request was replayed and compared, and the operator did not say that is fine.
fn unseen(twin: &Twin, rules: &[Rule]) -> bool {
    twin.replayed == twin.unknown && !rules.iter().any(|r| matches!(r, Rule::All))
}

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
    /// The rules as the operator wrote them, for the report.
    pub accepting: String,
    pub command: String,
    /// Files the command needs: a twin has no way out, so it cannot fetch them.
    pub with: Vec<PathBuf>,
    /// How many reads a twin replays at once.
    pub at_once: usize,
    /// The command does everything again that earlier patches did, so the point may be from before them.
    pub anew: bool,
}

/// The machine a swap replaced, kept running for undo.
pub struct Kept {
    pub old: Arc<Upstream>,
    /// The first request it did not see. Not known when the journal of the gate that swapped was set aside: undo then
    /// cannot replay what the machine missed.
    pub from: Option<u64>,
    /// What it could send out before the swap: while it waits it may send nothing.
    pub ways: WaysOut,
}

struct Verdict {
    patch: Value,
    swapped: bool,
    why: String,
    held: Option<Held>,
}

fn refused(patch: Value, why: impl Into<String>) -> Res<Verdict> {
    Ok(Verdict { patch, swapped: false, why: why.into(), held: None })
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
    twins_net: String,
    reports: PathBuf,
    serving: Serving,
    one: Mutex<()>,
    /// Held by whatever needs the points to stay as they are, and by the keeper of points for as long as it is at them.
    points: Mutex<()>,
    kept: Mutex<Option<Kept>>,
    runs: AtomicU64,
    /// What keeps points from being taken or let go of without being asked for, when something does.
    trouble: std::sync::Mutex<Option<String>>,
}

/// The number of the newest report in a folder, so that a gate that starts again never writes over an earlier one.
fn last_run(reports: &Path) -> u64 {
    let names = std::fs::read_dir(reports).into_iter().flatten().filter_map(|e| e.ok()?.file_name().into_string().ok());
    names.filter_map(|n| n.strip_prefix("run-")?.strip_suffix(".json")?.parse().ok()).max().unwrap_or(0)
}

impl Flow {
    /// `kept` is the machine that a swap of an earlier gate replaced, when it still waits.
    pub fn new(
        name: String,
        gate: Arc<Gate>,
        virt: Virt,
        tail: Tail,
        twins_net: String,
        dir: &Path,
        kept: Option<Kept>,
    ) -> Self {
        let reports = dir.join("reports");
        Flow {
            name,
            gate,
            virt,
            tail: Mutex::new(tail),
            twins_net,
            serving: Serving::at(dir),
            one: Mutex::new(()),
            points: Mutex::new(()),
            trouble: std::sync::Mutex::new(None),
            kept: Mutex::new(kept),
            runs: AtomicU64::new(last_run(&reports)),
            reports,
        }
    }

    /// How many requests are whole in the journal, counted from the first without a gap.
    async fn complete(&self) -> Res<u64> {
        let mut t = self.tail.lock().await;
        t.poll()?;
        Ok(t.complete)
    }

    /// The turn of a flow: one at a time, and the points stay as they are until it is over. The keeper of points is
    /// done with them in a moment, so a flow waits for it.
    async fn turn(&self) -> Res<(MutexGuard<'_, ()>, MutexGuard<'_, ()>)> {
        let one = self.one.try_lock().map_err(|_| "another flow is running")?;
        Ok((one, self.points.lock().await))
    }

    /// Takes a point while the gate is held, and waits until it is ready before opening again, so that the point
    /// holds exactly the requests numbered below the one it names. `own` tells that nobody asked to keep it.
    pub async fn point(&self, own: bool, to: &Say) -> Res<Value> {
        let (taken, held) = self.gate.hold(|| self.take(own)).await;
        let (p, held_ms) = (taken?, held.whole().as_secs_f64() * 1e3);
        say(to, format!("point {} holds every request below {}; visitors waited {held_ms:.0} ms for it", p.id, p.next));
        Ok(json!({"point": p.id, "next": p.next, "at": p.at, "held_ms": held_ms}))
    }

    /// Called only while the gate is held.
    async fn take(&self, own: bool) -> Res<Point> {
        // Asked only now: a swap may have put another machine there while the gate was still open.
        let (up, next) = (self.gate.upstream(), self.gate.next_number());
        let at = up.clock.read().await.unwrap_or_else(|_| gate::now());
        let id = self.virt.capture(&up.id, &format!("{}-point-{next}", self.name)).await?;
        if let Err(e) = self.gate.journal().point(&id, next, at, own) {
            let _ = self.virt.forget(&id).await; // nobody could ever tell what it holds
            return Err(format!("the point could not be written down: {e}").into());
        }
        Ok(Point { id, next, at, own, of: Some(up.is()) })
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

    /// The points of the journal that virtax still has, in the order they were taken.
    async fn points(&self) -> Res<Vec<Point>> {
        let there = self.virt.points().await?;
        let mut t = self.tail.lock().await;
        t.poll()?;
        Ok(t.points.iter().filter(|p| there.contains(&p.id)).cloned().collect())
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
        Ok(t.point(&id).ok_or_else(|| format!("no point {id} in this journal"))?.clone())
    }

    /// Every point a patch can start from, for `uchron points`.
    pub async fn list(&self) -> Res<Value> {
        let here = Some(self.gate.upstream().is());
        let all = self.points().await?;
        let one = |p: &Point| json!({"point": p.id, "at": p.at, "next": p.next, "own": p.own, "here": p.of == here});
        Ok(json!({"points": all.iter().map(one).collect::<Vec<_>>(), "trouble": self.trouble()}))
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
    /// before the next is due.
    pub async fn keep_points(&self, plan: Plan) {
        let Some(every) = plan.every else { return };
        let mut tick = tokio::time::interval(every.min(LOOK));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut last: Option<(String, Instant)> = None;
        let mut not_before = Instant::now();
        loop {
            tick.tick().await;
            let Ok(_still) = self.points.try_lock() else { continue }; // a flow needs them as they are
            if Instant::now() < not_before {
                continue;
            }
            let (why, pause) = match self.tend(&plan, every, &mut last).await {
                Ok(None) => (None, Duration::ZERO),
                Ok(why) => (why, every.min(AGAIN)),
                Err(e) => (Some(format!("no point is taken: {e}")), every),
            };
            not_before = Instant::now() + pause;
            self.troubled(why);
        }
    }

    /// One look at the points. What it gives is what is wrong with them.
    async fn tend(&self, plan: &Plan, every: Duration, last: &mut Option<(String, Instant)>) -> Res<Option<String>> {
        let (points, asked) = {
            let mut t = self.tail.lock().await;
            t.poll()?;
            (t.points.clone(), self.gate.next_number())
        };
        let mut stays = None;
        for id in points::outlived(&points, gate::now(), plan).into_iter().map(|p| &p.id) {
            // First in virtax: a point that only the journal knows is never offered, one that only virtax knows stays.
            if let Err(e) = self.virt.forget(id).await {
                stays = Some(format!("{id} has had its time, but virtax does not let go of it: {e}"));
                break; // the next would take as long to fail, and a point may be due
            }
            self.gate.journal().gone(id)?;
        }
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
            return Ok(stays.or_else(|| self.trouble()));
        }
        if let Some(full) = self.full().await? {
            return Ok(Some(format!("no point is taken: {full}")));
        }
        let Some((taken, held)) = self.gate.hold_if_quiet(QUIET, || self.take(true)).await else {
            return Ok(Some("no point is taken: a request that takes long keeps the gate from closing for it".into()));
        };
        let (p, held_ms) = (taken?, held.whole().as_secs_f64() * 1e3);
        eprintln!("uchron: point {} of {}; visitors waited {held_ms:.0} ms", p.id, points::shown(p.at));
        Ok(stays)
    }

    /// Two twins from a point, one patched, the journal replayed into both, and with `swap` the candidate in the
    /// machine's place when the control answered exactly as the machine did and every change is one the operator
    /// expects. Whatever happens, a report is written and the twins that are not needed are cleared away.
    pub async fn patch(&self, ask: PatchAsk, to: &Say) -> Res<Value> {
        let _turn = self.turn().await?;
        if ask.swap && self.kept.lock().await.is_some() {
            return Err("the last swap still waits: run uchron undo or uchron keep first".into());
        }
        let started = Instant::now();
        let run = self.runs.fetch_add(1, SeqCst) + 1;
        let up = self.gate.upstream();
        let Point { id: point, next, at, of, .. } = self.find_point(&ask.from, to).await?;
        if of.as_ref() != Some(&up.is()) {
            let gap = format!(
                "{point} is from before another machine took the place of the one it holds, so the twins have no patch \
                 that went in since"
            );
            if ask.swap && !ask.anew {
                return Err(format!(
                    "{gap}. Swapped in, the patched one would open those holes again. Give a point from after that, or \
                     say --anew when the command puts in all of them"
                )
                .into());
            }
            say(to, gap);
        }
        // Visitors may still carry tokens from the machine before the one the point holds.
        let tokens = self.tail.lock().await.tokens.get(&of.unwrap_or_default()).cloned().unwrap_or_default();
        if let Some(full) = self.full().await? {
            return Err(format!("no twin is born: {full}").into());
        }
        let net = self.virt.network(&self.twins_net).await?;
        let names = [format!("{}-control-{run}", self.name), format!("{}-candidate-{run}", self.name)];
        say(to, format!("two twins are born from {point} on {}, with no way out", self.twins_net));
        let (c, k) = tokio::join!(self.virt.twin(&point, &names[0], &net), self.virt.twin(&point, &names[1], &net));
        let (c, k) = match (c, k) {
            (Ok(c), Ok(k)) => (c, k),
            (c, k) => {
                for born in [&c, &k].into_iter().filter_map(|b| b.as_ref().ok()) {
                    self.virt.remove(&born.id).await;
                }
                return Err(c.err().or(k.err()).unwrap_or_else(|| "a twin was not born".into()));
            }
        };
        let [control_name, candidate_name] = names;
        let (port, clock) = (up.addr.port(), up.clock.port());
        let mut control = Twin::new("control", control_name, c.id.clone(), SocketAddr::new(c.ip, port), clock, next)
            .knowing(tokens.clone())
            .at_once(ask.at_once);
        let mut candidate =
            Twin::new("candidate", candidate_name, k.id.clone(), SocketAddr::new(k.ip, port), clock, next)
                .knowing(tokens)
                .at_once(ask.at_once);
        let shut_in = [c.shut_in, k.shut_in];
        say(to, format!("both twins were born: control at {}, candidate at {}", c.ip, k.ip));

        let ran = if shut_in == [true, true] {
            self.run(&ask, &up, &mut control, &mut candidate, to).await
        } else {
            refused(
                Value::Null,
                format!("virtax reads back a way out for a twin (shut in: {shut_in:?}), nothing replayed"),
            )
        };
        let swapped = matches!(&ran, Ok(v) if v.swapped);
        let (left_control, left_candidate) = tokio::join!(self.virt.remove(&control.id), async {
            if swapped { None } else { self.virt.remove(&candidate.id).await }
        });
        let mut report = json!({
            "run": run, "machine": up.name, "point": point, "point_at": at, "replayed_from": next, "accept": ask.accepting,
            "swap_asked": ask.swap, "control": control.summary(), "candidate": candidate.summary(),
            "candidate_changes_expected": expected(&candidate, &ask.accept), "shut_in": shut_in,
            "left_behind": [left_control, left_candidate], "seconds": started.elapsed().as_secs_f64(),
        });
        say(to, "the twins that are not needed are cleared away".to_string());
        report["steps"] = to.steps();
        // What the command's exit code tells a script: the patch is in, or a rehearsal found nothing against it.
        report["fine"] = json!(match &ran {
            Ok(v) if ask.swap => v.swapped,
            Ok(v) => {
                v.patch["exit"] == 0
                    && control.changed.is_empty()
                    && expected(&candidate, &ask.accept)
                    && !unseen(&candidate, &ask.accept)
            }
            Err(_) => false,
        });
        match &ran {
            Ok(v) => {
                say(to, v.why.clone());
                report["patch"] = v.patch.clone();
                report["swapped"] = json!(v.swapped);
                report["why"] = json!(v.why);
                report["visitors_waited_ms"] = ms(&v.held);
            }
            Err(e) => {
                report["swapped"] = json!(false);
                report["error"] = json!(e.to_string());
            }
        }
        std::fs::create_dir_all(&self.reports)?;
        let file = self.reports.join(format!("run-{run}.json"));
        std::fs::write(&file, serde_json::to_vec_pretty(&report)?)?;
        report["report"] = json!(file.display().to_string());
        ran.map(|_| report)
    }

    async fn run(
        &self,
        ask: &PatchAsk,
        up: &Arc<Upstream>,
        control: &mut Twin,
        candidate: &mut Twin,
        to: &Say,
    ) -> Res<Verdict> {
        tokio::try_join!(control.ready(), candidate.ready())?;
        say(to, "both twins answer; the patch runs in the candidate".to_string());
        for file in &ask.with {
            let name = file.file_name().and_then(|n| n.to_str()).ok_or("--with needs the name of a file")?;
            let bytes = tokio::fs::read(file).await.map_err(|e| format!("{}: {e}", file.display()))?;
            self.virt.put(&candidate.id, PATCH_FOLDER, name, &bytes).await?;
        }
        let folder = (!ask.with.is_empty()).then_some(PATCH_FOLDER);
        let (code, said) =
            tokio::time::timeout(LONGEST, self.virt.exec(&candidate.id, &ask.command, folder))
                .await
                .map_err(|_| "the patch did not end within 15 minutes; it cannot be asked anything while it runs")??;
        let patch = json!({"command": ask.command, "exit": code, "said": last_chars(&said, 800)});
        if code != Some(0) {
            return refused(patch, format!("the patch failed inside the candidate (exit {code:?}), nothing swapped"));
        }
        candidate.ready().await?;
        say(to, format!("the candidate is patched; both twins replay from request {}", control.next));
        let deadline = Instant::now() + LONGEST;
        loop {
            let until = self.complete().await?;
            tokio::try_join!(control.catch_up(&self.tail, until), candidate.catch_up(&self.tail, until))?;
            if self.complete().await?.saturating_sub(control.next.min(candidate.next)) <= CAUGHT_UP {
                break;
            }
            if Instant::now() > deadline {
                return Err("the twins did not catch up with live traffic within 15 minutes".into());
            }
        }
        candidate.learn_from(control);
        let (changed_c, changed_k) = (control.changed.len(), candidate.changed.len());
        say(
            to,
            format!(
                "caught up: {} requests replayed, control changed {changed_c}, candidate {changed_k}",
                candidate.replayed
            ),
        );
        if unseen(candidate, &ask.accept) {
            let why = "no request came since the point, so nothing shows what the patch changes: nothing swapped. Give \
                       --from an earlier point, or accept all";
            return refused(patch, why);
        }
        let mut held = None;
        if !ask.swap && !control.changed.is_empty() && control.askable() {
            let (looked, for_it) = self.gate.hold(|| self.last_look(up, control, candidate)).await;
            held = Some(for_it);
            if let Err(why) = looked? {
                return Ok(Verdict { patch, swapped: false, why, held });
            }
        }
        // With --swap a few differences are looked into once more while the gate is held.
        if !control.changed.is_empty() && !(ask.swap && control.askable()) {
            return Ok(Verdict { patch, swapped: false, why: UNTRUSTED.into(), held });
        }
        if !ask.swap {
            let why = "not asked to swap; the report says what the patch would change".into();
            return Ok(Verdict { patch, swapped: false, why, held });
        }
        // What the unpatched twin tells in the same way may still turn out not to be the patch's doing.
        let accepted = |no: &u64, c: &Change| ask.accept.iter().any(|r| r.covers(*no, c));
        if candidate.changed.iter().any(|(no, c)| !control.changed.contains_key(no) && !accepted(no, c)) {
            return refused(
                patch,
                format!("the patch changed {changed_k} answers, not all of them accepted: nothing swapped"),
            );
        }
        // The new machine is let out like the machine it replaces, or it could not reach what the application needs.
        let ways = self.virt.ways_out(&up.id).await?;
        let same_way = ways.first().map(|(_, egress)| (TWIN_NET.to_string(), egress.clone()));
        let (c, k, rules, kept) = (&mut *control, &mut *candidate, ask.accept.as_slice(), ways.clone());
        let (swapped, held) = self
            .gate
            .hold(|| async move {
                let until = match self.last_look(up, c, k).await? {
                    Ok(until) => until,
                    Err(why) => return Res::Ok(Err(why)),
                };
                if !c.changed.is_empty() {
                    return Res::Ok(Err(UNTRUSTED.to_string()));
                }
                if !expected(k, rules) {
                    return Res::Ok(Err("the last requests, replayed while the gate was held, changed the verdict: \
                                        nothing swapped"
                        .to_string()));
                }
                k.clock.set(up.clock.read().await?, false).await?;
                self.virt.let_out(&k.id, same_way.into_iter().collect()).await?;
                let new = k.upstream();
                self.serving
                    .write(&new, Some((up, Some(until))))
                    .map_err(|e| format!("the swap could not be written down: {e}"))?;
                let old = self.gate.set_upstream(new);
                *self.kept.lock().await = Some(Kept { old, from: Some(until), ways: kept });
                Res::Ok(Ok(()))
            })
            .await;
        let held = Some(held);
        let swapped = swapped?;
        if swapped.is_ok() {
            // It gets no more visitors, but whoever broke into it may still be there.
            match self.virt.let_out(&up.id, shut(&ways)).await {
                Ok(()) => say(to, format!("{} may send nothing out while it waits", up.name)),
                Err(e) => say(to, format!("{} STILL HAS A WAY OUT: {e}", up.name)),
            }
        }
        Ok(match swapped {
            Ok(()) => Verdict {
                patch,
                swapped: true,
                why: format!("swapped: {} answers now; {} is kept for undo", candidate.name, up.name),
                held,
            },
            Err(why) => Verdict { patch, swapped: false, why, held },
        })
    }

    /// Called only while the gate is held, so that every request there will be until it opens is in the journal. Both
    /// twins get the last of them, and where the unpatched one still tells something else than the machine told, both
    /// are asked the same now. Gives the number of the next request, or why nothing can be said.
    async fn last_look(&self, up: &Upstream, control: &mut Twin, candidate: &mut Twin) -> Res<Result<u64, String>> {
        let until = self.complete().await?;
        tokio::try_join!(control.catch_up(&self.tail, until), candidate.catch_up(&self.tail, until))?;
        candidate.learn_from(control);
        if until != self.gate.next_number() {
            return Ok(Err(format!("request {until} is not whole in the journal, nothing swapped")));
        }
        let window = self.tail.lock().await.window.clone();
        let agreed = control.ask_both(up, &window).await?;
        candidate.forgive(&agreed);
        Ok(Ok(until))
    }

    /// Puts back the machine the last swap replaced, after replaying into it every request it missed. When that
    /// fails halfway, undo can be asked again: it goes on from where it stopped.
    pub async fn undo(&self, to: &Say) -> Res<Value> {
        let _turn = self.turn().await?;
        let current = self.gate.upstream();
        let (up, from, ways) = match &*self.kept.lock().await {
            Some(Kept { old, from: Some(from), ways }) => (old.clone(), *from, ways.clone()),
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
        let learned = up.tokens.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mut old = Twin::new("old", up.name.clone(), up.id.clone(), up.addr, up.clock.port(), from)
            .knowing(learned)
            .at_once(AT_ONCE);
        say(to, format!("replaying into {} what {} answered from request {from} on", old.name, current.name));
        // Should this gate break off now, the next one must not replay a second time what the machine gets here.
        self.serving.write(&current, Some((&up, None)))?;
        let held = match self.bring_back(&mut old, &current, &ways).await {
            Ok(held) => held,
            Err(e) => {
                *up.tokens.lock().unwrap_or_else(|e| e.into_inner()) = old.tokens();
                let _ = self.serving.write(&current, Some((&up, Some(old.next))));
                *self.kept.lock().await = Some(Kept { old: up.clone(), from: Some(old.next), ways });
                return Err(e);
            }
        };
        *self.kept.lock().await = None;
        let left = self.virt.remove(&current.id).await;
        say(to, format!("{} answers again; {} is cleared away", old.name, current.name));
        if !old.changed.is_empty() {
            let (n, name) = (old.changed.len(), &old.name);
            say(to, format!("{name} answered {n} requests otherwise than visitors were told since the swap"));
        }
        Ok(json!({"undone": true, "machine": old.name, "removed": current.name, "left_behind": left,
                  "visitors_waited_ms": held.whole().as_secs_f64() * 1e3, "old": old.summary()}))
    }

    async fn bring_back(&self, old: &mut Twin, current: &Upstream, ways: &WaysOut) -> Res<Held> {
        let deadline = Instant::now() + LONGEST;
        loop {
            let until = self.complete().await?;
            old.catch_up(&self.tail, until).await?;
            if self.complete().await?.saturating_sub(old.next) <= CAUGHT_UP {
                break;
            }
            if Instant::now() > deadline {
                return Err("the old machine did not catch up with live traffic within 15 minutes".into());
            }
        }
        let (done, held) = self
            .gate
            .hold(|| async move {
                let until = self.complete().await?;
                old.catch_up(&self.tail, until).await?;
                if until != self.gate.next_number() {
                    return Err(format!("request {until} is not whole in the journal, nothing swapped").into());
                }
                old.clock.set(current.clock.read().await?, false).await?;
                self.virt.let_out(&old.id, ways.clone()).await?;
                let back = old.upstream();
                self.serving.write(&back, None)?;
                self.gate.set_upstream(back);
                Res::Ok(())
            })
            .await;
        done.map(|()| held)
    }

    /// Makes the last swap final: the machine it replaced is cleared away, and undo is no longer possible.
    pub async fn keep(&self, to: &Say) -> Res<Value> {
        let _turn = self.turn().await?;
        let mut waits = self.kept.lock().await;
        if waits.is_some() {
            self.serving.write(&self.gate.upstream(), None)?;
        }
        let kept = waits.take().ok_or("nothing to keep: no swap waits")?;
        let left = self.virt.remove(&kept.old.id).await;
        say(to, format!("{} is cleared away; the swap is final", kept.old.name));
        Ok(json!({"kept": self.gate.upstream().name, "removed": kept.old.name, "left_behind": left}))
    }

    /// The newest report.
    pub fn last_report(&self) -> Res<Value> {
        let newest = std::fs::read_dir(&self.reports)
            .map_err(|_| "no report yet")?
            .filter_map(Result::ok)
            .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
            .ok_or("no report yet")?;
        Ok(serde_json::from_slice(&std::fs::read(newest.path())?)?)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn a_new_gate_goes_on_after_the_newest_report() {
        let dir = std::env::temp_dir().join(format!("uchron-reports-{}", std::process::id()));
        assert_eq!(last_run(&dir), 0);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["run-2.json", "run-10.json", "run-x.json", "notes"] {
            std::fs::write(dir.join(name), "{}").unwrap();
        }
        assert_eq!(last_run(&dir), 10);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    pub fn change(target: &str, marks: &[&str]) -> Change {
        Change {
            method: "POST".into(),
            target: target.into(),
            marks: marks.iter().map(|m| m.to_string()).collect(),
            status: (200, 404),
            diffs: vec![crate::compare::Diff { was: "a".into(), now: "b".into(), habit: None }],
            question: None,
        }
    }

    #[test]
    fn rules_accept_only_the_changes_they_name() {
        let mut t = Twin::new("candidate", "t".into(), String::new(), "127.0.0.1:1".parse().unwrap(), 9, 0);
        t.changed.insert(4, change("/lama/vendor/phpunit/eval-stdin.php", &["host", "x-tamu"]));
        t.changed.insert(5, change("/assets/pintu.php", &["host", "x-tamu"]));
        let accepts = |rules: &str| expected(&t, &Rule::parse(rules).unwrap());
        assert!(!accepts("none") && !accepts(""));
        assert!(accepts("header:X-Tamu") && !accepts("header:cookie"));
        assert!(!accepts("path:/lama/") && accepts("path:/lama/, 5") && accepts("4,5") && !accepts("4"));
        assert!(accepts("all"));
        assert!(Rule::parse("path:lama").is_err() && Rule::parse("sometimes").is_err());
        t.changed.clear();
        assert!(expected(&t, &[]), "nothing changed needs nothing accepted");
        assert!(unseen(&t, &[]) && unseen(&t, &Rule::parse("path:/").unwrap()), "but nothing replayed proves nothing");
        assert!(!unseen(&t, &Rule::parse("all").unwrap()));
        t.replayed = 1;
        assert!(!unseen(&t, &[]));
    }
}
