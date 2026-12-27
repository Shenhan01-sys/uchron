//! What an agent is not told. A value that went through the gate as somebody's password, key, cookie or token, and what
//! looks like one in a file, becomes `«secret 3»` wherever it stands. The same value always has the same number, so an
//! agent can still see that the key a scanner sends is the token of a settings file, without learning it.
//!
//! This keeps secrets out of prompts and logs. It holds nobody back who wants them: whoever may run commands on a copy
//! of the machine can have them printed in a way that nothing here knows.

use crate::{http1::Headers, record::Record};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;
use std::collections::HashMap;

/// Shorter values are words of everyday life, and hiding them would hide the page.
const SHORTEST: usize = 4;
/// A mixture of letters and digits this long is a code of some kind, wherever it stands.
const CODE: usize = 20;

#[derive(Default)]
pub struct Secrets {
    numbers: HashMap<String, usize>,
    /// The same values, the longest first: one may be the beginning of another.
    longest: Vec<String>,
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

impl Secrets {
    fn add(&mut self, value: &str) {
        let value = value.trim();
        if value.len() < SHORTEST || value.starts_with('«') || self.numbers.contains_key(value) {
            return;
        }
        self.numbers.insert(value.to_string(), self.numbers.len() + 1);
        let at = self.longest.partition_point(|v| v.len() >= value.len());
        self.longest.insert(at, value.to_string());
    }

    fn fields(&mut self, form: &str) {
        for (name, value) in form.split('&').filter_map(|f| f.split_once('=')) {
            if private(&unescaped(name)) || personal(&unescaped(name)) {
                self.add(value);
                self.add(&unescaped(value));
            }
        }
    }

    fn json(&mut self, v: &Value, named: bool) {
        match v {
            Value::Object(all) => all.iter().for_each(|(k, v)| self.json(v, named || private(k) || personal(k))),
            Value::Array(all) => all.iter().for_each(|v| self.json(v, named)),
            Value::String(s) if named => self.add(s),
            Value::Number(n) if named => self.add(&n.to_string()),
            _ => {}
        }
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
        match serde_json::from_slice(&r.request.body) {
            Ok(v) => self.json(&v, false),
            Err(_) if sent.is_empty() => self.fields(&String::from_utf8_lossy(&r.request.body)),
            Err(_) => {}
        }
        if let Ok(v) = serde_json::from_slice(&r.response.plain()) {
            self.json(&v, false);
        }
    }

    /// Finds what looks like a secret in a text nobody sent through the gate: a value behind a telling name, a private
    /// key, and long codes.
    fn spot(&mut self, text: &str) {
        let mut in_key = false;
        for line in text.lines() {
            if line.contains("PRIVATE KEY-----") {
                in_key = line.contains("-----BEGIN");
            } else if in_key {
                self.add(line);
            }
            let words: Vec<(usize, &str)> = line
                .char_indices()
                .filter(|(i, c)| word(*c) && !line[..*i].ends_with(word))
                .map(|(i, _)| (i, line[i..].split(|c| !word(c)).next().unwrap_or_default()))
                .collect();
            for (i, w) in &words {
                let mixed = w.bytes().any(|b| b.is_ascii_digit()) && w.bytes().any(|b| b.is_ascii_alphabetic());
                if w.len() >= CODE && mixed {
                    self.add(w);
                }
                if private(w) {
                    self.behind(&line[i + w.len()..]);
                }
            }
        }
    }

    /// The value that stands behind a telling name: a quoted one, or the rest of a setting's line.
    fn behind(&mut self, rest: &str) {
        let signs = |c: char| " \t'\"=:>,()".contains(c);
        let gap = &rest[..rest.len() - rest.trim_start_matches(signs).len()];
        let after = &rest[gap.len()..];
        // name="csrf_token" value="…"
        let after = after.strip_prefix("value").or_else(|| after.strip_prefix("content")).map_or((gap, after), |a| {
            let value = a.trim_start_matches(signs);
            (&a[..a.len() - value.len()], value)
        });
        match after {
            (gap, value) if gap.ends_with(['\'', '"']) && (gap.len() > 1 || gap.contains('=')) => {
                let quote = if gap.ends_with('"') { '"' } else { '\'' };
                self.add(value.split(quote).next().unwrap_or_default());
            }
            (gap, value) if gap.contains(['=', ':']) && !value.starts_with(['$', '{', '[', '<', '@', '/']) => {
                let value = value.split_whitespace().next().unwrap_or_default();
                if value.len() >= 6 && !value.contains(['(', ';']) {
                    self.add(value);
                }
            }
            _ => {}
        }
    }

    /// The text as an agent may read it.
    pub fn clean(&mut self, text: &str) -> String {
        self.spot(text);
        let mut out = without_short_codes(text);
        for value in &self.longest {
            if out.contains(value.as_str()) {
                out = out.replace(value.as_str(), &format!("«secret {}»", self.numbers[value]));
            }
        }
        out
    }

    /// The same for every text inside a value.
    pub fn clean_all(&mut self, v: &mut Value) {
        match v {
            Value::String(s) => *s = self.clean(s),
            Value::Array(all) => all.iter_mut().for_each(|v| self.clean_all(v)),
            Value::Object(all) => all.values_mut().for_each(|v| self.clean_all(v)),
            _ => {}
        }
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
}
