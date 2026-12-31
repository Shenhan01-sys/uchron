//! Which keys left with the answers to a break-in. What was stolen cannot be brought back, but a key can be changed by
//! somebody who knows which one it is.
//!
//! Only the journal is read: the answers to the requests that `--attack` names, held against what everybody else sent
//! through the gate, and against what keys usually look like. Reports are shown to others, so a key is told by its kind,
//! the name it stood behind and the requests that got it. Its value is told nowhere, and it is taken out of everything
//! else in the report as well: of an attack that is answered otherwise now, a report tells what it was answered then.

mod keys;

use super::{Flow, PatchAsk, SAID, Verdict};
use crate::{
    Res,
    http1::{Request, Response},
    judge::numbers,
    record::{Fate, Record},
    rules::Rule,
    secrets::{Secrets, Sent, sent, unescaped},
    twin::marks,
};
use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};
use flate2::read::MultiGzDecoder;
use keys::{Kind, Taken, find_keys, name_before, named, plain};
use memchr::memmem;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    io::Read,
    sync::{Arc, Mutex},
    time::Duration,
};

/// How long all of it may take. The twins are gone by then and the gate is open, so only the report waits for it.
const PATIENCE: Duration = Duration::from_secs(20);
/// What a visitor may want of a page. Anything else that stands there is their own word.
const METHODS: [&str; 9] = ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "TRACE", "CONNECT"];
/// How much of one answer is looked at, and how much of all of them.
const LARGE: usize = 8 << 20;
const ALL: usize = 128 << 20;
/// How far back from the point others are listened to, for whoever signed in before it is signed in still.
const EARLIER: u64 = 50_000;
const EARLIER_BYTES: usize = 64 << 20;
const AT_ONCE: usize = 1 << 20;
/// How much of what the intruder sent is kept, of one request and of all.
const SENT: usize = 1 << 20;
const ALL_SENT: usize = 16 << 20;
/// How many keys are told apart, and how many lines the report has for them.
const MOST: usize = 20_000;
const LINES: usize = 100;
/// How much of all their values a part of a page is held against.
const VALUES: usize = 256 << 10;
/// A part that is shorter says nothing of the value it is from.
const PART: usize = 6;
/// So much of an address stands in a report.
const TARGET: usize = 120;
/// A run of letters and digits this long in an answer may be a file in another writing, as an intruder asks for it whom
/// the server would not give the file as it is.
const WRAPPED: usize = 100;

type Error = Box<dyn std::error::Error + Send + Sync>;

/// What stands in a report where a key stood.
const GONE: &str = "«left out»";
const ALL_GONE: &str = "(left out, for a key stood in it, or may have)";

/// A key in the answer to one request.
#[derive(PartialEq, Eq, Hash)]
struct Theft {
    no: u64,
    kind: Kind,
    /// The name it stood behind, and whether that is the name of a header.
    name: Option<String>,
    header: bool,
    /// The number its value has in here.
    value: usize,
}

/// What was found, for the report and for what must not be in it.
#[derive(Default)]
pub struct Stolen {
    told: Option<Value>,
    /// The requests whose answers had keys in them. Without a list, any may have.
    with_keys: Option<BTreeSet<u64>>,
    /// Those of them that were not read, or not to their end. Any may have a key where nobody looked.
    unread: BTreeSet<u64>,
    values: Secrets,
    /// All values in one text, one below the other.
    together: String,
}

/// What an answer says, as far as it can be read, and whether that is all of it.
fn opened(answer: &Response) -> (Vec<u8>, bool) {
    let coding = answer.headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case("content-encoding"));
    let coding: Vec<String> = coding
        .map(|(_, v)| String::from_utf8_lossy(v).trim().to_ascii_lowercase())
        .filter(|c| c != "identity")
        .collect();
    let packed = match coding.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        // A backup is packed by itself.
        [] | [""] => answer.body.starts_with(&[0x1f, 0x8b]),
        ["gzip" | "x-gzip"] => true,
        _ => return (Vec::new(), false),
    };
    let (mut out, room) = (Vec::new(), LARGE as u64 + 1);
    let whole = match packed {
        true => MultiGzDecoder::new(answer.body.as_slice()).take(room).read_to_end(&mut out).is_ok(),
        false => answer.body.as_slice().take(room).read_to_end(&mut out).is_ok(),
    };
    let large = out.len() > LARGE;
    out.truncate(LARGE);
    let begins = |all: &[&[u8]]| all.iter().any(|b| out.starts_with(b));
    // An archive, a compression uchron does not read, or a text of two bytes for each letter.
    let closed = begins(&[b"PK\x03\x04", b"BZh", b"\xfd7zXZ", b"7z\xbc\xaf", b"Rar!", b"\x28\xb5\x2f\xfd", b"%PDF"])
        || begins(&[b"\xff\xfe", b"\xfe\xff", b"\x1f\x8b"]);
    (out, whole && !large && !closed && !answer.streams())
}

/// Every file in a text that was put into letters and digits.
fn unwrapped(text: &[u8]) -> Vec<String> {
    let sign = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/');
    let runs = text.split(|b| !sign(b)).filter(|run| run.len() >= WRAPPED);
    let read = |run: &[u8]| {
        let whole = &run[..run.len() - usize::from(run.len() % 4 == 1)];
        let text = String::from_utf8(STANDARD_NO_PAD.decode(whole).ok()?).ok()?;
        (!text.contains(|c: char| c.is_control() && !c.is_whitespace())).then_some(text)
    };
    runs.filter_map(read).collect()
}

/// Whether a text is a page that somebody opens in a browser.
fn is_page(text: &str) -> bool {
    let first = String::from_utf8_lossy(&text.as_bytes()[..text.len().min(2048)]).to_ascii_lowercase();
    ["<html", "<!doctype html", "<head", "<body"].iter().any(|tag| first.contains(tag))
}

/// Whether a value stands by itself, and is not a part of a longer word.
fn alone(text: &[u8], at: &std::ops::Range<usize>) -> bool {
    let word = |i: usize| text.get(i).is_some_and(u8::is_ascii_alphanumeric);
    let coded = at.start > 1 && text[at.start - 2] == b'\\';
    !(at.start > 0 && word(at.start - 1) && word(at.start) && !coded) && !(word(at.end) && word(at.end - 1))
}

/// What kind of key it is that somebody sent under this name, and whether its value is telling enough to be looked for
/// where no name stands before it. Everybody has a cookie for the colours, and somebody the password `order`.
fn of_somebody(how: Sent, name: &str, value: &str) -> Option<(Kind, bool)> {
    let has = |of: fn(&u8) -> bool| value.bytes().any(|b| of(&b));
    let letters = has(u8::is_ascii_alphabetic);
    let mixed = letters && has(u8::is_ascii_digit);
    let telling = value.len() >= 8 && letters && !value.bytes().all(|b| b.is_ascii_alphabetic());
    let kind = by(how, name)?;
    match kind {
        Kind::VisitorSession if how == Sent::Cookie && keys::by_name(name).is_none() => {
            let counts_visits = name.starts_with(['_', 'g']) && name.contains("_g") || name.starts_with("_f");
            (value.len() >= 16 && mixed && !counts_visits).then_some((kind, true))
        }
        Kind::VisitorPassword => Some((kind, telling)),
        _ => Some((kind, telling && (mixed || value.len() >= 12))),
    }
}

/// What kind of key somebody sends so. A code against forged forms is none: it is good for one form of one visitor.
fn by(how: Sent, name: &str) -> Option<Kind> {
    let low = name.to_ascii_lowercase();
    if ["csrf", "xsrf", "authenticity", "captcha"].iter().any(|w| low.contains(w)) {
        return None;
    }
    let ends_so = ["key", "auth"].iter().any(|w| low.rsplit(['-', '_']).next() == Some(w));
    match how {
        Sent::Cookie => Some(Kind::VisitorSession),
        Sent::Password => Some(Kind::VisitorPassword),
        Sent::Login => Some(Kind::VisitorKey),
        Sent::Header => (ends_so || keys::by_name(name).is_some()).then_some(Kind::VisitorKey),
        Sent::Field => keys::by_name(name).map(|kind| match kind {
            Kind::Password => Kind::VisitorPassword,
            Kind::Session => Kind::VisitorSession,
            _ => Kind::VisitorKey,
        }),
    }
}

/// The same value as other pages write it: between tags, in a JSON, and what it means where it was found so.
fn written(value: &str) -> Vec<String> {
    let signs = [('&', "&amp;"), ('<', "&lt;"), ('>', "&gt;"), ('"', "&quot;"), ('\'', "&#039;")];
    let tagged = signs.iter().fold(value.to_string(), |v, (sign, coded)| v.replace(*sign, coded));
    let read =
        signs.iter().rev().fold(value.replace("&#39;", "'"), |v, (sign, coded)| v.replace(coded, &sign.to_string()));
    let quoted = json!(value).to_string();
    let quoted = quoted[1..quoted.len() - 1].to_string();
    let slashed = quoted.replace('/', "\\/");
    let mut all = vec![value.to_string(), tagged, read, slashed, quoted];
    all.extend(serde_json::from_str::<String>(&format!("\"{value}\"")).ok());
    all.dedup();
    all
}

/// Looks for keys in one answer after the other.
#[derive(Default)]
struct Search {
    /// What others sent: the kind of each value by its number, and whether it is looked for everywhere.
    others: Secrets,
    kinds: HashMap<usize, (Kind, bool)>,
    /// The values that were found, by their numbers.
    values: Secrets,
    found: HashMap<usize, String>,
    thefts: HashSet<Theft>,
    /// What the intruder sent with each request, and what the server gave them to keep.
    own: Vec<(u64, String)>,
    own_bytes: usize,
    looked_at: usize,
    answers: u64,
    unread: BTreeSet<u64>,
    /// Whether there were more than are told apart.
    more: bool,
}

impl Search {
    /// Learns what somebody sent who is not known to be the intruder.
    fn hear(&mut self, r: &Request) {
        sent(r, &mut |how, name, value| {
            let Some((kind, everywhere)) = of_somebody(how, name, value.trim()) else { return };
            for value in written(value.trim()) {
                if let Some(number) = self.others.put(&value) {
                    let as_before = self.kinds.entry(number).or_insert((kind, everywhere));
                    as_before.1 |= everywhere;
                }
            }
        });
    }

    /// Keeps what the intruder has from nobody else: what they sent, and what the server told their browser to keep.
    fn keep_own(&mut self, r: &Record) {
        let first = |bytes: &[u8]| String::from_utf8_lossy(&bytes[..bytes.len().min(SENT)]).into_owned();
        let body = first(&r.request.body);
        let mut own = [r.request.target.as_str(), &unescaped(&r.request.target), &body, &unescaped(&body)].join("\n");
        r.request.headers.iter().for_each(|(_, v)| own += &format!("\n{}", first(v)));
        sent(&r.request, &mut |_, _, value| {
            if own.len() < 4 * SENT {
                own += &format!("\n{value}");
            }
        });
        let gives = r.response.headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie"));
        gives.for_each(|(_, v)| own += &format!("\n{}", first(v)));
        if self.own_bytes < ALL_SENT {
            self.own_bytes += own.len();
            self.own.push((r.no, own));
        }
    }

    fn add(&mut self, no: u64, kind: Kind, name: Option<String>, header: bool, value: &str) {
        if self.thefts.len() >= MOST {
            self.more = true;
            return;
        }
        if let Some(number) = self.values.put(value) {
            self.found.entry(number).or_insert_with(|| value.trim().to_string());
            self.thefts.insert(Theft { no, kind, name, header, value: number });
        }
    }

    /// Looks through one text of an answer, behind the name of a header when it is one. Tells whether it came to the end.
    fn read(&mut self, no: u64, text: &str, header: Option<&str>) -> bool {
        let (mut taken, mut hits, b) = (Taken::default(), Vec::new(), text.as_bytes());
        let mut told: HashSet<(usize, Option<String>)> = HashSet::new();
        let mut others = std::mem::take(&mut self.others);
        let mut whole = others.places(text, |at, number| {
            let Some((kind, true)) = self.kinds.get(&number).copied() else { return };
            if !alone(b, &at) || !taken.take(&at) {
                return;
            }
            let name = header.map_or_else(|| name_before(b, at.start), plain);
            if told.len() < MOST && told.insert((number, name.clone())) {
                hits.push((kind, name, at));
            }
        });
        let known = |value: &str| {
            let number = others.number(value)?;
            self.kinds.get(&number).map(|(kind, _)| *kind)
        };
        let tell = &mut |key: keys::Key| {
            let name = header.map_or(key.name, plain);
            if hits.len() < MOST {
                hits.push((key.kind, name, key.at));
            }
        };
        whole &= find_keys(text, is_page(text), &mut taken, &known, tell);
        if let Some(name) = header
            && let Some(kind) = named(name, text)
            && taken.take(&(0..text.len()))
        {
            hits.push((kind, plain(name), 0..text.len()));
        }
        self.others = others;
        self.more |= hits.len().max(told.len()) >= MOST;
        for (kind, name, at) in hits {
            self.add(no, kind, name, header.is_some(), text.get(at).unwrap_or_default());
        }
        whole
    }

    /// Looks for keys in what one request of the attack was answered.
    fn look(&mut self, r: &Record) {
        self.keep_own(r);
        self.answers += 1;
        if r.response.status == 0 || self.looked_at >= ALL {
            self.unread.insert(r.no); // nobody knows what it was, or there is too much of it
            return;
        }
        let (body, mut whole) = opened(&r.response);
        self.looked_at += body.len();
        for (name, value) in r.response.headers.iter().filter(|(k, _)| !k.eq_ignore_ascii_case("set-cookie")) {
            whole &= self.read(r.no, &String::from_utf8_lossy(value), Some(name));
        }
        let text = String::from_utf8_lossy(&body);
        let before = self.thefts.len();
        whole &= self.read(r.no, &text, None);
        for text in unwrapped(&body) {
            whole &= self.read(r.no, &text, None);
        }
        if before < self.thefts.len() && signs_in(&r.request) {
            self.forget_what_they_were_given(r.no, &text);
        }
        if !whole {
            self.unread.insert(r.no);
        }
    }

    /// Whoever signs in is told a token of their own, and maybe one to get the next. More than that is no answer to it.
    fn forget_what_they_were_given(&mut self, no: u64, text: &str) {
        let given = |t: &Theft| t.no == no && !t.header && matches!(t.kind, Kind::Token | Kind::Session | Kind::Signed);
        let own = self.thefts.iter().filter(|t| given(t)).map(|t| t.value).collect::<BTreeSet<_>>().len() <= 3;
        if own && text.trim_start().starts_with('{') {
            self.thefts.retain(|t| !given(t));
        }
    }

    /// Leaves out what the intruder had sent before, or with the same request, or was given to keep. What they sent only
    /// later they may have from the answer.
    fn without_their_own(&mut self) {
        let mut first: HashMap<usize, u64> = HashMap::new();
        for (no, own) in &self.own {
            let tell = |at, number| {
                if alone(own.as_bytes(), &at) {
                    let before = first.entry(number).or_insert(*no);
                    *before = (*before).min(*no);
                }
            };
            self.values.places(own, tell);
        }
        self.thefts.retain(|t| first.get(&t.value).is_none_or(|no| *no > t.no));
    }

    /// What the report tells, and what is taken out of the rest of it.
    fn over(mut self) -> Stolen {
        self.without_their_own();
        let left: BTreeSet<usize> = self.thefts.iter().map(|t| t.value).collect();
        let mut out = Stolen { with_keys: Some(BTreeSet::new()), ..Stolen::default() };
        for value in left.iter().filter_map(|number| self.found.get(number)) {
            // A private key has many lines, and a page may show some of them.
            let lines =
                value.split(['\n', '\r']).flat_map(|line| line.split("\\n")).filter(|line| !line.contains("-----"));
            let lines: Vec<&str> = if value.contains("-----BEGIN") { lines.collect() } else { vec![value] };
            for value in lines.into_iter().flat_map(written) {
                out.values.put(&value);
                if out.together.len() < VALUES {
                    out.together += &format!("{value}\n");
                }
            }
        }
        type Place = (bool, Kind, bool, Option<String>);
        let mut places: BTreeMap<Place, (BTreeSet<u64>, HashSet<usize>)> = BTreeMap::new();
        for t in self.thefts {
            out.with_keys.get_or_insert_default().insert(t.no);
            // Somebody may have a key for a name.
            let name = t.name.filter(|name| !out.holds(name));
            let place = places.entry((!t.kind.known(), t.kind, t.header, name)).or_default();
            place.0.insert(t.no);
            place.1.insert(t.value);
        }
        if self.more {
            out.with_keys = None; // there are keys that nobody knows
        } else {
            out.with_keys.get_or_insert_default().extend(&self.unread);
        }
        out.unread.clone_from(&self.unread);
        let more = self.more || places.len() > LINES;
        let found = places.into_iter().take(LINES).map(|((_, kind, header, name), (requests, values))| {
            json!({"kind": kind.words().0, "known": kind.known(), "name": name, "in": if header { "header" } else { "body" },
                   "requests": requests, "count": values.len()})
        });
        let found: Vec<Value> = found.collect();
        out.told = Some(json!({"answers": self.answers, "found": found, "more": more, "unread": self.unread}));
        out
    }
}

/// A text that was cut off, without the words next to the cut: of half a key nobody would see that it is one. The sum that
/// stands behind some cuts goes as well, for whoever guesses what was cut off could hold it against that.
fn whole_words(text: &str) -> String {
    let parts: Vec<&str> = text.split('…').collect();
    let last = parts.len() - 1;
    let whole = |(i, part)| {
        let mut part: &str = part;
        if i > 0 {
            let behind = part.strip_prefix(']').unwrap_or(part).trim_start();
            part = behind.find(char::is_whitespace).map_or("", |at| &behind[at..]);
        }
        if i < last {
            let before = part.strip_suffix('[').unwrap_or(part).trim_end();
            // A blank may be longer than a byte.
            part = before
                .char_indices()
                .rfind(|(_, c)| c.is_whitespace())
                .map_or("", |(at, c)| &before[..at + c.len_utf8()]);
        }
        part
    };
    parts.into_iter().enumerate().map(whole).collect::<Vec<_>>().join("…")
}

/// Of an answer with a key in it no part is told. Where it changed, half of the key may stand alone. These are the names
/// that a report has for such parts.
fn leave_out_parts(told: &mut serde_json::Map<String, Value>) {
    fn hide(v: &mut Value) {
        match v {
            Value::Array(all) => all.iter_mut().for_each(hide),
            Value::String(s) if !(s.starts_with("status ") && s.len() <= 10) => *s = ALL_GONE.into(),
            _ => {}
        }
    }
    for name in ["told", "example", "first", "still", "reads", "accept"] {
        told.get_mut(name).into_iter().for_each(hide);
    }
}

/// Whether a request brought a password or a secret, as one does that signs somebody in.
fn signs_in(r: &Request) -> bool {
    let mut signs = false;
    sent(r, &mut |how, name, _| {
        let secret = |name| matches!(keys::by_name(name), Some(Kind::Password | Kind::Secret));
        signs |= how == Sent::Password || how == Sent::Field && secret(name);
    });
    signs
}

impl Stolen {
    /// The keys could not be looked for. Then any answer to the attack may hold one, and none is told.
    fn unknown() -> Self {
        let told = json!({"answers": 0, "found": [], "more": false, "unread": [], "failed": true});
        Stolen { told: Some(told), ..Stolen::default() }
    }

    /// Whether one of the values, or a good part of one, stands in a text.
    fn holds(&mut self, text: &str) -> bool {
        let mut found = false;
        let whole = self.values.places(text, |_, _| found = true);
        found || !whole || self.is_part(text.trim()) || text.split_whitespace().any(|word| self.is_part(word))
    }

    fn is_part(&self, text: &str) -> bool {
        let text = text.trim_matches(|c: char| !c.is_alphanumeric());
        text.len() >= PART && memmem::find(self.together.as_bytes(), text.as_bytes()).is_some()
    }

    /// The text without the values. Nothing when there is none in it.
    fn without(&mut self, text: &str) -> Option<String> {
        let uncut = text.contains('…').then(|| whole_words(text));
        let text = uncut.as_deref().unwrap_or(text);
        let mut all: Vec<std::ops::Range<usize>> = Vec::new();
        let whole = self.values.places(text, |at, _| match all.last_mut() {
            Some(last) if at.start <= last.end => last.end = last.end.max(at.end),
            _ => all.push(at),
        });
        if !whole || all.is_empty() && self.holds(text) {
            return Some(ALL_GONE.into());
        }
        let (mut out, mut told) = (String::new(), 0);
        for at in &all {
            out += text.get(told..at.start).unwrap_or_default();
            out += GONE;
            told = at.end;
        }
        if all.is_empty() { uncut } else { Some(out + text.get(told..).unwrap_or_default()) }
    }

    /// The same for a sentence of uchron's own. What it tells of a page stands in quotes or brackets, and a password may be
    /// a word that uchron uses.
    fn without_in(&mut self, says: &str) -> Option<String> {
        let at = says.find(['"', '('])?;
        if self.with_keys.is_none() || !self.unread.is_empty() {
            return Some(format!("{}{ALL_GONE}", &says[..at])); // nobody knows what it holds
        }
        self.without(&says[at..]).map(|rest| format!("{}{rest}", &says[..at]))
    }

    fn silent(&self) -> bool {
        self.told.is_none() || self.with_keys.as_ref().is_some_and(BTreeSet::is_empty)
    }

    /// Takes the values out of what a flow came to, before anybody is told.
    pub(super) fn hushed(&mut self, ran: Res<Verdict>) -> Res<Verdict> {
        if self.silent() {
            return ran;
        }
        match ran {
            Ok(v) => Ok(Verdict { why: self.without_in(&v.why).unwrap_or(v.why), ..v }),
            Err(e) => Err(self.hushed_error(e)),
        }
    }

    fn hushed_error(&mut self, e: Error) -> Error {
        self.without_in(&e.to_string()).map_or(e, Into::into)
    }

    /// Writes into a report which keys are gone, and takes their values out of all the rest of it.
    pub fn tell(&mut self, report: &mut Value) {
        let Some(told) = self.told.clone() else { return };
        if !self.silent() {
            let all = report["attack"]["requests"].as_array().into_iter().flatten().filter_map(Value::as_u64);
            let of_attack = self.with_keys.clone().unwrap_or_else(|| all.collect());
            for b in report["attack"]["became"].as_array_mut().into_iter().flatten() {
                let b_no = b["no"].as_u64();
                let leaked = b_no.is_some_and(|no| of_attack.contains(&no));
                if let Some(both) = b.get_mut("both").filter(|both| leaked && both.is_object()) {
                    let unread = b_no.is_some_and(|no| self.unread.contains(&no));
                    self.leave_out_both(both, unread);
                }
            }
            self.clean("", report, &of_attack);
        }
        report["stolen"] = told;
    }

    /// What the attack was told then is left out, and what it is told now when that still has a key in it, or may have.
    fn leave_out_both(&mut self, both: &mut Value, unread: bool) {
        let now = both["now"].as_str().unwrap_or_default().to_string();
        let uncut = if now.contains('…') { whole_words(&now) } else { now.clone() };
        let still = unread || self.with_keys.is_none() || self.without(&now).is_some_and(|told| told != uncut);
        both["now"] = json!(if still { ALL_GONE } else { &uncut });
        (both["was"], both["like"]) = (json!(ALL_GONE), json!([ALL_GONE]));
    }

    /// Takes the values out of everything below this name, and all that these requests of the attack were answered.
    fn clean(&mut self, name: &str, v: &mut Value, of_attack: &BTreeSet<u64>) {
        match v {
            // The names of machines, points and runs are uchron's own.
            Value::String(_) if matches!(name, "machine" | "point" | "in" | "role" | "event") => {}
            // So is GET, but a visitor may have written anything there.
            Value::String(s) if name == "method" && METHODS.contains(&s.as_str()) => {}
            Value::String(s) => {
                let own = matches!(name, "why" | "error" | "against" | "steps" | "left_behind");
                // Of a long address only the beginning is kept.
                if name == "target" && s.chars().count() >= TARGET {
                    s.truncate(s.rfind(['=', '/', '&', '?']).map_or(0, |at| at + 1));
                }
                // Of what a patch said only the end is kept.
                if name == "said" && s.chars().count() >= SAID {
                    *s = whole_words(&format!("…{s}"));
                }
                if let Some(clean) = if own { self.without_in(s) } else { self.without(s) } {
                    *s = clean;
                }
            }
            Value::Array(all) => all.iter_mut().for_each(|v| self.clean(name, v, of_attack)),
            Value::Object(all) if name != "swap_identity" => {
                let rule = all.get("accept").cloned();
                let numbers = all.get("requests").and_then(Value::as_array).into_iter().flatten().chain(all.get("no"));
                if numbers.filter_map(Value::as_u64).any(|no| of_attack.contains(&no)) {
                    leave_out_parts(all);
                }
                all.iter_mut().for_each(|(name, v)| self.clean(name, v, of_attack));
                // A rule with something left out accepts nothing. The numbers of its requests say the same.
                if all.get("accept") != rule.as_ref()
                    && let Some(requests) = all.get("requests").and_then(Value::as_array)
                {
                    let by_number = requests.iter().map(Value::to_string).collect::<Vec<_>>().join(",");
                    all.insert("accept".into(), json!(by_number));
                }
            }
            _ => {}
        }
    }
}

impl Flow {
    /// The keys in the answers to the attack, from what the journal has since the point, whose first request is `next`. It
    /// may be asked only with the gate open.
    pub(super) async fn stolen(&self, ask: &PatchAsk, next: u64) -> Stolen {
        if ask.attack.is_empty() {
            return Stolen::default();
        }
        let found = tokio::time::timeout(PATIENCE, self.search(&ask.spared(), next)).await;
        // Why it failed is not told: an error may name a part of what it was at.
        found.ok().and_then(Result::ok).unwrap_or_else(Stolen::unknown)
    }

    /// An error as it may be told, when it may name what somebody was answered.
    pub(super) async fn quietly(&self, ask: &PatchAsk, next: u64, e: Error) -> Error {
        self.stolen(ask, next).await.hushed_error(e)
    }

    async fn search(&self, attack: &[Rule], next: u64) -> Res<Stolen> {
        let until = self.complete().await?;
        let mut no = self.tail.lock().await.back(next, EARLIER, EARLIER_BYTES);
        let (mut search, mut blows) = (Search::default(), Vec::new());
        loop {
            let few = self.tail.lock().await.asked(no, until, AT_ONCE)?;
            let Some((few, then)) = few else { break };
            no = then;
            let of_attack = |(no, r): &(u64, Request)| attack.iter().any(|rule| rule.names(*no, &r.target, &marks(r)));
            let (theirs, others): (Vec<_>, Vec<_>) = few.into_iter().partition(of_attack);
            blows.extend(theirs.into_iter().map(|(no, _)| no).filter(|no| *no >= next));
            search = apart(search, move |s| others.iter().for_each(|(_, r)| s.hear(r))).await?;
        }
        for no in blows {
            // What the visitor was given, whatever an undo brought back since.
            let seen = self.tail.lock().await.seen(no)?;
            if let Some(r) = seen.filter(|r| r.fate != Fate::Never) {
                search = apart(search, move |s| s.look(&r)).await?;
            }
        }
        Ok(tokio::task::spawn_blocking(|| search.over()).await?)
    }
}

/// A report with the list in it, and without the values.
pub(super) async fn told_in(stolen: &Arc<Mutex<Stolen>>, mut report: Value) -> Value {
    let stolen = stolen.clone();
    let work = move || {
        stolen.lock().unwrap_or_else(|e| e.into_inner()).tell(&mut report);
        report
    };
    tokio::task::spawn_blocking(work).await.unwrap_or_else(|e| std::panic::resume_unwind(e.into_panic()))
}

/// Does a part of the work on a thread of its own: whoever serves visitors shall not wait for it.
async fn apart(mut search: Search, work: impl FnOnce(&mut Search) + Send + 'static) -> Res<Search> {
    let work = move || {
        work(&mut search);
        search
    };
    Ok(tokio::task::spawn_blocking(work).await?)
}

/// What a report says of stolen keys: a first sentence, a line for each kind and place, and what else there is to know.
/// Nothing when it was not looked for them, as in the reports of an earlier uchron.
pub fn says(stolen: &Value) -> Option<(String, Vec<String>, Vec<String>)> {
    let list = |k: &str| stolen[k].as_array().cloned().unwrap_or_default();
    let of = |v: &Value| v.as_array().into_iter().flatten().filter_map(Value::as_u64).collect::<Vec<u64>>();
    if !stolen.is_object() {
        return None;
    }
    if stolen["failed"] == true {
        let why = "uchron could not look for keys in the answers to the attack: read them yourself";
        return Some((why.into(), vec![], vec![]));
    }
    let item = |f: &Value| {
        let what = Kind::ALL.iter().map(|k| k.words()).find(|(word, _)| f["kind"] == *word).map_or("a key", |(_, w)| w);
        let name = match (f["name"].as_str().and_then(plain), f["in"] == "header") {
            (Some(name), true) => format!("the header {name}"),
            (Some(name), false) => name,
            (None, true) => "in a header".into(),
            (None, false) => "in the text".into(),
        };
        let many = f["count"].as_u64().filter(|n| *n > 1).map(|n| format!(", {n} of them")).unwrap_or_default();
        format!("{name}: {what}{many}, in the answer to {}", numbers(&of(&f["requests"])))
    };
    let items: Vec<String> = list("found").iter().map(item).collect();
    let mut notes = Vec::new();
    if stolen["more"] == true {
        notes.push("There are more than are told here.".to_string());
    }
    let unread = of(&stolen["unread"]);
    if !unread.is_empty() {
        notes.push(format!(
            "What was answered to {} could not be read, or not to its end: look yourself.",
            numbers(&unread)
        ));
    }
    let knows = "uchron only knows the keys that went through the gate, and those that look like one";
    let first = match items.is_empty() {
        true => {
            format!("no key was found in the answers to the attack. That is no proof that none was stolen: {knows}")
        }
        false => {
            notes.push(format!("There may be others: {knows}."));
            "change these, for they left with the answers to the attack:".into()
        }
    };
    Some((first, items, notes))
}

/// The same as the lines of a report.
pub fn lines(stolen: &Value) -> Vec<String> {
    let Some((first, items, notes)) = says(stolen) else { return Vec::new() };
    let below = items.into_iter().chain(notes).map(|line| format!("           {line}"));
    [format!("  stolen   {first}")].into_iter().chain(below).collect()
}

/// And as a part of the page.
pub fn card(stolen: &Value, text: impl Fn(&str) -> String) -> String {
    let Some((first, items, notes)) = says(stolen) else { return String::new() };
    let items: String = items.iter().map(|item| format!("<li>{}</li>", text(item))).collect();
    let list = if items.is_empty() { items } else { format!("<ul>{items}</ul>") };
    let notes: String = notes.iter().map(|note| format!("<p class=\"soft\">{}</p>", text(note))).collect();
    let mut first = first;
    first[..1].make_ascii_uppercase();
    let ends = if first.ends_with(':') { "" } else { "." };
    format!("<h2>Which keys left with it</h2><div class=\"card\"><p>{}{ends}</p>{list}{notes}</div>", text(&first))
}

#[cfg(test)]
mod tests;
