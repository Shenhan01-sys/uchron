//! What one night of `uchron audit --nightly` knows of the nights before it.
//!
//! An audit starts a day back. So a break-in that one night told of is behind the point where the next one starts: both
//! twins are born with what it did, no answer comes out otherwise, and the updates could go in on top of it. A request that
//! an audit began with therefore stays open until the machine that answers never got it, or until somebody says that they
//! have looked. Updates that went in close the hole, and undo nothing. The same goes for an update that changed more than
//! comes down to a few requests: somebody who used a hole often looks like that.
//!
//! Nothing is kept for that but what every audit leaves behind anyway, the gate's reports of its swaps, and what somebody
//! has looked at. All of it is read anew each night, and whatever cannot be read makes one question more and never one less.

use crate::{
    Res, audit,
    points::{day, shown},
    serving::Serving,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::Path,
    process::Stdio,
    time::Duration,
};
use tokio::io::AsyncWriteExt;

const AUDITS: &str = "audits";
const REPORT: &str = "audit.json";
const SEEN: &str = "seen";
const TOLD: &str = "told.json";
/// How long whoever passes a report on may take for it.
const PATIENCE: Duration = Duration::from_secs(60);
/// How many kinds of answers are named of an update.
const NAMED: usize = 5;
/// After how many days it is told that there is nothing new. Whoever hears nothing for longer knows that no audit runs.
const SILENT: f64 = 6.5;

/// A machine that took another one's place, as the gate wrote it down.
#[derive(Debug, Clone, PartialEq)]
struct Swap {
    from: String,
    to: String,
    /// The requests it was given are those from here on,
    first: u64,
    /// up to here, where visitors came to it,
    until: u64,
    /// but for these.
    without: BTreeSet<u64>,
    point_at: f64,
    /// Its point was not one of the machine whose place it took.
    anew: bool,
}

/// A request that an audit began with.
#[derive(Debug, Clone, PartialEq)]
pub struct Root {
    pub no: u64,
    /// When it came. Numbers begin again when a journal was damaged, and times do not.
    at: f64,
    asked: String,
    how: String,
    updates: Vec<String>,
    night: f64,
}

/// An update with which more came out otherwise than comes down to a few requests, or with which it is not known what it
/// comes down to.
#[derive(Debug, Clone, PartialEq)]
pub struct Broke {
    update: String,
    /// The kinds of answers, and how many more there were than are named.
    what: Vec<String>,
    more: u64,
    /// The first night that told of it, with a run of it, and the last.
    night: f64,
    run: Option<u64>,
    last: f64,
    /// Whether there is something in it that this night does not tell by itself.
    before: bool,
}

/// The command that puts the updates in from before everything that is open.
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    /// It was rehearsed just so.
    Ready(String),
    /// It was not, for the requests were found in different nights.
    Untried(String),
    /// Once somebody has looked at what those requests would be answered now.
    IfNo {
        run: u64,
        line: String,
    },
    None(String),
}

#[derive(Debug, Default)]
pub struct Open {
    pub roots: Vec<Root>,
    pub broke: Vec<Broke>,
    /// Nights whose reports cannot be read.
    unread: Vec<String>,
}

impl Broke {
    pub fn update(&self) -> &str {
        &self.update
    }
}

impl Open {
    pub fn is_empty(&self) -> bool {
        self.roots.is_empty() && self.unread.is_empty() && self.broke.is_empty()
    }

    fn before(&self) -> impl Iterator<Item = &Broke> {
        self.broke.iter().filter(|b| b.before)
    }
}

/// All that is known, in the order in which it happened.
#[derive(Debug, Default)]
pub struct Nights {
    all: Vec<Value>,
    unread: Vec<String>,
    swaps: Vec<Swap>,
    /// The run of the last one.
    swapped: u64,
    /// Which machine answers.
    machine: String,
    seen: Vec<(u64, f64)>,
    /// Updates that somebody has looked at, and up to which night.
    looked: Vec<(String, f64)>,
}

fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn texts(v: &Value) -> Vec<String> {
    list(v).filter_map(Value::as_str).map(String::from).collect()
}

fn number(v: &Value) -> u64 {
    v.as_u64().unwrap_or(0)
}

fn same(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-3
}

/// What came of all, and of each when that was looked at.
fn parts(night: &Value) -> impl Iterator<Item = &Value> {
    [night].into_iter().chain(list(&night["parts"]))
}

/// Whether a night could tell of everything there was to try.
fn told(night: &Value) -> bool {
    night["updates"].is_array() && parts(night).all(|p| p["verdict"] != "not known")
}

/// Up to which request a night has looked. When nothing was missing it had nothing to try.
fn end(night: &Value) -> Option<u64> {
    night["until"].as_u64().or(night["next"].as_u64())
}

/// Whether something came out otherwise and it is not known which requests that began with.
fn breaks(part: &Value) -> bool {
    match part["verdict"].as_str() {
        Some("breaks" | "changes") => true,
        Some("not known") => list(&part["groups"]).next().is_some(),
        _ => false,
    }
}

/// The smallest parts, each with its updates: all of them together when nobody looked at each.
fn each(night: &Value) -> impl Iterator<Item = &Value> {
    let whole = list(&night["parts"]).next().is_none().then_some(night);
    whole.into_iter().chain(list(&night["parts"]))
}

/// Writes it whole or not at all.
fn write(file: &Path, v: &Value) -> Res<()> {
    let half = file.with_extension("half");
    let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&half)?;
    f.write_all(&serde_json::to_vec_pretty(v)?)?;
    f.sync_all()?;
    Ok(fs::rename(&half, file)?)
}

/// The right to be the audit of this night. It ends with the process that has it.
pub fn alone(dir: &Path) -> Res<fs::File> {
    let file = fs::OpenOptions::new().create(true).append(true).mode(0o600).open(dir.join("nightly.lock"))?;
    file.try_lock().map_err(|_| "another nightly audit of this machine still runs")?;
    Ok(file)
}

/// Keeps what came of a night, also when that is only why nothing did.
pub fn keep(folder: &Path, night: &Value) -> Res<()> {
    write(&folder.join(REPORT), night)
}

/// A swap, when this report is of one.
fn swap(report: &[u8]) -> Option<Swap> {
    // Most reports are of rehearsals, and long.
    memchr::memmem::find(report, b"\"swapped\": true")?;
    let r: Value = serde_json::from_slice(report).ok()?;
    let gap = |s: &Value| s[1].as_str().is_some_and(|said| said.contains(crate::flow::FROM_BEFORE));
    Some(Swap {
        from: r["machine"].as_str().filter(|_| r["swapped"] == true)?.into(),
        to: r["candidate"]["machine"].as_str()?.into(),
        first: r["replayed_from"].as_u64()?,
        until: r["replayed_until"].as_u64()?,
        // Those that say nothing may have got what they got then.
        without: list(&r["attack"]["requests"])
            .filter(|no| !list(&r["attack"]["silent"]).any(|silent| silent == *no))
            .filter_map(Value::as_u64)
            .collect(),
        point_at: r["point_at"].as_f64()?,
        anew: list(&r["steps"]).any(gap),
    })
}

impl Nights {
    /// Reads all that is left of the nights before. `name` is the machine's when no swap ever happened.
    pub fn read(dir: &Path, name: &str) -> Res<Self> {
        let mut nights = Nights::default();
        let folders = |of: &str| -> Res<Vec<fs::DirEntry>> {
            match fs::read_dir(dir.join(of)) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
                all => Ok(all?.collect::<Result<_, _>>()?),
            }
        };
        for folder in folders(AUDITS)? {
            let text = match fs::read(folder.path().join(REPORT)) {
                Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => {
                    continue;
                }
                text => text.map_err(drop),
            };
            match text.and_then(|text| serde_json::from_slice::<Value>(&text).map_err(drop)) {
                Ok(r) if r["night"].is_f64() => nights.all.push(r),
                Ok(_) => {} // one that somebody asked for, and read
                Err(()) => nights.unread.push(folder.path().display().to_string()),
            }
        }
        nights.unread.sort();
        nights.all.sort_by(|a, b| a["night"].as_f64().unwrap_or(0.0).total_cmp(&b["night"].as_f64().unwrap_or(0.0)));
        // Without anything open nobody has to know which machine got what, nor without a command whether it was run.
        let ready = nights.all.last().is_some_and(|n| n["put_in"].is_string());
        if ready || nights.all.iter().any(|n| parts(n).any(|p| list(&p["roots"]).next().is_some())) {
            let mut swaps = Vec::new();
            for report in folders("reports")? {
                let name = report.file_name().into_string().unwrap_or_default();
                let run = name.strip_prefix("run-").and_then(|n| n.strip_suffix(".json")?.parse::<u64>().ok());
                if let (Some(run), Some(swap)) = (run, fs::read(report.path()).ok().and_then(|text| swap(&text))) {
                    swaps.push((run, swap));
                }
            }
            swaps.sort_by_key(|(run, _)| *run);
            nights.swapped = swaps.last().map_or(0, |(run, _)| *run);
            nights.swaps = swaps.into_iter().map(|(_, swap)| swap).collect();
        }
        // One that is damaged names no machine, and that one is taken to have got everything.
        nights.machine = match Serving::at(dir).last() {
            Ok(last) => last.map_or(name.to_string(), |last| last.answers.name),
            Err(_) => String::new(),
        };
        let seen = fs::read_to_string(dir.join(SEEN)).unwrap_or_default();
        for v in seen.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()) {
            nights.seen.extend(v["no"].as_u64().zip(v["at"].as_f64()));
            nights.looked.extend(v["update"].as_str().map(String::from).zip(v["night"].as_f64()));
        }
        Ok(nights)
    }

    /// Adds this night to those before it.
    pub fn and(mut self, night: Value) -> Self {
        self.all.push(night);
        self
    }

    /// Whether the machine that answers never got this request: a swap left it out, and nothing has undone that.
    fn never_got(&self, no: u64, at: f64) -> bool {
        let mut machine = &self.machine;
        for _ in 0..=self.swaps.len() {
            let Some(s) = self.swaps.iter().rfind(|s| s.to == *machine) else { return false };
            if s.first <= no {
                return s.without.contains(&no) && s.point_at <= at;
            }
            // Its point holds what became of the request. That is for the machine to say whose point it was.
            let before = self.swaps.iter().rfind(|b| b.to == s.from);
            if s.anew || before.is_none_or(|b| s.first < b.until) {
                return false;
            }
            machine = &s.from;
        }
        false
    }

    /// Every request that any night began with, but for those that somebody has looked at and those that the machine
    /// never got. The last night's word on the updates tells what else is open.
    pub fn open(&self) -> Open {
        let mut roots: Vec<Root> = Vec::new();
        for n in &self.all {
            let night = n["night"].as_f64().unwrap_or(0.0);
            for p in parts(n) {
                for no in list(&p["roots"]).filter_map(Value::as_u64) {
                    let of = |all: &Value| list(all).find(|q| q["no"] == no).cloned().unwrap_or_default();
                    let (q, b) = (of(&n["asked"]), of(&p["became"]));
                    let at = q["at"].as_f64().or(p["since"].as_f64()).unwrap_or(night);
                    let updates = texts(&p["updates"]);
                    if let Some(had) = roots.iter_mut().find(|r| r.no == no && same(r.at, at)) {
                        // The part that began with it knows better than the whole which update it is about.
                        if updates.len() < had.updates.len() {
                            had.updates = updates;
                        }
                        continue;
                    }
                    let asked = |k: &str| q[k].as_str().unwrap_or("?").chars().take(72).collect::<String>();
                    roots.push(Root {
                        no,
                        at,
                        asked: format!("{} {}", asked("method"), asked("target")),
                        how: audit::became(&b),
                        updates,
                        night,
                    });
                }
            }
        }
        roots.retain(|r| {
            !self.seen.iter().any(|(no, at)| *no == r.no && same(*at, r.at)) && !self.never_got(r.no, r.at)
        });
        roots.sort_by(|a, b| a.at.total_cmp(&b.at));
        Open { roots, broke: self.broke(), unread: self.unread.clone() }
    }

    /// The updates that broke something, until another night had those requests and found nothing, or somebody has looked.
    /// That one of them went in says nothing about who came before.
    fn broke(&self) -> Vec<Broke> {
        let Some(tonight) = self.all.last() else { return Vec::new() };
        let has = |p: &Value, name: &str| list(&p["updates"]).any(|u| u == name);
        let mut found: BTreeMap<String, Broke> = BTreeMap::new();
        for (i, n) in self.all.iter().enumerate() {
            let night = n["night"].as_f64().unwrap_or(0.0);
            for p in each(n).filter(|p| breaks(p)) {
                let named = list(&p["groups"]).flat_map(|g| list(&g["requests"])).filter_map(Value::as_u64).min();
                let earliest = p["earliest"].as_u64().or(named);
                for update in texts(&p["updates"]) {
                    let tried = |p: &Value| has(p, &update) && matches!(p["verdict"].as_str(), Some("put in" | "look"));
                    let fine = |later: &Value| {
                        told(later)
                            // Numbers begin again when a journal was damaged. Its first point is from after this night.
                            && later["since"].as_f64().is_some_and(|since| since <= night)
                            && later["first"].as_u64().zip(earliest).is_some_and(|(from, earliest)| from <= earliest)
                            && each(later).any(tried)
                            && !each(later).any(|p| breaks(p) && has(p, &update))
                    };
                    let looked = self.looked.iter().any(|(name, until)| *name == update && night <= *until);
                    if looked || self.all[i + 1..].iter().any(fine) {
                        continue;
                    }
                    let b = found.entry(update.clone()).or_insert_with(|| Broke {
                        update,
                        what: Vec::new(),
                        more: 0,
                        night,
                        run: list(&n["runs"]).find_map(Value::as_u64),
                        last: night,
                        before: false,
                    });
                    b.last = night;
                    b.more = b.more.max(number(&p["more_groups"]));
                    for page in list(&p["groups"]).map(page) {
                        if !b.what.contains(&page) {
                            b.what.push(page);
                        }
                    }
                }
            }
        }
        let mut all: Vec<Broke> = found.into_values().collect();
        for b in &mut all {
            let own = || each(tonight).filter(|p| breaks(p) && has(p, &b.update));
            let pages: BTreeSet<String> = own().flat_map(|p| list(&p["groups"])).map(page).collect();
            b.before = own().next().is_none() || b.what.iter().any(|what| !pages.contains(what));
        }
        all
    }

    /// The command from before all that is open. `there` tells which points this machine can still be put back to.
    pub fn line(&self, open: &Open, there: Option<&BTreeSet<String>>) -> Line {
        let numbers: BTreeSet<u64> = open.roots.iter().map(|r| r.no).collect();
        if !open.roots.is_empty() && !open.broke.is_empty() {
            let of: Vec<&str> = open.broke.iter().map(Broke::update).collect();
            return Line::None(format!(
                "whatever came out otherwise with {} as well would come along. Once you have looked at that and said so, \
                 uchron seen gives the command",
                of.join("; ")
            ));
        }
        let Some(first) = open.roots.iter().map(|r| r.no).min() else { return Line::None(String::new()) };
        let Some(there) = there else { return Line::None("the gate does not tell which points there are".into()) };
        let of = |n: &Value| list(&n["roots"]).filter_map(Value::as_u64).collect::<BTreeSet<u64>>();
        let mut why = "no audit found a way to put the updates in without them".to_string();
        let mut usable = Vec::new();
        // A journal from before this one may have had a request of the same number.
        let its = |n: &Value| {
            let at = list(&n["asked"]).find(|q| q["no"] == first).and_then(|q| q["at"].as_f64());
            open.roots.iter().any(|r| r.no == first && at.is_some_and(|at| same(at, r.at)))
        };
        for n in self.all.iter().rev().filter(|n| of(n).contains(&first) && its(n)) {
            if n["put_in"].as_str().or(n["if_no"].as_str()).is_none() {
                continue;
            }
            if !n["point"].as_str().is_some_and(|point| there.contains(point)) {
                why = "the point from before them is gone, or it is one of a machine from before a swap".into();
            } else if texts(&n["files"]).iter().any(|file| !Path::new(file).exists()) {
                why = "the files of that audit are gone. They are kept for two weeks".into();
            } else {
                usable.push(n);
            }
        }
        if let Some(n) = usable.iter().find(|n| of(n) == numbers) {
            return match (n["put_in"].as_str(), n["if_no"].as_str()) {
                (Some(line), _) => Line::Ready(line.into()),
                (_, line) => Line::IfNo { run: number(&n["look_at"]["run"]), line: line.unwrap_or_default().into() },
            };
        }
        // Found in different nights, they were never left out together.
        for n in usable {
            let listed = |all: &BTreeSet<u64>| all.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
            let (was, all) = (format!(" --attack {} ", listed(&of(n))), format!(" --attack {} ", listed(&numbers)));
            let line = n["put_in"].as_str().unwrap_or_default();
            if line.matches(&was).count() == 1 && line.matches(" --swap -- ").count() == 1 {
                return Line::Untried(line.replacen(&was, &all, 1).replacen(" --swap -- ", " -- ", 1));
            }
        }
        Line::None(why)
    }

    /// What the last night has to put in, as somebody hears it who has looked at all that was open. A command that leaves
    /// requests out is none for them any more: those were somebody who may. After a swap the machine is another one, most
    /// likely by that very command.
    pub fn ready(&self, open: &Open) -> Option<String> {
        let night = self.all.last().filter(|_| open.is_empty())?;
        let line = night["put_in"].as_str().filter(|line| line.contains(" --from now "))?;
        list(&night["runs"]).filter_map(Value::as_u64).max().is_none_or(|run| run > self.swapped).then_some(())?;
        texts(&night["files"]).iter().all(|file| Path::new(file).exists()).then_some(())?;
        let without = texts(&night["without"]).join("; ");
        let but = if without.is_empty() { String::new() } else { format!("\n\nThat leaves out {without}.") };
        let at = shown(night["night"].as_f64().unwrap_or(0.0));
        Some(format!("By the night of {at} this can go in:\n\n  {line}{but}"))
    }

    /// Requests that were in no audit that could tell: from where the last one ended, when there was one, up to where this
    /// one starts.
    fn gap(&self) -> Option<(Option<u64>, u64)> {
        let (last, before) = self.all.split_last().filter(|(last, _)| told(last))?;
        let blind = before.last().is_some_and(|n| !told(n));
        // Where nothing was missing it starts nowhere, and all that came since the last one was in none.
        let from = last["first"].as_u64().or(last["next"].as_u64().filter(|_| blind))?;
        match before.iter().rev().find(|n| told(n)).and_then(end) {
            Some(until) => (until < from).then_some((Some(until), from)),
            None => (blind && from > 0).then_some((None, from)),
        }
    }

    /// What this night has to say, in short pieces: how things stand, and what came up.
    fn says(&self, open: &Open) -> (BTreeSet<String>, BTreeSet<String>) {
        let (mut stands, mut came) = (BTreeSet::new(), BTreeSet::new());
        let Some(night) = self.all.last() else { return (stands, came) };
        for p in parts(night) {
            for update in list(&p["updates"]).filter_map(Value::as_str) {
                // Of the whole it is only told what is not told of each.
                if std::ptr::eq(p, night) && night["parts"].is_array() {
                    continue;
                }
                stands.insert(format!("{update}: {}", p["verdict"].as_str().unwrap_or("?")));
            }
            if p["verdict"] == "not known" {
                // The same reason counts other requests each night.
                let why: String = p["why"].as_str().unwrap_or("?").chars().filter(|c| !c.is_ascii_digit()).collect();
                stands.insert(format!("not known: {why}"));
            }
            came.extend(list(&p["roots"]).map(|no| format!("request {no}")));
            came.extend(list(&p["groups"]).map(page));
            came.extend(list(&p["unanswered"]).map(|no| format!("unanswered {no}")));
        }
        for (k, how) in [("open", "open"), ("left_out", "left out")] {
            stands.extend(texts(&night[k]).into_iter().map(|what| format!("{how}: {what}")));
        }
        stands.insert(format!("verdict: {}", night["verdict"].as_str().unwrap_or("?")));
        stands.extend(open.roots.iter().map(|r| format!("still open: {} of {}", r.no, r.at)));
        stands.extend(open.broke.iter().map(|b| format!("still broken: {} since {}", b.update, b.night)));
        stands.extend(open.unread.iter().map(|f| format!("unread: {f}")));
        came.extend(list(&night["not_replayed"]).map(|no| format!("unanswered {no}")));
        came.extend(self.gap().map(|gap| format!("in no audit: {gap:?}")));
        (stands, came)
    }

    /// Whether anybody has to hear of this night, and what is to be kept once they have.
    pub fn news(&self, dir: &Path, open: &Open, now: f64) -> Option<Value> {
        let (stands, mut came) = self.says(open);
        let was = fs::read(dir.join(TOLD)).ok().and_then(|text| serde_json::from_slice::<Value>(&text).ok());
        let set = |v: &Value| -> Option<BTreeSet<String>> {
            v.as_array()?.iter().map(|s| s.as_str().map(String::from)).collect()
        };
        let was = was.and_then(|was| Some((set(&was["stands"])?, set(&was["came"])?, was["at"].as_f64()?)));
        if let Some((stood, had, at)) = was {
            let quiet = stands == stood && came.is_subset(&had) && (0.0..SILENT * day()).contains(&(now - at));
            if quiet {
                return None;
            }
            came.extend(had);
        }
        Some(json!({"at": now, "stands": stands, "came": came}))
    }

    /// What a script needs to know: 1 when this night could not tell, whatever is open besides, and 3 when there is
    /// something to look at.
    pub fn exit(&self, open: &Open) -> i32 {
        match self.all.last().map_or(1, audit::exit) {
            1 => 1,
            0 if open.is_empty() => 0,
            _ => 3,
        }
    }

    /// The night as somebody reads it in the morning: first what is open, and then what this night was about.
    pub fn text(&self, machine: &str, open: &Open, line: &Line) -> String {
        let named = crate::named(machine);
        let mut out = Vec::new();
        if !open.roots.is_empty() {
            out.push(standing(&named, open, line));
        }
        out.extend(changed(&named, open.before()));
        if !open.unread.is_empty() {
            out.push(
                "NOT TO BE READ, so it is not known what was found there. Take the folder away when you want to hear no \
                 more of it:"
                    .into(),
            );
            out.extend(open.unread.iter().map(|f| format!("  {f}")));
        }
        let Some(night) = self.all.last() else { return crate::mend::plainly(&out.join("\n")) };
        if !out.is_empty() {
            out.push("\nTHIS NIGHT\n".into());
        }
        match night["updates"].is_array() {
            true => {
                let mut r = withheld(night, open);
                // That there is one says something about the part. What it is does not belong here now.
                for (part, was) in r["parts"].as_array_mut().into_iter().flatten().zip(list(&night["parts"])) {
                    part["if_no"] = was["if_no"].as_str().map_or(Value::Null, |_| json!(""));
                }
                out.push(audit::text(machine, &r, &json!({"requests": night["asked"]})));
                let own: BTreeSet<String> = open.broke.iter().filter(|b| !b.before).map(typed).collect();
                if !own.is_empty() {
                    let seen: Vec<String> = own.iter().map(|name| format!("  uchron seen {named} {name}")).collect();
                    out.push(format!(
                        "Somebody who used a hole often looks like that as well. So nothing goes in on top of it before \
                         somebody has looked and said so:\n\n{}\n",
                        seen.join("\n")
                    ));
                }
                if night["since"].is_f64() {
                    out.push("  note  what came before that was not looked at this night".into());
                }
            }
            false => out.push(format!("NOT KNOWN: {}", night["why"].as_str().unwrap_or("?"))),
        }
        if let Some((until, from)) = self.gap() {
            let which = until.map_or(format!("before {from}"), |until| format!("{until} to {}", from - 1));
            out.push(format!("  note  requests {which} were in no audit that could tell anything"));
        }
        crate::mend::plainly(&out.join("\n"))
    }
}

/// A night without its commands, for as long as something is open: to put updates in now would be on top of that.
pub fn withheld(night: &Value, open: &Open) -> Value {
    let mut r = night.clone();
    if open.is_empty() || !r.is_object() {
        return r;
    }
    (r["held"], r["put_in"], r["if_no"]) = (json!(true), Value::Null, Value::Null);
    for part in r["parts"].as_array_mut().into_iter().flatten() {
        (part["put_in"], part["if_no"]) = (Value::Null, Value::Null);
    }
    r
}

fn page(group: &Value) -> String {
    format!("{}: {} became {}", group["what"].as_str().unwrap_or("?"), group["status"][0], group["status"][1])
}

/// The first package of an update, when that is a name and nothing else.
fn package(update: &str) -> Option<&str> {
    let first = update.split(' ').next()?.trim_end_matches(',');
    let plain = |c: char| c.is_ascii_alphanumeric() || "+.-".contains(c);
    let name = first.starts_with(|c: char| c.is_ascii_alphanumeric()) && first.chars().all(plain);
    (name && first.parse::<u64>().is_err()).then_some(first)
}

/// What somebody types for it behind `uchron seen`.
fn typed(b: &Broke) -> String {
    package(&b.update).map_or_else(|| audit::quoted(&b.update), String::from)
}

/// The updates with which more came out otherwise than comes down to a few requests, and what can be done about them.
pub fn changed<'a>(machine: &str, all: impl Iterator<Item = &'a Broke>) -> Option<String> {
    let (mut lines, mut names) = (Vec::new(), BTreeSet::new());
    for b in all {
        lines.push(format!("  {}", b.update));
        let more = b.more + b.what.len().saturating_sub(NAMED) as u64;
        lines.extend(b.what.iter().take(NAMED).map(|what| format!("          {what}")));
        if more > 0 {
            lines.push(format!("          and {more} more kinds"));
        }
        let run = b.run.map(|run| format!(": uchron report {machine} --run {run}")).unwrap_or_default();
        lines.push(format!("          found in the night of {}{run}", shown(b.night)));
        names.insert(typed(b));
    }
    if names.is_empty() {
        return None;
    }
    let seen: Vec<String> = names.iter().map(|name| format!("  uchron seen {machine} {name}")).collect();
    Some(format!(
        "STILL OPEN. With these updates more would have been answered otherwise than comes down to a few requests:\n\n{}\n\n\
         That may be what the update does to those pages. Somebody who used a hole often looks the same, and an update that \
         went in since has undone nothing. Uchron cannot tell. When you have looked, say so:\n\n{}\n",
        lines.join("\n"),
        seen.join("\n")
    ))
}

/// The requests that are open, and what can be done about them.
pub fn standing(machine: &str, open: &Open, line: &Line) -> String {
    let one = open.roots.len() == 1;
    let (these, them) = if one { ("This request", "it") } else { ("These requests", "them") };
    let mut out = vec![format!(
        "STILL OPEN. {these} would have been answered otherwise with the updates, and the machine that answers now got {them}:\n"
    )];
    for r in &open.roots {
        out.push(format!("  {:>6}  {}  {}: {}", r.no, shown(r.at), r.asked, r.how));
        out.push(format!("          found in the night of {}, with {}", shown(r.night), r.updates.join("; ")));
    }
    out.push(String::new());
    let lost =
        "What was done to the machine since, and not by a visitor, is not in there: updates that went in, for one.";
    match line {
        Line::Ready(line) => out.push(format!("To put the updates in from before {them}:\n\n  {line}\n\n{lost}")),
        Line::IfNo { run, line } => out.push(format!(
            "Look at what would be answered now: uchron report {machine} --run {run}. If that is a no, the updates go in from \
             before {them} with:\n\n  {line}\n\n{lost}"
        )),
        Line::Untried(line) => out.push(format!(
            "They were found in different nights, and nobody has rehearsed yet how it is without all of them. This does, and \
             swaps nothing. When nothing speaks against it, put --swap in front of the last --:\n\n  {line}\n\n{lost}"
        )),
        Line::None(why) => out.push(format!("There is no command that undoes {them}: {why}.")),
    }
    let numbers: Vec<String> = open.roots.iter().map(|r| r.no.to_string()).collect();
    out.push(format!(
        "Was that somebody who may? Uchron cannot tell. Then say so, and it is open no more:\n\n  uchron seen {machine} {}\n",
        numbers.join(",")
    ));
    out.join("\n")
}

/// Writes down that somebody has looked at these: at requests, by their numbers, or at an update, by its name. All of them
/// have to be open.
pub fn seen(dir: &Path, open: &Open, what: &str, now: f64) -> Res<()> {
    let numbers: Result<Vec<u64>, _> = what.split(',').map(|n| n.trim().parse::<u64>()).collect();
    let mut lines = String::new();
    match numbers {
        Ok(numbers) => {
            for no in numbers {
                let these: Vec<&Root> = open.roots.iter().filter(|r| r.no == no).collect();
                if these.is_empty() {
                    return Err(format!("request {no} is not open here").into());
                }
                lines.extend(these.iter().map(|r| format!("{}\n", json!({"no": no, "at": r.at, "said": now}))));
            }
        }
        Err(_) => {
            // What a night finds that still runs is not what somebody has looked at.
            let these = open.broke.iter().filter(|b| b.update == what || package(&b.update) == Some(what));
            lines.extend(these.map(|b| format!("{}\n", json!({"update": b.update, "night": b.last, "said": now}))));
            if lines.is_empty() {
                return Err(
                    format!("{what:?} is no number of a request, and no update of that name is open here").into()
                );
            }
        }
    }
    let mut file = fs::OpenOptions::new().append(true).create(true).mode(0o600).open(dir.join(SEEN))?;
    // A line that broke off halfway must not take the next one along.
    file.write_all(format!("\n{lines}").as_bytes())?;
    Ok(file.sync_all()?)
}

/// Gives a report to whoever passes it on. It is told when that ends with 0, and in time.
pub async fn tell(command: &str, report: &str) -> Res<()> {
    tell_within(PATIENCE, command, report).await
}

async fn tell_within(patience: Duration, command: &str, report: &str) -> Res<()> {
    let mut run = tokio::process::Command::new("sh");
    run.arg("-c").arg(command).process_group(0).kill_on_drop(true);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("VIRTAX") {
            run.env_remove(name);
        }
    }
    let mut child = run.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn()?;
    let group = child.id();
    let (mut stdin, text) = (child.stdin.take().ok_or("it takes no text")?, format!("{report}\n"));
    let telling = tokio::spawn(async move {
        let _ = stdin.write_all(text.as_bytes()).await; // it may know enough after the first lines
    });
    let done = tokio::time::timeout(patience, child.wait()).await;
    telling.abort();
    let took = matches!(&done, Ok(Ok(status)) if status.success());
    // One that took it may have left somebody behind who carries it on.
    if let Some(group) = group.filter(|_| !took).and_then(|id| rustix::process::Pid::from_raw(id as i32)) {
        let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
    }
    match done {
        Ok(_) if took => Ok(()),
        Ok(status) => Err(format!("it ended with {}", status?).into()),
        Err(_) => Err(format!("it took longer than {} seconds", patience.as_secs()).into()),
    }
}

/// Keeps what was told, once it was.
pub fn told_of(dir: &Path, news: &Value) -> Res<()> {
    write(&dir.join(TOLD), news)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        audit::tests::{against, group, of, report},
        points::{self, Plan},
        record::Point,
    };
    use std::path::PathBuf;

    const HOUR: f64 = 3600.0;
    const NGINX: &str = "nginx 7.18";
    const PHP: &str = "php 8.4";

    /// A folder like the one beside a journal.
    struct Kept(PathBuf);

    impl Kept {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("uchron-nights-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join(AUDITS)).unwrap();
            fs::create_dir_all(dir.join("reports")).unwrap();
            Kept(dir)
        }

        fn night(&self, night: &Value) -> PathBuf {
            let folder = self.0.join(AUDITS).join(format!("{:.0}", night["night"].as_f64().unwrap()));
            fs::create_dir_all(&folder).unwrap();
            keep(&folder, night).unwrap();
            folder.join(REPORT)
        }

        /// The gate puts `to` in the place of `from`, with what came since `first` but for `without`.
        fn swap(&self, run: u64, (from, to): (&str, &str), (first, until): (u64, u64), without: &[u64], said: &str) {
            let r = json!({"machine": from, "candidate": {"machine": to}, "replayed_from": first, "replayed_until": until,
                "point_at": first as f64, "attack": {"requests": without}, "swapped": true, "steps": [[0.1, said]]});
            fs::write(self.0.join(format!("reports/run-{run}.json")), serde_json::to_vec_pretty(&r).unwrap()).unwrap();
            self.answers(to);
        }

        fn answers(&self, machine: &str) {
            let v = json!({"answers": {"name": machine, "id": "m", "tokens": []}, "replaced": null, "from": null});
            fs::write(self.0.join("serving.json"), v.to_string()).unwrap();
        }

        fn read(&self) -> Nights {
            Nights::read(&self.0, "shop").unwrap()
        }

        fn open(&self) -> Vec<u64> {
            self.read().open().roots.iter().map(|r| r.no).collect()
        }
    }

    impl Drop for Kept {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// A night about the requests from `first` to `until`. Request number n comes at n seconds.
    fn night(at: f64, (first, until): (u64, u64), updates: &[&str], verdict: &str) -> Value {
        json!({"night": at, "first": first, "until": until, "since": first as f64, "point": format!("pnt_{first}"),
               "updates": updates, "verdict": verdict, "requests": until - first, "roots": [], "put_in": null, "runs": [1],
               "open": [], "left_out": [], "files": []})
    }

    /// One in which all began with these.
    fn look(at: f64, since: (u64, u64), updates: &[&str], roots: &[u64]) -> Value {
        let mut n = night(at, since, updates, "look");
        let listed = roots.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
        n["roots"] = json!(roots);
        n["changed"] = json!(roots.len());
        n["asked"] = roots
            .iter()
            .map(|no| json!({"no": no, "at": *no as f64, "method": "POST", "target": "/old.php"}))
            .collect();
        n["became"] = roots.iter().map(|no| json!({"no": no, "status": [200, 403]})).collect();
        n["put_in"] = json!(format!(
            "uchron patch shop --from pnt_{} --attack {listed} --with 'u.sh' --swap -- 'sh u.sh'",
            since.0
        ));
        n
    }

    fn there(points: &[u64]) -> BTreeSet<String> {
        points.iter().map(|p| format!("pnt_{p}")).collect()
    }

    /// The report as it is read, with these points left.
    fn text(nights: &Nights, points: &[u64]) -> String {
        let open = nights.open();
        nights.text("shop", &open, &nights.line(&open, Some(&there(points))))
    }

    #[test]
    fn a_quiet_night_puts_nothing_in_on_top_of_what_is_open() {
        let mut clean = night(300.0, (150, 300), &[NGINX], "put in");
        clean["put_in"] = json!("uchron patch shop --from now --with 'u.sh' --swap -- 'sh u.sh'");
        let first = look(200.0, (50, 200), &[NGINX], &[70]);
        let line = first["put_in"].as_str().unwrap();
        let nights = Nights { machine: "shop".into(), ..Default::default() }.and(first.clone()).and(clean.clone());
        let told = text(&nights, &[50, 150]);
        assert_eq!(nights.exit(&nights.open()), 3);
        assert!(told.starts_with("STILL OPEN.") && told.contains("POST /old.php: 200 became 403"), "{told}");
        assert!(told.contains(line) && told.matches(" --swap ").count() == 1, "{told}");
        assert!(!told.contains("PUT THEM IN") && !told.contains("--from now"), "{told}");
        assert!(told.contains("uchron seen shop 70"), "{told}");
        // Without anything open it is as it was.
        let alone = Nights::default().and(clean);
        assert_eq!(alone.exit(&alone.open()), 0);
        assert!(text(&alone, &[]).contains("PUT THEM IN") && text(&alone, &[]).contains("--from now"));
        // When there is nothing left to go back to, there is no command, and it says why.
        for (points, files, why) in
            [(vec![150], json!([]), "the point from"), (vec![50], json!(["/nowhere.deb"]), "files")]
        {
            let mut first = first.clone();
            first["files"] = files;
            let told = text(&Nights::default().and(first), &points);
            assert!(
                told.contains(&format!("no command that undoes it: the {}", why.trim_start_matches("the "))),
                "{told}"
            );
            assert!(!told.contains("--swap"), "{told}");
        }
    }

    #[test]
    fn what_closes_the_hole_does_not_close_what_somebody_did_through_it() {
        let kept = Kept::new("closes");
        kept.night(&look(200.0, (50, 200), &[NGINX], &[70]));
        assert_eq!(kept.open(), [70]);
        // Ubuntu puts the update in by itself, and nothing is missing any more.
        kept.night(&night(300.0, (150, 300), &[], "nothing"));
        assert_eq!(kept.open(), [70]);
        assert_eq!(kept.read().exit(&kept.read().open()), 3);
        // Somebody holds it back.
        let mut held = night(400.0, (250, 400), &[], "left out");
        held["open"] = json!(["nginx: somebody holds it back on the machine"]);
        kept.night(&held);
        assert_eq!(kept.open(), [70]);
        // Another swap, from a point that has what the thief did already.
        kept.swap(5, ("shop", "shop-candidate-5"), (250, 420), &[300], "");
        assert_eq!(kept.open(), [70]);
        // One from before it that passes it on like any other request.
        kept.swap(
            6,
            ("shop-candidate-5", "shop-candidate-6"),
            (50, 430),
            &[71],
            "pnt_50 is from before another machine took the place of the one it holds",
        );
        assert_eq!(kept.open(), [70]);
        // And the one that leaves it out.
        kept.swap(7, ("shop-candidate-6", "shop-candidate-7"), (50, 440), &[70, 71], "");
        assert!(kept.open().is_empty());
        // A machine that comes from that one never got it either,
        kept.swap(8, ("shop-candidate-7", "shop-candidate-8"), (440, 500), &[], "");
        assert!(kept.open().is_empty());
        // and to undo both brings it back.
        kept.answers("shop-candidate-7");
        assert!(kept.open().is_empty());
        kept.answers("shop-candidate-6");
        assert_eq!(kept.open(), [70]);
        // From an older machine's point nobody can tell, nor when the reports or the file that names the machine are damaged.
        kept.swap(
            9,
            ("shop-candidate-7", "shop-candidate-9"),
            (440, 510),
            &[],
            "pnt_440 is from before another machine took the place of the one it holds",
        );
        assert_eq!(kept.open(), [70]);
        // Nor from one that starts before the other took its place, whatever was said of it.
        kept.swap(10, ("shop-candidate-7", "shop-candidate-10"), (439, 520), &[], "");
        assert_eq!(kept.open(), [70]);
        kept.answers("shop-candidate-7");
        fs::write(kept.0.join("serving.json"), "{").unwrap();
        assert_eq!(kept.open(), [70]);
        kept.answers("shop-candidate-7");
        let report = fs::read(kept.0.join("reports/run-7.json")).unwrap();
        fs::write(kept.0.join("reports/run-7.json"), &report[..report.len() - 2]).unwrap();
        assert_eq!(kept.open(), [70]);
    }

    #[test]
    fn a_number_from_an_older_journal_is_another_request() {
        let kept = Kept::new("older");
        let mut old = look(9000.0, (50, 200), &[NGINX], &[70]);
        old["asked"][0]["at"] = json!(8000.0);
        kept.night(&old);
        // The journal began anew, and its request 70 is left out. The point is from after the old one.
        let r = json!({"machine": "shop", "candidate": {"machine": "shop-candidate-5"}, "replayed_from": 50, "replayed_until": 90,
            "point_at": 8500.0, "attack": {"requests": [70]}, "swapped": true, "steps": []});
        fs::write(kept.0.join("reports/run-5.json"), serde_json::to_vec_pretty(&r).unwrap()).unwrap();
        kept.answers("shop-candidate-5");
        assert_eq!(kept.open(), [70]);
        // Both numbers are open by themselves, and to have seen one is not to have seen the other.
        seen(&kept.0, &kept.read().open(), "70", 9100.0).unwrap();
        assert!(kept.open().is_empty());
        let mut new = look(9200.0, (50, 200), &[NGINX], &[70]);
        new["asked"][0]["at"] = json!(8600.0);
        kept.night(&new);
        assert!(kept.open().is_empty(), "this is the one that the swap left out");
        kept.answers("shop");
        assert_eq!(kept.open(), [70]);
        assert!(text(&kept.read(), &[50]).contains("--attack 70 "));
        // Without a line of its own it does not get that of the old one, which leaves out somebody else.
        new["put_in"] = Value::Null;
        kept.night(&new);
        let told = text(&kept.read(), &[50]);
        assert!(told.contains("There is no command") && !told.contains("uchron patch"), "{told}");
    }

    #[test]
    fn somebody_who_has_looked_closes_that_request_and_nothing_else() {
        let kept = Kept::new("seen");
        kept.night(&look(200.0, (50, 200), &[NGINX], &[70, 90]));
        let e = seen(&kept.0, &kept.read().open(), "70,71", 1.0).unwrap_err().to_string();
        assert!(e.contains("71") && kept.open() == [70, 90], "{e}");
        seen(&kept.0, &kept.read().open(), "70", 1.0).unwrap();
        assert_eq!(kept.open(), [90]);
        // The update is as missing as before.
        let mut clean = night(300.0, (150, 300), &[NGINX], "put in");
        clean["put_in"] = json!("uchron patch shop --from now --swap -- 'x'");
        kept.night(&clean);
        assert!(text(&kept.read(), &[50]).contains(NGINX));
        seen(&kept.0, &kept.read().open(), "90", 1.0).unwrap();
        assert!(text(&kept.read(), &[50]).contains("PUT THEM IN"));
    }

    #[test]
    fn two_who_came_in_different_nights_are_left_out_together_or_there_is_no_command_that_swaps() {
        let nights = Nights { machine: "shop".into(), ..Default::default() }
            .and(look(200.0, (50, 200), &[NGINX], &[70]))
            .and(look(400.0, (250, 400), &[NGINX], &[300]));
        let told = text(&nights, &[50, 250]);
        assert!(told.contains("--from pnt_50 --attack 70,300 --with 'u.sh' -- 'sh u.sh'"), "{told}");
        assert!(told.contains("nobody has rehearsed") && !told.contains("--swap -- '"), "{told}");
        // The first one's point is gone: what is left leaves out the second alone.
        let told = text(&nights, &[250]);
        assert!(told.contains("There is no command") && !told.contains("uchron patch"), "{told}");
        // A night that saw both has the line.
        let nights = nights.and(look(500.0, (50, 500), &[NGINX], &[70, 300]));
        assert!(
            matches!(nights.line(&nights.open(), Some(&there(&[50]))), Line::Ready(line) if line.contains("70,300"))
        );
        assert!(matches!(nights.line(&nights.open(), None), Line::None(why) if why.contains("the gate")));
    }

    #[test]
    fn what_broke_something_stays_until_those_pages_were_asked_for_again() {
        let mut broke = night(200.0, (50, 200), &[NGINX, PHP], "breaks");
        broke["parts"] = json!([
            {"updates": [NGINX], "verdict": "breaks", "groups": [{"what": "GET /map", "status": [200, 404], "requests": [120, 130]}]},
            {"updates": [PHP], "verdict": "put in"}]);
        let nights = |then: Vec<Value>| then.into_iter().fold(Nights::default().and(broke.clone()), Nights::and);
        let open =
            |then: Vec<Value>| -> Vec<String> { nights(then).open().before().map(|b| b.update.clone()).collect() };
        let clean = |first, updates: &[&str]| night(300.0, (first, 300), updates, "put in");
        assert!(open(vec![]).is_empty(), "it is told as this night's own");
        assert_eq!(open(vec![clean(150, &[NGINX, PHP])]), [NGINX], "nobody asked for the map since 150");
        assert!(open(vec![clean(120, &[NGINX, PHP])]).is_empty(), "and now it was fine");
        assert_eq!(open(vec![clean(120, &[PHP])]), [NGINX], "it was not tried again");
        assert_eq!(open(vec![night(300.0, (120, 300), &[NGINX], "nothing")]), [NGINX], "it was in there already");
        assert_eq!(open(vec![json!({"night": 300.0, "verdict": "not known", "why": "no gate"})]), [NGINX]);
        let mut unsure = clean(120, &[NGINX, PHP]);
        unsure["verdict"] = json!("not known");
        assert_eq!(open(vec![unsure]), [NGINX]);
        // The kinds of answers that are named need not be all, and the first of all counts.
        let mut later = broke.clone();
        later["parts"][0]["earliest"] = json!(110);
        let later = Nights::default().and(later).and(clean(115, &[NGINX, PHP]));
        assert_eq!(later.open().before().count(), 1);
        // The same again is told by that night itself, and what is new in it does not hide what was there before.
        let mut again = broke.clone();
        again["night"] = json!(300.0);
        assert!(open(vec![again.clone()]).is_empty());
        again["parts"][0]["groups"][0]["what"] = json!("GET /cart");
        let both = nights(vec![again]);
        let told = text(&both, &[]);
        assert!(told.contains("GET /map: 200 became 404") && told.contains("GET /cart: 200 became 404"), "{told}");
        let nights = nights(vec![clean(150, &[NGINX, PHP])]);
        assert_eq!(nights.exit(&nights.open()), 3);
        let told = text(&nights, &[]);
        assert!(told.contains("GET /map: 200 became 404") && told.contains("uchron seen shop nginx\n"), "{told}");
        assert!(!told.contains("PUT THEM IN") && !told.contains("seen shop php"), "{told}");
    }

    /// Up to three requests are named, and from the fourth on nobody can tell them from a page that changed.
    #[tokio::test]
    async fn whoever_used_a_hole_often_stays_as_open_as_whoever_used_it_once() {
        for often in [1, 3, 4, 10] {
            let kept = Kept::new(&format!("often-{often}"));
            let thieves: Vec<u64> = (145..145 + often).collect();
            let nights = lived(&kept, 1, &thieves, None).await;
            let first = nights.last().unwrap().all.last().unwrap();
            assert_eq!(first["verdict"], if often > 3 { "breaks" } else { "look" });
            // In the morning Ubuntu puts it in by itself, and night after night nothing is missing.
            for day in 1..4 {
                let mut n = night(first["night"].as_f64().unwrap() + f64::from(day) * 86400.0, (0, 0), &[], "nothing");
                (n["first"], n["until"], n["next"]) = (Value::Null, Value::Null, json!(300 + 240 * day));
                kept.night(&n);
                let nights = kept.read();
                let told = text(&nights, &[]);
                assert_eq!(nights.exit(&nights.open()), 3, "{often}: {told}");
                assert!(
                    told.starts_with("STILL OPEN.") && told.contains(if often > 3 { "200 became 403" } else { "145" }),
                    "{often}: {told}"
                );
            }
            // Somebody else's update is not this one, and to have looked at one night is not to have looked at the next.
            assert!(seen(&kept.0, &kept.read().open(), "php", 1.0).is_err());
            let what = if often > 3 { "nginx".to_string() } else { listed(&thieves) };
            seen(&kept.0, &kept.read().open(), &what, 1.0).unwrap();
            let nights = kept.read();
            assert_eq!(nights.exit(&nights.open()), 0, "{often}: {}", text(&nights, &[]));
            let mut again = first.clone();
            again["night"] = json!(first["night"].as_f64().unwrap() + 9.0 * 86400.0);
            for q in again["asked"].as_array_mut().unwrap() {
                q["at"] = json!(q["at"].as_f64().unwrap() + 9.0 * 86400.0);
            }
            kept.night(&again);
            kept.night(&night(first["night"].as_f64().unwrap() + 10.0 * 86400.0, (9000, 9100), &[NGINX], "put in"));
            assert!(text(&kept.read(), &[]).starts_with("STILL OPEN."), "{often}");
        }
    }

    fn listed(numbers: &[u64]) -> String {
        numbers.iter().map(u64::to_string).collect::<Vec<_>>().join(",")
    }

    /// Whoever types another command at three in the morning ends the audit there, and so does a full pool.
    #[tokio::test]
    async fn what_was_seen_before_an_audit_broke_off_is_open() {
        const GONE: &str = "it gave way to somebody who wanted something else of this gate";
        // Of these updates each has its pages, and php has the thief.
        let pages = |name: &str| match name {
            "nginx" => vec![100, 110, 120, 130, 140, 150],
            "php" => vec![145],
            _ => vec![],
        };
        let mut ends = BTreeMap::new();
        for names in [
            &["php"][..],
            &["nginx"],
            &["nginx", "php"],
            &["php", "nginx"],
            &["nginx", "curl", "php"],
            &["curl", "nginx", "php"],
            &["php", "curl"],
        ] {
            for stop in 1.. {
                let plan = of(None, names);
                let (mut tries, mut shown) = (0, BTreeSet::new());
                let (mut n, _) = against(&plan, |ask| {
                    tries += 1;
                    if tries == stop {
                        return json!({"error": GONE});
                    }
                    let (with, without) = (ask["with"].to_string(), format!(",{},", ask["attack"].as_str().unwrap()));
                    let mut groups = Vec::new();
                    for name in names.iter().filter(|name| with.contains(&format!("/{name}.deb"))) {
                        let left = pages(name).into_iter().filter(|no| !without.contains(&format!(",{no},")));
                        let left: Vec<u64> = left.collect();
                        if !left.is_empty() {
                            groups.push(
                                json!({"what": format!("GET /{name}"), "count": left.len(), "status": [200, 403],
                                "expected": false, "requests": left}),
                            );
                            shown.insert(format!("{name} 7.18"));
                        }
                    }
                    let mut r = report(groups);
                    (r["replayed_from"], r["replayed_until"]) = (json!(0), json!(270));
                    r["attack"] = json!({"became": [], "unsure": []});
                    r
                })
                .await;
                (n["night"], n["asked"]) = (json!(100.0), json!([]));
                let off = tries >= stop;
                if off {
                    let of = |p: &Value| format!("{} {} {} {}", p["updates"], p["verdict"], p["roots"], p["why"]);
                    ends.insert(names.join(" "), list(&n["parts"]).map(of).collect::<Vec<_>>());
                }
                assert_eq!(n["verdict"] == "not known", off, "{names:?} at {stop}: {n}");
                let mut clean = night(200.0, (240, 510), &names.iter().map(|_| NGINX).collect::<Vec<_>>(), "put in");
                clean["put_in"] = json!("uchron patch shop --from now --with 'u.sh' --swap -- 'sh u.sh'");
                clean["parts"] = json!([{"updates": clean["updates"], "verdict": "put in", "put_in": clean["put_in"]}]);
                let one = Nights::default().and(n.clone());
                let two = Nights::default().and(n).and(clean);
                let (first, second) = (text(&one, &[]), text(&two, &[]));
                assert_eq!(one.exit(&one.open()), if off { 1 } else { 3 });
                assert_eq!(
                    first.contains("GET /") || first.contains("145"),
                    !shown.is_empty(),
                    "{names:?} at {stop}: {first}"
                );
                let open = two.open();
                for update in &shown {
                    let named = open.broke.iter().any(|b| b.update == *update)
                        || open.roots.iter().any(|r| r.no == 145 && r.updates.contains(update));
                    assert!(named, "{names:?} at {stop} lost {update}: {second}");
                }
                assert_eq!(two.exit(&open) == 3, !shown.is_empty(), "{names:?} at {stop}: {second}");
                assert_eq!(second.contains("PUT THEM IN"), shown.is_empty(), "{names:?} at {stop}: {second}");
                assert_eq!(
                    withheld(two.all.last().unwrap(), &open).to_string().contains("--from now"),
                    shown.is_empty()
                );
                if !off {
                    assert!(stop > 2, "{names:?}");
                    break;
                }
            }
        }
        // At the last moment before all is known, each stands there once, with what was found of it by itself.
        let off = |names: &str| format!("[{names}] \"not known\" [] {GONE:?}");
        let (nginx, php) = ("[\"nginx 7.18\"] \"breaks\" [] null", "[\"php 7.18\"] \"look\" [145] null");
        assert_eq!(ends["php nginx"], [php.to_string(), off("\"nginx 7.18\"")]);
        assert_eq!(ends["nginx php"], [nginx.to_string(), off("\"php 7.18\"")]);
        let curl = "[\"curl 7.18\"] \"put in\" [] null";
        assert_eq!(ends["curl nginx php"], [nginx.to_string(), curl.to_string(), off("\"php 7.18\"")]);
        // All but nginx began with that one, and it was not found out any more whose doing it was.
        let both = "[\"curl 7.18\",\"php 7.18\"] \"look\" [145] null";
        assert_eq!(ends["nginx curl php"], [nginx, both]);
    }

    /// What a night finds of a hole that somebody used five times, beside what else there is.
    fn five(at: f64, first: u64, others: Value) -> Value {
        let mut n = night(at, (first, first + 100), &[NGINX, PHP], "breaks");
        let group = json!([{"what": "POST /old.php", "count": 5, "status": [200, 403],
            "requests": (first + 40..first + 45).collect::<Vec<_>>()}]);
        n["parts"] =
            json!([{"updates": [NGINX], "verdict": "breaks", "groups": group, "earliest": first + 40}, others]);
        n
    }

    #[tokio::test]
    async fn no_command_is_given_beside_an_update_that_is_open() {
        // The night in which it is found: nginx has the thief, and php changes nothing.
        let (mut n, _) = against(&of(None, &["nginx", "php"]), |ask| {
            let without = format!(",{},", ask["attack"].as_str().unwrap());
            let left: Vec<u64> = (141..146).filter(|no| !without.contains(&format!(",{no},"))).collect();
            let theirs = ask["with"].to_string().contains("/nginx.deb") && !left.is_empty();
            let mut r = report(if theirs { vec![group(&left, (200, 403))] } else { vec![] });
            (r["replayed_from"], r["replayed_until"]) = (json!(0), json!(270));
            r["attack"] = json!({"became": [], "unsure": []});
            r
        })
        .await;
        (n["night"], n["asked"]) = (json!(100.0), json!([]));
        assert!(n["put_in"].as_str().unwrap().contains("--from now"));
        let one = Nights::default().and(n);
        let told = text(&one, &[]);
        assert!(!told.contains("--swap") && told.contains("uchron seen shop nginx\n"), "{told}");
        assert!(!withheld(one.all.last().unwrap(), &one.open()).to_string().contains("--swap"));
        // One request is accused with php, and there is a line that leaves out only that.
        let line = "uchron patch shop --from pnt_50 --attack 70 --with 'php.deb' --swap -- 'sh u.sh'";
        let look = json!({"updates": [PHP], "verdict": "look", "roots": [70], "put_in": null, "if_no": line});
        let mut n = five(200.0, 50, look);
        (n["roots"], n["put_in"], n["without"]) = (json!([70]), json!(line), json!([NGINX]));
        n["asked"] = json!([{"no": 70, "at": 70.0, "method": "POST", "target": "/php.php"}]);
        let kept = Kept::new("beside");
        kept.night(&n);
        assert!(!withheld(&n, &kept.read().open()).to_string().contains("--swap"));
        kept.night(&night(300.0, (150, 300), &[NGINX, PHP], "put in"));
        let told = text(&kept.read(), &[50]);
        assert!(!told.contains("--swap") && told.contains("POST /php.php") && told.contains(NGINX), "{told}");
        // Once somebody has looked at the five, it is there.
        seen(&kept.0, &kept.read().open(), "nginx", 1.0).unwrap();
        assert!(text(&kept.read(), &[50]).contains(line));
    }

    #[test]
    fn who_has_looked_gets_the_command_for_the_other_updates() {
        let kept = Kept::new("ready");
        let line = "uchron patch shop --from now --with 'php.deb' --swap -- 'sh u.sh'";
        let mut n = five(200.0, 100, json!({"updates": [PHP], "verdict": "put in"}));
        (n["put_in"], n["without"]) = (json!(line), json!([NGINX]));
        kept.night(&n);
        let nights = kept.read();
        assert_eq!(nights.ready(&nights.open()), None, "nobody has looked");
        seen(&kept.0, &nights.open(), "nginx", 1.0).unwrap();
        let nights = kept.read();
        let told = nights.ready(&nights.open()).unwrap();
        assert!(told.contains(line) && told.contains(&format!("leaves out {NGINX}")), "{told}");
        // The files are gone, or the line leaves out somebody of whom it was said that they may.
        let with = |k: &str, v: Value| {
            let mut n = n.clone();
            n[k] = v;
            kept.night(&n);
            let nights = kept.read();
            nights.ready(&nights.open())
        };
        assert_eq!(with("files", json!(["/nowhere.deb"])), None);
        assert_eq!(with("put_in", json!("uchron patch shop --from pnt_50 --attack 70 --swap -- 'x'")), None);
        assert!(with("files", json!([])).is_some());
        // Somebody has put it in since, or something else was swapped in: then the line has done its work, or is out of date.
        // A swap from before the night is in what it tells.
        kept.swap(7, ("shop", "shop-candidate-7"), (50, 90), &[], "");
        assert!(with("runs", json!([8, 9])).is_some(), "that was before the night");
        kept.swap(10, ("shop-candidate-7", "shop-candidate-10"), (50, 130), &[], "");
        assert_eq!(with("runs", json!([8, 9])), None, "it is in there already");
    }

    #[test]
    fn who_comes_after_somebody_has_looked_is_told() {
        let kept = Kept::new("after-seen");
        let mut heard = Vec::new();
        for day in 1..5 {
            let at = f64::from(day) * 86400.0;
            kept.night(&five(at, u64::from(day as u32) * 100, json!({"updates": [PHP], "verdict": "put in"})));
            let nights = kept.read();
            let news = nights.news(&kept.0, &nights.open(), at);
            heard.push(news.is_some());
            if let Some(news) = news {
                told_of(&kept.0, &news).unwrap();
            }
            if day == 1 {
                seen(&kept.0, &nights.open(), "nginx", at + 1.0).unwrap();
            }
        }
        assert_eq!(heard, [true, true, false, false]);
    }

    #[test]
    fn a_journal_that_began_anew_closes_no_update() {
        let found = five(200.0, 50, json!({"updates": [PHP], "verdict": "put in"}));
        let mut anew = night(300.0, (0, 30), &[NGINX, PHP], "put in");
        anew["since"] = json!(250.0);
        let nights = Nights::default().and(found.clone()).and(anew.clone());
        assert_eq!(nights.exit(&nights.open()), 3, "{}", text(&nights, &[]));
        // The same numbers, from a point that is older than what was found, are the same requests.
        anew["since"] = json!(150.0);
        let nights = Nights::default().and(found).and(anew);
        assert_eq!(nights.exit(&nights.open()), 0, "{}", text(&nights, &[]));
    }

    #[test]
    fn what_was_in_no_audit_is_named_whatever_the_nights_before_it_were() {
        let fine = |at: f64, since| night(at, since, &[NGINX], "put in");
        let blind = |at: f64| json!({"night": at, "verdict": "not known", "why": "the pool is full"});
        let quiet = |at: f64, next: u64| {
            let mut n = night(at, (0, 0), &[], "nothing");
            (n["first"], n["until"], n["next"]) = (Value::Null, Value::Null, json!(next));
            n
        };
        let gap = |all: Vec<Value>| all.into_iter().fold(Nights::default(), Nights::and).gap();
        assert_eq!(gap(vec![fine(1.0, (50, 100))]), None);
        assert_eq!(gap(vec![fine(1.0, (50, 100)), fine(2.0, (90, 200))]), None);
        assert_eq!(gap(vec![fine(1.0, (50, 100)), fine(2.0, (120, 200))]), Some((Some(100), 120)));
        assert_eq!(gap(vec![fine(1.0, (50, 100)), blind(2.0), fine(3.0, (150, 300))]), Some((Some(100), 150)));
        assert_eq!(gap(vec![blind(1.0), fine(2.0, (150, 300))]), Some((None, 150)), "no night before could tell");
        assert_eq!(gap(vec![blind(1.0), fine(2.0, (0, 300))]), None, "there is nothing before it");
        assert_eq!(gap(vec![quiet(1.0, 100), blind(2.0), fine(3.0, (150, 300))]), Some((Some(100), 150)));
        assert_eq!(gap(vec![quiet(1.0, 100), fine(2.0, (90, 300))]), None);
        assert_eq!(gap(vec![quiet(1.0, 100), quiet(2.0, 200)]), None);
        assert_eq!(gap(vec![fine(1.0, (50, 100)), blind(2.0), quiet(3.0, 300)]), Some((Some(100), 300)));
        assert_eq!(gap(vec![blind(1.0), quiet(2.0, 300)]), Some((None, 300)));
        assert_eq!(gap(vec![fine(1.0, (50, 100)), blind(2.0)]), None, "this one has a reason of its own");
        // It is told, and once.
        let day = 86400.0;
        let all = vec![blind(day), fine(2.0 * day, (150, 300)), fine(3.0 * day, (250, 400))];
        assert_eq!(told_of_each("gaps", all.clone()), [true, true, false]);
        let nights = all.into_iter().take(2).fold(Nights::default(), Nights::and);
        assert!(text(&nights, &[]).contains("requests before 150 were in no audit"), "{}", text(&nights, &[]));
    }

    #[test]
    fn a_swap_does_not_close_a_request_of_which_its_report_says_that_it_tells_nothing() {
        let kept = Kept::new("silent");
        kept.night(&look(200.0, (50, 200), &[NGINX], &[70, 90]));
        kept.swap(7, ("shop", "shop-candidate-7"), (50, 210), &[70, 90], "");
        assert!(kept.open().is_empty());
        let file = kept.0.join("reports/run-7.json");
        let mut r: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        r["attack"]["silent"] = json!([90]);
        fs::write(&file, serde_json::to_vec_pretty(&r).unwrap()).unwrap();
        assert_eq!(kept.open(), [90]);
    }

    #[test]
    fn a_night_that_could_not_tell_ends_with_1_whatever_is_open() {
        let blind = json!({"night": 300.0, "verdict": "not known", "why": "no gate answers"});
        let nights = Nights { machine: "shop".into(), ..Default::default() }
            .and(look(200.0, (50, 200), &[NGINX], &[70]))
            .and(blind);
        assert_eq!(nights.exit(&nights.open()), 1);
        let told = text(&nights, &[50]);
        assert!(told.starts_with("STILL OPEN.") && told.contains("NOT KNOWN: no gate answers"), "{told}");
    }

    /// Whether each of these nights in a row is told, when every telling arrives.
    fn told_of_each(name: &str, all: Vec<Value>) -> Vec<bool> {
        let kept = Kept::new(name);
        let mut heard = Vec::new();
        for n in all {
            let now = n["night"].as_f64().unwrap();
            kept.night(&n);
            let nights = kept.read();
            let news = nights.news(&kept.0, &nights.open(), now);
            heard.push(news.is_some());
            if let Some(news) = news {
                told_of(&kept.0, &news).unwrap();
            }
        }
        heard
    }

    #[test]
    fn somebody_hears_of_what_is_new_and_of_nothing_else() {
        let day = 86400.0;
        let n =
            |d: u64, updates: &[&str], verdict: &str| night(d as f64 * day, (d * 100, d * 100 + 100), updates, verdict);
        let with = |mut n: Value, k: &str, v: Value| {
            n[k] = v;
            n
        };
        let blind = |d: u64, why: &str| json!({"night": d as f64 * day, "verdict": "not known", "why": why});
        let two = |d: u64, more: Value| {
            let nginx = json!({"updates": [NGINX], "verdict": "breaks", "groups": [{"what": "GET /map", "status": [200, 404], "requests": [d * 100 + 1]}]});
            with(n(d, &[NGINX, PHP], "breaks"), "parts", json!([nginx, more]))
        };
        let fine = json!({"updates": [PHP], "verdict": "put in"});
        let accused =
            json!({"updates": [PHP], "verdict": "look", "roots": [250], "look_at": {"requests": [250], "run": 3}});
        let stories = [
            ("quiet", vec![n(1, &[], "nothing"), n(2, &[], "nothing"), n(3, &[], "nothing")], vec![true, false, false]),
            (
                "put-in",
                vec![
                    n(1, &[], "nothing"),
                    n(2, &[NGINX], "put in"),
                    n(3, &[NGINX], "put in"),
                    n(4, &[NGINX, PHP], "put in"),
                ],
                vec![true, true, false, true],
            ),
            ("went-in", vec![n(1, &[NGINX], "put in"), n(2, &[], "nothing")], vec![true, true]),
            ("verdict", vec![n(1, &[NGINX], "put in"), n(2, &[NGINX], "changes")], vec![true, true]),
            (
                "behind",
                vec![two(1, fine.clone()), two(2, accused.clone()), two(3, fine.clone())],
                vec![true, true, true],
            ),
            ("same-breaks", vec![two(1, fine.clone()), two(2, fine.clone())], vec![true, false]),
            (
                "page",
                vec![
                    two(1, fine.clone()),
                    with(two(2, fine), "groups", json!([{"what": "GET /cart", "status": [200, 500]}])),
                ],
                vec![true, true],
            ),
            (
                "blind",
                vec![
                    blind(1, "the pool is full: 12 GiB"),
                    blind(2, "the pool is full: 13 GiB"),
                    blind(3, "the archives changed. Whoever broke in could have done that"),
                    n(4, &[NGINX], "put in"),
                    blind(5, "the pool is full: 9 GiB"),
                ],
                vec![true, false, true, true, true],
            ),
            (
                "held",
                vec![
                    n(1, &[], "nothing"),
                    with(n(2, &[], "left out"), "open", json!(["nginx: held"])),
                    with(n(3, &[], "left out"), "open", json!(["nginx: held"])),
                ],
                vec![true, true, false],
            ),
            (
                "silence",
                vec![
                    n(1, &[NGINX], "put in"),
                    with(n(2, &[NGINX], "put in"), "unanswered", json!([212])),
                    with(n(3, &[NGINX], "put in"), "unanswered", json!([212])),
                    with(n(4, &[NGINX], "put in"), "not_replayed", json!([377])),
                ],
                vec![true, true, false, true],
            ),
            ("gap", vec![n(1, &[NGINX], "put in"), n(4, &[NGINX], "put in")], vec![true, true]),
            ("weekly", (1..=16).map(|d| n(d, &[], "nothing")).collect(), (1..=16).map(|d| d % 7 == 1).collect()),
        ];
        for (name, nights, told) in stories {
            assert_eq!(told_of_each(name, nights), told, "{name}");
        }
        // One thief, then a second through the same page, then nothing.
        let thieves = vec![
            look(day, (100, 200), &[NGINX], &[150]),
            look(2.0 * day, (100, 300), &[NGINX], &[150]),
            look(3.0 * day, (200, 400), &[NGINX], &[350]),
            n(4, &[NGINX], "put in"),
        ];
        assert_eq!(told_of_each("thieves", thieves), [true, false, true, true]);
    }

    #[test]
    fn an_undo_is_news_and_so_is_what_was_not_heard() {
        let kept = Kept::new("undone");
        let hear = |at: f64, arrives: bool| {
            kept.night(&night(at, (150, 300), &[], "nothing"));
            let nights = kept.read();
            let news = nights.news(&kept.0, &nights.open(), at);
            if let (Some(news), true) = (&news, arrives) {
                told_of(&kept.0, news).unwrap();
            }
            news.is_some()
        };
        kept.night(&look(200.0, (50, 200), &[NGINX], &[70]));
        kept.swap(7, ("shop", "shop-candidate-7"), (50, 210), &[70], "");
        assert_eq!([hear(300.0, false), hear(301.0, true), hear(302.0, true)], [true, true, false]);
        kept.answers("shop");
        assert_eq!([hear(303.0, true), hear(304.0, true)], [true, false]);
        // What was told last is not to be read, at whatever letter it breaks off, or is from a time to come.
        let whole = fs::read(kept.0.join(TOLD)).unwrap();
        for end in 0..whole.len() {
            fs::write(kept.0.join(TOLD), &whole[..end]).unwrap();
            let nights = kept.read();
            assert!(nights.news(&kept.0, &nights.open(), 305.0).is_some(), "at letter {end}");
        }
        fs::write(kept.0.join(TOLD), &whole).unwrap();
        let nights = kept.read();
        assert!(nights.news(&kept.0, &nights.open(), 305.0).is_none());
        assert!(nights.news(&kept.0, &nights.open(), 200.0).is_some());
    }

    #[test]
    fn no_damaged_file_takes_what_is_open_away_without_a_word() {
        let kept = Kept::new("damaged");
        let file = kept.night(&look(200.0, (50, 200), &[NGINX], &[70, 90]));
        kept.night(&night(300.0, (150, 300), &[NGINX], "put in"));
        let whole = fs::read(&file).unwrap();
        for end in 0..whole.len() {
            fs::write(&file, &whole[..end]).unwrap();
            let nights = kept.read();
            let (open, told) = (nights.open(), text(&nights, &[50]));
            assert!(told.starts_with("NOT TO BE READ") && told.contains("audits/200"), "at letter {end}: {told}");
            assert!(!told.contains("PUT THEM IN") && nights.exit(&open) == 3, "at letter {end}: {told}");
        }
        fs::write(&file, &whole).unwrap();
        seen(&kept.0, &kept.read().open(), "70", 1.0).unwrap();
        let line = fs::read(kept.0.join(SEEN)).unwrap();
        for end in 0..line.len() {
            fs::write(kept.0.join(SEEN), &line[..end]).unwrap();
            let open = kept.open();
            // The last letter only ends the line.
            assert!(open == [70, 90] || end + 1 == line.len() && open == [90], "at letter {end}: {open:?}");
            seen(&kept.0, &kept.read().open(), "90", 1.0).unwrap();
            assert!(!kept.open().contains(&90), "a line that broke off at {end} took the next one along");
        }
    }

    #[test]
    fn a_second_audit_of_the_same_night_does_not_begin() {
        let kept = Kept::new("alone");
        let one = alone(&kept.0).unwrap();
        assert!(alone(&kept.0).unwrap_err().to_string().contains("still runs"));
        drop(one);
        alone(&kept.0).unwrap();
    }

    #[tokio::test]
    async fn it_is_told_when_the_command_took_it() {
        let kept = Kept::new("tell");
        let file = kept.0.join("mail").display().to_string();
        tell(&format!("cat >'{file}'"), "two\nlines").await.unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "two\nlines\n");
        tell("true", &"long ".repeat(100_000)).await.unwrap();
        assert!(tell("cat >/dev/null; exit 4", "x").await.unwrap_err().to_string().contains('4'));
        assert!(tell("no-such-command-here", "x").await.is_err());
    }

    #[tokio::test]
    async fn who_took_it_may_leave_somebody_behind_who_carries_it_on_and_who_did_not_may_not() {
        let kept = Kept::new("courier");
        for (ends, arrives) in [("exit 0", true), ("exit 4", false)] {
            let file = kept.0.join(ends);
            let mail = format!("letter=$(cat); (sleep 0.3; echo \"$letter\" >'{}') & {ends}", file.display());
            assert_eq!(tell(&mail, "STILL OPEN").await.is_ok(), arrives);
            tokio::time::sleep(Duration::from_secs(1)).await;
            assert_eq!(file.exists(), arrives, "{ends}");
        }
    }

    #[tokio::test]
    async fn who_does_not_take_it_in_time_was_not_told() {
        let began = std::time::Instant::now();
        assert!(
            tell_within(Duration::from_secs(1), "sleep 300 & wait", "x")
                .await
                .unwrap_err()
                .to_string()
                .contains("longer")
        );
        assert!(began.elapsed() < Duration::from_secs(30));
    }

    /// Nights at three, one after the other, of a shop that ten people an hour come to. `thieves` came through a hole that
    /// the update closes, and what somebody did at `by_hand` did not come through the gate.
    async fn lived(kept: &Kept, nights: u32, thieves: &[u64], by_hand: Option<u64>) -> Vec<Nights> {
        let plan = Plan {
            every: points::span("1h").ok(),
            all: points::span("1d").unwrap(),
            daily: points::span("14d").unwrap(),
        };
        let (mut there, mut all) = (Vec::<Point>::new(), Vec::new());
        for hour in 0..24 * nights + 4 {
            let (now, next) = (f64::from(hour) * HOUR, u64::from(hour) * 10);
            there.push(Point { id: format!("pnt_{next}"), next, at: now, own: true, ..Default::default() });
            let gone: Vec<String> = points::outlived(&there, now, &plan).iter().map(|p| p.id.clone()).collect();
            there.retain(|p| !gone.contains(&p.id));
            if hour % 24 != 3 || hour < 24 {
                continue;
            }
            let list = there.iter().map(|p| json!({"point": p.id, "at": p.at, "next": p.next, "here": true}));
            let from = audit::start(&json!({"points": list.collect::<Vec<_>>()}), now).unwrap();
            let first = there.iter().find(|p| p.id == from).unwrap().next;
            let mut plan = of(None, &["nginx"]);
            plan.ask["from"] = json!(from);
            let (mut n, _) = against(&plan, |ask| {
                let without = ask["attack"].as_str().unwrap().to_string();
                let without: Vec<u64> = without.split(',').filter_map(|no| no.parse().ok()).collect();
                let changed: Vec<Value> = thieves
                    .iter()
                    .filter(|no| (first..next).contains(no) && !without.contains(no))
                    .map(|no| group(&[*no], (200, 403)))
                    .collect();
                let mut r = report(changed);
                (r["point"], r["replayed_from"], r["replayed_until"]) = (json!(from), json!(first), json!(next));
                r["attack"] = json!({"became": [], "unsure": []});
                r["control"]["changed"] = json!(u8::from(by_hand.is_some_and(|no| (first..next).contains(&no))));
                r
            })
            .await;
            let at = |no: &Value| json!({"no": no, "at": no.as_f64().unwrap() * 360.0, "method": "POST", "target": "/old.php"});
            n["asked"] = list_of(&n["roots"]).iter().map(at).collect();
            (n["night"], n["files"]) = (json!(now), json!([]));
            kept.night(&n);
            all.push(kept.read());
        }
        all
    }

    fn list_of(v: &Value) -> Vec<Value> {
        list(v).cloned().collect()
    }

    #[tokio::test]
    async fn a_break_in_that_one_night_told_of_is_not_forgotten_by_the_next() {
        let kept = Kept::new("forgotten");
        let nights = lived(&kept, 5, &[145], None).await; // at half past two in the afternoon of the first day
        let last = nights.last().unwrap();
        assert!(last.all.last().unwrap()["first"].as_u64() > Some(145), "the last night starts behind it");
        assert_eq!(last.all.last().unwrap()["verdict"], "put in", "and by itself has nothing to say of it");
        for n in &nights {
            assert_eq!(n.exit(&n.open()), 3);
            assert!(text(n, &[]).starts_with("STILL OPEN."));
        }
    }

    #[tokio::test]
    async fn what_somebody_did_by_hand_blinds_no_more_nights_than_it_must() {
        let kept = Kept::new("by-hand");
        let nights = lived(&kept, 6, &[], Some(145)).await;
        let could: Vec<bool> = nights.iter().map(|n| told(n.all.last().unwrap())).collect();
        assert_eq!(could.iter().position(|c| *c), Some(1), "{could:?}");
        assert!(could[1..].iter().all(|c| *c), "{could:?}");
        // On the second day it is another matter: a night before could tell, and one now starts behind what was in none.
        let kept = Kept::new("by-hand-later");
        let nights = lived(&kept, 6, &[], Some(385)).await;
        let could: Vec<bool> = nights.iter().map(|n| told(n.all.last().unwrap())).collect();
        assert_eq!(could, [true, false, true, true, true, true]);
        assert!(nights[1].exit(&nights[1].open()) == 1 && text(&nights[1], &[]).contains("NOT KNOWN"));
        let told = text(&nights[2], &[]);
        assert!(told.contains("requests 270 to 479 were in no audit"), "{told}");
    }
}
