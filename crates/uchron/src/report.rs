//! What a patch changed, for somebody who must decide within a minute: the changed answers in a few groups, each with
//! what it was, what it is now, whose requests they were, and the rule that accepts exactly that group.
//!
//! Answers are of one group when the same kind of page changed in the same way. When one and the same change shows on
//! different kinds of page, such as a new version number at the bottom of each, that change is a group of its own, and
//! so are changes of nothing but blanks. What else changed on such a page is told apart from them.

use crate::{
    Res,
    compare::{self, Diff, SHOWN},
    flow::{inside, stolen},
    http1::Response,
    judge::{Judged, numbers},
    mend::plainly,
    points::shown,
    rules::blank,
    twin::Change,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::Path,
};

/// The number of the newest report in a folder, or 0. A gate that starts again goes on after it.
pub fn last_run(reports: &Path) -> u64 {
    let names = std::fs::read_dir(reports).into_iter().flatten().filter_map(|e| e.ok()?.file_name().into_string().ok());
    names.filter_map(|n| n.strip_prefix("run-")?.strip_suffix(".json")?.parse().ok()).max().unwrap_or(0)
}

/// The report of one run, or of the newest. It needs no gate: reports are files beside the journal.
pub fn read(reports: &Path, run: Option<u64>) -> Res<Value> {
    let run = match run.unwrap_or_else(|| last_run(reports)) {
        0 => return Err(format!("no report yet in {}", reports.display()).into()),
        run => run,
    };
    let file = reports.join(format!("run-{run}.json"));
    let bytes = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(serde_json::from_slice(&bytes)?)
}

/// How many request numbers the text names before it only counts the rest.
const NAMED: usize = 5;
const WIDE: usize = 72;
/// From how many lines on no more is told of what an attack got.
const LOOKS: usize = 40;
/// How many parts are shown that are the same in two answers, how much of one, and how much of a text is kept.
const PARTS: usize = 3;
const PART: usize = 240;
const KEPT: usize = 6_000;
/// How many headers are named that only some requests for one page carry.
const ODD: usize = 3;

/// The kind of page a target asks for: numbers and codes become `#`, and a file is known by its folder and its ending.
pub fn kind(target: &str) -> String {
    let plain = |word: &str| !word.is_empty() && word.chars().all(|c| c.is_ascii_alphabetic() || "-_.".contains(c));
    let code = |s: &str| s.len() >= 16 || s.chars().all(|c| c.is_ascii_digit());
    let (path, query) = target.split_once('?').map_or((target, None), |(p, q)| (p, Some(q)));
    let mut parts: Vec<String> =
        path.split('/').map(|s| if !s.is_empty() && code(s) && !plain(s) { "#".into() } else { s.into() }).collect();
    if let Some(last) = parts.last_mut()
        && let Some((_, ending)) = last.rsplit_once('.')
    {
        *last = format!("*.{ending}");
    }
    let mut out = parts.join("/");
    if let Some(query) = query {
        let fields: Vec<String> = query
            .split('&')
            .map(|f| match f.split_once('=') {
                Some((k, v)) if !plain(v) => format!("{k}=#"),
                _ => f.to_string(),
            })
            .collect();
        out.push('?');
        out.push_str(&fields.join("&"));
    }
    out
}

/// What was one way in the machine's answer and another way in the twin's.
type Pair<'a> = (&'a str, &'a str);

#[derive(PartialEq, Eq, Hash, Clone)]
enum Key<'a> {
    /// One kind of page, by its method, kind and status before and after, asked for by one kind of client.
    Page(&'a str, String, (u16, u16), Vec<&'a str>),
    /// Changes that show together, on several kinds of page.
    Everywhere(BTreeSet<Pair<'a>>, Vec<&'a str>),
    Blanks(Vec<&'a str>),
}

/// An answer in a group, with the difference that shows what the group is about.
struct Member<'a> {
    no: u64,
    change: &'a Change,
    example: Option<&'a Diff>,
}

fn client(c: &Change) -> Vec<&str> {
    c.marks.iter().map(String::as_str).collect::<BTreeSet<_>>().into_iter().collect()
}

fn pair(d: &Diff) -> Pair<'_> {
    (&d.was, &d.now)
}

/// Whether a part of a page is long and plain enough to stand in a rule on its own: `change:3=>4` would take much more
/// than somebody who accepts it has seen.
fn telling(text: &str) -> bool {
    (4..SHOWN).contains(&text.len())
        && text.trim() == text
        && !text.contains([',', '\'', '\n'])
        && !text.contains("=>")
        && plainly(text) == text
}

/// The longest beginning all of them share.
fn common<'a>(targets: &[&'a str]) -> &'a str {
    let first = targets.first().copied().unwrap_or_default();
    let mut n = first.len();
    for t in targets {
        n = n.min(first.bytes().zip(t.bytes()).take_while(|(a, b)| a == b).count());
    }
    (0..=n).rev().find_map(|n| first.get(..n)).unwrap_or_default()
}

/// Every change in the group it belongs to. An answer that changed in two ways may be in two groups.
fn sorted(changed: &BTreeMap<u64, Change>) -> HashMap<Key<'_>, Vec<Member<'_>>> {
    type Shown<'a> = (BTreeSet<u64>, BTreeSet<(&'a str, String)>);
    let mut shows: HashMap<Pair, Shown> = HashMap::new();
    for (no, c) in changed.iter().filter(|(_, c)| c.status.0 == c.status.1) {
        for d in c.diffs.iter().filter(|d| !blank(d)) {
            let (requests, kinds) = shows.entry(pair(d)).or_default();
            requests.insert(*no);
            kinds.insert((&c.method, kind(&c.target)));
        }
    }
    shows.retain(|_, (_, kinds)| kinds.len() > 1);
    let mut together: HashMap<&BTreeSet<u64>, BTreeSet<Pair>> = HashMap::new();
    for (p, (requests, _)) in &shows {
        together.entry(requests).or_default().insert(*p);
    }
    let mut groups: HashMap<Key, Vec<Member>> = HashMap::new();
    for (no, change) in changed {
        let mut into: HashMap<Key, &Diff> = HashMap::new();
        for d in &change.diffs {
            let everywhere = shows.get(&pair(d)).and_then(|(requests, _)| together.get(requests));
            let key = match everywhere {
                Some(pairs) => Key::Everywhere(pairs.clone(), client(change)),
                None if blank(d) => Key::Blanks(client(change)),
                None => Key::Page(&change.method, kind(&change.target), change.status, client(change)),
            };
            into.entry(key).or_insert(d);
        }
        for (key, d) in into {
            groups.entry(key).or_default().push(Member { no: *no, change, example: Some(d) });
        }
    }
    groups
}

/// The rule that accepts this group and nothing that is in no group of these requests.
fn rule(key: &Key, numbers: &[u64], prefix: &str, changed: &BTreeMap<u64, Change>) -> String {
    let others = || changed.iter().filter(|(no, _)| numbers.binary_search(no).is_err());
    let by_number = || numbers.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
    match key {
        Key::Everywhere(pairs, _)
            if pairs.len() <= 3
                && pairs.iter().all(|(was, now)| telling(was) && telling(now))
                && !others().any(|(_, c)| c.diffs.iter().any(|d| pairs.contains(&pair(d)))) =>
        {
            pairs.iter().map(|(was, now)| format!("change:{was}=>{now}")).collect::<Vec<_>>().join(",")
        }
        Key::Blanks(_) if !others().any(|(_, c)| c.diffs.iter().any(blank)) => "blanks".into(),
        Key::Page(..)
            if numbers.len() > NAMED
                && prefix.len() > 1
                && !prefix.contains([',', '\''])
                && plainly(prefix) == prefix
                && !others().any(|(_, c)| c.target.starts_with(prefix)) =>
        {
            format!("path:{prefix}")
        }
        _ => by_number(),
    }
}

/// The changed answers in groups, the largest first.
pub fn groups(changed: &BTreeMap<u64, Change>) -> Vec<Value> {
    // A header every changed request carries tells nothing about whose request it was.
    let shared: BTreeSet<&str> = changed
        .values()
        .map(|c| client(c).into_iter().collect::<BTreeSet<_>>())
        .reduce(|a, b| a.intersection(&b).copied().collect())
        .unwrap_or_default();
    let mut out: Vec<(usize, u64, Value)> = sorted(changed)
        .into_iter()
        .map(|(key, members)| {
            let first = &members[0];
            let numbers: Vec<u64> = members.iter().map(|m| m.no).collect();
            let targets: BTreeSet<&str> = members.iter().map(|m| m.change.target.as_str()).collect();
            let kinds = targets.iter().map(|t| kind(t)).collect::<BTreeSet<_>>().len();
            let on = format!("on {kinds} {} of page", if kinds == 1 { "kind" } else { "kinds" });
            let what = match (&key, targets.len()) {
                (Key::Everywhere(..), _) => format!("the same change {on}"),
                (Key::Blanks(_), _) => format!("nothing but blanks {on}"),
                (Key::Page(method, ..), 1) => format!("{method} {}", first.change.target),
                (Key::Page(method, kind, ..), _) => format!("{method} {kind}"),
            };
            let prefix = common(&targets.into_iter().collect::<Vec<_>>());
            let mine: Vec<&str> = client(first.change).into_iter().filter(|h| !shared.contains(h)).collect();
            let value = json!({
                "what": what, "count": numbers.len(), "status": [first.change.status.0, first.change.status.1],
                "only_these_carry": mine, "first": first.no, "example": first.example.map(|d| json!([d.was, d.now])),
                "unit": first.example.and_then(|d| d.unit.as_deref()),
                "reads": first.example.and_then(|d| compare::around(&first.change.response.as_ref()?.plain(), d)),
                "accept": rule(&key, &numbers, prefix, changed), "requests": numbers,
            });
            (members.len(), first.no, value)
        })
        .collect();
    out.sort_by_key(|(count, first, _)| (std::cmp::Reverse(*count), *first));
    out.into_iter().map(|(_, _, v)| v).collect()
}

/// What the patch itself changed, in groups: first what nobody expects, then what somebody does.
pub fn judged(j: &Judged) -> Vec<Value> {
    let marked = |changed, expected: bool| {
        groups(changed).into_iter().map(move |mut g| {
            g["expected"] = json!(expected);
            g
        })
    };
    marked(&j.unexpected, false).chain(marked(&j.expected, true)).collect()
}

fn short(text: &str, n: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= n { flat } else { flat.chars().take(n - 1).chain(['…']).collect() }
}

/// Whether the patch is refused until somebody says that this request got a no.
fn waits(attack: &Value, no: u64) -> bool {
    attack["unsure"].as_array().into_iter().flatten().any(|n| *n == no)
}

/// What became of each request of an attack, and first of those that somebody has to look at.
pub fn asked_first(attack: &Value) -> Vec<&Value> {
    let mut all: Vec<&Value> = attack["became"].as_array().into_iter().flatten().collect();
    all.sort_by_key(|b| !b["no"].as_u64().is_some_and(|no| waits(attack, no)));
    all
}

/// What an attack was told then and would be told now, for whoever has to say whether that is a no.
fn looks(attack: &Value, all: &[u64]) -> Vec<String> {
    let mut out = Vec::new();
    for f in asked_first(attack) {
        let Some(no) = f["no"].as_u64().filter(|no| all.contains(no)) else { continue };
        // Those that somebody has to accept by their number are never left out.
        if out.len() >= LOOKS && !waits(attack, no) {
            out.push("             and more, in the file of this report".into());
            break;
        }
        for d in f["told"].as_array().into_iter().flatten() {
            out.push(format!("             {no}: {} became {}", quote(&d[0]), quote(&d[1])));
        }
        if let Some(more) = f["more"].as_u64().filter(|n| *n > 0) {
            out.push(format!("             {no}: and {} more", count(more, "place")));
        }
        let both = &f["both"];
        match (both["same"].as_u64(), both["words"].as_u64()) {
            (Some(0), Some(0)) => {
                out.push(format!("             {no}: it was told nothing then, and now {}", quote(&both["now"])))
            }
            (Some(0), Some(n)) => {
                out.push(format!("             {no}: none of its {} is told any more", count(n, "word")))
            }
            (Some(same), Some(n)) => {
                out.push(format!("             {no}: STILL TOLD AS THEN: {same} of {}", count(n, "word")));
                let like = both["like"].as_array().into_iter().flatten();
                let part = |v: &Value| ends_of(v.as_str().unwrap_or(""), PART);
                out.extend(like.map(|v| format!("             {no}:   {:?}", part(v))));
            }
            _ => out.push(format!("             {no}: what is the same in both was not kept: ask for it by hand")),
        }
    }
    out
}

/// Whether somebody has to look at what an attack is answered now: as before it is no refusal by itself.
pub fn to_look_at(became: &Value) -> bool {
    let (was, now) = (&became["status"][0], &became["status"][1]);
    was == now || (was == 304 && now == 200)
}

/// What an answer tells, as the judge counts it: where it sends somebody on, and all of its body.
fn told(answer: &Response) -> Vec<u8> {
    let to = answer.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("location"));
    let to = to.map(|(_, v)| String::from_utf8_lossy(v).into_owned()).unwrap_or_default();
    let way = to.split_once("://").map_or(to.as_str(), |(_, rest)| rest.find('/').map_or("", |at| &rest[at..]));
    [way.as_bytes(), b" ", &answer.plain()].concat()
}

/// The same for somebody who reads it. Of a page's tags only the values stay, for a form holds what it is about in those, and
/// scripts stay whole, for many a page holds its data in one. Styles go.
fn legible(told: &[u8]) -> String {
    let page = String::from_utf8_lossy(told);
    let (mut out, mut at, mut styles) = (String::new(), 0, true);
    while let Some(from) = page[at..].find('<').map(|n| at + n) {
        // What only looks like a tag is told as it stands.
        if !page[from + 1..].starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?')) {
            out.push_str(&page[at..=from]);
            at = from + 1;
            continue;
        }
        out.push_str(&page[at..from]);
        out.push(' ');
        let ends = page[from..].find('>').map_or(page.len(), |n| from + n);
        values(&page[from + 1..ends], &mut out);
        at = (ends + 1).min(page.len());
        if styles && page[from + 1..].get(..5).is_some_and(|name| name.eq_ignore_ascii_case("style")) {
            match page[at..].find("</") {
                Some(n) => at += n,
                None => styles = false,
            }
        }
    }
    out.push_str(&page[at..]);
    let plain = [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&nbsp;", " "), ("&amp;", "&")];
    let out = plain.into_iter().fold(out, |out, (coded, sign)| out.replace(coded, sign));
    let out: String = out.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What is left when a part begins in the middle of a tag's name: that is no word of the page.
fn behind_a_tag(part: &[u8]) -> &[u8] {
    let name = part.iter().take_while(|b| b.is_ascii_alphanumeric() || **b == b'/').count();
    if part.get(name) == Some(&b'>') { &part[name + 1..] } else { part }
}

/// The values in a tag, but for those that only say how a page looks.
fn values(tag: &str, out: &mut String) {
    let mut rest = tag;
    while let Some(at) = rest.find('=') {
        let name = rest[..at].split_whitespace().next_back().unwrap_or("").to_ascii_lowercase();
        let after = rest[at + 1..].trim_start();
        let (value, next) = match after.chars().next() {
            Some(q @ ('"' | '\'')) => after[1..].split_once(q).unwrap_or((&after[1..], "")),
            _ => after.split_once(char::is_whitespace).unwrap_or((after, "")),
        };
        if !matches!(name.as_str(), "class" | "style" | "id" | "type" | "rel" | "lang" | "charset") {
            out.push_str(value);
            out.push(' ');
        }
        rest = next;
    }
}

/// What an answer tells somebody who reads it.
pub fn read_as(answer: &Response) -> String {
    legible(&told(answer))
}

/// The beginning and the end of a text that is too long, with what is left out between them: what matters on a page often
/// stands behind a menu.
fn ends_of(text: &str, most: usize) -> String {
    let all = text.chars().count();
    if all <= most {
        return text.to_string();
    }
    let first: String = text.chars().take(most / 2).collect();
    let last: String = text.chars().skip(all - most / 2).collect();
    format!("{first} [… {} characters left out …] {last}", all - most / 2 * 2)
}

/// Both answers to an attack for somebody to look at, and what is the same in them: how many of the words it got then are
/// told now, counted as the judge counts them, and the longest parts of that.
pub fn both(then: &Response, now: &Response) -> Value {
    let (was, now) = (told(then), told(now));
    let [a, b] = [&was, &now].map(|page| compare::words(page));
    let word = |w: &&&[u8]| w.iter().any(u8::is_ascii_alphanumeric);
    let mut there: HashMap<&[u8], usize> = HashMap::new();
    b.iter().filter(word).for_each(|w| *there.entry(w).or_default() += 1);
    let (mut all, mut same) = (0, Vec::new());
    for w in a.iter().filter(word) {
        all += 1;
        if let Some(n) = there.get_mut(w).filter(|n| **n > 0) {
            *n -= 1;
            same.push(String::from_utf8_lossy(w).into_owned());
        }
    }
    let soon = std::time::Instant::now() + std::time::Duration::from_secs(1);
    let ops = similar::capture_diff_slices_deadline(similar::Algorithm::Patience, &a, &b, Some(soon));
    let parts = ops.iter().filter_map(|op| match op {
        similar::DiffOp::Equal { old_index, len, .. } => Some(&a[*old_index..old_index + len]),
        _ => None,
    });
    let mut parts: Vec<(usize, &[&[u8]])> = parts.map(|part| (part.iter().filter(word).count(), part)).collect();
    parts.sort_by_key(|(words, _)| std::cmp::Reverse(*words));
    let parts =
        parts.into_iter().take_while(|(words, _)| *words > 0).map(|(_, part)| legible(behind_a_tag(&part.concat())));
    let mut like: Vec<String> = parts.filter(|part| !part.is_empty()).take(PARTS).collect();
    if like.is_empty() && !same.is_empty() {
        like.push(same.join(" ")); // in another order, or in what is not shown
    }
    let like: Vec<String> = like.iter().map(|part| ends_of(part, KEPT)).collect();
    json!({"same": same.len(), "words": all, "like": like, "was": ends_of(&legible(&was), KEPT), "now": ends_of(&legible(&now), KEPT)})
}

fn quote(text: &Value) -> String {
    let text = text.as_str().unwrap_or("");
    if text.trim().is_empty() { "nothing".into() } else { format!("{:?}", short(text, WIDE)) }
}

fn count(n: u64, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// The points there are to go back to, as somebody reads them.
pub fn points(r: &Value) -> String {
    let all = r["points"].as_array().cloned().unwrap_or_default();
    let mut out: Vec<String> = all
        .iter()
        .map(|p| {
            format!(
                "{}  {}  before request {}{}{}",
                shown(p["at"].as_f64().unwrap_or(0.0)),
                p["point"].as_str().unwrap_or("?"),
                p["next"],
                if p["own"] == true { "" } else { ", asked for" },
                if p["here"] == true { "" } else { ", of an earlier machine" }
            )
        })
        .collect();
    if all.is_empty() {
        out.push("no point yet: there is nothing to go back to".into());
    }
    if let Some(why) = r["trouble"].as_str() {
        out.push(format!("Now {why}"));
    }
    plainly(&out.join("\n"))
}

/// Requests of the journal, as somebody reads them who looks for an attack.
pub fn requests(r: &Value) -> String {
    let all = r["requests"].as_array().cloned().unwrap_or_default();
    let word = |v: &Value| v.as_str().unwrap_or("?").to_string();
    let mut out = Vec::new();
    if r["older"].as_u64().unwrap_or(0) > 0 {
        out.push(format!("{} older ones are not shown: give --since or --only", r["older"]));
    }
    if all.is_empty() {
        out.push("no request in the journal is like that".into());
    }
    // An intruder often is somebody who lacks a header everybody else sends to the same page, or the other way round.
    let page = |q: &Value| format!("{} {}", word(&q["method"]), kind(&word(&q["target"])));
    let carried = |q: &Value| -> BTreeSet<String> { q["headers"].as_array().into_iter().flatten().map(word).collect() };
    let mut headers: HashMap<String, HashMap<String, usize>> = HashMap::new();
    let mut pages: HashMap<String, usize> = HashMap::new();
    for q in &all {
        *pages.entry(page(q)).or_default() += 1;
        let of_page = headers.entry(page(q)).or_default();
        carried(q).into_iter().for_each(|h| *of_page.entry(h).or_default() += 1);
    }
    let apart = |q: &Value| -> String {
        let (n, mine) = (pages[&page(q)], carried(q));
        let mut odd: Vec<(usize, String)> = headers[&page(q)]
            .iter()
            .filter(|(_, with)| **with < n)
            .map(|(h, with)| if mine.contains(h) { (*with, h.clone()) } else { (n - with, format!("no {h}")) })
            .collect();
        odd.sort(); // what the fewest do first
        let odd: Vec<String> = odd.into_iter().take(ODD).map(|(_, h)| h).collect();
        if odd.is_empty() { String::new() } else { format!("  [{}]", odd.join(", ")) }
    };
    out.extend(all.iter().map(|q| {
        let (at, target) = (shown(q["at"].as_f64().unwrap_or(0.0)), short(&word(&q["target"]), WIDE));
        format!("{:>8}  {at}  {}  {} {target}{}", q["no"], q["status"], word(&q["method"]), apart(q))
    }));
    plainly(&out.join("\n"))
}

/// Which requests made a page what it is, as somebody reads it.
pub fn blamed(r: &Value) -> String {
    let word = |v: &Value| v.as_str().unwrap_or("?").to_string();
    let when = |v: &Value| format!("request {} at {}", v["no"], shown(v["at"].as_f64().unwrap_or(0.0)));
    let before = match r["clean"].is_null() {
        true => "the first answer for that page that is known".to_string(),
        false => format!("and not yet in {}", when(&r["clean"])),
    };
    let page = short(&word(&r["page"]), WIDE);
    let mut out = vec![format!("GET {page} {} in {}, {before}", word(&r["sign"]), when(&r["seen"])), String::new()];
    let all = r["blamed"].as_array().cloned().unwrap_or_default();
    out.extend(all.iter().map(|b| {
        let (at, target) = (shown(b["at"].as_f64().unwrap_or(0.0)), short(&word(&b["target"]), WIDE));
        format!("{:>8}  {at}  {}  {} {target}", b["no"], b["status"], word(&b["method"]))
    }));
    let anyway = r["anyway"] == true;
    let (who, them) = match all.len() {
        1 if anyway => ("This request brought it to light".to_string(), "it"),
        1 => ("This request did it".to_string(), "it"),
        n if anyway => (format!("These {n} brought it to light"), "them"),
        n => (format!("Each of these {n} did it by itself"), "them"),
    };
    let reads = all.iter().any(|b| b["method"] == "GET");
    let among = match r["suspects"].as_u64() {
        Some(n) if n > all.len() as u64 && reads => format!(", among all {n} in between"),
        Some(n) if n > all.len() as u64 => format!(", among {n} in between that may write"),
        _ => String::new(),
    };
    let without = match r["more"] == true {
        true => format!("There may be more: a twin without {them} came to the same"),
        false if anyway => format!(
            "A twin without {them} came to the same a day later, so somebody before that may have done it, or time alone"
        ),
        false => format!("A twin without {them} never came to that"),
    };
    out.extend([String::new(), format!("{who}{among}. {without}.")]);
    if let Some(n) = r["idle"].as_u64().filter(|n| *n > 0) {
        out.push(format!(
            "Before request {}, {n} reads were left out, for nobody needed later what they told. If one of them \
             did more than tell, such as a link that deletes, this may be wrong.",
            r["from"]
        ));
    }
    if r["put_away"] == true {
        out.push("It came to light only later: until then others were still given a page from before that.".into());
    }
    if r["alone"] == true {
        out.push("Nobody saw that page both with and without it, so it may be so for this one visitor alone.".into());
    }
    for left in r["left_behind"].as_array().into_iter().flatten() {
        out.push(format!("Still there: {}", word(left)));
    }
    out.push(format!("If it was a break-in, a patch goes in from before it with:\n\n  {}", word(&r["patch"])));
    plainly(&out.join("\n"))
}

/// A report as somebody reads it.
pub fn text(r: &Value) -> String {
    let word = |v: &Value| v.as_str().unwrap_or("?").to_string();
    let (control, candidate) = (&r["control"], &r["candidate"]);
    let changed = |t: &Value| t["changed"].as_u64().unwrap_or(0);
    let agreed = control["agreed"].as_array().cloned().unwrap_or_default();
    let mut out = vec![
        format!(
            "{} run {}: {}",
            word(&r["machine"]),
            r["run"],
            r["why"].as_str().or(r["error"].as_str()).unwrap_or("?")
        ),
        String::new(),
        format!(
            "  patch    {}{}",
            r["patch"]["in"].as_str().map(|machine| format!("in {machine}: ")).unwrap_or_default(),
            short(r["patch"]["command"].as_str().unwrap_or("it did not run"), WIDE)
        ),
        format!(
            "  replay   {} since {}{}, in {:.0} s",
            count(candidate["replayed"].as_u64().unwrap_or(0), "request"),
            word(&r["point"]),
            r["point_at"].as_f64().map(|at| format!(" of {}", shown(at))).unwrap_or_default(),
            r["seconds"].as_f64().unwrap_or(0.0)
        ),
        match changed(control) {
            0 if control["replayed"].as_u64() > control["unknown"].as_u64().or(Some(0)) => {
                let exactly = if agreed.is_empty() { "exactly " } else { "" };
                format!(
                    "  witness  the unpatched twin answered {exactly}as the machine did, so the replay can be trusted"
                )
            }
            0 => "  witness  nothing was replayed and compared, so nothing shows whether to trust it".into(),
            n => format!("  witness  the unpatched twin changed {}: DO NOT TRUST THIS REPLAY", count(n, "answer")),
        },
    ];
    if changed(control) > 0 {
        out.push(
            "           Is that a thing the application decides by chance, such as who was faster? Then name the line it \
             stands on with --accept line:TEXT, and it is compared on no machine"
                .into(),
        );
    }
    let (unknown, never) =
        (candidate["unknown"].as_u64().unwrap_or(0), candidate["never_arrived"].as_u64().unwrap_or(0));
    if unknown + never > 0 {
        out.insert(
            4,
            format!(
                "  silence  {} had no answer to compare with: {unknown} replayed all the same, {never} left out, \
                 because the machine never got them",
                count(unknown + never, "request")
            ),
        );
    }
    let left: Vec<u64> = r["left_out"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
    if !left.is_empty() && changed(control) == 0 {
        out.push(format!(
            "  left out {}, whose answer never came: without it the unpatched twin agrees with the machine, and with it \
             it does not, so the machine never got it",
            numbers(&left)
        ));
    }
    let moved: Vec<u64> = r["other_second"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
    if !moved.is_empty() {
        out.push(format!(
            "  second   one turned while the machine was at {}. This is the replay on the other side of it, for on the \
             first the unpatched twins made a code that was not the machine's",
            numbers(&moved)
        ));
    }
    let hasty: Vec<u64> = r["in_haste"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
    if !hasty.is_empty() {
        out.push(format!(
            "  twice    replayed at full speed, the patched twin told something else at {}. This is the replay in step \
             with the visitors, for the application works on after it answered, patched or not",
            numbers(&hasty)
        ));
    }
    let anew: Vec<&str> = candidate["made_anew"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !anew.is_empty() {
        out.push(format!(
            "  left out what the application makes anew for every answer: {}",
            short(&anew.join(", "), WIDE)
        ));
    }
    let heard = candidate["moments"].as_u64().unwrap_or(0);
    if heard > 0 {
        out.push(format!(
            "  another unpatched twin told {} just as the patched one did, given a moment: not the patch's doing",
            count(heard, "answer")
        ));
    }
    // Whoever reads this knows better than uchron whether that can be.
    for a in agreed.iter().take(NAMED) {
        let told = |n: usize| short(&word(&a["first"][n]), 40);
        out.push(format!(
            "  but for  request {}, {} {}: the journal says {:?}, and the unpatched twin {:?}. Asked once more, the machine \
             says the same as the twin: it had answered before it was done, or the journal is not what it told",
            a["no"],
            word(&a["method"]),
            short(&word(&a["target"]), 60),
            told(0),
            told(1)
        ));
    }
    if agreed.len() > NAMED {
        out.push(format!("           and {} more like it", agreed.len() - NAMED));
    }
    let attack = &r["attack"];
    if !attack.is_null() {
        let number = |k: &str| attack[k].as_array().map_or(0, Vec::len) as u64;
        out.push(format!(
            "  attack   {}, named by {}; the patched twin answered {} otherwise",
            count(number("requests"), "request"),
            short(&word(&attack["named"]), 30),
            number("fended")
        ));
        let mut became: BTreeMap<String, Vec<u64>> = BTreeMap::new();
        for f in attack["became"].as_array().into_iter().flatten() {
            let (was, now) = (&f["status"][0], &f["status"][1]);
            let how =
                if was == now { format!("still {now}, with other content") } else { format!("{was} became {now}") };
            became.entry(how).or_default().extend(f["no"].as_u64());
        }
        for (how, all) in &became {
            let look = match how.starts_with("still") || how == "304 became 200" {
                true => ": look whether that is a no",
                false => "",
            };
            out.push(format!("           {how}, for {}{look}", numbers(all)));
            if !look.is_empty() {
                out.extend(looks(attack, all));
            }
        }
        let silent: Vec<u64> = attack["silent"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
        if !silent.is_empty() {
            out.push(format!(
                "           turned away then and answered alike now, or never known: {}. These do not show whether the \
                 hole is closed",
                numbers(&silent)
            ));
        }
        out.push(format!(
            "  undone   {} the patched twin gave as in the history without the attack",
            count(attack["undone"].as_u64().unwrap_or(0), "answer")
        ));
    }
    for (i, line) in inside::lines(&r["inside"]).iter().enumerate() {
        out.push(format!("  {}   {line}", if i == 0 { "inside" } else { "      " }));
    }
    out.extend(stolen::lines(&r["stolen"]));
    if let Some(why) = r["restart"]["why"].as_str() {
        let took = r["restart"]["seconds"].as_f64().map(|s| format!(" It took {s:.0} s")).unwrap_or_default();
        out.push(format!("  restart  {why}.{took}"));
    }
    for against in r["against"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        out.push(format!("  against  {against}"));
    }
    let (accepted, groups): (Vec<Value>, Vec<Value>) =
        candidate["groups"].as_array().cloned().unwrap_or_default().into_iter().partition(|g| g["expected"] == true);
    if groups.is_empty() && accepted.is_empty() {
        let and = if attack.is_null() { "" } else { " otherwise" };
        out.push(format!("  patched  the patched twin{and} answered exactly as the machine did"));
    } else if groups.is_empty() {
        out.push("  patched  every change of the patch itself is one you expect:".into());
    } else {
        let n: BTreeSet<u64> =
            groups.iter().filter_map(|g| g["requests"].as_array()).flatten().filter_map(Value::as_u64).collect();
        let (n, g) = (count(n.len() as u64, "answer"), count(groups.len() as u64, "group"));
        out.push(format!("  patched  the patched twin changed {n}, in {g}:"));
    }
    for (i, g) in groups.iter().enumerate() {
        let (before, after) = (&g["status"][0], &g["status"][1]);
        let status =
            if before == after { format!("still {after}, other content") } else { format!("{before} became {after}") };
        let requests: Vec<String> = g["requests"].as_array().into_iter().flatten().map(Value::to_string).collect();
        let rest = requests.len().saturating_sub(NAMED);
        let named = requests[..requests.len() - rest].join(", ");
        out.push(String::new());
        out.push(format!("  {}. {} × {}", i + 1, requests.len(), short(&word(&g["what"]), WIDE)));
        out.push(format!(
            "     {status}; {} {named}{}",
            if requests.len() == 1 { "request" } else { "requests" },
            if rest > 0 { format!(" and {rest} more") } else { String::new() }
        ));
        if before == after
            && let (Some(a), Some(b)) = (g["example"][0].as_str(), g["example"][1].as_str())
        {
            let reads = g["reads"].as_str().map_or(String::new(), |r| format!(", as in {:?}", short(r, 40)));
            out.push(format!("     for example {:?} became {:?}{reads}", short(a, 30), short(b, 30)));
        }
        let only: Vec<&str> =
            g["only_these_carry"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        if !only.is_empty() {
            out.push(format!("     not every changed request carries: {}", short(&only.join(", "), WIDE)));
        }
        out.push(format!("     as expected?  --accept '{}'", word(&g["accept"])));
    }
    if !accepted.is_empty() && !groups.is_empty() {
        out.push("\n  expected, by your rules:".into());
    }
    for g in &accepted {
        let example = match (g["example"][0].as_str(), g["example"][1].as_str()) {
            (Some(a), Some(b)) => format!(", such as {:?} for {:?}", short(b, 24), short(a, 24)),
            _ => String::new(),
        };
        out.push(format!("  {} × {}{example}", g["count"], short(&word(&g["what"]), 48)));
    }
    plainly(&out.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{judge::judge, rules::Rule};

    fn change(method: &str, target: &str, status: (u16, u16), marks: &[&str], diff: (&str, &str)) -> Change {
        Change {
            method: method.into(),
            target: target.into(),
            marks: marks.iter().map(|m| m.to_string()).collect(),
            status,
            alike: false,
            diffs: vec![Diff { was: diff.0.into(), now: diff.1.into(), ..Diff::default() }],
            question: None,
            response: None,
            still: vec![],
            turned: 0.0,
        }
    }

    fn requests(g: &Value) -> Vec<u64> {
        g["requests"].as_array().unwrap().iter().map(|n| n.as_u64().unwrap()).collect()
    }

    /// Every changed answer is in a group, each group's rule touches the answers of that group and no other, and with
    /// all the rules together nothing is left to accept.
    fn sound(changed: &BTreeMap<u64, Change>, groups: &[Value]) {
        let all: BTreeSet<u64> = groups.iter().flat_map(requests).collect();
        assert_eq!(all.into_iter().collect::<Vec<_>>(), changed.keys().copied().collect::<Vec<_>>());
        let rules = |g: &Value| Rule::parse(g["accept"].as_str().unwrap()).unwrap();
        for g in groups {
            assert_eq!(g["count"].as_u64(), Some(requests(g).len() as u64));
            let touches = |(no, c): &(&u64, &Change)| {
                c.diffs.iter().any(|d| rules(g).iter().any(|r| r.covers(**no, &c.target, &c.marks, d)))
            };
            let accepted: Vec<u64> = changed.iter().filter(touches).map(|(no, _)| *no).collect();
            assert_eq!(accepted, requests(g), "the rule of {} takes its own group and no other", g["what"]);
        }
        let everything: Vec<Rule> = groups.iter().flat_map(rules).collect();
        assert!(judge(changed, None, &[], &everything).against.is_empty());
    }

    /// The report stands on the screen above the patch. What an agent wrote, or an intruder in a page, may hide neither.
    #[test]
    fn nothing_in_a_report_is_an_order_to_a_terminal() {
        let orders = "# tidy \u{1b}[8m\u{202e}\nrm /x";
        let changed = BTreeMap::from([
            (1, change("GET", "/a", (200, 200), &[], ("was \u{1b}[8m", "is now"))),
            (2, change("GET", "/b/c", (200, 200), &[], ("was \u{1b}[8m", "is now"))),
        ]);
        let g = groups(&changed);
        assert_eq!(g[0]["accept"], "1,2", "a rule that nobody can read is none to copy");
        let r = json!({"machine": "shop", "run": 3, "why": orders, "point": "pnt_1", "patch": {"command": orders, "exit": 0},
            "control": {"changed": 0, "replayed": 3}, "candidate": {"replayed": 3, "groups": g}, "attack": null,
            "against": [orders]});
        let blame = json!({"page": orders, "sign": orders, "patch": orders, "blamed": [{"no": 1, "target": orders}]});
        let asked = json!({"requests": [{"no": 1, "method": "GET", "target": orders, "headers": [orders]}]});
        for told in [text(&r), blamed(&blame), super::requests(&asked), crate::html::page(&r)] {
            assert!(told.contains("[8m") && plainly(&told) == told, "{told:?}");
        }
    }

    #[test]
    fn a_hundred_broken_static_files_are_one_group() {
        let changed: BTreeMap<u64, Change> = (0..115)
            .map(|n| {
                let file = ["vendor", "light", "print"][n as usize % 3];
                let target = format!("/css/v-a1b2c3/{file}.min.css");
                (n * 2 + 7, change("GET", &target, (200, 404), &["host", "cookie"], ("status 200", "status 404")))
            })
            .collect();
        let g = groups(&changed);
        sound(&changed, &g);
        assert_eq!(g.len(), 1);
        assert_eq!(
            (g[0]["what"].as_str(), g[0]["accept"].as_str()),
            (Some("GET /css/v-a1b2c3/*.css"), Some("path:/css/v-a1b2c3/"))
        );
    }

    #[test]
    fn an_intruder_is_not_mixed_with_honest_visitors_of_the_same_page() {
        let form = |project: u8| format!("/?controller=TaskCreationController&action=show&project_id={project}");
        let honest = &["host", "cookie"][..];
        let changed = BTreeMap::from([
            (4, change("POST", "/old/eval-stdin.php", (200, 200), &["host", "x-guest"], ("in", ""))),
            (5, change("GET", "/assets/door.php", (200, 404), &["host", "x-guest"], ("status 200", "status 404"))),
            (6, change("GET", &form(1), (200, 200), honest, ("3 tasks", "4 tasks"))),
            (7, change("GET", &form(2), (200, 200), honest, ("8 tasks", "9 tasks"))),
            (8, change("GET", &form(2), (200, 200), &["host", "x-guest"], ("9 tasks", "7 tasks"))),
        ]);
        let g = groups(&changed);
        sound(&changed, &g);
        assert_eq!(g.len(), 4);
        assert_eq!(requests(&g[0]), vec![6, 7], "one kind of page, whatever its number");
        assert!(g.iter().any(|g| requests(g) == [8] && g["only_these_carry"][0] == "x-guest"));
    }

    #[test]
    fn one_change_on_every_page_is_one_group() {
        let version = ("1.2.60", "1.2.61");
        let changed: BTreeMap<u64, Change> = (0..40)
            .map(|n| {
                let target = ["/", "/boards", "/help/1", "/people?page=2"][n as usize % 4];
                (n, change("GET", target, (200, 200), &["host"], version))
            })
            .collect();
        let g = groups(&changed);
        sound(&changed, &g);
        assert_eq!((g.len(), g[0]["what"].as_str()), (1, Some("the same change on 4 kinds of page")));
        assert_eq!(g[0]["accept"], "change:1.2.60=>1.2.61");
    }

    #[test]
    fn a_new_version_on_every_page_does_not_hide_what_else_changed() {
        let changed: BTreeMap<u64, Change> = (0..12)
            .map(|n| {
                let target = ["/", "/boards", "/issues/1"][n as usize % 3];
                let mut c = change("GET", target, (200, 200), &["host"], ("28.4.0", "28.5.0"));
                if target == "/boards" {
                    c.diffs.push(Diff { was: "".into(), now: "\n\t".into(), ..Diff::default() });
                }
                if n == 5 {
                    c.diffs.push(Diff { was: "3 open".into(), now: "4 open".into(), ..Diff::default() });
                }
                (n, c)
            })
            .collect();
        let g = groups(&changed);
        sound(&changed, &g);
        let told: Vec<(usize, &str)> = g.iter().map(|g| (requests(g).len(), g["accept"].as_str().unwrap())).collect();
        assert_eq!(told, [(12, "change:28.4.0=>28.5.0"), (4, "blanks"), (1, "5")]);
    }

    #[test]
    fn the_text_fits_on_a_screen_and_says_whether_to_trust_it() {
        let changed: BTreeMap<u64, Change> = (0..90)
            .map(|n| (n, change("GET", &format!("/css/a{n}.css"), (200, 404), &["host"], ("status 200", "status 404"))))
            .collect();
        let mut r = json!({"machine": "shop", "run": 3, "why": "nothing swapped", "point": "pnt_1", "seconds": 61.5,
            "patch": {"command": "dpkg -i nginx.deb"}, "control": {"changed": 0, "replayed": 200},
            "candidate": {"changed": 90, "replayed": 200, "groups": groups(&changed)}});
        let page = text(&r);
        assert!(page.lines().count() <= 40 && page.contains("can be trusted"), "{page}");
        assert!(
            page.contains("90 × GET /css/*.css") && page.contains("and 85 more") && page.contains("200 became 404"),
            "{page}"
        );
        r["control"]["changed"] = json!(1);
        assert!(text(&r).contains("DO NOT TRUST"));
    }

    #[test]
    fn a_request_is_shown_with_what_tells_it_from_others_for_the_same_page() {
        let ask = |no: u64, target: &str, headers: &[&str]| json!({"no": no, "at": 0.0, "status": 200, "method": "POST", "target": target, "headers": headers});
        let all = json!({"older": 0, "requests": [ask(3, "/old/rename", &["host", "x-key"]), ask(4, "/old/rename", &["host"]),
            ask(5, "/old/rename", &["host", "x-key"]), ask(6, "/", &["host", "cookie"])]});
        let told = super::requests(&all);
        let lines: Vec<&str> = told.lines().collect();
        assert!(lines[0].ends_with("/old/rename  [x-key]") && lines[1].ends_with("[no x-key]"), "{told}");
        assert!(lines[3].ends_with("POST /"), "{told}");
    }

    #[test]
    fn a_new_gate_goes_on_after_the_newest_report() {
        let dir = std::env::temp_dir().join(format!("uchron-reports-{}", std::process::id()));
        assert_eq!(last_run(&dir), 0);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["run-2.json", "run-10.json", "run-x.json", "notes"] {
            std::fs::write(dir.join(name), "{}").unwrap();
        }
        assert_eq!(last_run(&dir), 10);
        assert_eq!((read(&dir, None).unwrap(), read(&dir, Some(2)).unwrap()), (json!({}), json!({})));
        assert!(read(&dir, Some(3)).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_page_on_which_the_journal_and_the_machine_disagree_is_named() {
        let mut r = json!({"machine": "shop", "run": 1, "why": "swapped", "point": "pnt_1", "candidate": {"replayed": 9, "changed": 0},
            "control": {"changed": 0, "replayed": 9, "agreed": []}});
        assert!(text(&r).contains("the unpatched twin answered exactly as"));
        r["control"]["agreed"] = json!([{"no": 61, "method": "GET", "target": "/board", "first": ["other", "order"]}]);
        let told = text(&r);
        assert!(
            told.contains("the unpatched twin answered as the")
                && told.contains("request 61, GET /board: the journal says \"other\""),
            "{told}"
        );
    }

    #[test]
    fn a_page_that_says_no_first_and_goes_on_as_before_is_shown_as_that() {
        let of_body =
            |status: u16, body: String| Response { status, reason: "OK".into(), headers: vec![], body: body.into() };
        let page = |first: &str| {
            let all = "<title>Shop</title><style>b{color:red}</style><h1>Customers</h1><ul><li>ana smith, card 4111</li>\
                       <li>bob jones, card 4222, a &lt; b</li></ul><script>let x = 1 < 2;</script><p>bye</p>";
            of_body(200, format!("{first}{all}"))
        };
        let both = both(&page(""), &page("<p>Access denied. Please log in.</p>"));
        assert_eq!((&both["same"], &both["words"]), (&json!(37), &json!(37)), "{both}");
        assert!(
            both["like"][0].as_str().unwrap().contains("ana smith, card 4111 bob jones, card 4222, a < b"),
            "{both}"
        );
        assert!(!both.to_string().contains("color"), "{both}");
        let of = |both: Value, more: u64| {
            text(&json!({"attack": {"named": "0", "requests": [0], "unsure": [0], "became": [
                {"no": 0, "status": [200, 200], "told": [["", "Access denied."]], "more": more, "both": both}]}}))
        };
        let told = of(both, 2);
        for part in [
            "0: nothing became \"Access denied.\"",
            "0: and 2 places more",
            "STILL TOLD AS THEN: 37 of 37 words",
            "ana smith, card 4111",
        ] {
            assert!(told.contains(part), "{part} not in {told}");
        }
        let gone = super::both(&page(""), &of_body(200, "no".into()));
        assert!(of(gone, 0).contains("none of its 37 words is told any more"));
        let known = of_body(304, String::new());
        assert!(of(super::both(&known, &page("")), 0).contains("told nothing then, and now \"Shop Customers ana"));
        assert!(of(Value::Null, 0).contains("was not kept"));
    }
    /// The judge counts words also where nobody reads them on a page. A report that did not would say that nothing is left of
    /// an answer that still hands out everything.
    #[test]
    fn what_is_still_told_is_counted_as_the_judge_counts_it_whatever_the_answer_looks_like() {
        let rows = r#"[{"name":"ana","card":"4111","street":"mill7"},{"name":"bob","card":"4222","street":"lane9"}]"#;
        let form =
            "<form><input name=name value=\"ana smith\"><input name=card value='4111 2222'><input value=mill7></form>";
        let page = |status, to: &str, body: String| {
            let headers = if to.is_empty() { vec![] } else { vec![("Location".to_string(), to.as_bytes().to_vec())] };
            Response { status, reason: "OK".into(), headers, body: body.into() }
        };
        let far = "/files/all-customers.csv?key=letmein";
        for (then, now, kept) in [
            (
                page(200, "", format!("{{\"ok\":true,\"customers\":{rows}}}")),
                page(200, "", format!("{{\"ok\":false,\"error\":\"denied\",\"customers\":{rows}}}")),
                "4111",
            ),
            (
                page(200, "", format!("<h1>Profile</h1>{form}")),
                page(200, "", format!("<h1>Denied</h1>{form}")),
                "4111 2222",
            ),
            (
                page(200, "", format!("<h1>Customers</h1><script>window.data={rows}</script>")),
                page(200, "", format!("<h1>Denied</h1><script>window.data={rows}</script>")),
                "4222",
            ),
            (page(302, far, String::new()), page(302, &format!("http://shop{far}"), "Denied".into()), "letmein"),
            (
                page(200, "", format!("<nav>{}</nav><p>ana smith card 4111</p>", "menu entry ".repeat(400))),
                page(
                    200,
                    "",
                    format!("<h1>Denied</h1><nav>{}</nav><p>ana smith card 4111</p>", "menu entry ".repeat(400)),
                ),
                "card 4111",
            ),
        ] {
            let both = both(&then, &now);
            let (same, words) = (both["same"].as_u64().unwrap(), both["words"].as_u64().unwrap());
            assert!(same * 2 >= words && same > 0, "{both}");
            for side in ["was", "now"] {
                assert!(both[side].as_str().unwrap().contains(kept), "{side}: {both}");
            }
            let became = json!([{"no": 7, "status": [then.status, now.status], "told": [], "more": 0, "both": both}]);
            let told = text(&json!({"attack": {"named": "7", "requests": [7], "unsure": [7], "became": became}}));
            let still: Vec<&str> = told.lines().filter(|l| l.contains("  7:")).collect();
            assert!(still[0].contains("STILL TOLD AS THEN"), "{told}");
            assert!(still[1..].iter().any(|l| l.contains(kept)), "{kept} not in {told}");
        }
        // What only decorates, and a page that never ends one of its parts.
        assert_eq!(legible(b"<b class=x>a</b> 1 < 2 <style>b{c:d}</style>e"), "a 1 < 2 e");
        assert_eq!(legible(b"<style>all of it"), "all of it");
        let began = std::time::Instant::now();
        assert!(!legible("<script><style>".repeat(100_000).as_bytes()).contains('<'));
        assert!(began.elapsed().as_secs() < 5, "{:?}", began.elapsed());
    }

    #[test]
    fn those_that_somebody_has_to_accept_are_shown_first_and_never_left_out() {
        let one = |no: u64| {
            let told = [["b", "x"], ["d", "y"], ["f", "z"], ["h", "q"]];
            json!({"no": no, "status": [200, 200], "told": told, "more": 1, "both": {"same": 3, "words": 5, "like": ["it"]}})
        };
        let became: Vec<Value> = (1..=40).map(one).collect();
        let unsure: Vec<u64> = (25..=40).collect();
        let told = text(&json!({"attack": {"named": "1", "requests": [1], "unsure": unsure, "became": became}}));
        for no in 25..=40 {
            assert!(told.contains(&format!("             {no}: STILL TOLD")), "{no} not in {told}");
        }
        assert!(told.contains("and more, in the file of this report") && !told.contains(" 1: STILL"), "{told}");
    }

    #[test]
    fn whoever_has_to_say_whether_it_is_a_no_is_shown_what_the_attack_would_be_told() {
        let told = json!([["the book of all customers", "you may not\u{1b}[2J see this"], ["", "sorry"]]);
        let mut r = json!({"attack": {"named": "40,41", "requests": [40, 41], "became": [
            {"no": 40, "status": [200, 200], "told": told},
            {"no": 41, "status": [200, 403], "told": [["the book", "not for you"]]}]}});
        let page = text(&r);
        assert!(page.contains("still 200, with other content, for request 40: look whether that is a no"), "{page}");
        assert!(page.contains("40: \"the book of all customers\" became \"you may not\\u{1b}[2J see this\""), "{page}");
        assert!(page.contains("40: nothing became \"sorry\"") && !page.contains("not for you"), "{page}");
        let one = |no: u64| json!({"no": no, "status": [200, 200], "told": [["a", "b"]]});
        r["attack"]["became"] = (0..50).map(one).collect();
        let page = text(&r);
        assert!(page.contains(" 19: \"a\" became \"b\"") && !page.contains(" 20: \"a\""), "{page}");
        assert!(page.contains("and more, in the file of this report"), "{page}");
    }

    #[test]
    fn who_is_to_blame_is_told_with_what_speaks_for_it() {
        let look = |no: u64| json!({"no": no, "at": 5.0});
        let one = json!({"no": 92, "at": 5.0, "status": 200, "method": "POST", "target": "/old/rename.php"});
        let mut r = json!({"page": "/", "sign": "shows \"bad\"", "seen": look(93), "clean": look(90), "blamed": [one], "more": false,
                           "suspects": 2, "alone": false, "patch": "uchron patch shop --attack 92"});
        let said = blamed(&r);
        for part in [
            "GET / shows \"bad\" in request 93 at",
            "not yet in request 90",
            "POST /old/rename.php",
            "This request did it, among 2",
            "A twin without it never came",
            "uchron patch shop --attack 92",
        ] {
            assert!(said.contains(part), "{part} is missing:\n{said}");
        }
        r["anyway"] = json!(true);
        let light = blamed(&r);
        assert!(light.contains("brought it to light, among 2") && light.contains("or time alone"), "{light}");
        assert!(!light.contains("did it,") && !light.contains("never came"), "{light}");
        r["anyway"] = json!(false);
        assert!(!said.contains("one visitor") && !said.contains("left out") && !said.contains("came to light"));
        r["put_away"] = json!(true);
        assert!(blamed(&r).contains("came to light only later"));
        r["idle"] = json!(7);
        r["from"] = json!(91);
        let said = blamed(&r);
        assert!(said.contains("Before request 91, 7 reads were left out"), "{said}");
        (r["clean"], r["alone"], r["more"], r["suspects"]) = (Value::Null, json!(true), json!(true), json!(2));
        r["blamed"] = json!([one, one]);
        let said = blamed(&r);
        for part in [
            "the first answer for that page",
            "Each of these 2 did it by itself. There may be more",
            "this one visitor alone",
        ] {
            assert!(said.contains(part), "{part} is missing:\n{said}");
        }
        (r["anyway"], r["more"]) = (json!(true), json!(false));
        let light = blamed(&r);
        assert!(light.contains("These 2 brought it to light") && !light.contains("by itself"), "{light}");
        r["blamed"][1]["method"] = json!("GET");
        r["suspects"] = json!(9);
        assert!(blamed(&r).contains("among all 9 in between"), "a read may have done it, too");
    }
}
