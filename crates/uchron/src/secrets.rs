//! What an agent is not told. A value that went through the gate as somebody's password, key, cookie or token, and what
//! looks like one in a file, becomes `«secret 3»` wherever it stands. The same value always has the same number, so an
//! agent can still see that the key a scanner sends is the token of a settings file, without learning it.
//!
//! This keeps secrets out of prompts and logs. It holds nobody back who wants them: whoever may run commands on a copy
//! of the machine can have them printed in a way that nothing here knows.

use crate::{http1::Headers, record::Record};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::de::{DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Number, Value};
use std::{
    collections::{HashMap, HashSet},
    fmt,
    sync::{Arc, Mutex},
};

/// Shorter values are words of everyday life, and hiding them would hide the page.
const SHORTEST: usize = 4;
/// A mixture of letters and digits this long is a code of some kind, wherever it stands.
const CODE: usize = 20;

/// Whoever writes a text can make it look like nothing but secrets. This many of them, and this many bytes, are remembered
/// by their look alone; and a value is looked for behind telling names until so many times the text was read.
const SPOTTED: usize = 50_000;
const SPOTTED_BYTES: usize = 2 << 20;
const READ_AGAIN: usize = 8;
/// Values are looked for by their first this many bytes, all at once. What stands behind that in a longer one is compared
/// only where those are found.
const HEAD: usize = 1024;
/// How much may be done for each byte of a text, where one step is one value looked at or a few bytes compared. Texts that
/// somebody made for it could take hours; what others write takes a hundredth of this.
const STEPS: usize = 64;
/// And so much for any question, however short it is.
const SOME_STEPS: usize = 16 << 20;
const COMPARED: usize = 32;
/// What is told instead of a text with more in it. A part of it would hold what could not be hidden.
pub const TOO_MANY: &str = "[left out: more of this looks like secrets than can be hidden]";
/// What visitors send is remembered too, and somebody may send millions of passwords. Beyond this many values or bytes an
/// agent is told nothing any more: that is better than a gate without memory, or a secret that is told.
const MOST: usize = 1_000_000;
const MOST_BYTES: usize = 64 << 20;
/// How many parts a JSON may have. A few bytes for each become a hundred times as many in memory.
const PARTS: usize = 50_000;

/// A value, or the first bytes of longer ones.
struct Known {
    begins: Arc<str>,
    /// When it is a value itself, its number.
    number: Option<usize>,
    /// Those that begin like this and are longer, the longest first.
    longer: Vec<Arc<str>>,
    /// The longest of the others that this one begins with.
    shorter: Option<u32>,
}

#[derive(Default)]
pub struct Secrets {
    numbers: HashMap<Arc<str>, usize>,
    /// The same values in the order of their letters, once somebody looks for them.
    sorted: Vec<Known>,
    /// The first letters of all of them, for most places of a text begin none.
    heads: HashSet<[u8; SHORTEST]>,
    /// How much was remembered by its look alone: values and bytes.
    spotted: [usize; 2],
    /// How many steps are left for what is being cleaned.
    steps: usize,
    /// How many bytes all of them have, and whether one was left out for want of room.
    bytes: usize,
    full: bool,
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
    let name = name.to_ascii_lowercase();
    name.split(['_', '-']).any(|w| ["cvv", "cvv2", "cvc", "csc", "pin", "otp"].contains(&w))
}

/// The fields of a form that is sent in parts, by name.
fn parts(kind: &str, body: &[u8]) -> Vec<(String, String)> {
    let after = |text: &str, what: &str| {
        let rest = text.split_once(what)?.1;
        let value = rest.strip_prefix('"').unwrap_or(rest);
        Some(value.split(['"', ';', '\r', '\n']).next().unwrap_or_default().to_string())
    };
    let Some(boundary) = after(kind, "boundary=").filter(|b| !b.is_empty()) else { return Vec::new() };
    let body = String::from_utf8_lossy(body);
    let field = |part: &str| {
        let (head, value) = part.split_once("\r\n\r\n")?;
        (!head.contains("filename=")).then_some(())?;
        Some((after(head, " name=")?, value.strip_suffix("\r\n").unwrap_or(value).to_string()))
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
        let gap = rest.len() - rest.trim_start_matches(|c: char| "\"'=:>, \r\n".contains(c)).len();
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

/// A part of a JSON, and whether it stands behind a telling name.
struct Named<'a> {
    secrets: &'a mut Secrets,
    named: bool,
}

impl Named<'_> {
    fn number<E>(self, n: impl Into<Number>) -> Result<(), E> {
        if self.named {
            self.secrets.add(&n.into().to_string());
        }
        Ok(())
    }
}

impl<'de> DeserializeSeed<'de> for Named<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, read: D) -> Result<(), D::Error> {
        read.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Named<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut all: A) -> Result<(), A::Error> {
        while let Some(name) = all.next_key::<String>()? {
            let named = self.named || private(&name) || personal(&name);
            all.next_value_seed(Named { secrets: self.secrets, named })?;
        }
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut all: A) -> Result<(), A::Error> {
        while all.next_element_seed(Named { secrets: self.secrets, named: self.named })?.is_some() {}
        Ok(())
    }

    fn visit_str<E>(self, s: &str) -> Result<(), E> {
        if self.named {
            self.secrets.add(s);
        }
        Ok(())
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

impl Secrets {
    fn add(&mut self, value: &str) {
        let value = value.trim();
        if value.len() < SHORTEST || value.starts_with('«') || self.numbers.contains_key(value) {
            return;
        }
        if self.numbers.len() >= MOST || self.bytes + value.len() > MOST_BYTES {
            self.full = true;
            return;
        }
        self.bytes += value.len();
        let value: Arc<str> = value.into();
        self.heads.extend(value.as_bytes().first_chunk());
        self.numbers.insert(value, self.numbers.len() + 1);
        self.sorted.clear();
    }

    /// Remembers what only looks like a secret. Tells whether there was room for it.
    fn add_spotted(&mut self, value: &str) -> bool {
        let before = self.numbers.len();
        let [values, bytes] = self.spotted;
        if values >= SPOTTED || bytes + value.len() > SPOTTED_BYTES {
            return value.trim().len() < SHORTEST || self.numbers.contains_key(value.trim());
        }
        self.add(value);
        if self.numbers.len() > before {
            self.spotted = [values + 1, bytes + value.len()];
        }
        true
    }

    /// Puts all of them in order, when there is a new one.
    fn sort(&mut self) {
        if !self.sorted.is_empty() {
            return;
        }
        let mut all: Vec<(&Arc<str>, usize)> = self.numbers.iter().map(|(value, number)| (value, *number)).collect();
        all.sort_unstable();
        // What begins with the same bytes stands together, and the shortest of it first.
        for (value, number) in all {
            let begins = &value[..value.floor_char_boundary(HEAD)];
            let is_whole = begins.len() == value.len();
            match self.sorted.last_mut().filter(|last| *last.begins == *begins) {
                Some(last) => last.longer.push(value.clone()),
                None => self.sorted.push(Known {
                    begins: if is_whole { value.clone() } else { begins.into() },
                    number: is_whole.then_some(number),
                    longer: if is_whole { Vec::new() } else { vec![value.clone()] },
                    shorter: None,
                }),
            }
        }
        let mut open: Vec<u32> = Vec::new();
        for i in 0..self.sorted.len() {
            self.sorted[i].longer.sort_by_key(|value| std::cmp::Reverse(value.len()));
            while open.pop_if(|o| !self.sorted[i].begins.starts_with(&*self.sorted[*o as usize].begins)).is_some() {}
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
        let mut known = &self.sorted[self.sorted.partition_point(|k| k.begins.as_bytes() <= text).checked_sub(1)?];
        let value = known.begins.as_bytes();
        let same = value.chunks(64).zip(text.chunks(64)).take_while(|(a, b)| a == b).count() * 64;
        let rest = value.iter().skip(same).zip(text.iter().skip(same));
        let alike = same.min(value.len()) + rest.take_while(|(a, b)| a == b).count();
        *steps += 16;
        loop {
            *steps += 1;
            if known.begins.len() <= alike {
                let too_long = known.longer.partition_point(|value| value.len() > text.len());
                for value in &known.longer[too_long..] {
                    *steps += 1 + value.len() / COMPARED;
                    if text.starts_with(value.as_bytes()) {
                        return Some((value.len(), self.numbers[value]));
                    }
                }
                if let Some(number) = known.number {
                    return Some((known.begins.len(), number));
                }
            }
            known = &self.sorted[known.shorter? as usize];
        }
    }

    fn fields(&mut self, form: &str) {
        for (name, value) in form.split('&').filter_map(|f| f.split_once('=')) {
            if private(&unescaped(name)) || personal(&unescaped(name)) {
                self.add(value);
                self.add(&unescaped(value));
            }
        }
    }

    /// Learns from a JSON of any size as it is read: whoever visits may have sent it, and as a whole it could fill the memory.
    /// Tells whether it was one.
    fn json(&mut self, text: &[u8]) -> bool {
        let mut read = serde_json::Deserializer::from_slice(text);
        Named { secrets: self, named: false }.deserialize(&mut read).is_ok() && read.end().is_ok()
    }

    fn headers(&mut self, headers: &Headers) {
        for (name, value) in headers {
            let value = String::from_utf8_lossy(value);
            match name.to_ascii_lowercase().as_str() {
                "cookie" => value.split(';').filter_map(|c| c.split_once('=')).for_each(|(_, v)| self.add(v)),
                "set-cookie" => {
                    if let Some((_, v)) = value.split(';').next().and_then(|c| c.split_once('=')) {
                        self.add(v);
                    }
                }
                "authorization" | "proxy-authorization" => {
                    let (scheme, given) = value.split_once(' ').unwrap_or(("", &value));
                    self.add(given);
                    let basic = scheme.eq_ignore_ascii_case("basic").then(|| STANDARD.decode(given).ok()).flatten();
                    if let Some(pair) = basic
                        && let Some((_, password)) = String::from_utf8_lossy(&pair).split_once(':')
                    {
                        self.add(password);
                    }
                }
                name if private(name) => self.add(&value),
                _ => {}
            }
        }
    }

    /// Learns what a request and its answer gave away.
    pub fn learn(&mut self, r: &Record) {
        self.headers(&r.request.headers);
        self.headers(&r.response.headers);
        if let Some((_, query)) = r.request.target.split_once('?') {
            self.fields(query);
        }
        let kind = r.request.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-type"));
        let kind = kind.map(|(_, v)| String::from_utf8_lossy(v).into_owned()).unwrap_or_default();
        let sent = if kind.starts_with("multipart/") { parts(&kind, &r.request.body) } else { Vec::new() };
        for (name, value) in &sent {
            if private(name) || personal(name) {
                self.add(value);
            }
        }
        if !self.json(&r.request.body) && sent.is_empty() {
            self.fields(&String::from_utf8_lossy(&r.request.body));
        }
        self.json(&r.response.plain());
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
        // name="csrf_token" value="…"
        let after = after.strip_prefix("value").or_else(|| after.strip_prefix("content")).map_or((gap, after), |a| {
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
            return without_short_codes(text);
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
        out + &text[told..]
    }

    /// Whether everything in it that looks like a secret could be remembered. What stands in one text may be a secret by
    /// the look of another.
    fn spot_all(&mut self, v: &mut Value) {
        match v {
            Value::String(s) => {
                self.steps += STEPS * s.len();
                if !self.spot(s) {
                    *s = TOO_MANY.into();
                }
            }
            Value::Array(all) => all.iter_mut().for_each(|v| self.spot_all(v)),
            Value::Object(all) => all.values_mut().for_each(|v| self.spot_all(v)),
            _ => {}
        }
    }

    fn hide_all(&mut self, v: &mut Value) {
        match v {
            Value::String(s) => *s = self.hide(s),
            Value::Array(all) => all.iter_mut().for_each(|v| self.hide_all(v)),
            Value::Object(all) => all.values_mut().for_each(|v| self.hide_all(v)),
            _ => {}
        }
    }

    /// The same for every text inside a value.
    pub fn clean_all(&mut self, v: &mut Value) {
        self.steps = SOME_STEPS;
        self.spot_all(v);
        self.hide_all(v);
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
            let (mut s, began) = (Secrets::default(), std::time::Instant::now());
            let told = s.clean(&text);
            println!("{} KiB of {:.12}… took {:?}", text.len() >> 10, text, began.elapsed());
            assert!(told == TOO_MANY || !told.contains("key='key"), "{:.200}", told);
            assert!(s.numbers.len() <= SPOTTED && s.numbers.keys().map(|v| v.len()).sum::<usize>() <= SPOTTED_BYTES);
            assert!(began.elapsed().as_secs() < 20, "{:?} for {}…", began.elapsed(), &text[..20]);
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

    #[test]
    fn when_visitors_sent_more_secrets_than_can_be_remembered_nothing_is_told() {
        let mut s = Secrets::default();
        let body = |from: u32| format!("{{\"token\":{:?}}}", (from..from + 400_000).collect::<Vec<u32>>());
        for n in 1..=3 {
            assert_eq!(s.clean("honest words"), "honest words");
            s.learn(&record("/", &[], &body(n * 1_000_000), ""));
        }
        assert!(s.numbers.len() <= MOST);
        assert_eq!(s.clean("honest words"), TOO_MANY);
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
        let (mut s, began) = (Secrets::default(), std::time::Instant::now());
        (0..490).for_each(|i| s.add(&alike(i)));
        assert_eq!(s.clean(&"a".repeat(1 << 20)), TOO_MANY);
        let mut many = Value::from(vec!["a".repeat(5_000); 300]);
        s.clean_all(&mut many);
        assert_eq!(many[299], TOO_MANY);
        let mut many = Value::from(vec!["x"; 5_000]);
        s.clean_all(&mut many);
        assert_eq!(many, Value::from(vec!["x"; 5_000]));
        assert!(began.elapsed().as_secs() < 5, "{:?}", began.elapsed());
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
    fn a_json_that_is_small_on_the_wire_and_large_in_memory_is_not_read() {
        let of = |n: usize| format!("[{}0]", "{\"a\":0},".repeat(n));
        assert!(json(of(20_000).as_bytes()).is_some() && json(of(60_000).as_bytes()).is_none());
        let words = format!("[\"{}\"]", "a, b [c] {d} \\\" ".repeat(100_000));
        assert!(json(words.as_bytes()).is_some(), "what stands in a text is no part");
    }
}
