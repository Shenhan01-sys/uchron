//! What an agent is not told. A value that went through the gate as somebody's password, key, cookie or token, and what
//! looks like one in a file, becomes `«secret 3»` wherever it stands. The same value always has the same number, so an
//! agent can still see that the key a scanner sends is the token of a settings file, without learning it.
//!
//! This keeps secrets out of prompts and logs. It holds nobody back who wants them: whoever may run commands on a copy
//! of the machine can have them printed in a way that nothing here knows.

use crate::{
    Res,
    http1::{Headers, Request},
    record::{Record, Tail},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::de::{DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Number, Value};
use std::{
    collections::{BTreeSet, HashMap, HashSet, hash_map::RandomState},
    fmt,
    hash::BuildHasher,
    ops::Range,
    sync::{Arc, Mutex},
};

/// Shorter values are words of everyday life, and hiding them would hide the page.
const SHORTEST: usize = 4;
/// A mixture of letters and digits this long is a code of some kind, wherever it stands.
const CODE: usize = 20;

/// Whoever writes a text can make it look like nothing but secrets. This many of them are remembered by their look alone,
/// and a value is looked for behind telling names until so many times the text was read.
const SPOTTED: usize = 50_000;
const READ_AGAIN: usize = 8;
/// Of a longer value only this many bytes are kept, and a sum over all of it: somebody's cookie may have thousands, and
/// another thousand with each answer.
const HEAD: usize = 256;
/// How much may be done for each byte of a text, where one step is one value looked at or a few bytes summed up. Texts that
/// somebody made for it could take hours; what others write takes a hundredth of this.
const STEPS: usize = 16;
/// And so much for any question, however short it is.
const SOME_STEPS: usize = 16 << 20;
const COMPARED: usize = 4;
/// What is told instead of a text with more in it. A part of it would hold what could not be hidden.
pub const TOO_MANY: &str = "[left out: more of this looks like secrets than can be hidden]";
/// So many values are kept with a number each. Somebody may send millions in one request, and of what comes after these only
/// the words are remembered, eight bytes for each. In 64 MiB there are not as many, but in two requests there may be. Beyond it
/// an agent is told nothing any more, which is better than a gate without memory, or a secret that is told.
const MOST: usize = 200_000;
const MOST_WORDS: usize = 14_000_000;
/// How much of the journal is read at once.
const AT_ONCE: usize = 1 << 20;
/// How many parts a JSON may have. A few bytes for each become a hundred times as many in memory.
const PARTS: usize = 50_000;

type Sum = [u8; 16];

/// A value, or the first bytes of longer ones.
struct Known {
    begins: Arc<[u8]>,
    /// When it is a value itself, its number.
    number: Option<usize>,
    /// How long those are that begin like this and are longer, the longest first.
    longer: Vec<usize>,
    /// The longest of the others that this one begins with.
    shorter: Option<u32>,
}

#[derive(Default)]
pub struct Secrets {
    /// Every value with its number, and longer ones by their sum.
    numbers: HashMap<Arc<[u8]>, usize>,
    long: HashMap<Sum, usize>,
    /// How the longer ones begin, and how long those are.
    begin: HashMap<Arc<[u8]>, BTreeSet<usize>>,
    /// The same in the order of their bytes, once somebody looks for them.
    sorted: Vec<Known>,
    /// The first letters of all of them, for most places of a text begin none.
    heads: HashSet<[u8; SHORTEST]>,
    /// The words of whatever there was no room for any more, and how they are made to numbers.
    words: HashSet<u64>,
    hasher: RandomState,
    /// How many are remembered by their look alone.
    spotted: usize,
    /// How many steps are left for what is being cleaned.
    steps: usize,
    /// Whether something was left out for want of room.
    full: bool,
}

fn sum(value: &[u8]) -> Sum {
    let sum = ring::digest::digest(&ring::digest::SHA256, value);
    *sum.as_ref().first_chunk().expect("it has 32 bytes")
}

/// The words of a text, each with the place where it begins.
fn pieces(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let sign = |c: char| c.is_whitespace() || "\"'`,;=:<>&()[]{}\\|".contains(c);
    let end = |c: char| matches!(c, '.' | '!' | '?');
    let begins = |piece: &str| piece.as_ptr() as usize - text.as_ptr() as usize;
    text.split(sign).map(move |piece| piece.trim_matches(end)).map(move |piece| (begins(piece), piece))
}

/// Whether what stands under this name in a message is no words of anybody's, but of the language that agents and models speak.
/// With something else in its place the model would refuse the question, and any cookie may hold a word like `auto`.
fn spoken(name: &str, text: &str) -> bool {
    let of = |signs: &str| text.bytes().all(|b| b.is_ascii_alphanumeric() || signs.as_bytes().contains(&b));
    match name {
        "role" | "type" | "name" | "media_type" | "id" | "tool_use_id" | "tool_call_id" => {
            text.len() <= 128 && of("_-./:")
        }
        "signature" | "data" => of("+/=-_"),
        _ => false,
    }
}

/// Every text in which somebody may say something. With `any` that is all of them, and so it is in what a tool is told.
fn said<'a>(name: &str, any: bool, v: &'a mut Value, all: &mut Vec<&'a mut String>) {
    match v {
        Value::String(s) if any || !spoken(name, s) => all.push(s),
        Value::Array(list) => list.iter_mut().for_each(|v| said(name, any, v, all)),
        Value::Object(parts) => parts.iter_mut().for_each(|(of, v)| said(of, any || name == "input", v, all)),
        _ => {}
    }
}

/// Does something with the secrets on a thread of its own: it takes a while, somebody else may be at it, and whoever asks may
/// have visitors to serve or an exam to end.
pub async fn with<T: Send + 'static>(
    secrets: &Arc<Mutex<Secrets>>,
    work: impl FnOnce(&mut Secrets) -> T + Send + 'static,
) -> T {
    let secrets = secrets.clone();
    let work = move || work(&mut secrets.lock().unwrap_or_else(|e| e.into_inner()));
    tokio::task::spawn_blocking(work).await.unwrap_or_else(|e| std::panic::resume_unwind(e.into_panic()))
}

/// Learns from every request from `no` on. They are read a few at a time, for the gate needs the tail as well, and no more
/// of them than fit into a little memory.
pub async fn learn(secrets: &Arc<Mutex<Secrets>>, tail: &tokio::sync::Mutex<Tail>, mut no: u64) -> Res<()> {
    loop {
        let few = tail.lock().await.few(no, AT_ONCE)?;
        let Some((few, next)) = few else { return Ok(()) };
        no = next;
        with(secrets, move |s| {
            few.iter().for_each(|r| s.learn(r));
            s.has_room()
        })
        .await?;
    }
}

/// A JSON, unless it has so many parts that reading it would fill the memory.
pub fn json(text: &[u8]) -> Option<Value> {
    let (mut parts, mut quoted, mut i) = (0, false, 0);
    while i < text.len() {
        match text[i] {
            b'\\' if quoted => i += 1,
            b'"' => quoted = !quoted,
            b',' | b'[' | b'{' if !quoted => parts += 1,
            _ => {}
        }
        i += 1;
    }
    (parts <= PARTS).then(|| serde_json::from_slice(text).ok()).flatten()
}

/// Whether a field, header or setting of this name holds something nobody should be told.
fn private(name: &str) -> bool {
    const PARTS: [&str; 14] = [
        "pass",
        "pwd",
        "secret",
        "token",
        "apikey",
        "api_key",
        "api-key",
        "auth",
        "session",
        "csrf",
        "credential",
        "private",
        "cookie",
        "pin_code",
    ];
    let name = name.to_ascii_lowercase();
    let whole = |w: &str| name.split(|c: char| !c.is_ascii_alphanumeric()).any(|part| part == w);
    PARTS.iter().any(|part| name.contains(part)) || whole("key") || whole("pin") || whole("cvv") || whole("sid")
}

/// Fields whose value is somebody's own, although no word in it says so. In code such names are everyday ones.
fn personal(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["cardnumber", "iban", "ssn"].iter().any(|n| name.contains(n)) || name.split(['_', '-']).any(|w| w == "card")
}

/// Whether a value of this name is a secret although it is as short as a word of everyday life. It is hidden where the
/// name stands, and nowhere else.
fn short_code(name: &str) -> bool {
    // `otpCode` is two words, and so is `%5Botp`, a bracket and a name.
    let begins =
        |(at, c): (usize, char)| c.is_ascii_uppercase() && name[..at].ends_with(|c: char| c.is_ascii_lowercase());
    let mut ends: Vec<usize> = name.char_indices().filter(|at| begins(*at)).map(|(at, _)| at).collect();
    ends.push(name.len());
    let mut from = 0;
    ends.into_iter().any(|end| {
        let part = name[std::mem::replace(&mut from, end)..end].to_ascii_lowercase();
        let part = part.strip_prefix("5b").unwrap_or(&part);
        part.split(['_', '-']).any(|w| ["cvv", "cvv2", "cvc", "csc", "pin", "otp"].contains(&w))
    })
}

/// The fields of a form that is sent in parts, by name.
fn parts(kind: &str, body: &[u8]) -> Vec<(String, String)> {
    let after = |text: &str, what: &str| {
        let rest = &text[text.to_ascii_lowercase().find(what)? + what.len()..];
        let value = rest.strip_prefix('"').unwrap_or(rest);
        Some(value.split(['"', ';', '\r', '\n']).next().unwrap_or_default().to_string())
    };
    let Some(boundary) = after(kind, "boundary=").filter(|b| !b.is_empty()) else { return Vec::new() };
    let body = String::from_utf8_lossy(body);
    let field = |part: &str| {
        let (head, value) = part.split_once("\r\n\r\n")?;
        (!head.contains("filename=")).then_some(())?;
        Some((
            after(head, " name=").or_else(|| after(head, ";name="))?,
            value.strip_suffix("\r\n").unwrap_or(value).to_string(),
        ))
    };
    body.split(&format!("--{boundary}")).filter_map(field).collect()
}

/// Codes too short to be hidden everywhere, hidden behind their names.
fn without_short_codes(text: &str) -> String {
    let (mut out, mut rest) = (String::with_capacity(text.len()), text);
    while let Some(at) = rest.find(word) {
        let name = rest[at..].split(|c| !word(c)).next().unwrap_or_default();
        let end = at + name.len();
        out.push_str(&rest[..end]);
        rest = &rest[end..];
        if !short_code(name) {
            continue;
        }
        let behind = rest.strip_prefix("%5D").or_else(|| rest.strip_prefix("%5d")).unwrap_or(rest);
        let gap = rest.len() - behind.trim_start_matches(|c: char| "\"'=:>,] \r\n".contains(c)).len();
        let digits = rest[gap..].bytes().take_while(u8::is_ascii_digit).count();
        if rest[..gap].contains(['=', ':', '"', '\n'])
            && (3..9).contains(&digits)
            && !rest[gap + digits..].starts_with(word)
        {
            out.push_str(&rest[..gap]);
            out.push_str("«secret»");
            rest = &rest[gap + digits..];
        }
    }
    out + rest
}

/// What a form or a link means where it writes signs as `%2B`.
pub fn unescaped(text: &str) -> String {
    let (mut out, bytes, mut i) = (Vec::with_capacity(text.len()), text.as_bytes(), 0);
    while i < bytes.len() {
        let hex = bytes.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(b)) => {
                out.push(b);
                i += 2;
            }
            (b'+', _) => out.push(b' '),
            (b, _) => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// How somebody sent a value that nobody else should be told.
#[derive(Clone, Copy, PartialEq)]
pub enum Sent {
    Cookie,
    /// What stands behind the scheme of an `Authorization`, and the password in a `Basic` one.
    Login,
    Password,
    Header,
    /// A field of a form, a link or a JSON.
    Field,
}

/// Whoever wants to hear of such a value: how it was sent, under which name, and what it is.
type Tell<'a> = dyn FnMut(Sent, &str, &str) + 'a;

/// A part of a JSON, and the telling name that it stands behind, if there is one.
struct Named<'a, 'b> {
    tell: &'a mut Tell<'b>,
    named: Option<&'a str>,
}

impl Named<'_, '_> {
    fn value<E>(self, value: &str) -> Result<(), E> {
        if let Some(name) = self.named {
            (self.tell)(Sent::Field, name, value);
        }
        Ok(())
    }

    fn number<E>(self, n: impl Into<Number>) -> Result<(), E> {
        if self.named.is_some() { self.value(&n.into().to_string()) } else { Ok(()) }
    }
}

impl<'de> DeserializeSeed<'de> for Named<'_, '_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, read: D) -> Result<(), D::Error> {
        read.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Named<'_, '_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut all: A) -> Result<(), A::Error> {
        while let Some(name) = all.next_key::<String>()? {
            let named = if private(&name) || personal(&name) { Some(name.as_str()) } else { self.named };
            all.next_value_seed(Named { tell: &mut *self.tell, named })?;
        }
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut all: A) -> Result<(), A::Error> {
        while all.next_element_seed(Named { tell: &mut *self.tell, named: self.named })?.is_some() {}
        Ok(())
    }

    fn visit_str<E>(self, s: &str) -> Result<(), E> {
        self.value(s)
    }

    fn visit_u64<E>(self, n: u64) -> Result<(), E> {
        self.number(n)
    }

    fn visit_i64<E>(self, n: i64) -> Result<(), E> {
        self.number(n)
    }

    fn visit_f64<E>(self, n: f64) -> Result<(), E> {
        Number::from_f64(n).map_or(Ok(()), |n| self.number(n))
    }

    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }

    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }
}

fn fields(form: &str, tell: &mut Tell) {
    for (name, value) in form.split('&').filter_map(|f| f.split_once('=')) {
        let name = unescaped(name);
        if private(&name) || personal(&name) {
            tell(Sent::Field, &name, value);
            tell(Sent::Field, &name, &unescaped(value));
        }
    }
}

/// Reads a JSON of any size as it comes: whoever visits may have sent it, and as a whole it could fill the memory. Tells
/// whether it was one.
fn read_json(text: &[u8], tell: &mut Tell) -> bool {
    let mut read = serde_json::Deserializer::from_slice(text);
    Named { tell, named: None }.deserialize(&mut read).is_ok() && read.end().is_ok()
}

fn read_headers(headers: &Headers, tell: &mut Tell) {
    for (name, value) in headers {
        let value = String::from_utf8_lossy(value);
        match name.to_ascii_lowercase().as_str() {
            "cookie" => {
                value.split(';').filter_map(|c| c.split_once('=')).for_each(|(k, v)| tell(Sent::Cookie, k.trim(), v))
            }
            "set-cookie" => {
                if let Some((k, v)) = value.split(';').next().and_then(|c| c.split_once('=')) {
                    tell(Sent::Cookie, k.trim(), v);
                }
            }
            "authorization" | "proxy-authorization" => {
                let (scheme, given) = value.split_once(' ').unwrap_or(("", &value));
                tell(Sent::Login, name, given);
                let basic = scheme.eq_ignore_ascii_case("basic").then(|| STANDARD.decode(given).ok()).flatten();
                if let Some(pair) = basic
                    && let Some((_, password)) = String::from_utf8_lossy(&pair).split_once(':')
                {
                    tell(Sent::Password, name, password);
                }
            }
            lower if private(lower) => tell(Sent::Header, name, &value),
            _ => {}
        }
    }
}

/// Tells of every value in a request that is somebody's password, key, cookie or token.
pub fn sent(r: &Request, tell: &mut Tell) {
    read_headers(&r.headers, tell);
    if let Some((_, query)) = r.target.split_once('?') {
        fields(query, tell);
    }
    let kind = r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-type"));
    let kind = kind.map(|(_, v)| String::from_utf8_lossy(v).into_owned()).unwrap_or_default();
    let all = if kind.starts_with("multipart/") { parts(&kind, &r.body) } else { Vec::new() };
    for (name, value) in all.iter().filter(|(name, _)| private(name) || personal(name)) {
        tell(Sent::Field, name, value);
    }
    if !read_json(&r.body, tell) && all.is_empty() {
        fields(&String::from_utf8_lossy(&r.body), tell);
    }
}

impl Secrets {
    fn knows(&self, value: &[u8]) -> bool {
        if value.len() > HEAD { self.long.contains_key(&sum(value)) } else { self.numbers.contains_key(value) }
    }

    /// Whether all of its words are among those that found no room.
    fn knows_words(&self, value: &str) -> bool {
        let mut all = pieces(value).filter(|(_, piece)| piece.len() >= SHORTEST).peekable();
        !self.words.is_empty() && all.peek().is_some() && all.all(|(_, piece)| self.has_word(piece))
    }

    fn has_word(&self, piece: &str) -> bool {
        self.words.contains(&self.hasher.hash_one(piece))
    }

    fn add(&mut self, value: &str) {
        let text = value.trim();
        let value = text.as_bytes();
        if value.len() < SHORTEST || text.starts_with('«') || self.knows(value) {
            return;
        }
        let number = self.numbers.len() + self.long.len() + 1;
        if number > MOST {
            for (_, piece) in pieces(text).filter(|(_, piece)| piece.len() >= SHORTEST) {
                self.full |= self.words.len() >= MOST_WORDS;
                if !self.full {
                    self.words.insert(self.hasher.hash_one(piece));
                }
            }
            return;
        }
        self.heads.extend(value.first_chunk());
        self.sorted.clear();
        if value.len() <= HEAD {
            self.numbers.insert(value.into(), number);
            return;
        }
        self.long.insert(sum(value), number);
        match self.begin.get_mut(&value[..HEAD]) {
            Some(all) => _ = all.insert(value.len()),
            None => _ = self.begin.insert(value[..HEAD].into(), BTreeSet::from([value.len()])),
        }
    }

    /// Remembers what only looks like a secret. Tells whether there was room for it.
    fn add_spotted(&mut self, value: &str) -> bool {
        if value.trim().len() < SHORTEST || self.knows(value.trim().as_bytes()) || self.knows_words(value.trim()) {
            return true;
        }
        self.spotted += 1;
        if self.spotted <= SPOTTED {
            self.add(value);
        }
        self.spotted <= SPOTTED
    }

    /// Tells whoever pays for the agent when visitors sent more than can be remembered.
    pub fn has_room(&self) -> Res<()> {
        let why = format!(
            "nothing may be told to an agent: more than {MOST_WORDS} different passwords, keys, cookies or tokens went \
             through the gate lately, and there is no room to remember which of them have to be hidden. Somebody may have \
             sent them for that"
        );
        if self.full { Err(why.into()) } else { Ok(()) }
    }

    /// Puts all of them in order, when there is a new one.
    fn sort(&mut self) {
        if !self.sorted.is_empty() {
            return;
        }
        let known =
            |begins: &Arc<[u8]>, number| Known { begins: begins.clone(), number, longer: vec![], shorter: None };
        self.sorted.extend(self.numbers.iter().map(|(value, number)| known(value, Some(*number))));
        self.sorted.extend(self.begin.keys().filter(|b| !self.numbers.contains_key(*b)).map(|b| known(b, None)));
        self.sorted.sort_unstable_by(|a, b| a.begins.cmp(&b.begins));
        let mut open: Vec<u32> = Vec::new();
        for i in 0..self.sorted.len() {
            if let Some(all) = self.begin.get(&self.sorted[i].begins) {
                self.sorted[i].longer = all.iter().rev().copied().collect();
            }
            while open.pop_if(|o| !self.sorted[i].begins.starts_with(&self.sorted[*o as usize].begins)).is_some() {}
            self.sorted[i].shorter = open.last().copied();
            open.push(i as u32);
        }
    }

    /// The longest of the values that a text begins with: its length and its number. Counts what that took.
    fn beginning(&self, text: &[u8], steps: &mut usize) -> Option<(usize, usize)> {
        if !self.heads.contains(text.first_chunk()?) {
            return None;
        }
        // Every value that the text begins with is one that this last one before the text begins with as well.
        let mut known = &self.sorted[self.sorted.partition_point(|k| *k.begins <= *text).checked_sub(1)?];
        let alike = known.begins.iter().zip(text).take_while(|(a, b)| a == b).count();
        *steps += 16;
        loop {
            *steps += 1;
            if known.begins.len() <= alike {
                let too_long = known.longer.partition_point(|long| *long > text.len());
                for long in &known.longer[too_long..] {
                    *steps += 1 + long / COMPARED;
                    if *steps > self.steps {
                        return None; // whoever asked sees that as well
                    }
                    if let Some(number) = self.long.get(&sum(&text[..*long])) {
                        return Some((*long, *number));
                    }
                }
                if let Some(number) = known.number {
                    return Some((known.begins.len(), number));
                }
            }
            known = &self.sorted[known.shorter? as usize];
        }
    }

    /// Learns what a request and its answer gave away.
    pub fn learn(&mut self, r: &Record) {
        let mut tell = |_: Sent, _: &str, value: &str| self.add(value);
        sent(&r.request, &mut tell);
        read_headers(&r.response.headers, &mut tell);
        read_json(&r.response.plain(), &mut tell);
    }

    /// Remembers a value and gives its number, unless it is too short or there is no room for it.
    pub fn put(&mut self, value: &str) -> Option<usize> {
        self.add(value);
        self.number(value)
    }

    /// The number of a value that is known.
    pub fn number(&self, value: &str) -> Option<usize> {
        let value = value.trim().as_bytes();
        if value.len() > HEAD { self.long.get(&sum(value)).copied() } else { self.numbers.get(value).copied() }
    }

    /// Tells where the values that are known stand in a text, and the number of each: at every place the longest. Gives
    /// whether it came to the end, for a text may be made to take hours.
    pub fn places(&mut self, text: &str, mut tell: impl FnMut(Range<usize>, usize)) -> bool {
        self.sort();
        self.steps = SOME_STEPS + STEPS * text.len();
        let mut steps = 0;
        for at in 0..text.len() {
            if let Some((long, number)) = self.beginning(&text.as_bytes()[at..], &mut steps) {
                tell(at..at + long, number);
            }
            if steps > self.steps {
                return false;
            }
        }
        true
    }

    /// Finds what looks like a secret in a text nobody sent through the gate: a value behind a telling name, a private
    /// key, and long codes. Tells whether all of them could be remembered.
    fn spot(&mut self, text: &str) -> bool {
        let (mut in_key, mut may_read) = (false, READ_AGAIN * text.len());
        for line in text.lines() {
            if line.contains("PRIVATE KEY-----") {
                in_key = line.contains("-----BEGIN");
            } else if in_key && !self.add_spotted(line) {
                return false;
            }
            let mut rest = line;
            while let Some(at) = rest.find(word) {
                let from = &rest[at..];
                let w = &from[..from.find(|c| !word(c)).unwrap_or(from.len())];
                rest = &from[w.len()..];
                let mixed =
                    |w: &str| w.bytes().any(|b| b.is_ascii_digit()) && w.bytes().any(|b| b.is_ascii_alphabetic());
                if w.len() >= CODE && mixed(w) && !self.add_spotted(w) {
                    return false;
                }
                if w.len() >= 3 && private(w) && !self.behind(rest, &mut may_read) {
                    return false;
                }
            }
        }
        !self.full
    }

    /// The value that stands behind a telling name: a quoted one, or the rest of a setting's line. Tells whether it could be
    /// remembered.
    fn behind(&mut self, rest: &str, may_read: &mut usize) -> bool {
        let signs = |c: char| " \t'\"=:>,()".contains(c);
        let gap = &rest[..rest.len() - rest.trim_start_matches(signs).len()];
        let after = &rest[gap.len()..];
        // name="csrf_token" value="…". A value may begin with these words, too.
        let named = after.strip_prefix("value").or_else(|| after.strip_prefix("content"));
        let after = named.filter(|a| a.starts_with(signs) && !gap.contains(['=', ':'])).map_or((gap, after), |a| {
            let value = a.trim_start_matches(signs);
            (&a[..a.len() - value.len()], value)
        });
        let value = match after {
            (gap, value) if gap.ends_with(['\'', '"']) && (gap.len() > 1 || gap.contains('=')) => {
                let quote = if gap.ends_with('"') { '"' } else { '\'' };
                value.split(quote).next()
            }
            (gap, value) if gap.contains(['=', ':']) && !value.starts_with(['$', '{', '[', '<', '@', '/']) => {
                let value = value.trim_start(); // there are more blanks than those above
                let end = value.find(|c: char| c.is_whitespace() || c == '(' || c == ';').unwrap_or(value.len());
                *may_read = may_read.saturating_sub(end);
                (end >= 6 && !value[end..].starts_with(['(', ';'])).then(|| &value[..end])
            }
            _ => None,
        };
        // Names that stand behind each other without a space would each have all the others for their value.
        *may_read = may_read.saturating_sub(value.map_or(0, str::len));
        *may_read > 0 && value.is_none_or(|value| self.add_spotted(value))
    }

    /// The text as an agent may read it.
    pub fn clean(&mut self, text: &str) -> String {
        self.steps = SOME_STEPS + STEPS * text.len();
        if self.spot(text) { self.hide(text) } else { TOO_MANY.into() }
    }

    /// Puts its number in the place of every value that is known. Where two overlap, both are gone.
    fn hide(&mut self, text: &str) -> String {
        self.sort();
        if self.sorted.is_empty() {
            return without_short_codes(text); // and then there are no words that found no room, either
        }
        let text = without_short_codes(text);
        // What is told already, and the value that is being left out: where it ends, and its number.
        let (mut out, mut told, mut steps) = (String::with_capacity(text.len()), 0, 0);
        let mut gone: Option<(usize, usize)> = None;
        for at in 0..text.len() {
            if let Some((end, number)) = gone.take_if(|(end, _)| *end <= at) {
                out.push_str(&format!("«secret {number}»"));
                told = end;
            }
            let found = self.beginning(&text.as_bytes()[at..], &mut steps);
            if steps > self.steps {
                self.steps = 0; // for all the texts that come after this one as well
                return TOO_MANY.into();
            }
            let Some((long, number)) = found else { continue };
            match &mut gone {
                Some((end, _)) => *end = at + long.max(*end - at),
                None => {
                    out.push_str(&text[told..at]);
                    gone = Some((at + long, number));
                }
            }
        }
        self.steps -= steps;
        if let Some((end, number)) = gone {
            out.push_str(&format!("«secret {number}»"));
            told = end;
        }
        self.without_words(out + &text[told..])
    }

    /// Leaves out the words of values that found no room among the others.
    fn without_words(&self, text: String) -> String {
        if self.words.is_empty() {
            return text;
        }
        let (mut out, mut told) = (String::with_capacity(text.len()), 0);
        let known = |piece: &str| piece.len() >= SHORTEST && self.has_word(piece);
        for (at, piece) in pieces(&text).filter(|(_, piece)| known(piece)) {
            out.push_str(&text[told..at]);
            out.push_str("«secret»");
            told = at + piece.len();
        }
        out + &text[told..]
    }

    /// The same for all of these. What stands in one of them may be a secret by the look of another.
    fn clean_each(&mut self, all: Vec<&mut String>) {
        self.steps = SOME_STEPS + STEPS * all.iter().map(|s| s.len()).sum::<usize>();
        let whole: Vec<bool> = all.iter().map(|s| self.spot(s)).collect();
        for (text, whole) in all.into_iter().zip(whole) {
            *text = if whole { self.hide(text) } else { TOO_MANY.into() };
        }
    }

    /// The same for every text inside a value.
    pub fn clean_all(&mut self, v: &mut Value) {
        let mut all = Vec::new();
        said("", true, v, &mut all);
        self.clean_each(all);
    }

    /// The same for a question to a model: for what is said in it, and not for how it is asked. The tools and the settings are
    /// the agent's own, and it had them before it heard anything.
    pub fn clean_question(&mut self, asked: &mut Value) {
        let mut all = Vec::new();
        if let Value::Object(parts) = asked {
            let of_words = |name: &str| matches!(name, "system" | "messages");
            parts.iter_mut().filter(|(name, _)| of_words(name)).for_each(|(_, v)| said("", false, v, &mut all));
        }
        self.clean_each(all);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        http1::{Request, Response},
        record::Fate,
    };

    fn record(target: &str, headers: &[(&str, &str)], body: &str, answer: &str) -> Record {
        let headers = headers.iter().map(|(k, v)| (k.to_string(), v.as_bytes().to_vec())).collect();
        let request = Request {
            method: "POST".into(),
            target: target.into(),
            version: 1,
            headers,
            body: body.into(),
            framed: true,
        };
        let response = Response {
            status: 200,
            reason: "OK".into(),
            headers: vec![("Set-Cookie".into(), b"sid=k3k3k3k3; Path=/".to_vec())],
            body: answer.into(),
        };
        Record { no: 0, t0: 0.0, t1: 0.0, request, response, fate: Fate::Answered, writes: false, beside: None }
    }

    #[test]
    fn what_went_through_the_gate_as_a_secret_is_told_nowhere() {
        let mut s = Secrets::default();
        let basic = format!("Basic {}", STANDARD.encode("jsonrpc:lab-only-key"));
        let headers = [("Cookie", "kb=v1s1t0r; theme=dark-blue"), ("Authorization", &basic), ("X-Key", "warehouse 7")];
        s.learn(&record(
            "/login?token=t0k3n",
            &headers,
            "username=ana&password=p%40ss+word",
            r#"{"api_key": "zz99zz"}"#,
        ));
        s.learn(&record("/", &[], r#"{"user": "ana", "credentials": {"value": "hunter2"}}"#, ""));
        let told = s.clean(
            "ana p%40ss+word p@ss word lab-only-key kb=v1s1t0r warehouse 7 t0k3n zz99zz hunter2 k3k3k3k3 and the board",
        );
        for secret in
            ["p@ss word", "p%40ss", "lab-only", "v1s1t0r", "warehouse 7", "t0k3n", "zz99zz", "hunter2", "k3k3"]
        {
            assert!(!told.contains(secret), "{secret} in {told}");
        }
        assert!(told.starts_with("ana ") && told.ends_with(" and the board"), "{told}");
    }

    #[test]
    fn a_form_sent_in_parts_and_the_code_on_the_back_of_a_card_are_hidden_too() {
        let mut s = Secrets::default();
        let kind = [("Content-Type", "multipart/form-data; boundary=\"b0und\"")];
        let field = |name: &str, value: &str| {
            format!("--b0und\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
        };
        let body = [field("title", "a crate"), field("new_password", "two words"), field("cvv", "123")].concat();
        s.learn(&record("/pay", &kind, &format!("{body}--b0und--\r\n"), ""));
        s.learn(&record("/pay", &[], "card=4111111111111111&card_cvv=987&amount=123", ""));
        let told =
            s.clean(&format!("{body} two words, card=4111111111111111&card_cvv=987&amount=123 {{\"pin\": 4321}}"));
        for secret in ["two words", "\r\n123", "4111", "987", "4321"] {
            assert!(!told.contains(secret), "{secret} in {told}");
        }
        assert!(told.contains("a crate") && told.contains("amount=123"), "{told}");
        assert_eq!(s.clean("function pin(a) { return 123; }"), "function pin(a) { return 123; }");
    }

    #[test]
    fn the_same_secret_has_the_same_number_wherever_it_stands() {
        let mut s = Secrets::default();
        s.learn(&record("/", &[("X-Key", "lab-only-key")], "", ""));
        let header = s.clean("X-Key: lab-only-key");
        let file = s.clean("define('API_AUTHENTICATION_TOKEN', 'lab-only-key');");
        let number = header.strip_prefix("X-Key: ").unwrap();
        assert_eq!(file, format!("define('API_AUTHENTICATION_TOKEN', '{number}');"));
    }

    #[test]
    fn a_short_code_is_hidden_however_its_name_is_written_and_nothing_beside_it() {
        for text in [
            r#"{"otpCode":"123456"}"#,
            r#"{"pinCode": 123456}"#,
            r#"{"cardCvv":"123456"}"#,
            "user[otp]=123456",
            "user%5Botp%5D=123456&x=1",
            "user%5botp%5d=123456",
            "OTP: 123456",
        ] {
            let told = without_short_codes(text);
            assert_eq!(told, text.replace("123456", "«secret»"));
        }
        for text in
            [r#"{"shopping":"123456"}"#, "spinCount=123456", "options[0]=123456", "opinion=123456", "OTPS=123456"]
        {
            assert_eq!(without_short_codes(text), text);
        }
    }

    #[test]
    fn a_form_in_parts_is_read_however_its_head_is_written() {
        for (kind, head) in [
            ("multipart/form-data; boundary=x", "form-data; name=\"password\""),
            ("multipart/form-data; boundary=x", "form-data;name=\"password\""),
            ("multipart/form-data; Boundary=x", "form-data; Name=password"),
        ] {
            let body = format!("--x\r\nContent-Disposition: {head}\r\n\r\nhunter2\r\n--x--\r\n");
            assert_eq!(
                parts(kind, body.as_bytes()),
                [("password".to_string(), "hunter2".to_string())],
                "{kind}, {head}"
            );
        }
    }

    #[test]
    fn what_looks_like_a_secret_in_a_file_is_hidden_and_the_code_around_it_is_not() {
        let mut s = Secrets::default();
        let file = "DB_PASSWORD=correcthorse\n\
                    $password = $_POST['password'];\n\
                    'secret' => 's3cr3t!',\n\
                    <input name=\"csrf_token\" value=\"abcdef\">\n\
                    commit 0123456789abcdef0123456789abcdef01234567\n\
                    -----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBg\n-----END PRIVATE KEY-----\n\
                    if (!hash_equals($token, $given)) { http_response_code(403); }\n";
        let told = s.clean(file);
        for secret in ["correcthorse", "s3cr3t!", "abcdef", "0123456789", "MIIEvQ"] {
            assert!(!told.contains(secret), "{secret} in {told}");
        }
        for code in
            ["$password = $_POST['password'];", "if (!hash_equals($token, $given)) { http_response_code(403); }"]
        {
            assert!(told.contains(code), "{code} not in {told}");
        }
    }

    #[test]
    fn no_part_of_a_known_value_is_left_wherever_they_begin_and_overlap() {
        let mut dice = 7u64;
        let mut next = |n: u64| {
            dice = dice.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (dice >> 33) % n
        };
        for _ in 0..3_000 {
            let mut word = |from: u64, n: u64| -> String {
                let long = from + next(n);
                (0..long).map(|_| ["a", "b", "é"][next(3) as usize]).collect()
            };
            let (mut s, values) = (Secrets::default(), (0..6).map(|_| word(3, 6)).collect::<Vec<_>>());
            values.iter().for_each(|v| s.add(v));
            let text = word(0, 60);
            let mut gone = vec![false; text.len()];
            for v in values.iter().filter(|v| v.len() >= SHORTEST) {
                for at in (0..text.len()).filter(|at| text.as_bytes()[*at..].starts_with(v.as_bytes())) {
                    gone[at..at + v.len()].fill(true);
                }
            }
            let left: String = text.char_indices().filter(|(i, _)| !gone[*i]).map(|(_, c)| c).collect();
            let told = s.clean(&text);
            let told: Vec<&str> = told.split('«').map(|part| part.split('»').next_back().unwrap()).collect();
            assert_eq!(told.concat(), left, "{text:?} {values:?}");
        }
    }

    /// Whoever writes a text can make it as hard to clean as they like. It takes no longer than its length allows, and a
    /// text that is too much is told not at all, rather than with a secret in it.
    #[test]
    fn a_text_made_to_be_hard_to_clean_is_left_out_and_a_long_one_is_not() {
        let codes = |n: usize| (0..n).map(|i| format!("a{i:019} ")).collect::<String>();
        let long = |n: usize| (0..n).map(|i| format!("{} ", format!("a{i:09}").repeat(200))).collect::<String>();
        let nested = |n: usize| "key=".repeat(n);
        // Each value is the beginning of the next, and the text after them could be any of them at each of its letters.
        let alike = (4..1000).map(|n| format!("key=\"{}\" ", "a".repeat(n))).collect::<String>() + &"a".repeat(300_000);
        let known = codes(40_000).repeat(3);
        let hard = [
            codes(200_000),
            long(600),
            nested(500_000),
            "key='".repeat(300_000),
            "key=\"(".repeat(300_000),
            alike,
            known,
        ];
        for text in hard {
            let mut s = Secrets::default();
            let told = s.clean(&text);
            assert!(told == TOO_MANY || !told.contains("key='key"), "{:.200}", told);
            assert!(s.numbers.len() + s.long.len() <= SPOTTED);
            // What was known before is hidden still, and a text without anything new is told.
            assert_eq!(s.clean("an honest word"), "an honest word");
        }
        let mut s = Secrets::default();
        let honest =
            format!("{}password=correcthorse {}", "a line of a file, as they are. ".repeat(100_000), codes(20_000));
        let told = s.clean(&honest);
        assert!(told.starts_with("a line of a file") && told.matches("«secret").count() == 20_001);
        assert!(!told.contains("correcthorse") && !told.contains("a00000"));
    }

    #[test]
    fn a_password_in_a_json_of_any_size_is_hidden_everywhere() {
        for people in [10, 5_000, 60_000] {
            let one = |i: u32| {
                format!("{{\"id\":{i},\"name\":\"n{i}\",\"password\":\"hunter{i:06}\",\"pins\":[{{\"pin\":7.25}}]}}")
            };
            let all = format!("[{}]", (0..people).map(one).collect::<Vec<_>>().join(","));
            for (asked, answered) in [("", all.as_str()), (all.as_str(), "")] {
                let mut s = Secrets::default();
                s.learn(&record("/", &[], asked, answered));
                let told = s.clean("login ana hunter000007 ok, and 7.25");
                assert!(told.starts_with("login ana «secret ") && !told.contains("7.25"), "{people}: {told}");
                assert!(!s.clean(&all[..400]).contains("hunter"));
            }
        }
    }

    /// Somebody may have such a word for a password on purpose. Whoever answers has to understand the question all the same.
    #[test]
    fn what_agents_and_models_say_to_each_other_stays_as_it_is() {
        let mut s = Secrets::default();
        let words =
            "user assistant text tool_use tool_result auto high disabled null json_object image/png look path object";
        for word in words.split(' ') {
            s.learn(&record("/", &[("Cookie", &format!("theme={word}"))], "", ""));
        }
        let id = "toolu_01A09q90qw90lq917835lq9";
        let call = |text: &str| {
            serde_json::json!({"model": "null-1", "tool_choice": {"type": "auto"}, "thinking": {"type": "disabled"},
              "output_config": {"effort": "high"}, "response_format": {"type": "json_object"},
              "tools": [{"name": "look", "input_schema": {"type": "object", "required": ["path"]}}],
              "system": [{"type": "text", "text": text}], "messages": [
                {"role": "user", "content": [{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "aGk="}}]},
                {"role": "assistant", "content": [
                    {"type": "thinking", "thinking": text, "signature": "EuYBCkQYAiJAZWR3MzR5dzQ1eQ+/a9=="},
                    {"type": "tool_use", "id": id, "name": "look", "input": {"command": text, "id": text}}]},
                {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": text}]}]})
        };
        let mut asked = call("password=hunter2x");
        s.clean_question(&mut asked);
        assert_eq!(asked, call("password=«secret 16»"));
        // The other form that is spoken.
        let call = |text: &str| {
            serde_json::json!({"model": "auto", "tool_choice": "auto", "reasoning_effort": "high", "stop": ["object"],
              "response_format": {"type": "json_object"}, "stream_options": {"include_usage": true},
              "tools": [{"type": "function", "function": {"name": "look", "parameters": {"type": "object", "enum": ["high"]}}}],
              "messages": [{"role": "system", "content": text}, {"role": "user", "content": [{"type": "text", "text": text}]},
                {"role": "assistant", "content": null, "tool_calls": [
                    {"id": "call_Ab12Ab12Ab12Ab12Ab12Ab12", "type": "function", "function": {"name": "look", "arguments": text}}]},
                {"role": "tool", "tool_call_id": "call_Ab12Ab12Ab12Ab12Ab12Ab12", "content": text}]})
        };
        let mut asked = call("{\"password\": \"hunter2x\", \"path\": \"/x\"}");
        s.clean_question(&mut asked);
        assert_eq!(asked, call("{\"password\": \"«secret 16»\", \"«secret 14»\": \"/x\"}"));
        // The same names with something else in them are no more than names.
        let mut other = serde_json::json!({"messages": [{"role": "a hunter2x", "id": "call_ hunter2x", "signature": "is hunter2x!"}]});
        s.clean_question(&mut other);
        assert!(!other.to_string().contains("hunter"), "{other}");
    }

    /// One request may have as much as the gate lets in. They are looked at one after the other, however many there are.
    #[test]
    fn a_journal_with_large_requests_is_learned_from_in_little_memory() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["secrets::tests::learns_from_large_requests", "--exact", "--ignored", "--nocapture"])
            .env("MallocLargeCache", "0") // a Mac would count what was freed already
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{said}{}", String::from_utf8_lossy(&out.stderr));
    }

    #[ignore = "started by the test above"]
    #[tokio::test]
    async fn learns_from_large_requests() {
        use std::io::Write;
        let number = |name: &str, usual: usize| std::env::var(name).map_or(usual, |n| n.parse().unwrap());
        let (many, large) = (number("UCHRON_MANY", 12), number("UCHRON_LARGE", 10) << 20);
        let path = std::env::temp_dir().join(format!("uchron-large-{}.jsonl", std::process::id()));
        let mut file = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
        let body = STANDARD.encode(format!("password=hunter2x&note={}", "y".repeat(large)));
        for no in 0..many {
            let (t0, u) = (5.0 + no as f64, "/upload");
            writeln!(
                file,
                r#"{{"k":"q","no":{no},"t0":{t0},"m":"POST","u":"{u}","v":1,"h":[],"f":true,"b":"{body}"}}"#
            )
            .unwrap();
            writeln!(
                file,
                r#"{{"k":"a","no":{no},"t1":{t0},"s":413,"r":"No","h":[["Set-Cookie","a=c00kie{no}"]],"b":""}}"#
            )
            .unwrap();
        }
        file.flush().unwrap();
        drop((file, body));
        let mut tail = Tail::open(&path).unwrap();
        tail.poll().unwrap();
        std::fs::remove_file(&path).unwrap();
        let mib = || {
            let me = std::process::id().to_string();
            let out = std::process::Command::new("ps").args(["-o", "rss=", "-p", &me]).output().unwrap();
            String::from_utf8_lossy(&out.stdout).trim().parse::<u64>().unwrap() >> 10
        };
        let (secrets, tail, before) = (Arc::default(), tokio::sync::Mutex::new(tail), mib());
        let over = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let is_over = over.clone();
        // On a thread of its own, for the journal is read without a pause.
        let watcher = std::thread::spawn(move || {
            let mut most = 0;
            while !is_over.load(std::sync::atomic::Ordering::SeqCst) {
                most = most.max(mib());
            }
            most
        });
        learn(&secrets, &tail, 0).await.unwrap();
        over.store(true, std::sync::atomic::Ordering::SeqCst);
        let most = watcher.join().unwrap();
        println!("{many} of {} MiB: {} MiB more", large >> 20, most.saturating_sub(before));
        assert!(most.saturating_sub(before) < number("UCHRON_MAY", 100) as u64, "{most} MiB, and {before} before");
        let last = many - 1;
        assert_eq!(with(&secrets, move |s| s.clean(&format!("hunter2x c00kie{last}"))).await.matches('«').count(), 2);
    }

    /// What one visitor sends may not make the agent blind to everything, and is hidden all the same.
    #[test]
    fn a_visitor_who_sends_millions_of_secrets_hides_nothing_but_those() {
        let mut s = Secrets::default();
        let many = format!("{{\"token\":{:?}}}", (1_000_000..1_600_000).collect::<Vec<u32>>());
        s.learn(&record("/", &[], &many, ""));
        s.learn(&record("/", &[], &format!("password={}", "x".repeat(4 << 20)), ""));
        s.learn(&record("/login", &[("Cookie", "sid=b0ard-s3cret")], "password=corr3ct horse!&user=ana", ""));
        assert!(!s.full && s.numbers.len() + s.long.len() == MOST);
        let told = s.clean("honest words, 1000007 and 1599999, \"b0ard-s3cret\", corr3ct horse!, by ana.");
        assert!(told.contains(" and «secret», "), "{told}");
        for secret in ["1000007", "1599999", "b0ard", "corr3ct", "horse"] {
            assert!(!told.contains(secret), "{secret} in {told}");
        }
        assert!(told.starts_with("honest words, ") && told.ends_with(", by ana."), "{told}");
        // What only looks like a secret is counted once, wherever it is remembered.
        let codes = (0..1_000).map(|i| format!("a{i:019} ")).collect::<String>();
        for _ in 0..60 {
            assert_ne!(s.clean(&codes), TOO_MANY);
        }
        assert_eq!(s.spotted, 1_000);
    }

    #[test]
    fn when_there_is_room_for_no_more_secrets_nothing_is_told() {
        let mut s = Secrets::default();
        (0..MOST).for_each(|i| s.add(&format!("n{i:07}")));
        (0..MOST_WORDS as u64).for_each(|i| _ = s.words.insert(i));
        assert!(!s.full && s.clean("honest words") == "honest words");
        s.learn(&record("/", &[], "password=hunter2", ""));
        assert!(s.full && s.has_room().is_err() && s.clean("honest words") == TOO_MANY);
    }

    /// A shop that gives every visitor another long cookie with each answer.
    #[test]
    fn long_cookies_that_change_all_the_time_take_little_memory_and_are_hidden() {
        let mut s = Secrets::default();
        let cookie = |i: usize| format!("{}{i:06}{}", "eyJhbGciOi.".repeat(20), "claims-and-more ".trim().repeat(250));
        for i in 0..50_000 {
            s.add(&cookie(i));
        }
        let kept: usize = s.begin.keys().map(|begins| begins.len()).sum();
        assert!(!s.full && s.long.len() == 50_000 && kept <= 50_000 * HEAD);
        assert_eq!(s.clean(&format!("Cookie: a={}; b=1", cookie(31_007))), "Cookie: a=«secret 31008»; b=1");
    }

    /// The place where a long value is cut may be in the middle of a letter.
    #[test]
    fn long_values_that_begin_alike_are_found_whatever_letter_stands_where_they_are_cut() {
        for long in HEAD - 3..HEAD + 3 {
            let values = ["b", "é", "e", "\u{1d11e}", ""].map(|next| format!("{}{next}and so on", "x".repeat(long)));
            let mut s = Secrets::default();
            values.iter().for_each(|v| s.add(v));
            for (i, v) in (1..).zip(&values) {
                assert_eq!(s.clean(&format!("it is {v}!")), format!("it is «secret {i}»!"), "{long}");
            }
        }
    }

    /// A look has to be cleaned while the questions of the same agent are, and its gate may have one processor.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn whoever_waits_for_the_secrets_keeps_no_visitor_waiting() {
        let secrets = Arc::<Mutex<Secrets>>::default();
        let (of, (tell, told)) = (secrets.clone(), std::sync::mpsc::channel());
        std::thread::spawn(move || {
            let _held = of.lock().unwrap();
            tell.send(()).unwrap();
            std::thread::sleep(std::time::Duration::from_secs(1));
        });
        told.recv().unwrap();
        let began = std::time::Instant::now();
        let looks = tokio::spawn(async move { with(&secrets, |s| s.clean("nothing much")).await });
        let visitor = tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            began.elapsed()
        });
        assert!(visitor.await.unwrap().as_millis() < 500);
        assert_eq!(looks.await.unwrap(), "nothing much");
    }

    /// Hundreds of long values that begin alike, and a text that could be any of them at each of its letters.
    #[test]
    fn a_text_that_would_take_hours_is_left_out() {
        let alike = |i: usize| format!("{}{i:04}", "a".repeat(4_080));
        let mut s = Secrets::default();
        (0..490).for_each(|i| s.add(&alike(i)));
        assert_eq!(s.clean(&"a".repeat(1 << 20)), TOO_MANY);
        assert_eq!(s.steps, 0, "that is what bounds the time");
        let mut many = Value::from(vec!["a".repeat(5_000); 300]);
        s.clean_all(&mut many);
        assert_eq!(many[299], TOO_MANY);
        let mut many = Value::from(vec!["x"; 5_000]);
        s.clean_all(&mut many);
        assert_eq!(many, Value::from(vec!["x"; 5_000]));
        assert!(s.steps >= SOME_STEPS, "short texts cost nothing, however long the values are");
        // Thousands of visitors with a long token each, that begins with the same words, are none of that.
        let token = |i: usize| format!("{}{i:04}", "eyJhbGciOi.".repeat(150));
        let mut s = Secrets::default();
        (0..5_000).for_each(|i| s.add(&token(i)));
        assert_eq!(s.clean(&format!("it is {}!", token(7))), "it is «secret 8»!");
    }

    #[test]
    fn any_blank_may_stand_before_a_secret() {
        for blank in ['\r', '\u{a0}', '\u{3000}', '\u{b}', '\u{85}', ' ', '\t'] {
            for sign in ['=', ':'] {
                let told = Secrets::default().clean(&format!("password{sign}{blank}hunter2 and on"));
                assert!(!told.contains("hunter2") && told.ends_with(" and on"), "{told:?}");
            }
        }
    }

    #[test]
    fn a_secret_may_begin_with_the_word_that_a_form_has_before_its_value() {
        for (word, set) in [
            ("valueof", "DB_PASSWORD=valueofnobody"),
            ("contentw", "api_key: contentwithnothing\n"),
            ("ab12", "DB_PASSWORD=\"value,ab12\""),
            ("zz9", "DB_PASSWORD='content:zz9'"),
        ] {
            let told = Secrets::default().clean(set);
            assert!(!told.contains(word), "{told}");
        }
        let form = Secrets::default().clean(r#"<input name="csrf_token" value="abcdefghijk">"#);
        assert!(form.contains("value=") && !form.contains("abcdefghijk"), "{form}");
    }

    #[test]
    fn a_json_that_is_small_on_the_wire_and_large_in_memory_is_not_read() {
        let of = |n: usize| format!("[{}0]", "{\"a\":0},".repeat(n));
        assert!(json(of(20_000).as_bytes()).is_some() && json(of(60_000).as_bytes()).is_none());
        let words = format!("[\"{}\"]", "a, b [c] {d} \\\" ".repeat(100_000));
        assert!(json(words.as_bytes()).is_some(), "what stands in a text is no part");
    }
}
