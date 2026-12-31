//! An exam for whoever writes patches without ever being let near the machine, such as an agent. The twins nobody
//! patches live through the journal once, and every patch is then held against them in a new twin of its own. One more
//! twin is a workbench, to look around in. Nothing in here can swap, and for as long as it lasts nothing else can.
//!
//! Everything it tells has been through [`Secrets`].

use super::{
    AGAIN_IN_STEP, AGAIN_SLOWLY, Birth, Flow, PatchAsk, SAID, Say, Seconds, Start, UNTRUSTED, Unpatched, broken,
    hurried, last_chars, refused, say,
    stolen::{self, Stolen},
};
use crate::{Res, judge::numbers, record::Record, report, rules::blank, secrets, secrets::Secrets, twin::Twin};
use futures_util::future::join_all;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::OwnedMutexGuard;

/// How long a look may take, and how much of what it says is told: the beginning and the end.
const LOOK: Duration = Duration::from_secs(60);
const TOLD: usize = 12_000;
/// How much of a request's or an answer's body is shown, and how many requests at most.
const SHOWN: usize = 1_500;
const SHOWN_AT_ONCE: usize = 6;
/// From how many of the newest requests secrets are learned. Older ones are told by their look alone.
const REMEMBERED: u64 = 50_000;

pub struct Exam {
    pub(super) flow: Arc<Flow>,
    ask: PatchAsk,
    birth: Birth,
    /// The first request the exam does not ask for.
    until: u64,
    unpatched: Unpatched,
    workbench: Twin,
    pub(super) secrets: Arc<std::sync::Mutex<Secrets>>,
    /// Which keys left with the attack. That is for the reports on the disk, and not for the agent: somebody who broke in
    /// may have chosen the names.
    stolen: Arc<std::sync::Mutex<Stolen>>,
    /// Where the agent lives, when it does not live beside uchron.
    pub(super) room: Option<super::room::Room>,
    _one: Arc<OwnedMutexGuard<()>>,
}

/// The beginning and the end of a text that is too long to be told.
fn told(text: &str) -> String {
    let all = text.chars().count();
    if all <= TOLD {
        return text.to_string();
    }
    let (head, tail) = (TOLD * 2 / 3, TOLD / 3);
    let first: String = text.chars().take(head).collect();
    let last: String = text.chars().skip(all - tail).collect();
    format!("{first}\n[… {} characters left out …]\n{last}", all - head - tail)
}

/// Parts of a page are kept only so far. Where one was cut off, its last word goes: of half a secret nobody would see that
/// it is one.
fn whole_words(v: &mut Value) {
    match v {
        Value::String(s) if (crate::compare::SHOWN - 3..=crate::compare::SHOWN).contains(&s.len()) => {
            s.truncate(s.trim_end_matches(|c: char| !c.is_whitespace()).len());
            s.push('…');
        }
        Value::Array(all) => all.iter_mut().for_each(whole_words),
        Value::Object(all) => all.values_mut().for_each(whole_words),
        _ => {}
    }
}

/// The part of a body around what somebody is to look at, or its beginning. Secrets go first: of one that is cut in two
/// nobody would see that it is one.
fn shown(body: &[u8], near: Option<&str>, secrets: &mut Secrets) -> String {
    let text = secrets.clean(&String::from_utf8_lossy(body));
    let near = near.map(|n| secrets.clean(n));
    let at = near.as_deref().filter(|n| n.trim().len() >= 3).and_then(|n| text.find(n)).unwrap_or(0);
    let before = text[..at].chars().count();
    let from = if before + SHOWN / 2 < SHOWN { 0 } else { before - SHOWN / 2 };
    let part: String = text.chars().skip(from).take(SHOWN).collect();
    let (head, rest) = (if from > 0 { "[…]\n" } else { "" }, text.chars().count() > from + SHOWN);
    let tail = if rest || from > 0 { format!("\n[… of {} bytes]", body.len()) } else { String::new() };
    format!("{head}{part}{tail}")
}

/// A request and its answer, as the machine got and gave them.
fn exhibit(r: &Record, near: Option<&str>, secrets: &mut Secrets) -> Value {
    secrets.learn(r);
    let headers: Vec<String> =
        r.request.headers.iter().map(|(k, v)| format!("{k}: {}", String::from_utf8_lossy(v))).collect();
    json!({"no": r.no, "request": format!("{} {}", r.request.method, r.request.target), "headers": headers,
           "body": shown(&r.request.body, None, secrets), "status": r.response.status,
           "answer": shown(&r.response.plain(), near, secrets)})
}

/// The right to hold an exam: no other flow runs, and the exam's runs begin with this one.
pub struct Turn {
    /// Whoever keeps this as well can clear up behind an exam before anybody else has the turn.
    pub one: Arc<OwnedMutexGuard<()>>,
    pub run: u64,
}

impl Flow {
    pub async fn turn_for(&self, ask: &PatchAsk) -> Res<Turn> {
        if ask.attack.is_empty() {
            return Err("an exam needs --attack: with no attack to fend off, an empty patch is as good as any".into());
        }
        self.virt.one_of(&self.gate.upstream().id, ask.inside.as_deref())?;
        let one = match self.one.clone().try_lock_owned() {
            Ok(one) => one,
            Err(_) => self.after_who_gives_way(self.one.clone().lock_owned()).await?,
        };
        self.count_on().await?;
        Ok(Turn { one: Arc::new(one), run: self.next_run() })
    }

    /// Opens an exam: the unpatched twins and the workbench are born, and the unpatched ones live through the journal.
    /// It clears nothing away when it fails: that is for [`Flow::clear`].
    pub async fn sit(self: &Arc<Self>, mut ask: PatchAsk, turn: Turn, to: &Say) -> Res<(Exam, Value)> {
        let Turn { mut one, run: first } = turn;
        let (mut run, mut in_step, mut doubts, mut seconds) = (first, 0, self.doubts(), Seconds::default());
        loop {
            let (birth, mut twins) = {
                let _points = self.points.lock().await;
                let birth = self.prepare(&ask, in_step, &doubts, &seconds, to).await?;
                *self.in_use.lock().unwrap_or_else(|e| e.into_inner()) = Some(birth.point.clone());
                say(to, format!("three twins are born from {}, each shut in by itself", birth.point));
                let twins = self.bear(&birth, run, &["control", "without", "workbench"]).await?;
                (birth, twins.into_iter())
            };
            let (Some(control), Some(without), Some(workbench)) = (twins.next(), twins.next(), twins.next()) else {
                return Err("a twin was not born".into());
            };
            let window = self.tail.lock().await.window.clone();
            let unpatched = Unpatched::new(control, Some(without.sparing(ask.spared())), window);
            let until = self.complete().await?;
            let (secrets, stolen, flow) = (Default::default(), Default::default(), self.clone());
            let mut exam =
                Exam { flow, ask, birth, until, unpatched, workbench, secrets, stolen, room: None, _one: one };
            let why = match exam.begin(to).await {
                Ok(brief) => {
                    // Every patch is held against these twins, so they had better write in the right second.
                    let odd = exam.unpatched.control.made_otherwise();
                    match self.other_second(&mut seconds, &exam.birth, odd).await {
                        Some(why) => why,
                        None => {
                            self.settle(&doubts);
                            return Ok((exam, brief));
                        }
                    }
                }
                Err(e) if e.to_string().starts_with(UNTRUSTED) => {
                    let without = self.doubt_arrival(&mut doubts, &exam.birth, &exam.unpatched.control).await;
                    let early = in_step == 0 && self.late.seen();
                    let Some(why) = without.or_else(|| early.then(|| AGAIN_SLOWLY.to_string())) else {
                        return Err(self.quietly(&exam.ask, exam.birth.next, e).await);
                    };
                    if why == AGAIN_SLOWLY {
                        in_step = exam.until;
                    }
                    why
                }
                Err(e) => return Err(self.quietly(&exam.ask, exam.birth.next, e).await),
            };
            say(to, why);
            let without = exam.unpatched.without.as_ref().map(|w| &w.id);
            let gone = [&exam.unpatched.control.id, &exam.workbench.id].into_iter().chain(without);
            join_all(gone.map(|id| self.remove(id))).await;
            ask = PatchAsk { from: Start::Id(exam.birth.point), ..exam.ask };
            (one, run) = (exam._one, self.next_run());
        }
    }
}

impl Exam {
    pub fn flow(&self) -> &Flow {
        &self.flow
    }

    async fn begin(&mut self, to: &Say) -> Res<Value> {
        let flow = self.flow.clone();
        tokio::try_join!(self.unpatched.ready(), self.workbench.ready())?;
        if let Err(e) = self.unpatched.catch_up(&flow.tail, self.until).await {
            return Err(if self.unpatched.control.lost() { format!("{UNTRUSTED} ({e})").into() } else { e.into() });
        }
        self.unpatched.teach_each_other();
        if let (Some(why), _) = flow.trust(&self.birth.up, &mut self.unpatched, None).await? {
            return Err(why.into());
        }
        self.until = self.unpatched.control.next;
        let without = self.unpatched.without.as_ref().ok_or("a twin is missing")?;
        let blows: Vec<u64> = without.spared.keys().copied().collect();
        say(
            to,
            format!(
                "the exam is ready: {} requests, {} of them the attack, whose work showed in {} answers",
                self.until - self.birth.next,
                blows.len(),
                without.changed.len()
            ),
        );
        let effects: Vec<Value> = without
            .changed
            .iter()
            .take(SHOWN_AT_ONCE)
            .map(|(no, c)| {
                let parts: Vec<Value> = c
                    .diffs
                    .iter()
                    .filter(|d| !blank(d))
                    .take(4)
                    .map(|d| json!({"told": d.was, "without_the_attack": d.now}))
                    .collect();
                json!({"no": no, "request": format!("{} {}", c.method, c.target), "status": [c.status.0, c.status.1],
                       "parts": parts})
            })
            .collect();
        // What came before the point as well: the copy holds it.
        secrets::learn(&self.secrets, &flow.tail, self.until.saturating_sub(REMEMBERED)).await?;
        self.stolen = Arc::new(flow.stolen(&self.ask, self.birth.next).await.into());
        let mut brief = json!({
            "machine": self.birth.up.name, "point": self.birth.point, "requests": self.until - self.birth.next,
            "attack": self.exhibits(&blows, None).await, "attacks": blows.len(), "effects": effects,
            "affected": without.changed.len(),
        });
        whole_words(&mut brief["effects"]);
        Ok(self.cleaned(brief, &["attack", "effects"]).await)
    }

    async fn exhibits(&self, numbers: &[u64], near: Option<&str>) -> Vec<Value> {
        let (near, mut all) = (near.map(String::from), Vec::new());
        // One after the other: a body may have many megabytes, and what is shown of it has few.
        for no in numbers.iter().take(SHOWN_AT_ONCE) {
            let Some(r) = self.flow.tail.lock().await.record(*no).ok().flatten() else { continue };
            let near = near.clone();
            all.push(secrets::with(&self.secrets, move |s| exhibit(&r, near.as_deref(), s)).await);
        }
        all
    }

    /// What of a command's words may be told.
    async fn told(&self, said: String) -> String {
        secrets::with(&self.secrets, move |s| told(&s.clean(&said))).await
    }

    /// The same with these parts of it cleaned.
    async fn cleaned(&self, mut v: Value, parts: &'static [&'static str]) -> Value {
        let clean = move |s: &mut Secrets| {
            parts.iter().for_each(|part| s.clean_all(&mut v[*part]));
            v
        };
        secrets::with(&self.secrets, clean).await
    }

    /// Runs a command on the workbench, a copy of the machine from before the attack.
    pub async fn look(&mut self, command: &str) -> Value {
        let looked = async {
            let machine = self.flow.virt.one_of(&self.workbench.id, self.ask.inside.as_deref())?;
            self.flow.virt.exec(machine, command, None).await
        };
        let ran = tokio::time::timeout(LOOK, looked).await;
        let (exit, said) = match ran {
            Ok(Ok((code, said))) => (json!(code), said),
            Ok(Err(e)) => (Value::Null, format!("it could not be run: {e}")),
            Err(_) => (Value::Null, format!("it did not end within {} seconds", LOOK.as_secs())),
        };
        json!({"exit": exit, "said": self.told(said).await})
    }

    /// Runs each patch in a new twin of its own, all side by side, and holds them against the unpatched ones. The
    /// reports are kept like any other; what this gives is what may be told to whoever wrote the patches.
    pub async fn attempt(&mut self, scripts: &[String], to: &Say) -> Res<Vec<Value>> {
        let (flow, exam) = (self.flow.clone(), &*self);
        let runs: Vec<(u64, &String)> = scripts.iter().map(|script| (flow.next_run(), script)).collect();
        let _points = flow.points.lock().await;
        let tried = join_all(runs.iter().map(|(run, script)| exam.one(*run, script, to))).await;
        let mut answers = tried.into_iter().collect::<Res<Vec<Value>>>()?;
        for answer in &mut answers {
            whole_words(&mut answer["examples"]);
            // Uchron's own names stay as they are: the point is a code too, and the command that puts the patch in must
            // name it. The report is for the operator.
            *answer = self.cleaned(answer.take(), &["against", "why", "patch", "examples"]).await;
        }
        Ok(answers)
    }

    async fn one(&self, run: u64, script: &str, to: &Say) -> Res<Value> {
        let (flow, birth, ask) = (&self.flow, &self.birth, &self.ask);
        // Beside its report, so that the same file can be put in for good afterwards.
        std::fs::create_dir_all(&flow.reports)?;
        let file = flow.reports.join(format!("run-{run}.sh"));
        std::fs::write(&file, script)?;
        let command = format!("sh run-{run}.sh");
        let with: Vec<PathBuf> = ask.with.iter().cloned().chain([file.clone()]).collect();
        let (began, mut birth, mut in_haste) = (Instant::now(), birth.clone(), Vec::new());
        let (candidate, ran) = loop {
            let mut candidate = flow.bear(&birth, run, &["candidate"]).await?.pop().ok_or("a twin was not born")?;
            let ran = async {
                candidate.ready().await?;
                let patch = flow.carry_in(ask, &command, &with, &candidate).await?;
                if patch["exit"] != 0 {
                    return broken(patch);
                }
                candidate.ready().await?;
                candidate.catch_up(&flow.tail, self.until).await?;
                flow.weigh(ask, &birth, &self.unpatched, &mut candidate, patch, to).await
            }
            .await;
            flow.remove(&candidate.id).await;
            let early = birth.late.unpatched() && matches!(&ran, Ok(v) if v.hurried);
            if birth.in_step == 0 && !early && matches!(&ran, Ok(v) if !v.clear) {
                in_haste = hurried(ask, &self.unpatched, &candidate);
            }
            if birth.in_step > 0 || !early && in_haste.is_empty() {
                break (candidate, ran);
            }
            say(to, if early { AGAIN_SLOWLY } else { AGAIN_IN_STEP }.to_string());
            birth.in_step = self.until;
        };
        let birth = &birth;
        let ran = ran.or_else(|e| refused(Value::Null, format!("the patch could not be examined: {e}")));
        let ran = self.stolen.lock().unwrap_or_else(|e| e.into_inner()).hushed(ran);
        let mut report = flow.write_up(ask, birth, &self.unpatched, &candidate, &ran, to).await;
        report["run"] = json!(run);
        report["in_haste"] = json!(in_haste);
        // The writer is told more of what the script said than the report keeps.
        let said = report["patch"]["said"].as_str().unwrap_or("").to_string();
        let for_the_writer = self.told(said.clone()).await;
        report["patch"]["said"] = json!(last_chars(&said, SAID));
        report["patch"]["command"] = json!(script);
        report["seconds"] = json!(began.elapsed().as_secs_f64());
        let mut kept = stolen::told_in(&self.stolen, report.clone()).await;
        flow.file(&mut kept)?;
        kept["stolen"] = Value::Null;
        let of = |v: &Value| -> Vec<u64> { v.as_array().into_iter().flatten().filter_map(Value::as_u64).collect() };
        let mut examples: Vec<Value> = Vec::new();
        let groups = report["candidate"]["groups"].as_array().cloned().unwrap_or_default();
        for g in groups.iter().filter(|g| g["expected"] != true).take(SHOWN_AT_ONCE) {
            let all = of(&g["requests"]);
            for mut e in self.exhibits(&all[..all.len().min(1)], g["example"][0].as_str()).await {
                e["like_this"] = json!(numbers(&all));
                e["became"] = json!({"status": g["status"][1], "example": g["example"]});
                examples.push(e);
            }
        }
        let shows = of(&report["attack"]["shows"]);
        for mut e in self.exhibits(&shows[..shows.len().min(2)], None).await {
            e["still_shows_the_attack"] = json!(true);
            examples.push(e);
        }
        Ok(json!({
            "fine": report["fine"], "run": run, "point": birth.point, "against": report["against"], "why": report["why"],
            "patch": {"exit": report["patch"]["exit"], "said": for_the_writer}, "examples": examples,
            "script": file.display().to_string(), "report": report::text(&kept),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_shown_around_what_changed_in_it() {
        let shown = |body: &[u8], near| shown(body, near, &mut Secrets::default());
        assert_eq!(shown(b"short", Some("ort")), "short");
        let page = format!("{}<b>crate, seen 7</b>{}", "ä".repeat(4_000), "z".repeat(4_000));
        let around = shown(page.as_bytes(), Some("crate, seen 7"));
        assert!(around.starts_with("[…]\n") && around.contains("ä<b>crate, seen 7</b>z") && around.len() < 4_000);
        for near in [None, Some("7"), Some("not in it")] {
            assert!(shown(page.as_bytes(), near).starts_with("ää"), "the beginning, when nothing tells where to look");
        }
    }

    #[test]
    fn a_secret_that_would_be_cut_in_two_is_told_neither_half() {
        let page = format!("{} password=correcthorse {}", "z".repeat(SHOWN - 20), "z".repeat(4_000));
        let told = shown(page.as_bytes(), None, &mut Secrets::default());
        assert!(told.contains("password=«secr") && !told.contains("corr"), "{told}");
    }

    #[test]
    fn of_a_part_that_was_cut_off_the_last_word_is_left_out() {
        let mut v = json!({"example": ["x ".repeat(56) + "password", "short text"], "no": 3});
        assert_eq!(v["example"][0].as_str().unwrap().len(), crate::compare::SHOWN);
        whole_words(&mut v);
        assert!(v["example"][0].as_str().unwrap().ends_with("x …") && v["example"][1] == "short text");
    }
}
