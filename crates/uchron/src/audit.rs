//! `uchron audit`: what would have been otherwise, had the updates been in since then.
//!
//! It is a row of rehearsals and nothing else: every one is a `uchron patch` without a swap, and gives way to whoever wants
//! something else of the gate. The first puts all updates in. When an answer comes out otherwise, the question is what that
//! began with: the first such request is taken away, and if everything else is then as it was, all of it followed from
//! that one. A twin whose services were only started again tells what is not the updates' doing.
//!
//! It is about answers. Uchron cannot tell a thief from the only one who uses a page, and what shows in no answer is not
//! seen here, so it never says that a hole was used, or that it was not.

use crate::{
    Res, gate,
    judge::numbers,
    points::{self, day, shown},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

/// What puts the updates in. It ends with STILL_OLD when somebody goes on running the old code.
pub const SCRIPT: &str = include_str!("uchron-update.sh");
pub const SCRIPT_NAME: &str = "uchron-update.sh";
const STILL_OLD: i64 = 75;
/// Behind this it names who runs old code that is only gone when the machine itself starts again.
const UNTIL: &str = "until the machine starts again, the old code is still run by: ";
/// How the script begins what it has to say.
const SAYS: &str = "uchron-update: ";
/// With how many requests taken away an audit is content. What has more beginnings than that is a page that changed.
const BEGINNINGS: usize = 3;
/// How many kinds of changed answers, and how many packages, are named.
const NAMED: usize = 5;
/// How many requests that never got an answer are named in the text.
const UNANSWERED: usize = 20;
/// After how many rehearsals no further one begins to tell apart which update it is.
const ENOUGH: usize = 24;

/// One that is only just a day old goes within a second, unless it is the first of its day, and a command that begins with it
/// would be of no use.
const GOES: f64 = 5.0;

/// The files that go in together: every package made of the same source.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Update {
    pub name: String,
    pub files: Vec<PathBuf>,
    /// Why a rehearsal says little about it, when it does.
    pub note: Option<String>,
}

/// What is to go in, and what is not, as whoever filled the folder told it.
#[derive(Debug, Default)]
pub struct Updates {
    pub all: Vec<Update>,
    /// What was missing as well and is not in the folder, with why, and whether the machine is or may be open for the
    /// want of it.
    pub left_out: Vec<(String, bool)>,
    /// Of when the list is that they were counted by.
    pub listed: Option<String>,
    /// Which archives they come from, and since when at least the machine asks those.
    pub from: Option<String>,
}

pub struct Plan {
    /// Where to start and how to judge, as `uchron patch` sends it.
    pub ask: Value,
    /// Starts the services again, on a machine whose services systemd does not know.
    pub restart: Option<String>,
    pub updates: Updates,
    /// Where the script is that puts them in.
    pub script: PathBuf,
    /// `uchron patch shop --data …`, for whoever puts them in.
    pub patch: String,
}

/// The updates in a folder. `uchron updates` leaves word in updates.json which files belong together, and what stays out.
/// Otherwise those of the same version do, for packages made of one source share it.
pub fn updates(folder: &Path, now: f64) -> Res<Updates> {
    let entries = std::fs::read_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let mut files = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == "deb") {
            let path = std::fs::canonicalize(path)?;
            if path.to_str().is_none_or(|p| p.contains(char::is_control)) {
                return Err(format!("{path:?} has a name that no command can be told").into());
            }
            files.push(path);
        }
    }
    files.sort();
    let told: Value = match std::fs::read(folder.join("updates.json")) {
        Ok(text) => serde_json::from_slice(&text).map_err(|e| format!("updates.json: {e}"))?,
        Err(_) if files.is_empty() => return Err(format!("there is no .deb in {}", folder.display()).into()),
        Err(_) => Value::Null,
    };
    let word = |v: &Value| v.as_str().unwrap_or("?").to_string();
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let listed = told["listed"].as_str().and_then(|at| at.parse::<jiff::Timestamp>().ok());
    if !told.is_null() && (listed.is_none() || !told["updates"].is_array()) {
        return Err("updates.json is not whole: it has to say what is missing, and of when the list is".into());
    }
    let mut found = Updates { listed: told["listed"].as_str().map(String::from), ..Default::default() };
    if let Some(at) = listed.map(|at| at.as_second()).filter(|at| (now as i64) - at > crate::updates::STALE) {
        let why = "it is not known what came out since";
        found.left_out.push((format!("the list is of {}: {why}", shown(at as f64)), true));
    }
    for s in list(&told["skipped"]) {
        found.left_out.push((format!("{}: {}", word(&s["source"]), word(&s["why"])), s["open"] != false));
    }
    let from: Vec<String> = list(&told["from"]).iter().map(word).collect();
    if !from.is_empty() {
        found.from =
            Some(format!("{}, as the machine does since {} or longer", from.join(", "), word(&told["from_since"])));
    }
    let mut taken = BTreeSet::new();
    for u in list(&told["updates"]) {
        let source = word(&u["source"]);
        let mut mine = Vec::new();
        for name in list(&u["files"]).iter().map(|f| word(&f["name"])) {
            // Two sources may need the same new package, and then it is a file of both.
            let file = files.iter().find(|f| f.file_name().is_some_and(|n| n == name.as_str()));
            mine.push(
                file.ok_or_else(|| format!("updates.json names {name} of {source}, and it is not there"))?.clone(),
            );
        }
        taken.extend(mine.iter().cloned());
        let notices: Vec<String> = list(&u["advisories"]).iter().map(word).collect();
        let notices = if notices.is_empty() { String::new() } else { format!(" ({})", some(&notices)) };
        let name = format!("{source} {} -> {}{notices}", word(&u["from"]), word(&u["to"]));
        found.all.push(Update { name, files: mine, note: u["note"].as_str().map(String::from) });
    }
    files.retain(|f| !taken.contains(f));
    let mut versions: Vec<(String, Vec<String>, Vec<PathBuf>)> = Vec::new();
    for file in files {
        let (package, version) = named(file.file_stem().and_then(|n| n.to_str()).unwrap_or("?"));
        match versions.iter_mut().find(|(v, ..)| *v == version) {
            Some((_, packages, of)) => (packages.push(package), of.push(file)).0,
            None => versions.push((version, vec![package], vec![file])),
        }
    }
    found.all.extend(versions.into_iter().map(|(version, packages, files)| Update {
        name: format!("{} {version}", some(&packages)).trim_end().to_string(),
        files,
        note: None,
    }));
    Ok(found)
}

/// The package and the version in `nginx_1.24.0-2ubuntu7.18_amd64`.
fn named(stem: &str) -> (String, String) {
    match stem.split('_').collect::<Vec<_>>()[..] {
        [package, version, ..] => (package.to_string(), version.replace("%3a", ":")),
        _ => (stem.to_string(), String::new()),
    }
}

/// The point to start from when nobody names one: the newest that is a day old, or else the oldest there is.
pub fn start(points: &Value, now: f64) -> Res<String> {
    let all: Vec<&Value> = points["points"].as_array().into_iter().flatten().filter(|p| p["here"] == true).collect();
    let old = all.iter().rev().find(|p| p["at"].as_f64().is_some_and(|at| at <= now - day() - GOES));
    let point = old.or(all.first()).and_then(|p| p["point"].as_str());
    Ok(point.ok_or("there is no point to start from: uchron watch takes one every hour in which somebody came")?.into())
}

pub fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

impl Plan {
    fn command(&self, again: Option<&str>) -> String {
        let restart = self.restart.as_ref().map(|r| format!("UCHRON_RESTART={} ", quoted(r))).unwrap_or_default();
        let again = again.map(|units| format!(" again {units}")).unwrap_or_default();
        format!("{restart}sh {SCRIPT_NAME}{}", again.trim_end())
    }

    /// Each once: what is new on the machine may be needed by two of them.
    pub fn files(&self, updates: &[Update]) -> Vec<PathBuf> {
        let files: BTreeSet<&PathBuf> = updates.iter().flat_map(|u| &u.files).collect();
        files.into_iter().chain([&self.script]).cloned().collect()
    }

    /// The command for whoever puts them in: from the point when it is about something that happened since.
    fn put_in(&self, updates: &[Update], from: &str, attack: &[u64], noes: &[u64], baseline: &Value) -> String {
        let mut line = format!("{} --from {from}", self.patch);
        if !attack.is_empty() {
            line.push_str(&format!(" --attack {}", listed(attack)));
        }
        let accept = self.ask["accept"].as_str().filter(|a| *a != "none").map(String::from);
        let accept: Vec<String> = accept.into_iter().chain((!noes.is_empty()).then(|| listed(noes))).collect();
        if !accept.is_empty() {
            line.push_str(&format!(" --accept {}", quoted(&accept.join(","))));
        }
        // What the restart alone changes stood against nothing here, and must not when it is meant.
        if let Some(baseline) = baseline.as_str() {
            line.push_str(&format!(" --baseline {}", quoted(baseline)));
        }
        for file in self.files(updates) {
            line.push_str(&format!(" --with {}", quoted(&file.display().to_string())));
        }
        format!("{line} --swap -- {}", quoted(&self.command(None)))
    }
}

fn listed(numbers: &[u64]) -> String {
    numbers.iter().map(u64::to_string).collect::<Vec<_>>().join(",")
}

/// What the script said about something, in its last words.
fn said<'a>(r: &'a Value, about: &str) -> Option<&'a str> {
    let lines = r["patch"]["said"].as_str()?.lines().rev();
    lines.filter_map(|l| l.strip_prefix(SAYS)?.strip_prefix(about)).map(str::trim).next()
}

/// What it means for the rest of the audit that a rehearsal told nothing.
#[derive(Clone, Copy, PartialEq)]
enum Mute {
    /// The gate wants none of it any more, or somebody else wanted the gate.
    Over,
    /// The packages would not go in. Fewer of them may.
    Refused,
    /// Another one would tell no more.
    Unclear,
}

/// Why a rehearsal tells nothing, when it does not.
fn mute(r: &Value) -> Option<(Mute, String)> {
    let number = |v: &Value| v.as_u64().unwrap_or(0);
    if let Some(e) = r["error"].as_str() {
        return Some((Mute::Over, e.to_string()));
    }
    let exit = &r["patch"]["exit"];
    if *exit == STILL_OLD {
        let whose = said(r, "STILL OLD: ").unwrap_or("it does not say whose");
        return Some((
            Mute::Unclear,
            format!(
                "the updates are on the disk, but the old code still runs: {whose}. What answered was not the update. Say \
                 with --restart how these are started again"
            ),
        ));
    }
    // The candidate never got that far, for a reason that has nothing to do with the updates.
    if exit.is_null() {
        return Some((Mute::Unclear, r["why"].as_str().unwrap_or("the rehearsal says nothing").to_string()));
    }
    if *exit != 0 {
        let last = r["patch"]["said"].as_str().unwrap_or("").trim().to_string();
        return Some((Mute::Refused, format!("the updates did not go in (exit {exit}): {last}")));
    }
    if number(&r["control"]["changed"]) > 0 {
        let why = r["why"].as_str().unwrap_or("?");
        return Some((Mute::Unclear, format!("the replay cannot be trusted: {why}")));
    }
    let candidate = &r["candidate"];
    (number(&candidate["replayed"]) <= number(&candidate["unknown"])).then(|| {
        (
            Mute::Unclear,
            "no request since the point has an answer to compare with. Give --from an earlier one".to_string(),
        )
    })
}

/// The groups of answers that came out otherwise: those that somebody expects, by --accept, or the others.
fn groups(r: &Value, expected: bool) -> Vec<&Value> {
    let all = r["candidate"]["groups"].as_array().into_iter().flatten();
    all.filter(|g| (g["expected"] == true) == expected).collect()
}

fn requests(groups: &[&Value]) -> BTreeSet<u64> {
    groups.iter().flat_map(|g| g["requests"].as_array().into_iter().flatten().filter_map(Value::as_u64)).collect()
}

/// The rehearsals of one audit, and what the first of them settled for all.
struct Audit<'a, F> {
    plan: &'a Plan,
    /// Puts one `uchron patch` to the gate.
    rehearse: F,
    runs: Vec<u64>,
    /// Every rehearsal starts from the point of the first, whatever comes in between.
    point: Option<String>,
    /// And ends where the first that told something did. People go on, and what they did since would stand out as the
    /// doing of whichever updates are tried last, and make each rehearsal longer than the one before.
    until: Option<u64>,
    /// The request that one began with.
    first: Option<u64>,
    /// Writes that got no answer and that a rehearsal went without.
    dropped: BTreeSet<u64>,
}

fn not_known(out: &mut Value, why: &str) {
    out["verdict"] = json!("not known");
    out["why"] = json!(why);
}

/// What came of some of the updates, and why nothing did.
struct Part {
    out: Value,
    mute: Option<Mute>,
}

fn begun(updates: &[Update]) -> Value {
    let names: Vec<&str> = updates.iter().map(|u| u.name.as_str()).collect();
    json!({"updates": names, "verdict": null, "roots": [], "put_in": null, "why": null})
}

/// Why updates that are fine by themselves are not when they go in together.
fn not_together(r: &Value) -> String {
    let against = r["against"].as_array().into_iter().flatten().chain([&r["why"]]).find_map(Value::as_str);
    let answers = r["changed"].as_u64().map(|n| format!("{} would have been otherwise", count(n, "answer")));
    against.map(String::from).or(answers).unwrap_or_else(|| "it is not known why".into())
}

impl<F: AsyncFnMut(Value) -> Res<Value>> Audit<'_, F> {
    /// One rehearsal of these updates, on a history in which the requests of `without` never came.
    async fn tried(&mut self, updates: &[Update], without: &[u64], baseline: &Value) -> Res<Value> {
        let mut ask = self.plan.ask.clone();
        ask["command"] = json!(self.plan.command(None));
        ask["with"] = json!(self.plan.files(updates));
        ask["baseline"] = baseline.clone();
        if !without.is_empty() {
            ask["attack"] = json!(listed(without));
        }
        if let Some(point) = &self.point {
            ask["from"] = json!(point);
            ask["before"] = Value::Null;
        }
        ask["until"] = json!(self.until);
        let r = (self.rehearse)(ask).await?;
        self.runs.extend(r["run"].as_u64());
        self.dropped.extend(r["left_out"].as_array().into_iter().flatten().filter_map(Value::as_u64));
        if let Some(point) = r["point"].as_str() {
            self.point.get_or_insert_with(|| point.to_string());
        }
        if self.until.is_none() && mute(&r).is_none() {
            (self.first, self.until) = (r["replayed_from"].as_u64(), r["replayed_until"].as_u64());
        }
        Ok(r)
    }

    /// What came of these updates, put in together, where the requests of `known` never came. Of what still changed, up to
    /// so many beginnings are looked for.
    async fn of(&mut self, updates: &[Update], known: &[u64], beginnings: usize) -> Res<Part> {
        let plan = self.plan;
        let mut out = begun(updates);
        let mut baseline = plan.restart.as_ref().map_or(Value::Null, |_| json!(plan.command(Some(""))));
        out["baseline"] = baseline.clone();
        let mut r = self.tried(updates, known, &baseline).await?;
        out["until_reboot"] = json!(said(&r, UNTIL));
        if said(&r, "nothing to put in").is_some() {
            out["verdict"] = json!("nothing");
            return Ok(Part { out, mute: None });
        }
        let mut dumb = mute(&r);
        let again = said(&r, "started again: ").filter(|units| *units != "by command").unwrap_or("").to_string();
        if dumb.is_none() && r["fine"] != true && baseline.is_null() && !again.is_empty() {
            baseline = json!(plan.command(Some(&again)));
            r = self.tried(updates, known, &baseline).await?;
            dumb = mute(&r);
        }
        if let Some((mute, why)) = dumb {
            not_known(&mut out, &why);
            return Ok(Part { out, mute: Some(mute) });
        }
        let candidate = &r["candidate"];
        out["point"] = r["point"].clone();
        out["since"] = r["point_at"].clone();
        out["requests"] = candidate["replayed"].clone();
        out["unanswered"] = candidate["unanswered"].clone();
        out["unknown"] = candidate["unknown"].clone();
        out["restart_alone"] = json!(r["baseline"]["as_well"].as_array().map_or(0, Vec::len));
        out["accepted"] = json!(requests(&groups(&r, true)).len());
        out["baseline"] = baseline;
        let changed = groups(&r, false);
        let all = requests(&changed);
        if all.is_empty() {
            self.settle(&mut out, updates, known, &r);
            return Ok(Part { mute: (out["verdict"] == "not known").then_some(Mute::Unclear), out });
        }
        out["changed"] = json!(all.len());
        let error = |g: &&&Value| g["status"][0].as_u64() < Some(400) && g["status"][1].as_u64() >= Some(400);
        let failed = requests(&changed.iter().filter(error).copied().collect::<Vec<_>>()).len();
        out["failed"] = json!(failed);
        out["groups"] = changed.iter().take(NAMED).map(|g| (*g).clone()).collect();
        out["more_groups"] = json!(changed.len().saturating_sub(NAMED));
        out["verdict"] = json!(if failed > 0 { "breaks" } else { "changes" });
        out["earliest"] = json!(all.first());

        // The first request is taken away, and then the first of what is still answered otherwise, until everything else is
        // as it was: then all of it began with them. Two in a row that nothing followed from are enough to see that there
        // are many beginnings, unless only one is left.
        let (mut roots, mut left, mut in_vain) = (known.to_vec(), all, 0);
        for _ in 0..beginnings {
            let Some(root) = left.pop_first().filter(|_| in_vain < 2 || left.is_empty()) else { break };
            roots.push(root);
            let r = self.tried(updates, &roots, &out["baseline"]).await?;
            if let Some((mute, why)) = mute(&r) {
                not_known(&mut out, &why);
                return Ok(Part { out, mute: Some(mute) });
            }
            let rest = requests(&groups(&r, false));
            if rest.is_empty() {
                self.settle(&mut out, updates, &roots, &r);
                break;
            }
            in_vain = if left.is_subset(&rest) { in_vain + 1 } else { 0 };
            left = rest;
        }
        Ok(Part { out, mute: None })
    }

    /// A rehearsal in which nothing changed that somebody would have to expect: without any request taken away the updates
    /// can go in, and otherwise all that they change began with those.
    fn settle(&self, out: &mut Value, updates: &[Update], roots: &[u64], r: &Value) {
        let from = if roots.is_empty() { "now" } else { self.point.as_deref().unwrap_or("now") };
        if r["fine"] == true {
            out["put_in"] = json!(self.plan.put_in(updates, from, roots, &[], &out["baseline"]));
        } else if roots.is_empty() {
            return not_known(out, r["why"].as_str().unwrap_or("the updates were refused"));
        } else {
            let noes: Vec<u64> =
                r["attack"]["unsure"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
            // Only somebody who looks can tell whether what those got is a no. Then this is the line.
            if !noes.is_empty() && r["against"].as_array().is_some_and(|all| all.len() == 1) {
                out["if_no"] = json!(self.plan.put_in(updates, from, roots, &noes, &out["baseline"]));
                out["look_at"] = json!({"requests": noes, "run": self.runs.last()});
            } else {
                out["against"] = r["against"].clone();
            }
        }
        out["verdict"] = json!(if roots.is_empty() { "put in" } else { "look" });
        out["roots"] = json!(roots);
        out["became"] = r["attack"]["became"].clone();
    }

    /// Tells which of them it is, and what that says of all. Halves that change nothing are done with, and the others are
    /// halved again. As soon as one is found all but it are tried together, for only what was rehearsed just so is
    /// recommended, and most often that is the end of it.
    async fn each(&mut self, whole: Part) -> Res<Value> {
        let (all, mut out) = (&self.plan.updates.all, whole.out);
        let (these, those) = all.split_at(all.len() / 2);
        let (mut open, mut bad, mut good) = (vec![those, these], Vec::<Value>::new(), Vec::<Value>::new());
        // What all but the bad ones came to, together, and how many of those there were then.
        let mut rest: Option<(usize, Value)> = None;
        while let Some(some) = open.pop() {
            if self.runs.len() >= ENOUGH {
                bad.push(untried(some, &out, "there were too many to look at each"));
                continue;
            }
            let part = self.of(some, &[], if some.len() == 1 { BEGINNINGS } else { 0 }).await?;
            if part.mute == Some(Mute::Over) {
                return Ok(over(out, all, part, bad.into_iter().chain(good)));
            }
            if fine(&part.out) {
                good.push(part.out);
            } else if some.len() > 1 && part.mute != Some(Mute::Unclear) {
                let (these, those) = some.split_at(some.len() / 2);
                open.extend([those, these]);
            } else {
                bad.push(part.out);
                let others = but(all, &bad);
                if !others.is_empty() && !(good.len() == 1 && open.is_empty()) && self.runs.len() < ENOUGH {
                    let part = self.of(&others, &[], BEGINNINGS).await?;
                    if part.mute == Some(Mute::Over) {
                        return Ok(over(out, all, part, bad.into_iter().chain(good)));
                    }
                    let done = fine(&part.out);
                    rest = Some((bad.len(), part.out));
                    if done {
                        break;
                    }
                }
            }
        }
        let others = but(all, &bad);
        if rest.as_ref().is_none_or(|(when, _)| *when != bad.len()) && !others.is_empty() {
            rest = match good.as_slice() {
                [one] if !bad.is_empty() => Some((bad.len(), one.clone())),
                _ => {
                    let roots: BTreeSet<u64> = good.iter().flat_map(roots_of).collect();
                    let roots: Vec<u64> = roots.into_iter().collect();
                    // Without any bad one that would be what was tried first, unless there are requests to leave out.
                    match bad.is_empty() && (roots.is_empty() || whole.mute.is_some()) {
                        true => None,
                        false => {
                            let part = self.of(&others, &roots, 0).await?;
                            if part.mute == Some(Mute::Over) {
                                return Ok(over(out, all, part, bad.into_iter().chain(good)));
                            }
                            Some((bad.len(), part.out))
                        }
                    }
                }
            };
        }
        if let Some((when, rest)) = &rest {
            let names = |bad: &[Value]| -> Vec<Value> {
                bad.iter().flat_map(|p| p["updates"].as_array().cloned().unwrap_or_default()).collect()
            };
            if fine(rest) {
                if let Err(part) = self.closes(rest, open, &mut good).await? {
                    return Ok(over(out, all, part, bad.into_iter().chain(good)));
                }
                for k in ["put_in", "roots", "became"] {
                    out[k] = rest[k].clone();
                }
                if rest["put_in"].is_string() {
                    out["without"] = json!(names(&bad));
                }
            } else if rest["if_no"].is_string() {
                (out["if_no"], out["look_at"]) = (rest["if_no"].clone(), rest["look_at"].clone());
                out["without"] = json!(names(&bad[..*when]));
            } else if *when == bad.len() && rest["updates"].as_array().is_some_and(|some| some.len() > 1) {
                out["together"] = json!(not_together(rest));
            }
        }
        // The one that somebody only has to look at may have been tried by itself, and all others are bad.
        let mut looks = bad.iter().filter(|p| p["if_no"].is_string());
        if let (Some(one), None, true, true) =
            (looks.next(), looks.next(), good.is_empty(), out["if_no"].is_null() && out["put_in"].is_null())
        {
            let theirs = |p: &&Value| p["updates"] != one["updates"];
            let without: Vec<Value> =
                bad.iter().filter(theirs).flat_map(|p| p["updates"].as_array().cloned().unwrap_or_default()).collect();
            (out["if_no"], out["look_at"], out["without"]) =
                (one["if_no"].clone(), one["look_at"].clone(), json!(without));
        }
        if whole.mute.is_none() {
            let is = |word: &str| bad.iter().any(|p| p["verdict"] == word);
            let worst = ["breaks", "changes", "not known"].into_iter().find(|w| is(w));
            // One that a few requests began, and that is held against for more than those, stays out as well.
            if worst.is_none() && is("look") {
                let mut roots: BTreeSet<u64> = roots_of(&out).collect();
                let mut became = out["became"].as_array().cloned().unwrap_or_default();
                let mut against = Vec::new();
                for p in &bad {
                    became.extend(
                        p["became"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(|b| b["no"].as_u64().is_none_or(|no| !roots.contains(&no)))
                            .cloned(),
                    );
                    roots.extend(roots_of(p));
                    let name = p["updates"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("; ");
                    against.extend(whys(p).chain(still(p)).map(|why| format!("{name}: {why}")));
                }
                (out["roots"], out["became"], out["against"]) = (json!(roots), json!(became), json!(against));
            }
            let look = (is("look") || out["put_in"].is_string()).then_some("look");
            if let Some(word) = worst.or(look) {
                out["verdict"] = json!(word);
            }
            let mute = bad.iter().find(|p| p["verdict"] == "not known");
            out["why"] = mute.map_or(Value::Null, |p| p["why"].clone());
        }
        out["parts"] = bad.into_iter().chain(good).collect();
        Ok(out)
    }

    /// All but the bad ones are fine together. When they change something that began with a few requests, it is told which
    /// of them does, and otherwise nobody needs to look at those that are still open.
    async fn closes(&mut self, rest: &Value, open: Vec<&[Update]>, good: &mut Vec<Value>) -> Res<Result<(), Part>> {
        let as_all = |some: &[Update]| {
            let mut part = rest.clone();
            part["updates"] = begun(some)["updates"].clone();
            part["put_in"] = Value::Null;
            part
        };
        if rest["verdict"] != "look" {
            good.extend(open.into_iter().filter(|some| !some.is_empty()).map(as_all));
            return Ok(Ok(()));
        }
        let mut open = open;
        while let Some(some) = open.pop() {
            let nothing_else = open.is_empty() && good.iter().all(|p| p["verdict"] != "look");
            if self.runs.len() >= ENOUGH || (nothing_else && some.len() == 1) {
                good.push(as_all(some));
                continue;
            }
            // What is all of them was tried just now.
            if some.len() == 1 || begun(some)["updates"] != rest["updates"] {
                let part = self.of(some, &[], if some.len() == 1 { BEGINNINGS } else { 0 }).await?;
                if part.mute == Some(Mute::Over) {
                    // It is one of these, and nobody knows which.
                    let left: Vec<Update> = [some].into_iter().chain(open).flatten().cloned().collect();
                    good.push(as_all(&left));
                    return Ok(Err(part));
                }
                if some.len() == 1 || fine(&part.out) {
                    good.push(part.out);
                    continue;
                }
            }
            let (these, those) = some.split_at(some.len() / 2);
            open.extend([those, these]);
        }
        Ok(Ok(()))
    }
}

/// Whether these updates can go in as they were rehearsed.
fn fine(part: &Value) -> bool {
    part["put_in"].is_string() || part["verdict"] == "nothing"
}

/// Somebody else wanted the gate, or it wants no more. That is no verdict on all, and what was found by then stays found.
fn over(mut out: Value, all: &[Update], part: Part, done: impl Iterator<Item = Value>) -> Value {
    let why = part.out["why"].as_str().unwrap_or("?").to_string();
    let mut parts: Vec<Value> = done.collect();
    // Those of it that were tried by themselves are done with.
    let mut last = part.out;
    let settled = |name: &Value| parts.iter().any(|p| p["updates"].as_array().is_some_and(|all| all.contains(name)));
    let open: Vec<Value> = last["updates"].as_array().into_iter().flatten().filter(|u| !settled(u)).cloned().collect();
    if last["groups"].is_array() && !open.is_empty() {
        last["updates"] = json!(open);
        parts.push(last);
    }
    let left = but(all, &parts);
    if !parts.is_empty() && !left.is_empty() {
        parts.push(untried(&left, &out, "it was not tried without the others"));
    }
    not_known(&mut out, &why);
    out["parts"] = json!(parts);
    out
}

/// Updates that nobody looked at by themselves. Whatever changed with all of them may be the doing of these.
fn untried(some: &[Update], whole: &Value, why: &str) -> Value {
    let mut part = begun(some);
    for k in ["changed", "failed", "groups", "more_groups", "earliest"] {
        part[k] = whole[k].clone();
    }
    not_known(&mut part, why);
    part
}

fn whys(part: &Value) -> impl Iterator<Item = &str> {
    part["against"].as_array().into_iter().flatten().filter_map(Value::as_str)
}

/// Of updates that go in once somebody has looked.
fn still(part: &Value) -> Option<&str> {
    part["if_no"].as_str().map(|_| "what it began with still gets most of what it got then. Look whether that is a no")
}

fn roots_of(part: &Value) -> impl Iterator<Item = u64> {
    part["roots"].as_array().into_iter().flatten().filter_map(Value::as_u64)
}

/// Every request that something began with, in all of it or in a part.
pub fn roots(r: &Value) -> BTreeSet<u64> {
    let parts = r["parts"].as_array().into_iter().flatten();
    [r].into_iter().chain(parts).flat_map(roots_of).collect()
}

/// All updates but those of these parts.
fn but(all: &[Update], parts: &[Value]) -> Vec<Update> {
    let of = |p: &Value, name: &str| p["updates"].as_array().is_some_and(|names| names.iter().any(|n| n == name));
    all.iter().filter(|u| !parts.iter().any(|p| of(p, &u.name))).cloned().collect()
}

/// Rehearses until it is known what came of the updates: of all of them together, and when that is not a short story, of
/// each. `rehearse` puts one `uchron patch` to the gate.
pub async fn audit(plan: &Plan, rehearse: impl AsyncFnMut(Value) -> Res<Value>) -> Res<Value> {
    let updates = &plan.updates.all;
    let mut a =
        Audit { plan, rehearse, runs: Vec::new(), point: None, until: None, first: None, dropped: BTreeSet::new() };
    let mut out = match updates.len() {
        0 => json!({"updates": [], "verdict": "nothing", "roots": [], "put_in": null}),
        1 => a.of(updates, &[], BEGINNINGS).await?.out,
        _ => {
            let whole = a.of(updates, &[], 1).await?;
            let long = matches!(whole.out["verdict"].as_str(), Some("breaks" | "changes"));
            match long || whole.mute == Some(Mute::Refused) {
                true => a.each(whole).await?,
                false => whole.out,
            }
        }
    };
    (out["runs"], out["first"], out["until"]) = (json!(a.runs), json!(a.first), json!(a.until));
    out["not_replayed"] = json!(a.dropped);
    out["from"] = json!(plan.updates.from);
    let left_out = |are: bool| -> Vec<&String> {
        plan.updates.left_out.iter().filter(|(_, open)| *open == are).map(|(what, _)| what).collect()
    };
    (out["open"], out["left_out"]) = (json!(left_out(true)), json!(left_out(false)));
    if out["verdict"] == "nothing" && !left_out(true).is_empty() {
        out["verdict"] = json!("left out");
    }
    out["listed"] = json!(plan.updates.listed);
    let little = updates.iter().filter_map(|u| Some(json!({"update": u.name, "why": u.note.as_ref()?})));
    out["little"] = little.collect();
    Ok(out)
}

/// The same from the point that [`start`] finds, of those that the gate tells when it is asked for nothing else. A rehearsal
/// keeps every point where it is, and as one ends the gate may let go of just the point that was found here. Then the next
/// is taken, once. Gives what the gate told of its points as well.
pub async fn from_start(plan: &mut Plan, mut ask: impl AsyncFnMut(Option<Value>) -> Res<Value>) -> Res<(Value, Value)> {
    let mut again = true;
    loop {
        let points = ask(None).await?;
        let from = start(&points, gate::now())?;
        plan.ask["from"] = json!(from);
        let r = audit(plan, async |one| ask(Some(one)).await).await?;
        if !(std::mem::take(&mut again) && r["why"] == points::unknown(&from)) {
            return Ok((r, points));
        }
    }
}

/// What a script that started the audit needs to know: 0 when nothing is to be looked at, 3 when something is, and 1 when
/// the audit could not tell. What is missing and not among the updates has to be looked at, whatever came of those.
pub fn exit(r: &Value) -> i32 {
    let open = r["open"].as_array().is_some_and(|all| !all.is_empty());
    match r["verdict"].as_str() {
        Some("put in" | "nothing") if !open => 0,
        Some("put in" | "look" | "changes" | "breaks" | "left out") => 3,
        _ => 1,
    }
}

fn count(n: u64, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

fn some(all: &[String]) -> String {
    let more = all.len().saturating_sub(NAMED);
    let named = all[..all.len() - more].join(", ");
    if more > 0 { format!("{named}, and {more} more") } else { named }
}

/// An audit as somebody reads it in the morning. `asked` are the requests it began with, as `uchron requests` tells them.
pub fn text(machine: &str, r: &Value, asked: &Value) -> String {
    let number = |k: &str| r[k].as_u64().unwrap_or(0);
    let names: Vec<String> =
        r["updates"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
    let these = if names.is_empty() { String::new() } else { format!(": {}", some(&names)) };
    let mut out = vec![format!("{machine}: {}{these}", count(names.len() as u64, "update"))];
    let verdict = r["verdict"].as_str().unwrap_or("?");
    if let Some(at) = r["since"].as_f64() {
        out.push(format!(
            "tried on the {} since {} ({})",
            count(number("requests"), "request"),
            shown(at),
            r["point"].as_str().unwrap_or("?")
        ));
    }
    out.push(String::new());
    let answers = count(number("changed"), "answer");
    match verdict {
        "nothing" => {
            let listed = r["listed"].as_str().and_then(|at| at.parse::<jiff::Timestamp>().ok());
            let by = listed.map(|at| format!(", by the list of {}", shown(at.as_second() as f64))).unwrap_or_default();
            out.push(format!("NOTHING TO DO. The machine has all of them already{by}."));
        }
        "left out" => out.push("LOOK AT WHAT IS LEFT OUT. There is nothing else to put in.".into()),
        // What an earlier night found is still open, and nothing goes in on top of that.
        "put in" if r["held"] == true => out.push(format!(
            "No answer in the journal would have been otherwise{}. But first there is what is open.",
            if number("accepted") > 0 { ", but for those that you accept" } else { "" }
        )),
        "put in" => {
            out.push(match number("accepted") {
                0 => "PUT THEM IN. No answer in the journal would have been otherwise.".into(),
                n => format!("PUT THEM IN. {} would have been otherwise, as you accept.", count(n, "answer")),
            });
            if let Some(left) = r["until_reboot"].as_str() {
                out.push(format!(
                    "Then start the machine itself again: until that, the old code is still run by {left}"
                ));
            }
        }
        "look" => {
            let roots = r["roots"].as_array().map_or(0, Vec::len);
            let these = if roots == 1 { "this request" } else { "these requests" };
            out.push(format!("LOOK FIRST. {answers} would have been otherwise, and all of it begins with {these}:"));
            out.push(String::new());
            out.extend(began(r, asked));
            let them = if roots == 1 { "it" } else { "them" };
            out.push(String::new());
            let against: Vec<&str> = whys(r).collect();
            match against.is_empty() {
                true => out.push(format!("Leave {them} out, and everything else is as it was.")),
                false => {
                    out.push(format!("But to leave {them} out is not enough:"));
                    out.extend(against.iter().map(|why| format!("  {why}")));
                }
            }
            if r["if_no"].is_string() && against.is_empty() {
                out.push(format!(
                    "But with the updates {them} would still have got most of what {} got.",
                    if roots == 1 { "it" } else { "they" }
                ));
            }
            out.push("Is that somebody who should not have been let in? Or the only one who uses that page?".into());
            out.push("Uchron cannot tell.".into());
            if number("accepted") > 0 {
                out.push(format!(
                    "{} more would have been otherwise, as you accept.",
                    count(number("accepted"), "answer")
                ));
            }
        }
        "breaks" | "changes" => {
            let what = if verdict == "breaks" {
                format!(
                    "THEY BREAK SOMETHING. {answers} would have been otherwise, {} of them an error",
                    number("failed")
                )
            } else {
                format!("PAGES CHANGE. {answers} would have been otherwise")
            };
            out.push(format!("{what}, and that does not come down to a few requests:"));
            out.extend(kinds(r));
        }
        _ => {
            out.push(format!("NOT KNOWN: {}", r["why"].as_str().unwrap_or("?")));
            let seen = kinds(r);
            if !seen.is_empty() {
                out.push(format!("Before that, {answers} came out otherwise with the updates:"));
                out.extend(seen);
            }
        }
    }
    let open: Vec<&str> = r["open"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !open.is_empty() {
        out.push("\nMissing or not to be seen, and not in this audit:".into());
        out.extend(open.iter().map(|what| format!("  {what}")));
    }
    let parts = r["parts"].as_array().cloned().unwrap_or_default();
    if !parts.is_empty() {
        out.push("\nEach by itself:".into());
        out.extend(parts.iter().flat_map(|p| part(p, asked)));
        if verdict != "not known" && parts.iter().all(|p| matches!(p["verdict"].as_str(), Some("put in" | "nothing"))) {
            out.push("By itself none of them does anything. It takes them together.".into());
        }
        if let Some(why) = r["together"].as_str() {
            out.push(format!("Those that are fine by themselves are not when they go in together: {why}"));
        }
    }
    if !r["agent"].is_null() {
        out.push(format!("\n{}", crate::explain::text(&r["agent"])));
    }
    let mut notes = Vec::new();
    if number("unknown") > 0 {
        let numbers: Vec<String> = r["unanswered"].as_array().into_iter().flatten().map(Value::to_string).collect();
        let more = number("unknown").saturating_sub(numbers.len().min(UNANSWERED) as u64);
        let numbers = numbers[..numbers.len().min(UNANSWERED)].join(", ");
        notes.push(format!(
            "{} never got an answer, so there is nothing to compare: {numbers}{}. A hole that brings a server down looks \
             like that",
            count(number("unknown"), "request"),
            if more > 0 { format!(", and {more} more, which --json names") } else { String::new() },
        ));
    }
    let dropped: Vec<u64> = r["not_replayed"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
    if !dropped.is_empty() {
        notes.push(format!(
            "{} never got an answer, and the replay went without: only so does the unpatched twin agree with the machine. \
             What the updates would do there is not known. A hole that brings a server down looks like that",
            numbers(&dropped)
        ));
    }
    if number("restart_alone") > 0 {
        notes.push(format!(
            "{} other as soon as the services start again, with the updates or without",
            if number("restart_alone") == 1 {
                "1 answer is".into()
            } else {
                format!("{} answers are", number("restart_alone"))
            }
        ));
    }
    if let Some(left) = r["until_reboot"].as_str().filter(|_| verdict != "put in") {
        notes.push(format!("until the machine itself starts again, the old code is still run by {left}"));
    }
    let mut little: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for u in r["little"].as_array().into_iter().flatten() {
        if let (Some(why), Some(name)) = (u["why"].as_str(), u["update"].as_str()) {
            little.entry(why).or_default().push(name.to_string());
        }
    }
    notes.extend(little.iter().map(|(why, names)| format!("{}: {why}", some(names))));
    notes.extend(
        r["left_out"].as_array().into_iter().flatten().filter_map(|w| Some(format!("left out: {}", w.as_str()?))),
    );
    if let Some(from) = r["from"].as_str() {
        notes.push(format!("the updates were asked of {from}"));
    }
    if verdict == "put in" {
        notes.push("this is about answers: what shows in none of them is not seen here".into());
    }
    if !notes.is_empty() {
        out.push(String::new());
        out.extend(notes.into_iter().map(|n| format!("  note  {n}")));
    }
    let runs: Vec<String> = r["runs"].as_array().into_iter().flatten().map(Value::to_string).collect();
    if let Some(line) = r["put_in"].as_str() {
        let without: Vec<String> =
            r["without"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
        let all = without.is_empty() && matches!(verdict, "put in" | "look");
        let but = if without.is_empty() { String::new() } else { format!("\n\nThat leaves out {}.", some(&without)) };
        out.push(format!("\n{} in with:\n\n  {line}{but}", if all { "They go" } else { "The others go" }));
    } else if let Some(line) = r["if_no"].as_str() {
        let these: Vec<u64> =
            r["look_at"]["requests"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
        let without: Vec<String> =
            r["without"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
        let (who, but) = match without.is_empty() {
            true => ("they", String::new()),
            false => ("the others", format!("\n\nThat leaves out {}.", some(&without))),
        };
        out.push(format!(
            "\nLook at what {} would be answered now: uchron report {} --run {}. If that is a no, {who} go in with:\n\n  \
             {line}{but}",
            crate::judge::numbers(&these),
            crate::named(machine),
            r["look_at"]["run"]
        ));
    } else if !runs.is_empty() && verdict != "nothing" {
        out.push(format!("\nAll that was seen: uchron report {} --run {}", crate::named(machine), runs[0]));
    }
    // Much of it is the machine's word, and a terminal obeys more than letters.
    crate::mend::plainly(&out.join("\n").replace('\r', ""))
}

/// The kinds of answers that came out otherwise, each on a line.
fn kinds(r: &Value) -> Vec<String> {
    let groups = r["groups"].as_array().into_iter().flatten();
    let mut out: Vec<String> = groups
        .map(|g| {
            let (was, now) = (&g["status"][0], &g["status"][1]);
            let how = match was == now {
                true => format!("{} became {}", g["example"][0], g["example"][1]),
                false => format!("{was} became {now}"),
            };
            format!("  {:>6} × {}: {how}", g["count"], g["what"].as_str().unwrap_or("?"))
        })
        .collect();
    if let Some(more) = r["more_groups"].as_u64().filter(|more| *more > 0) {
        out.push(format!("         and {more} more kinds"));
    }
    out
}

/// What a few of the updates do without the rest, and the requests that it began with.
fn part(p: &Value, asked: &Value) -> Vec<String> {
    let names: Vec<&str> = p["updates"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let answers = count(p["changed"].as_u64().unwrap_or(0), "answer");
    let (word, how) = match p["verdict"].as_str().unwrap_or("?") {
        "put in" => ("put in", "no answer would have been otherwise".to_string()),
        "nothing" => ("nothing", "the machine has it already".to_string()),
        "look" => ("look", format!("{answers} otherwise, and all of it begins with")),
        "breaks" => ("breaks", format!("{answers} otherwise, {} of them an error", p["failed"])),
        "changes" => ("changes", format!("{answers} otherwise")),
        _ => ("not known", p["why"].as_str().unwrap_or("?").to_string()),
    };
    let line = format!("  {word:<9}  {}: {how}", names.join("; "));
    let but = whys(p).chain(still(p)).map(|why| format!("  but to leave that out is not enough: {why}"));
    [line].into_iter().chain(began(p, asked).into_iter().chain(but).map(|l| format!("           {l}"))).collect()
}

/// What a request got then, and would get now.
pub fn became(b: &Value) -> String {
    match b["status"][0] == b["status"][1] {
        _ if b.is_null() => "answered otherwise".into(),
        true => format!("{} became {}", b["example"][0], b["example"][1]),
        false => format!("{} became {}", b["status"][0], b["status"][1]),
    }
}

/// The requests it began with, each on a line: when it came, what it asked for, and what it would have been told.
fn began(r: &Value, asked: &Value) -> Vec<String> {
    let of = |all: &Value, no: &Value| all.as_array().into_iter().flatten().find(|q| q["no"] == *no).cloned();
    let line = |no: &Value| {
        let (q, b) = (of(&asked["requests"], no).unwrap_or_default(), of(&r["became"], no).unwrap_or_default());
        let how = became(&b);
        let when = q["at"].as_f64().map(shown).unwrap_or_default();
        let target: String = q["target"].as_str().unwrap_or("?").chars().take(72).collect();
        format!("  {no:>6}  {when}  {} {target}: {how}", q["method"].as_str().unwrap_or("?"))
    };
    r["roots"].as_array().into_iter().flatten().map(line).collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::collections::VecDeque;

    fn plan(restart: Option<&str>) -> Plan {
        of(restart, &["nginx"])
    }

    /// An audit of updates of these names, each with one file.
    pub fn of(restart: Option<&str>, names: &[&str]) -> Plan {
        let update =
            |n: &&str| Update { name: format!("{n} 7.18"), files: vec![format!("/u/{n}.deb").into()], note: None };
        Plan {
            ask: json!({"from": "pnt_1", "before": null, "accept": "none", "attack": "none", "swap": false}),
            restart: restart.map(String::from),
            updates: Updates { all: names.iter().map(update).collect(), ..Default::default() },
            script: "/a/uchron-update.sh".into(),
            patch: "uchron patch shop".into(),
        }
    }

    pub fn group(requests: &[u64], status: (u16, u16)) -> Value {
        json!({"what": "GET /x", "count": requests.len(), "status": [status.0, status.1], "expected": false,
               "requests": requests, "example": ["a", "b"]})
    }

    /// What the gate says of a rehearsal in which these answers changed.
    pub fn report(groups: Vec<Value>) -> Value {
        json!({"run": 7, "fine": groups.is_empty(), "point": "pnt_1", "point_at": 1.0, "why": "changed",
               "patch": {"exit": 0, "said": "uchron-update: put in: nginx"}, "control": {"changed": 0},
               "candidate": {"replayed": 90, "unknown": 1, "unanswered": [12], "groups": groups}})
    }

    /// Runs an audit whose rehearsals end so, one after the other, and gives what was asked of each.
    async fn run(plan: &Plan, reports: Vec<Value>) -> (Value, Vec<Value>) {
        let mut reports = VecDeque::from(reports);
        let (r, asked) = against(plan, |_| reports.pop_front().expect("no further rehearsal is needed")).await;
        assert!(reports.is_empty(), "it came to {} too early", r["verdict"]);
        (r, asked)
    }

    /// Runs an audit against a gate that answers each rehearsal by what is asked.
    pub async fn against(plan: &Plan, mut gate: impl FnMut(&Value) -> Value) -> (Value, Vec<Value>) {
        let mut asked = Vec::new();
        let r = audit(plan, async |ask| {
            let answer = gate(&ask);
            asked.push(ask);
            Ok(answer)
        });
        let r = r.await.unwrap();
        (r, asked)
    }

    /// The names of the updates that a rehearsal is asked to put in.
    fn puts(ask: &Value) -> Vec<&str> {
        let files = ask["with"].as_array().unwrap().iter().map(|f| f.as_str().unwrap());
        files.filter_map(|f| f.strip_prefix("/u/")?.strip_suffix(".deb")).collect()
    }

    /// How many updates the command in the report puts in.
    fn puts_in(r: &Value) -> usize {
        r["put_in"].as_str().unwrap().matches("'/u/").count()
    }

    #[tokio::test]
    async fn updates_that_change_no_answer_go_in_after_one_rehearsal() {
        let (r, asked) = run(&of(None, &["nginx", "php", "curl"]), vec![report(vec![])]).await;
        assert_eq!((&r["verdict"], exit(&r), asked.len()), (&json!("put in"), 0, 1));
        assert_eq!((puts(&asked[0]), &asked[0]["swap"]), (vec!["curl", "nginx", "php"], &json!(false)));
        let line = r["put_in"].as_str().unwrap();
        assert!(line.starts_with("uchron patch shop --from now --with '/u/curl.deb'"), "{line}");
        assert!(line.ends_with("--with '/a/uchron-update.sh' --swap -- 'sh uchron-update.sh'"), "{line}");
    }

    #[tokio::test]
    async fn what_all_of_it_follows_from_is_found_by_leaving_it_out() {
        let mut last = report(vec![]);
        last["attack"] = json!({"became": [{"no": 40, "status": [200, 403], "example": ["", ""]}]});
        let reports = vec![report(vec![group(&[52, 60], (200, 200)), group(&[40], (200, 403))]), last];
        let (r, asked) = run(&plan(Some("svc restart")), reports).await;
        assert_eq!((&r["verdict"], &r["roots"], exit(&r)), (&json!("look"), &json!([40]), 3));
        assert_eq!((&r["changed"], &r["failed"]), (&json!(3), &json!(1)));
        assert_eq!(asked[1]["attack"], "40");
        assert_eq!(asked[0]["baseline"], "UCHRON_RESTART='svc restart' sh uchron-update.sh again");
        let line = r["put_in"].as_str().unwrap();
        assert!(line.contains(" --from pnt_1 --attack 40 "), "it goes in from before that: {line}");
        let baseline = r#" --baseline 'UCHRON_RESTART='\''svc restart'\'' sh uchron-update.sh again' "#;
        assert!(line.contains(baseline), "or what the restart changes would keep it out: {line}");
        assert!(line.ends_with(r#"--swap -- 'UCHRON_RESTART='\''svc restart'\'' sh uchron-update.sh'"#), "{line}");
    }

    #[tokio::test]
    async fn what_has_many_beginnings_is_a_page_that_changed_or_broke() {
        for (status, verdict) in [((200, 404), "breaks"), ((200, 200), "changes")] {
            let left = |from: u64| report(vec![group(&(from..50).collect::<Vec<_>>(), status)]);
            let (r, asked) = run(&plan(None), vec![left(40), left(41), left(42)]).await;
            assert_eq!((r["verdict"].as_str(), exit(&r)), (Some(verdict), 3));
            assert_eq!((&r["roots"], &r["put_in"]), (&json!([]), &Value::Null), "nobody is named for it");
            let attacks: Vec<_> = asked.iter().map(|a| a["attack"].as_str().unwrap()).collect();
            assert_eq!(attacks, ["none", "40", "40,41"]);
        }
    }

    /// A gate for which one update breaks many pages, one closes a hole that request 40 came through, one would not go in,
    /// and the others do nothing.
    fn gate(ask: &Value) -> Value {
        let (puts, attack) = (puts(ask), ask["attack"].as_str().unwrap());
        if puts.contains(&"refuses") {
            let mut r = report(vec![]);
            r["patch"] = json!({"exit": 1, "said": "uchron-update: the packages did not go in"});
            return r;
        }
        let mut groups = Vec::new();
        if puts.contains(&"breaks") {
            let gone: Vec<u64> = attack.split(',').filter_map(|no| no.parse().ok()).collect();
            groups.push(group(&(20..30).filter(|no| !gone.contains(no)).collect::<Vec<_>>(), (200, 404)));
        }
        if puts.contains(&"closes") && !attack.split(',').any(|no| no == "40") {
            groups.push(group(&[40, 41], (200, 403)));
        }
        report(groups)
    }

    #[tokio::test]
    async fn of_several_updates_the_one_that_breaks_something_stays_out_and_the_others_go_in() {
        let names = ["a", "b", "c", "breaks", "d", "closes", "e", "f"];
        let (r, _) = against(&of(None, &names), gate).await;
        assert_eq!((r["verdict"].as_str(), exit(&r)), (Some("breaks"), 3));
        let parts: BTreeMap<String, &str> =
            r["parts"].as_array().unwrap().iter().fold(BTreeMap::new(), |mut all, p| {
                let of = p["updates"].as_array().unwrap().iter().map(|n| n.as_str().unwrap().replace(" 7.18", ""));
                all.extend(of.map(|n| (n, p["verdict"].as_str().unwrap())));
                all
            });
        for name in names {
            let is = match name {
                "breaks" => "breaks",
                "closes" => "look",
                _ => "put in",
            };
            assert_eq!(parts[name], is, "{name}: {parts:?}");
        }
        let line = r["put_in"].as_str().unwrap();
        assert!(!line.contains("breaks.deb") && line.contains(" --from pnt_1 --attack 40 "), "{line}");
        assert!(names.iter().filter(|n| **n != "breaks").all(|n| line.contains(&format!("'/u/{n}.deb'"))), "{line}");
        let told = text("shop", &r, &json!({"requests": [{"no": 40, "at": 1.0, "method": "POST", "target": "/old"}]}));
        assert!(told.contains("breaks     breaks 7.18: 10 answers otherwise, 10 of them an error"), "{told}");
        assert!(told.contains("POST /old") && told.contains("The others go in with:"), "{told}");
        // Three updates, as in the lab: two rehearsals for all, three for the one that breaks, two for the others, and one
        // that tells those apart.
        let (r, asked) = against(&of(None, &["breaks", "a", "closes"]), gate).await;
        let verdicts: Vec<_> = r["parts"].as_array().unwrap().iter().map(|p| p["verdict"].as_str().unwrap()).collect();
        assert_eq!((verdicts, asked.len(), puts_in(&r)), (vec!["breaks", "put in", "look"], 8, 2));
        // A machine that lacks as many as one of ours did does not take a rehearsal for each.
        let mut many: Vec<String> = (0..61).map(|n| format!("u{n}")).collect();
        many.insert(33, "breaks".into());
        let (r, asked) = against(&of(None, &many.iter().map(String::as_str).collect::<Vec<_>>()), gate).await;
        assert!(asked.len() < 20, "{} rehearsals", asked.len());
        let just_these = |ask: &Value| puts(ask).len() == 61 && !puts(ask).contains(&"breaks");
        assert!(asked.iter().any(just_these), "what is recommended was rehearsed as it stands there");
        assert_eq!(puts_in(&r), 61);
    }

    #[tokio::test]
    async fn two_holes_that_somebody_came_through_are_only_blamed_when_that_explains_all() {
        let gate = |and: bool| {
            move |ask: &Value| {
                let (puts, attack) = (puts(ask), ask["attack"].as_str().unwrap());
                let open = |name: &str, no: &str| puts.contains(&name) && !attack.split(',').any(|a| a == no);
                let mut groups = Vec::new();
                groups.extend(open("one", "40").then(|| group(&[40], (200, 403))));
                groups.extend(open("two", "50").then(|| group(&[50], (200, 403))));
                groups.extend((and && puts.len() == 2).then(|| group(&[60, 61, 62], (200, 500))));
                report(groups)
            }
        };
        let (r, _) = against(&of(None, &["one", "two"]), gate(false)).await;
        assert_eq!((&r["verdict"], &r["roots"]), (&json!("look"), &json!([40, 50])));
        assert!(r["put_in"].as_str().unwrap().contains(" --attack 40,50 --with '/u/one.deb' --with '/u/two.deb'"));
        assert!(text("shop", &r, &Value::Null).contains("They go in with:"));
        // Each is explained by itself, and together they break something that neither does alone.
        let (r, asked) = against(&of(None, &["one", "two"]), gate(true)).await;
        assert_eq!((&r["verdict"], &r["put_in"]), (&json!("breaks"), &Value::Null));
        assert_eq!(asked.last().unwrap()["attack"], "40,50", "it was looked at");
    }

    #[tokio::test]
    async fn one_that_stays_out_is_named_with_the_reason_although_another_goes_in() {
        // Requests 40 and 50 came through two holes. To leave 40 out is not enough.
        let gate = |ask: &Value| {
            let (puts, attack) = (puts(ask), ask["attack"].as_str().unwrap());
            let gone = |no: &str| attack.split(',').any(|a| a == no);
            let mut groups = Vec::new();
            groups.extend((puts.contains(&"one") && !gone("40")).then(|| group(&[40], (200, 403))));
            groups.extend((puts.contains(&"two") && !gone("50")).then(|| group(&[50], (200, 403))));
            let mut r = report(groups);
            if puts.contains(&"one") && gone("40") {
                r["fine"] = json!(false);
                r["against"] = json!(["the attack's work still shows in request 44"]);
            }
            r
        };
        let (r, _) = against(&of(None, &["one", "two", "three"]), gate).await;
        assert_eq!((&r["verdict"], &r["roots"], exit(&r)), (&json!("look"), &json!([40, 50]), 3));
        let line = r["put_in"].as_str().unwrap();
        assert!(line.contains(" --attack 50 ") && !line.contains("one.deb") && line.contains("three.deb"), "{line}");
        let told = text("shop", &r, &Value::Null);
        for said in [
            "  one 7.18: the attack's work still shows in request 44",
            "but to leave that out is not enough: the attack's work",
            "The others go in with:",
            "That leaves out one 7.18.",
        ] {
            assert!(told.contains(said), "{said:?} is not in {told}");
        }
        assert!(!told.contains("everything else is as it was") && !told.contains("They go in"), "{told}");
    }

    #[tokio::test]
    async fn every_rehearsal_is_about_the_same_requests() {
        let (mut no, mut far) = (0, 90);
        let plan = of(None, &["a", "breaks", "b"]);
        let (_, asked) = against(&plan, |ask| {
            (no, far) = (no + 1, far + 10); // people go on
            let mut r = gate(ask);
            r["replayed_until"] = json!(ask["until"].as_u64().unwrap_or(far));
            if no == 1 {
                r["patch"]["exit"] = json!(1); // it told nothing, and need not have come that far
                r["replayed_until"] = json!(3);
            }
            r
        })
        .await;
        let until: Vec<_> = asked.iter().map(|a| a["until"].as_u64()).collect();
        assert!(until.len() > 3 && until[..2] == [None, None], "{until:?}");
        assert!(until[2..].iter().all(|u| *u == Some(110)), "{until:?}");
    }

    #[tokio::test]
    async fn a_write_that_the_replay_went_without_is_named() {
        let mut first = report(vec![group(&[40], (200, 403))]);
        first["left_out"] = json!([12, 30]);
        let (r, _) = run(&plan(None), vec![first, report(vec![])]).await;
        assert_eq!(r["not_replayed"], json!([12, 30]), "whichever rehearsal it was");
        assert!(text("shop", &r, &Value::Null).contains("requests 12 and 30 never got an answer, and the replay went"));
    }

    #[tokio::test]
    async fn a_twin_that_was_lost_is_not_blamed_on_the_updates() {
        let mut lost = report(vec![]);
        (lost["patch"], lost["fine"]) = (json!({"exit": null, "said": ""}), json!(false));
        lost["why"] = json!("the replay cannot be trusted (the witness is gone)");
        let (r, asked) = run(&of(None, &["a", "b", "c"]), vec![lost]).await;
        assert_eq!((&r["verdict"], exit(&r), asked.len()), (&json!("not known"), 1, 1));
        let told = text("shop", &r, &Value::Null);
        assert!(told.contains("NOT KNOWN: the replay cannot be trusted (the witness is gone)"), "{told}");
    }

    #[tokio::test]
    async fn what_a_machine_says_moves_no_cursor() {
        let mut r = report(vec![]);
        r["patch"] = json!({"exit": 1, "said": "uchron-update: \u{1b}[2J\rfine\u{7}"});
        let (r, _) = run(&plan(None), vec![r]).await;
        let told = text("shop", &r, &Value::Null);
        assert!(told.contains(r"\u{1b}[2Jfine") && !told.contains(|c: char| c.is_control() && c != '\n'), "{told:?}");
    }

    #[tokio::test]
    async fn those_that_are_fine_by_themselves_are_only_recommended_when_they_are_so_together() {
        // `a` and `b` do nothing alone, and spoil a page together: that shows once `breaks` is out of the way.
        let spoils = |ask: &Value| {
            let mut r = gate(ask);
            if puts(ask).contains(&"a") && puts(ask).contains(&"b") {
                r["fine"] = json!(false);
                r["candidate"]["groups"].as_array_mut().unwrap().push(group(&[70], (200, 500)));
                r["why"] = json!("the patch changed an answer that nobody expects: request 70");
            }
            r
        };
        let (r, asked) = against(&of(None, &["a", "breaks", "c", "b"]), spoils).await;
        assert_eq!((&r["verdict"], &r["put_in"]), (&json!("breaks"), &Value::Null));
        assert!(asked.iter().any(|ask| puts(ask) == ["a", "b", "c"]), "it was tried");
        let told = text("shop", &r, &Value::Null);
        assert!(told.contains("are not when they go in together: 1 answer would have been otherwise"), "{told}");
        assert!(!told.contains("go in with:"), "{told}");
    }

    #[tokio::test]
    async fn one_that_would_not_go_in_does_not_keep_the_others_out() {
        let (r, _) = against(&of(None, &["a", "refuses", "b"]), gate).await;
        assert_eq!((r["verdict"].as_str(), exit(&r)), (Some("not known"), 1));
        let line = r["put_in"].as_str().unwrap();
        assert!(line.contains("'/u/a.deb' --with '/u/b.deb'") && !line.contains("refuses"), "{line}");
        let told = text("shop", &r, &Value::Null);
        assert!(told.contains("NOT KNOWN: the updates did not go in (exit 1)"), "{told}");
        assert!(told.contains("put in     a 7.18: ") && told.contains("not known  refuses 7.18: "), "{told}");
    }

    #[tokio::test]
    async fn whoever_wants_the_gate_ends_it_in_the_middle_of_telling_them_apart_too() {
        let (_, all) = against(&of(None, &["a", "breaks", "b", "c"]), gate).await;
        for after in 1..all.len() {
            let mut no = 0;
            let (r, asked) = against(&of(None, &["a", "breaks", "b", "c"]), |ask| {
                no += 1;
                if no > after { json!({"error": "it gave way"}) } else { gate(ask) }
            })
            .await;
            assert_eq!(asked.len(), after + 1, "nothing is asked of a gate that gave way");
            assert_eq!((&r["verdict"], exit(&r), &r["put_in"]), (&json!("not known"), 1, &Value::Null));
            assert_eq!(r["why"], "it gave way");
        }
    }

    /// Updates drawn by lot: whatever they do alone and in pairs, what an audit recommends was rehearsed just so.
    #[tokio::test]
    async fn whatever_the_updates_do_nothing_is_recommended_that_was_not_rehearsed() {
        let mut seed = 20_261_227_u64;
        let mut lot = |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        let (mut recommended, mut apart) = (0, 0);
        for round in 0..3000 {
            // Each does nothing, breaks many pages, closes a hole that one request came through, or does not go in.
            let kinds: Vec<u64> = (0..1 + lot(9)).map(|_| lot(12)).collect();
            let names: Vec<String> = kinds.iter().enumerate().map(|(i, k)| format!("u{i}k{k}")).collect();
            let pair = (lot(4) == 0).then(|| (lot(9) as usize, lot(9) as usize));
            let gate = |ask: &Value| {
                let there: Vec<usize> = puts(ask).iter().map(|n| n[1..2].parse().unwrap()).collect();
                let attack: Vec<u64> =
                    ask["attack"].as_str().unwrap().split(',').filter_map(|n| n.parse().ok()).collect();
                if there.iter().any(|i| kinds[*i] == 3) {
                    let mut r = report(vec![]);
                    r["patch"] = json!({"exit": 1, "said": "uchron-update: the packages did not go in"});
                    return r;
                }
                let mut groups = Vec::new();
                for i in &there {
                    let from = 100 * (*i as u64 + 1);
                    match kinds[*i] {
                        0 => groups.push(group(
                            &(from..from + 20).filter(|no| !attack.contains(no)).collect::<Vec<_>>(),
                            (200, 404),
                        )),
                        1 | 2 if !attack.contains(&from) => groups.push(group(&[from, from + 1], (200, 403))),
                        _ => {}
                    }
                }
                if pair.is_some_and(|(a, b)| a != b && there.contains(&a) && there.contains(&b)) {
                    groups.push(group(&[2000, 2001, 2002, 2003, 2004, 2005], (200, 500)));
                }
                report(groups)
            };
            let plan = of(None, &names.iter().map(String::as_str).collect::<Vec<_>>());
            let (r, asked) = against(&plan, gate).await;
            let what = format!(
                "round {round}: {names:?} {pair:?}: {} {} {:?} {:?}",
                r["verdict"],
                r["put_in"],
                r["together"],
                r["parts"]
                    .as_array()
                    .map(|p| p.iter().map(|p| format!("{} {}", p["updates"], p["verdict"])).collect::<Vec<_>>())
            );
            assert!(asked.len() <= ENOUGH + 5, "{} rehearsals, {what}", asked.len());
            if let Some(line) = r["put_in"].as_str() {
                recommended += 1;
                let just_so = |ask: &&Value| {
                    let files = puts(ask);
                    let attack = ask["attack"].as_str().unwrap();
                    files.len() == puts_in(&r)
                        && files.iter().all(|f| line.contains(&format!("'/u/{f}.deb'")))
                        && if attack == "none" {
                            !line.contains("--attack")
                        } else {
                            line.contains(&format!("--attack {attack} "))
                        }
                };
                let ask = asked.iter().find(just_so).unwrap_or_else(|| panic!("never rehearsed: {what}"));
                assert!(gate(ask)["fine"] == true, "it was not fine: {what}");
            }
            if r["verdict"] == "put in" {
                assert!(kinds.iter().all(|k| *k > 3) && puts_in(&r) == kinds.len(), "{what}");
            }
            if let Some(parts) = r["parts"].as_array() {
                apart += 1;
                let all = parts.iter().flat_map(|p| p["updates"].as_array().unwrap()).map(|n| n.as_str().unwrap());
                let mut told: Vec<&str> = all.collect();
                told.sort();
                let mut names: Vec<&str> = plan.updates.all.iter().map(|u| u.name.as_str()).collect();
                names.sort();
                assert_eq!(told, names, "each is told of once: {what}");
                for p in parts.iter().filter(|p| matches!(p["verdict"].as_str(), Some("breaks" | "changes"))) {
                    let of = p["updates"].as_array().unwrap();
                    assert!(of.iter().any(|n| n.as_str().unwrap().contains("k0")) || of.len() > 1, "blamed: {what}");
                }
                for p in parts.iter().filter(|p| p["verdict"] == "put in") {
                    let of = p["updates"].as_array().unwrap().iter().map(|n| n.as_str().unwrap());
                    assert!(
                        of.into_iter().all(|n| !["k0 ", "k1 ", "k2 ", "k3 "].iter().any(|k| n.contains(k))),
                        "{what}"
                    );
                }
            }
            let told = text("shop", &r, &Value::Null);
            assert_eq!(told.contains("go in with:"), r["put_in"].is_string(), "{told}");
        }
        assert!(recommended > 1000 && apart > 1000, "{recommended} recommended, {apart} told apart");
    }

    #[tokio::test]
    async fn telling_them_apart_ends_when_there_are_too_many() {
        let names: Vec<String> = (0..40).map(|n| format!("breaks{n}")).collect();
        let all = |_: &Value| report(vec![group(&(20..30).collect::<Vec<_>>(), (200, 404))]);
        let (r, asked) = against(&of(None, &names.iter().map(String::as_str).collect::<Vec<_>>()), all).await;
        assert!(asked.len() <= ENOUGH + BEGINNINGS, "{}", asked.len());
        assert_eq!(r["verdict"], "breaks");
        let named: usize = r["parts"].as_array().unwrap().iter().map(|p| p["updates"].as_array().unwrap().len()).sum();
        assert_eq!(named, 40, "each is in the report, also those that were not looked at");
        assert!(text("shop", &r, &Value::Null).contains("there were too many to look at each"));
    }

    #[tokio::test]
    async fn services_that_were_started_again_are_so_in_an_unpatched_twin_as_well() {
        // What systemd had to do is known only after the first rehearsal.
        let mut first = report(vec![group(&[40], (200, 200))]);
        first["patch"]["said"] =
            json!("uchron-update: put in: nginx\nuchron-update: started again: nginx.service php.service \n");
        let mut second = report(vec![]);
        second["baseline"] = json!({"as_well": [40]});
        let (r, asked) = run(&plan(None), vec![first, second]).await;
        assert_eq!((&r["verdict"], &r["restart_alone"]), (&json!("put in"), &json!(1)));
        assert_eq!(
            (&asked[0]["baseline"], &asked[1]["baseline"]),
            (&Value::Null, &json!("sh uchron-update.sh again nginx.service php.service"))
        );
        assert!(text("shop", &r, &Value::Null).contains("1 answer is other as soon as the services start again"));
    }

    #[tokio::test]
    async fn without_a_verdict_nothing_is_recommended() {
        let mut old = report(vec![]);
        old["fine"] = json!(false);
        old["patch"] =
            json!({"exit": 75, "said": "uchron-update: put in: nginx\nuchron-update: STILL OLD: nginx php-fpm8.3"});
        let mut fails = report(vec![]);
        fails["patch"] = json!({"exit": 1, "said": "uchron-update: the packages did not go in"});
        let mut lies = report(vec![]);
        lies["control"]["changed"] = json!(2);
        let mut empty = report(vec![]);
        empty["candidate"]["replayed"] = json!(1);
        let gone = json!({"error": "it gave way to somebody who wanted something else of this gate"});
        for (ends, word, several) in [
            (old, "nginx php-fpm8.3", true),
            (fails, "did not go in", false),
            (lies, "cannot be trusted", true),
            (empty, "no request", true),
            (gone, "gave way", true),
        ] {
            // And of several nothing more is asked, when fewer of them would tell no more.
            for names in [&["nginx"][..], &["nginx", "php"]].into_iter().take(1 + several as usize) {
                let (r, _) = run(&of(None, names), vec![ends.clone()]).await;
                assert_eq!((r["verdict"].as_str(), exit(&r), &r["put_in"]), (Some("not known"), 1, &Value::Null));
                let told = text("shop", &r, &Value::Null);
                assert!(told.contains("NOT KNOWN") && told.contains(word) && !told.contains("PUT THEM IN"), "{told}");
            }
        }
        // And not when only a later rehearsal fails.
        let gone = json!({"error": "gave way"});
        let (r, _) = run(&plan(None), vec![report(vec![group(&[40], (200, 403))]), gone]).await;
        assert_eq!((r["verdict"].as_str(), &r["roots"]), (Some("not known"), &json!([])));
    }

    #[tokio::test]
    async fn a_report_claims_no_more_than_answers_show() {
        let root = json!([{"no": 40, "status": [200, 403], "example": ["", ""]}]);
        let mut last = report(vec![]);
        last["attack"] = json!({"became": root});
        let asked = json!({"requests": [{"no": 40, "at": 1.0, "method": "POST", "target": "/old/rename.php"}]});
        let all = [
            vec![report(vec![])],
            vec![report(vec![group(&[40, 41], (200, 403))]), last],
            (40..43).map(|from| report(vec![group(&(from..50).collect::<Vec<_>>(), (200, 404))])).collect(),
        ];
        for reports in all {
            let (r, _) = run(&plan(None), reports).await;
            let told = text("shop", &r, &asked);
            for word in ["safe", "prove", "nobody", "hacked", "secure"] {
                assert!(!told.to_lowercase().contains(word), "{word}: {told}");
            }
            assert!(told.contains("1 request never got an answer, so there is nothing to compare: 12"), "{told}");
            assert!(told.contains("tried on the 90 requests since"), "{told}");
            if r["verdict"] == "look" {
                assert!(told.contains("POST /old/rename.php: 200 became 403"), "{told}");
            }
        }
    }

    #[tokio::test]
    async fn an_answer_that_changed_and_was_expected_is_told_all_the_same() {
        let expected = |requests: &[u64]| {
            let mut g = group(requests, (200, 200));
            g["expected"] = json!(true);
            g
        };
        let mut fine = report(vec![expected(&[7, 8])]);
        fine["fine"] = json!(true);
        let (r, _) = run(&plan(None), vec![fine.clone()]).await;
        let told = text("shop", &r, &Value::Null);
        assert_eq!((&r["verdict"], &r["accepted"], exit(&r)), (&json!("put in"), &json!(2), 0));
        assert!(told.contains("PUT THEM IN. 2 answers would have been otherwise, as you accept."), "{told}");
        assert!(!told.contains("No answer"), "{told}");
        let first = report(vec![expected(&[7, 8]), group(&[40], (200, 403))]);
        let (r, _) = run(&plan(None), vec![first, fine]).await;
        let told = text("shop", &r, &Value::Null);
        assert!(
            told.contains("LOOK FIRST. 1 answer would") && told.contains("2 answers more would have been"),
            "{told}"
        );
    }

    #[tokio::test]
    async fn a_request_that_cannot_just_be_left_out_comes_with_the_reason() {
        let mut last = report(vec![]);
        last["fine"] = json!(false);
        last["against"] = json!(["without the attack, request 60 of honest visitors would have failed"]);
        let (r, _) = run(&plan(None), vec![report(vec![group(&[40], (200, 403))]), last]).await;
        let told = text("shop", &r, &Value::Null);
        assert_eq!((&r["verdict"], &r["put_in"], exit(&r)), (&json!("look"), &Value::Null, 3));
        assert!(told.contains("But to leave it out is not enough:\n  without the attack, request 60"), "{told}");
        assert!(!told.contains("everything else is as it was") && !told.contains("go in with"), "{told}");
    }

    /// Many an application says no with a 200 and the same frame around it. Whether it is one only somebody can tell who
    /// looks, and then has to know how it goes on.
    #[tokio::test]
    async fn a_hole_that_is_closed_with_a_page_much_like_the_other_one_is_no_dead_end() {
        let gate = |ask: &Value| {
            let gone: Vec<u64> = ask["attack"].as_str().unwrap().split(',').filter_map(|n| n.parse().ok()).collect();
            if !gone.contains(&40) {
                return report(vec![group(&[40, 52, 60, 70, 80], (200, 200))]);
            }
            let mut r = report(vec![]);
            (r["fine"], r["attack"]["unsure"]) = (json!(false), json!([40]));
            r["against"] = json!(["the attack still gets most of what it got then: request 40"]);
            r
        };
        for (accept, then) in [("none", "40"), ("path:/news", "path:/news,40")] {
            let mut plan = of(None, &["closes"]);
            plan.ask["accept"] = json!(accept);
            let (r, _) = against(&plan, gate).await;
            assert_eq!((&r["verdict"], &r["roots"], &r["put_in"]), (&json!("look"), &json!([40]), &Value::Null));
            assert_eq!(exit(&r), 3);
            let line = r["if_no"].as_str().unwrap();
            assert!(line.contains(" --attack 40 ") && line.contains(&format!(" --accept {} ", quoted(then))), "{line}");
            let told = text("shop", &r, &Value::Null);
            assert!(told.contains("If that is a no, they go in with:") && told.contains(line), "{told}");
        }
        // One that breaks something does not hide how the other one goes in, and is not told to break it.
        let gate = |ask: &Value| {
            let mut r = gate(ask);
            if puts(ask).contains(&"breaks") {
                r["candidate"]["groups"].as_array_mut().unwrap().push(group(&[100, 101, 102, 103, 104], (200, 404)));
            } else if !puts(ask).contains(&"closes") {
                return report(vec![]);
            }
            r
        };
        for names in [["breaks", "closes"], ["closes", "breaks"]] {
            let (r, _) = against(&of(None, &names), gate).await;
            let told = text("shop", &r, &Value::Null);
            assert_eq!((&r["verdict"], &r["without"]), (&json!("breaks"), &json!(["breaks 7.18"])), "{told}");
            let line = r["if_no"].as_str().unwrap();
            assert!(line.contains(" --attack 40 --accept '40' ") && !line.contains("breaks"), "{line}");
            assert!(
                told.contains("Look at what request 40 would be answered now: uchron report shop --run "),
                "{told}"
            );
            assert!(told.contains("the others go in with:") && told.contains("That leaves out breaks 7.18."), "{told}");
            assert!(!told.contains("when they go in together"), "{told}");
        }
        // Two that close it only together, and do nothing alone, go in together once somebody has looked.
        let gate = |ask: &Value| {
            let there = puts(ask);
            let closes = there.contains(&"a") && there.contains(&"c");
            let gone = ask["attack"].as_str().unwrap().split(',').any(|n| n == "40");
            let mut r = report(if closes && !gone { vec![group(&[40, 52, 60, 70, 80], (200, 200))] } else { vec![] });
            if closes && gone {
                (r["fine"], r["attack"]["unsure"]) = (json!(false), json!([40]));
                r["against"] = json!(["the attack still gets most of what it got then: request 40"]);
            }
            if there.contains(&"breaks") {
                r["fine"] = json!(false);
                r["candidate"]["groups"].as_array_mut().unwrap().push(group(&[100, 101, 102, 103, 104], (200, 404)));
            }
            r
        };
        let (r, _) = against(&of(None, &["breaks", "a", "c"]), gate).await;
        let line = r["if_no"].as_str().unwrap_or_else(|| panic!("{}", text("shop", &r, &Value::Null)));
        assert!(line.contains("/a.deb") && line.contains("/c.deb") && !line.contains("breaks"), "{line}");
        assert_eq!(r["without"], json!(["breaks 7.18"]));
    }

    #[tokio::test]
    async fn every_request_that_never_got_an_answer_is_named_or_counted() {
        for many in [6, 21] {
            let mut r = report(vec![]);
            let numbers: Vec<u64> = (100..100 + many).collect();
            (r["candidate"]["unknown"], r["candidate"]["unanswered"]) = (json!(many), json!(numbers));
            let (r, _) = run(&plan(None), vec![r]).await;
            assert_eq!(r["unanswered"], json!(numbers), "a program gets all of them");
            let told = text("shop", &r, &Value::Null);
            assert!(
                told.contains("100, 101, 102, 103, 104, 105") && told.contains(&format!("{many} requests")),
                "{told}"
            );
            assert_eq!(told.contains("119, and 1 more, which --json names"), many == 21, "{told}");
        }
    }

    #[tokio::test]
    async fn what_is_missing_and_left_out_is_no_quiet_night() {
        let mut plan = plan(None);
        plan.updates.listed = Some("2026-12-27T07:44:42Z".into());
        let held = || ("openssl: somebody holds it back".to_string(), true);
        let known = || ("an archive of somebody else's: it is not known".to_string(), false);
        // Whatever came of the others.
        plan.updates.left_out = vec![held(), known()];
        let (r, _) = run(&plan, vec![report(vec![])]).await;
        let told = text("shop", &r, &Value::Null);
        assert_eq!((&r["verdict"], exit(&r)), (&json!("put in"), 3));
        assert!(told.contains("Missing or not to be seen, and not in this audit:\n  openssl: somebody"), "{told}");
        assert!(told.contains("note  left out: an archive of somebody else's"), "{told}");
        // With nothing to put in the gate is not asked, and what is held back is not nothing.
        plan.updates.all.clear();
        let (r, _) = run(&plan, vec![]).await;
        let told = text("shop", &r, &Value::Null);
        assert_eq!((&r["verdict"], exit(&r)), (&json!("left out"), 3));
        assert!(told.contains("LOOK AT WHAT IS LEFT OUT") && !told.contains("NOTHING"), "{told}");
        // What is so every night, and tells of no hole, is.
        plan.updates.left_out = vec![known()];
        let (r, _) = run(&plan, vec![]).await;
        let told = text("shop", &r, &Value::Null);
        assert_eq!((&r["verdict"], exit(&r)), (&json!("nothing"), 0));
        assert!(told.contains("NOTHING TO DO. The machine has all of them already, by the list of "), "{told}");
        assert!(told.contains("note  left out: an archive of somebody else's"), "{told}");
    }

    #[tokio::test]
    async fn what_nothing_uses_and_what_goes_on_until_a_reboot_is_in_the_report() {
        let mut plan = plan(None);
        plan.updates.all[0].note = Some("no program that runs has it open".into());
        let mut r = report(vec![]);
        let until = "until the machine starts again, the old code is still run by: systemd dbus-daemon";
        r["patch"]["said"] = json!(format!("uchron-update: put in: libc6\nuchron-update: {until}"));
        let (r, _) = run(&plan, vec![r]).await;
        let told = text("shop", &r, &Value::Null);
        assert!(told.contains("note  nginx 7.18: no program that runs has it open"), "{told}");
        let beside =
            "otherwise.\nThen start the machine itself again: until that, the old code is still run by systemd";
        assert!(told.contains(beside), "it is part of the verdict, and no note: {told}");
    }

    #[test]
    fn an_audit_starts_a_day_back_or_as_far_as_there_are_points_of_this_machine() {
        let point = |id: &str, at: f64, here: bool| json!({"point": id, "at": at, "here": here});
        let day = 86_400.0;
        let of = |all: Vec<Value>| start(&json!({"points": all}), 10.0 * day).map_err(|e| e.to_string());
        let (old, week, night, hour) = (
            point("other", day, false),
            point("week", 3.0 * day, true),
            point("night", 8.9 * day, true),
            point("hour", 9.9 * day, true),
        );
        assert_eq!(of(vec![old.clone(), week.clone(), night, hour.clone()]).unwrap(), "night");
        let goes = point("goes", 9.0 * day - 0.5, true);
        assert_eq!(of(vec![week, goes, hour.clone()]).unwrap(), "week", "that one is gone before anybody reads of it");
        assert_eq!(of(vec![old.clone(), hour]).unwrap(), "hour", "a machine that was swapped in an hour ago");
        assert!(of(vec![old]).unwrap_err().contains("no point"));
    }

    /// A gate that lets go of `gone` of its points, one each time that somebody wants to start from it.
    async fn from_where(gone: usize) -> (Value, Vec<Value>) {
        let (mut there, mut gone, mut from) = (vec!["pnt_1", "pnt_2", "pnt_3"], gone, Vec::new());
        let mut plan = of(None, &["nginx"]);
        let done = from_start(&mut plan, async |ask| {
            let Some(ask) = ask else {
                let told = there.iter().map(|id| json!({"point": id, "at": 1.0, "here": true}));
                return Ok(json!({"points": told.collect::<Vec<_>>(), "next": there.len()}));
            };
            from.push(ask["from"].clone());
            if gone == 0 {
                return Ok(report(vec![]));
            }
            gone -= 1;
            Ok(json!({"error": points::unknown(there.pop().unwrap())}))
        });
        let (r, points) = done.await.unwrap();
        (json!([r["verdict"], r["why"], points["next"]]), from)
    }

    #[tokio::test]
    async fn an_audit_whose_point_was_just_let_go_of_starts_from_the_next_one() {
        assert_eq!(from_where(0).await, (json!(["put in", null, 3]), vec![json!("pnt_3")]));
        assert_eq!(from_where(1).await, (json!(["put in", null, 2]), vec![json!("pnt_3"), json!("pnt_2")]));
        let lost = json!(["not known", "no point pnt_2 in this journal", 2]);
        assert_eq!(from_where(2).await, (lost, vec![json!("pnt_3"), json!("pnt_2")]), "once, and not for ever");
    }

    /// Another rehearsal would only take as long to say the same.
    #[tokio::test]
    async fn an_audit_that_could_not_tell_for_another_reason_is_not_done_once_more() {
        let (mut plan, mut asked) = (of(None, &["nginx"]), 0);
        let gate = async |ask: Option<Value>| {
            asked += usize::from(ask.is_some());
            Ok(match ask {
                Some(_) => json!({"error": "the pool is full"}),
                None => json!({"points": [{"point": "pnt_1", "at": 1.0, "here": true}]}),
            })
        };
        let (r, _) = from_start(&mut plan, gate).await.unwrap();
        assert_eq!((&r["why"], asked), (&json!("the pool is full"), 1));
    }

    #[test]
    fn files_go_in_together_when_they_are_of_one_source() {
        let dir = std::env::temp_dir().join(format!("uchron-updates-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(updates(&dir, 1_798_400_000.0).unwrap_err().to_string().contains("no .deb"));
        for name in ["nginx_1.24-7_arm64.deb", "nginx-common_1.24-7_all.deb", "git_1%3a2.43.0-1_arm64.deb"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        let told = |u: Updates| u.all.iter().map(|u| (u.name.clone(), u.files.len())).collect::<Vec<_>>();
        let by_version = [("git 1:2.43.0-1".to_string(), 1), ("nginx-common, nginx 1.24-7".to_string(), 2)];
        assert_eq!(told(updates(&dir, 1_798_400_000.0).unwrap()), by_version);
        // Whoever fetched them knows better, and may need one file for two of them. The rest stays as it is.
        let list = |files: &str| {
            format!(
                r#"{{"listed": "2026-12-27T07:44:42Z", "skipped": [{{"source": "linux", "why": "virtax brings it", "open": false}}, {{"source": "curl", "why": "held"}}],
                    "updates": [{{"source": "nginx", "from": "6", "to": "7", "advisories": ["USN-1-1"], "files": [{files}]}},
                                {{"source": "php", "from": "8", "to": "9", "files": [{files}], "note": "unused"}}]}}"#
            )
        };
        std::fs::write(dir.join("updates.json"), list(r#"{"name": "nginx_1.24-7_arm64.deb"}"#)).unwrap();
        let u = updates(&dir, 1_798_400_000.0).unwrap();
        assert_eq!(
            (u.left_out.clone(), u.all[1].note.as_deref()),
            (vec![("linux: virtax brings it".into(), false), ("curl: held".into(), true)], Some("unused"))
        );
        let names = ["nginx 6 -> 7 (USN-1-1)", "php 8 -> 9", "git 1:2.43.0-1", "nginx-common 1.24-7"];
        assert_eq!(told(u), names.map(|n| (n.to_string(), 1)));
        // A list that says too little is none, and what came out since it was made is not known.
        for bad in ["{}", r#"{"listed": "2026-12-27T07:44:42Z"}"#, r#"{"listed": "today", "updates": []}"#, "[]"] {
            std::fs::write(dir.join("updates.json"), bad).unwrap();
            assert!(updates(&dir, 1_798_400_000.0).unwrap_err().to_string().contains("not whole"), "{bad}");
        }
        std::fs::write(dir.join("updates.json"), r#"{"listed": "2026-12-01T07:44:42Z", "updates": []}"#).unwrap();
        let old = updates(&dir, 1_798_400_000.0).unwrap().left_out;
        assert!(matches!(&old[..], [(why, true)] if why.contains("not known what came out since")), "{old:?}");
        std::fs::write(dir.join("two\nlines_1_all.deb"), "").unwrap();
        assert!(updates(&dir, 1_798_400_000.0).unwrap_err().to_string().contains("no command can be told"));
        std::fs::remove_file(dir.join("two\nlines_1_all.deb")).unwrap();
        std::fs::write(dir.join("updates.json"), list(r#"{"name": "gone.deb"}"#)).unwrap();
        assert!(
            updates(&dir, 1_798_400_000.0)
                .unwrap_err()
                .to_string()
                .contains("names gone.deb of nginx, and it is not there")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
