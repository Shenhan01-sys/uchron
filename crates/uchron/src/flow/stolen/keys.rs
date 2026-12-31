//! What looks like a key in a text: a value behind a telling name, and the shapes that well known services give theirs.
//!
//! The text is an answer to somebody who broke in, and they may have had a say in it. So it is read once from one end to
//! the other, no value is looked for further than a little way behind its name, and nothing in here may fail on a letter
//! that is cut in two: a failure would write a part of the text into the log.

use memchr::{memchr_iter, memmem};
use std::{collections::BTreeMap, ops::Range};

/// How far a value may stand behind its name, and how long it may be.
const NEAR: usize = 300;
const LONGEST: usize = 4096;
/// A private key may have this many bytes, and has at least so many that are letters and digits.
const BLOCK: usize = 16 << 10;
const FILLED: usize = 40;
/// How often a text is read in search of what stands behind names. Names that stand behind each other without a space
/// would each have all the others for their value.
const READ_AGAIN: usize = 16;
/// How long the name may be that is told of a key.
const NAMED: usize = 40;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    VisitorPassword,
    VisitorSession,
    VisitorKey,
    PrivateKey,
    Address,
    Password,
    Secret,
    ApiKey,
    Token,
    Session,
    Hash,
    Signed,
    Aws,
    GitHub,
    GitLab,
    Stripe,
    Slack,
    Google,
    Model,
}

impl Kind {
    pub const ALL: [Kind; 19] = [
        Kind::VisitorPassword,
        Kind::VisitorSession,
        Kind::VisitorKey,
        Kind::PrivateKey,
        Kind::Address,
        Kind::Password,
        Kind::Secret,
        Kind::ApiKey,
        Kind::Token,
        Kind::Session,
        Kind::Hash,
        Kind::Signed,
        Kind::Aws,
        Kind::GitHub,
        Kind::GitLab,
        Kind::Stripe,
        Kind::Slack,
        Kind::Google,
        Kind::Model,
    ];

    /// The word for programs, and the words for people.
    pub fn words(self) -> (&'static str, &'static str) {
        match self {
            Kind::VisitorPassword => ("visitor-password", "a password that somebody signed in with"),
            Kind::VisitorSession => ("visitor-session", "a session that somebody was signed in with"),
            Kind::VisitorKey => ("visitor-key", "a key or token that somebody sent"),
            Kind::PrivateKey => ("private-key", "a private key"),
            Kind::Address => ("address-with-password", "the password in an address"),
            Kind::Password => ("password", "a password, by its name"),
            Kind::Secret => ("secret", "a secret, by its name"),
            Kind::ApiKey => ("api-key", "a key, by its name"),
            Kind::Token => ("token", "a token, by its name"),
            Kind::Session => ("session", "a session, by its name"),
            Kind::Hash => ("password-hash", "the hash of a password, which can be guessed from it"),
            Kind::Signed => ("signed-token", "a signed token (JWT)"),
            Kind::Aws => ("aws-key", "what looks like a key of AWS"),
            Kind::GitHub => ("github-token", "what looks like a token of GitHub"),
            Kind::GitLab => ("gitlab-token", "what looks like a token of GitLab"),
            Kind::Stripe => ("stripe-key", "what looks like a key of Stripe"),
            Kind::Slack => ("slack-token", "what looks like a token of Slack"),
            Kind::Google => ("google-key", "what looks like a key of Google"),
            Kind::Model => ("model-key", "what looks like a key for a language model"),
        }
    }

    /// Whether somebody else was seen to use it.
    pub fn known(self) -> bool {
        matches!(self, Kind::VisitorPassword | Kind::VisitorSession | Kind::VisitorKey)
    }
}

/// Where a key stands in a text, and the name in front of it. The value itself is in here nowhere.
pub struct Key {
    pub kind: Kind,
    pub at: Range<usize>,
    pub name: Option<String>,
}

/// How a value stands behind its name.
#[derive(Clone, Copy, PartialEq)]
enum How {
    /// The rest of a line, as in a file of settings: `DB_PASSWORD=...`.
    Line,
    Quoted,
    /// With nothing around it, and whether the line ends behind it.
    Bare(bool),
    /// In the next field of a table, or in a tag of that name.
    Cell,
    /// In the same tag, as in a form that is filled in.
    Attribute,
}

/// Words that make any name one of something else, wherever they stand in it.
const OTHER: [&str; 24] = [
    "csrf",
    "xsrf",
    "csrfmiddlewaretoken",
    "authenticity",
    "requestverificationtoken",
    "captcha",
    "recaptcha",
    "hcaptcha",
    "turnstile",
    "form",
    "page",
    "next",
    "prev",
    "cursor",
    "continuation",
    "public",
    "publishable",
    "site",
    "sitekey",
    "placeholder",
    "example",
    "label",
    "hint",
    "error",
];
/// Words behind which a name tells something about a key, and not the key.
const ABOUT: [&str; 40] = [
    "length",
    "len",
    "min",
    "max",
    "minimum",
    "maximum",
    "count",
    "total",
    "limit",
    "size",
    "url",
    "uri",
    "path",
    "file",
    "filename",
    "policy",
    "field",
    "name",
    "lifetime",
    "timeout",
    "expires",
    "expiry",
    "expiration",
    "ttl",
    "type",
    "driver",
    "enabled",
    "required",
    "algorithm",
    "algo",
    "at",
    "date",
    "changed",
    "strength",
    "text",
    "title",
    "reset",
    "forgot",
    "id",
    "usage",
];
const KEYS: [&str; 17] = [
    "apikey",
    "privatekey",
    "accesskey",
    "secretkey",
    "encryptionkey",
    "signingkey",
    "masterkey",
    "authkey",
    "appkey",
    "accountkey",
    "sessionkey",
    "servicekey",
    "jwtkey",
    "hmackey",
    "noncekey",
    "sharedkey",
    "adminkey",
];
/// Words that only end like `pass`.
const EVERYDAY: [&str; 7] = ["bypass", "compass", "encompass", "overpass", "underpass", "surpass", "trespass"];
/// What stands in the place of a value, in examples, in schemas, in forms and in what they complain of.
const NOTHING: [&str; 49] = [
    "password",
    "passwort",
    "passwd",
    "pass",
    "secret",
    "token",
    "string",
    "text",
    "null",
    "none",
    "nil",
    "true",
    "false",
    "undefined",
    "empty",
    "blank",
    "required",
    "optional",
    "invalid",
    "valid",
    "missing",
    "incorrect",
    "wrong",
    "weak",
    "strong",
    "short",
    "reset",
    "forgot",
    "change",
    "confirm",
    "changeme",
    "change-me",
    "change_me",
    "default",
    "unset",
    "todo",
    "here",
    "value",
    "input",
    "field",
    "varchar",
    "boolean",
    "number",
    "integer",
    "readonly",
    "hidden",
    "current-password",
    "new-password",
    "user_password",
];
const HOLDS_NOTHING: [&str; 19] = [
    "example",
    "placeholder",
    "changeme",
    "your_",
    "your-",
    "yourpass",
    "yoursecret",
    "redacted",
    "masked",
    "replace_me",
    "put your unique",
    "xxxx",
    "***",
    "•",
    "●",
    "${",
    "{{",
    "%(",
    "<?",
];

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

/// The words of a name in lower case: `dbPassword2` and `DB_PASSWORD_2` are `db` and `password`.
fn words(name: &str) -> Vec<String> {
    let (b, mut out, mut word) = (name.as_bytes(), Vec::new(), String::new());
    for (i, c) in b.iter().enumerate() {
        let before = i.checked_sub(1).map(|i| b[i]);
        let next_low = b.get(i + 1).is_some_and(u8::is_ascii_lowercase);
        let begins = c.is_ascii_uppercase()
            && before.is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_uppercase() && next_low);
        if (begins || !c.is_ascii_alphabetic()) && !word.is_empty() {
            out.push(std::mem::take(&mut word));
        }
        if c.is_ascii_alphabetic() {
            word.push(c.to_ascii_lowercase() as char);
        }
    }
    out.extend((!word.is_empty()).then_some(word));
    out
}

/// Whether a name may be one of a key at all: most words of a text are none, and this is asked of each.
fn may_name(name: &[u8]) -> bool {
    const PARTS: [&[u8]; 10] =
        [b"pass", b"pwd", b"secret", b"token", b"key", b"sess", b"sid", b"cred", b"salt", b"authorization"];
    let begins = |at: &[u8]| PARTS.iter().any(|p| at.get(..p.len()).is_some_and(|a| a.eq_ignore_ascii_case(p)));
    (0..name.len()).any(|i| matches!(name[i] | 0x20, b'p' | b's' | b't' | b'k' | b'c' | b'a') && begins(&name[i..]))
}

/// What kind of key stands behind a name, when it is one of a key.
pub fn by_name(name: &str) -> Option<Kind> {
    if !may_name(name.as_bytes()) {
        return None;
    }
    let words = words(name);
    let (last, whole) = (words.last()?.as_str(), words.concat());
    let any = |of: &dyn Fn(&str) -> bool| words.iter().any(|w| of(w));
    let salts = matches!(last, "key" | "salt") && words.len() > 1 && shouts(name);
    if any(&|w| OTHER.contains(&w)) || any(&|w| w == "nonce") && !salts {
        return None;
    }
    if matches!(last, "sid" | "sessid" | "sessionid" | "phpsessid") || last == "id" && any(&|w| w == "session") {
        return Some(Kind::Session);
    }
    if ABOUT.contains(&last) {
        return None;
    }
    let pass = |w: &str| {
        ["password", "passwd", "passphrase"].iter().any(|p| w.contains(p))
            || w.ends_with("pwd")
            || w.ends_with("pass") && !EVERYDAY.contains(&w)
    };
    if any(&pass) {
        return Some(if any(&|w| matches!(w, "hash" | "digest" | "crypt")) { Kind::Hash } else { Kind::Password });
    }
    if any(&|w| w.contains("secret") || w.starts_with("credential")) {
        return Some(Kind::Secret);
    }
    if salts || KEYS.iter().any(|k| whole.contains(k)) {
        return Some(Kind::ApiKey);
    }
    any(&|w| w.contains("token") || matches!(w, "bearer" | "authorization")).then_some(Kind::Token)
}

/// Whether a name is written like those of an environment.
fn shouts(name: &str) -> bool {
    name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

/// Whether nothing but what belongs to a setting stands before it on its line. In a JSON a file of many lines is one text,
/// with `\n` between them.
fn begins_line(b: &[u8], at: usize) -> bool {
    let line = &b[at.saturating_sub(16)..at];
    let from = line.iter().rposition(|c| matches!(c, b'\n' | b'\r' | b'>' | b'"')).map_or(0, |i| i + 1);
    let from = memmem::rfind(line, b"\\n").map_or(from, |i| from.max(i + 2));
    let before = String::from_utf8_lossy(&line[from..]);
    matches!(before.trim_matches([' ', '\t', '#', ';', '$']), "" | "export" | "set" | "ENV" | "-e")
        && (from > 0 || line.len() == at)
}

/// Where the first of these bytes stands from `at` on, if it is no further than that.
fn find(b: &[u8], at: usize, far: usize, stops: impl Fn(u8) -> bool) -> Option<usize> {
    let end = b.len().min(at.saturating_add(far));
    b.get(at..end)?.iter().position(|c| stops(*c)).map(|i| at + i)
}

/// The rest of a line that is a setting, without the quotes around it and what somebody noted behind it.
fn rest_of_line(b: &[u8], from: usize) -> Range<usize> {
    let most = b.len().min(from + LONGEST);
    if let Some(quote) = b.get(from).filter(|c| matches!(c, b'"' | b'\''))
        && let Some(end) = closing(b, from + 1, &[*quote])
    {
        return from + 1..end;
    }
    let line = &b[from..most];
    let cuts: [&[u8]; 6] = [b"\n", b"\r", b"\\n", b"\\r", b"</", b" #"];
    let end = cuts.iter().filter_map(|cut| memmem::find(line, cut)).min().unwrap_or(line.len());
    let end = line[..end].iter().rposition(|c| !c.is_ascii_whitespace()).map_or(0, |i| i + 1);
    from..from + end
}

/// Where the quote stands that ends a value, but for those that a backslash takes the meaning from.
fn closing(b: &[u8], from: usize, quote: &[u8]) -> Option<usize> {
    let end = b.len().min(from + LONGEST);
    let mut i = from;
    while i < end {
        if b[i..].starts_with(quote) {
            return Some(i);
        }
        i += if b[i] == b'\\' { 2 } else { 1 };
    }
    None
}

/// The value in a tag of a form that has the name in one attribute and the value in another, and the name of the field.
fn in_tag(b: &[u8], name: &Range<usize>) -> Option<(Range<usize>, Option<Range<usize>>)> {
    let from = name.start - b[name.start.saturating_sub(NEAR)..name.start].iter().rev().position(|c| *c == b'<')?;
    let end = find(b, name.end, NEAR + LONGEST, |c| c == b'>')?;
    (!b[from..name.start].contains(&b'>')).then_some(())?;
    let of = |attribute: &[u8]| {
        let at = from + memmem::find(&b[from..end], attribute)? + attribute.len();
        let quote = b.get(at).filter(|c| matches!(c, b'"' | b'\''))?;
        Some(at + 1..find(b, at + 1, LONGEST, |c| c == *quote)?)
    };
    let value = of(b" value=").or_else(|| of(b" content="))?;
    Some((value, of(b" name=")))
}

/// Whether the name is the first of two words that a function takes which knows settings: `define('NAME', 'value')`.
fn in_call(b: &[u8], name: usize) -> bool {
    let before = String::from_utf8_lossy(&b[name.saturating_sub(12)..name]).into_owned();
    let before = before.trim_end_matches(['"', '\'', ' ']);
    before
        .strip_suffix('(')
        .is_some_and(|f| ["define", "env", "setenv", "putenv", "set"].iter().any(|w| f.ends_with(w)))
}

/// The value that stands behind a name, how it stands there, and the name of a form's field when it is another.
fn behind(b: &[u8], name: &Range<usize>, loud: bool) -> Option<(Range<usize>, How, Option<Range<usize>>)> {
    let next = |i: usize| b.get(i).copied().unwrap_or(0);
    if loud && next(name.end) == b'=' && begins_line(b, name.start) {
        return Some((rest_of_line(b, name.end + 1), How::Line, None));
    }
    let cell = |from: usize| Some((from..find(b, from, LONGEST, |c| c == b'<')?, How::Cell, None));
    if name.start > 0 && b[name.start - 1] == b'<' && next(name.end) == b'>' {
        return cell(name.end + 1);
    }
    let (mut i, mut quoted) = (name.end, false);
    for _ in 0..6 {
        match next(i) {
            b'"' | b'\'' | b'`' => (quoted, i) = (true, i + 1),
            b'\\' if next(i + 1) == b'"' => (quoted, i) = (true, i + 2),
            b']' | b' ' | b'\t' => i += 1,
            _ => break,
        }
    }
    let coded: [&[u8]; 3] = [b"&quot;", b"&#039;", b"&#39;"];
    let begins = |i: usize, all: &[&'static [u8]]| all.iter().find(|w| b[i.min(b.len())..].starts_with(w)).copied();
    i += begins(i, &coded).map_or(0, <[u8]>::len);
    i += b[i.min(b.len())..].iter().take_while(|c| matches!(c, b' ' | b'\t')).take(8).count();
    if begins(i, &[b"</td>", b"</th>"]).is_some() {
        let opens = find(b, i + 5, 40, |c| !c.is_ascii_whitespace()).filter(|at| b[*at..].starts_with(b"<td"))?;
        return cell(find(b, opens, NEAR, |c| c == b'>')? + 1);
    }
    if begins(i, &[b"==", b"::"]).is_some() {
        return None;
    }
    let sign = begins(i, &[b"=&gt;", b"=>", b":=", b"=", b":"]);
    let sign = sign.or_else(|| begins(i, &[b","]).filter(|_| quoted && in_call(b, name.start)));
    let Some(sign) = sign else {
        let (value, field) = in_tag(b, name).filter(|_| quoted)?;
        return Some((value, How::Attribute, field));
    };
    i += sign.len();
    let blank = |i: usize| find(b, i, NEAR, |c| !c.is_ascii_whitespace());
    // A list may go on in the next line.
    let quote = blank(i).filter(|at| matches!(b[*at], b'"' | b'\''));
    let line = quote.or_else(|| find(b, i, NEAR, |c| !matches!(c, b' ' | b'\t')))?;
    // What PHP says of a text: `string(7) "…"`.
    let told = blank(i).filter(|at| b[*at..].starts_with(b"string(")).and_then(|at| find(b, at, 20, |c| c == b')'));
    i = told.and_then(|at| blank(at + 1)).unwrap_or(line);
    if matches!(next(i), b'b' | b'u' | b'r') && matches!(next(i + 1), b'"' | b'\'') {
        i += 1;
    }
    if let Some(quote) = begins(i, &[b"\\\"", b"\"", b"'", b"`"]).or_else(|| begins(i, &coded)) {
        i += quote.len();
        return Some((i..closing(b, i, quote)?, How::Quoted, None));
    }
    i += begins(i, &[b"Bearer ", b"Basic ", b"Token "]).map_or(0, <[u8]>::len);
    let ends = |c: u8| c.is_ascii_whitespace() || b",;<>\"'&)}]|\\".contains(&c);
    let end = find(b, i, LONGEST, ends).unwrap_or(b.len().min(i + LONGEST));
    Some((i..end, How::Bare(matches!(next(end), 0 | b'\n' | b'\r' | b'\\')), None))
}

/// Whether a value says that there is none.
fn placeholder(value: &str) -> bool {
    let low = value.to_ascii_lowercase();
    let first = low.chars().next();
    // What a form complains of: `too_short`.
    let says = |part: &str| NOTHING.contains(&part);
    let complains = !low.contains(|c: char| c.is_ascii_digit()) && low.split(['_', '-']).any(says);
    low.chars().all(|c| Some(c) == first)
        || complains
        || low.starts_with(['$', '<', '%'])
        || NOTHING.contains(&low.trim_matches(['.', ':', '!', '?']))
        || HOLDS_NOTHING.iter().any(|w| low.contains(w))
}

/// Whether somebody would take this for a key of that kind. Between a label, what a form complains of, the name of a
/// variable and a weak password there is no sharp line, so whatever could be one of the others has to look like more.
fn plausible(kind: Kind, value: &str, how: How, loud: bool, page: bool) -> bool {
    let has = |of: fn(&u8) -> bool| value.bytes().any(|b| of(&b));
    let (digits, letters) = (has(u8::is_ascii_digit), has(u8::is_ascii_alphabetic));
    let (low, high) = (has(u8::is_ascii_lowercase), has(u8::is_ascii_uppercase));
    let blanks = value.contains(char::is_whitespace);
    let only = |signs: &str| value.bytes().all(|b| b.is_ascii_alphabetic() || signs.as_bytes().contains(&b));
    // `this.form.password`, and `getenv('X')`.
    let code = matches!(how, How::Bare(_)) && (value.contains(['(', '[', '{']) || value.contains('.') && only("._"));
    let place = value.contains("://") || value.starts_with(['/', '.']);
    if value.len() < 4 || value.chars().any(char::is_control) || placeholder(value) || code || place && !loud {
        return false;
    }
    let mixed = digits && letters || low && high && value.len() >= 20;
    match kind {
        Kind::Password if blanks => loud,
        Kind::Password if only("") => {
            let ends = matches!(how, How::Quoted | How::Cell | How::Bare(true));
            loud || !page && low && !high && ends
        }
        Kind::Password => !matches!(how, How::Bare(_)) || !page || value.len() >= 6 && digits && letters,
        Kind::Secret => value.len() >= 8 && !blanks && (mixed || digits || value.len() >= 20 || !only("_-.")),
        Kind::ApiKey => value.len() >= 12 && mixed && (!blanks || loud && value.len() >= 32),
        // A page tells the one who reads it tokens and sessions of their own.
        Kind::Token => value.len() >= 12 && mixed && !blanks && (!page || matches!(how, How::Cell | How::Line)),
        Kind::Session => value.len() >= 16 && mixed && !blanks && (!page || matches!(how, How::Cell | How::Line)),
        Kind::Hash => value.len() >= 32 && value.bytes().all(|b| b.is_ascii_hexdigit()),
        _ => true,
    }
}

/// A name as it may be told: of plain signs, not too long, and no code by itself.
pub fn plain(name: &str) -> Option<String> {
    let name: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')).collect();
    let name = name.trim_matches(['-', '.', '_']);
    let code = |part: &str| part.len() >= 16 && part.bytes().filter(u8::is_ascii_digit).count() > 1;
    let fine = !name.is_empty() && !name.split(['_', '-', '.']).any(code);
    fine.then(|| name.chars().take(NAMED).collect())
}

/// The whole name of which a part is a word: `spring.datasource.password`.
fn whole_name(b: &[u8], name: &Range<usize>) -> Range<usize> {
    let before = &b[name.start.saturating_sub(NAMED)..name.start];
    let goes_on = before.last() == Some(&b'.');
    let more = before.iter().rev().take_while(|c| goes_on && (is_word(**c) || **c == b'.')).count();
    name.start - more..name.end
}

/// The name that a value stands behind, when there is one right before it on its line.
pub fn name_before(b: &[u8], at: usize) -> Option<String> {
    let line = &b[at.saturating_sub(NEAR)..at];
    let line = &line[line.iter().rposition(|c| matches!(c, b'\n' | b'\r')).map_or(0, |i| i + 1)..];
    let (mut end, mut sign, mut listed, mut colon) = (line.len(), false, false, false);
    let word = |end: usize| line[..end].iter().rev().take_while(|c| is_word(**c) || **c == b'.').count();
    while end > 0 {
        match line[end - 1] {
            b'=' => (sign, end) = (true, end - 1),
            b':' => {
                // `"name":` is a name whatever stands there.
                colon |= !sign && !line[..end - 1].ends_with(b"\"") && !line[..end - 1].ends_with(b"'");
                (sign, end) = (true, end - 1);
            }
            b',' => (listed, end) = (true, end - 1),
            b' ' | b'\t' | b'"' | b'\'' | b'`' | b'\\' | b'[' | b']' | b'(' | b')' | b'$' => end -= 1,
            b'>' if line[..end - 1].ends_with(b"=") => (sign, end) = (true, end - 2),
            b'>' => (sign, end) = (true, line[..end].iter().rposition(|c| *c == b'<')?),
            b';' => end = line[..end].iter().rposition(|c| *c == b'&')?,
            _ => {
                let from = end - word(end);
                let coded = from > 0 && line[from - 1] == b'\\' && matches!(line.get(from), Some(b'n' | b'r' | b't'));
                let from = from + usize::from(coded && from < end);
                let name = &line[from..end];
                // `Authorization: Bearer …`, `string(7) "…"`.
                let passes = [&b"Bearer"[..], b"Basic", b"Token"].iter().any(|w| name.eq_ignore_ascii_case(w));
                let counts =
                    !name.is_empty() && name.iter().all(u8::is_ascii_digit) && line[..from].ends_with(b"string(");
                if passes || counts {
                    end = if counts { from - b"string(".len() } else { from };
                    continue;
                }
                // In a list the word before is another value, and so it is in `ana:her-password:her-token`.
                let begins = coded || line[..from].iter().all(|c| b" \t-#$".contains(c));
                let setting = begins && line.get(end + 1).is_some_and(|c| matches!(c, b' ' | b'\t'));
                let names = match (listed, colon) {
                    (true, _) => in_call(line, from),
                    (_, true) => setting || by_name(&String::from_utf8_lossy(name)).is_some(),
                    _ => sign,
                };
                return if names && !name.is_empty() { plain(&String::from_utf8_lossy(name)) } else { None };
            }
        }
    }
    None
}

/// The parts of a text that are taken already, so that no key is told twice.
#[derive(Default)]
pub struct Taken(BTreeMap<usize, usize>);

impl Taken {
    /// Takes a part, unless some of it is taken.
    pub fn take(&mut self, at: &Range<usize>) -> bool {
        let free = self.0.range(..at.end).next_back().is_none_or(|(_, end)| *end <= at.start);
        if free && at.start < at.end {
            self.0.insert(at.start, at.end);
        }
        free && at.start < at.end
    }
}

/// The words of a text, but for the `n` of a `\n` that stands before one.
fn runs(b: &[u8]) -> impl Iterator<Item = Range<usize>> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let from = at + b.get(at..)?.iter().position(|c| is_word(*c))?;
        at = from + b[from..].iter().take_while(|c| is_word(**c)).count();
        let coded = from > 0 && b[from - 1] == b'\\' && matches!(b[from], b'n' | b'r' | b't');
        Some(from + usize::from(coded)..at)
    })
}

/// Whose key has this shape.
fn of_service(word: &[u8]) -> Option<Kind> {
    let behind =
        |begins: &str, least: usize| word.strip_prefix(begins.as_bytes()).is_some_and(|rest| rest.len() >= least);
    let high = |rest: &[u8]| rest.iter().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    let any = |all: &[&str], least| all.iter().any(|begins| behind(begins, least));
    match word {
        [b'A', b'K' | b'S', b'I', b'A', rest @ ..] if rest.len() == 16 && high(rest) => Some(Kind::Aws),
        _ if any(&["ghp_", "gho_", "ghu_", "ghs_", "ghr_"], 36) || behind("github_pat_", 40) => Some(Kind::GitHub),
        _ if behind("glpat-", 20) => Some(Kind::GitLab),
        _ if any(&["sk_live_", "rk_live_", "whsec_"], 16) => Some(Kind::Stripe),
        _ if any(&["xoxb-", "xoxp-", "xoxa-", "xoxr-", "xoxs-", "xoxe-"], 10) => Some(Kind::Slack),
        _ if word.len() == 39 && behind("AIza", 35) => Some(Kind::Google),
        _ if any(&["sk-ant-", "sk-proj-"], 24) => Some(Kind::Model),
        _ => None,
    }
}

/// Where a signed token ends that begins with this word: three of them with dots between, and the first two are JSON.
fn signed(b: &[u8], first: &Range<usize>) -> Option<usize> {
    let part = |at: usize| b.get(at..).map_or(0, |rest| rest.iter().take_while(|c| is_word(**c)).count());
    let second = first.end + 1;
    let begins = |at: usize| b.get(at..).is_some_and(|rest| rest.starts_with(b"eyJ"));
    (begins(first.start) && b.get(first.end) == Some(&b'.') && begins(second)).then_some(())?;
    let third = second + part(second) + 1;
    (b.get(third - 1) == Some(&b'.') && part(third) >= 16).then(|| third + part(third))
}

/// Whether a key of Google stands where a page has one for everybody's browser: in the address of a map, or in what tells
/// a page of its project.
fn for_browsers(b: &[u8], at: &Range<usize>) -> bool {
    let near = &b[at.start.saturating_sub(NEAR)..b.len().min(at.end + NEAR)];
    b[..at.start].ends_with(b"key=") && memmem::find(near, b"googleapis.com/").is_some()
        || memmem::find(near, b"authDomain").is_some()
}

/// A private key that begins before `at`, where `PRIVATE KEY` stands.
fn block(b: &[u8], at: usize) -> Option<Range<usize>> {
    let from = at.saturating_sub(NAMED);
    let from = from + memmem::rfind(&b[from..at], b"-----BEGIN ")?;
    let head =
        at + b"PRIVATE KEY".len() + memmem::find(&b[at + b"PRIVATE KEY".len()..b.len().min(at + 24)], b"-----")? + 5;
    let most = &b[head..b.len().min(head + BLOCK)];
    let end = memmem::find(most, b"-----").unwrap_or(most.len());
    (most[..end].iter().filter(|c| c.is_ascii_alphanumeric()).count() >= FILLED).then_some(from..head + end)
}

/// The password in an address: `scheme://user:password@host`, by where `://` stands.
fn in_address(b: &[u8], at: usize) -> Option<(Range<usize>, usize)> {
    let scheme =
        b[at.saturating_sub(24)..at].iter().rev().take_while(|c| c.is_ascii_alphanumeric() || **c == b'+').count();
    (scheme > 1).then_some(())?;
    let from = at + 3;
    let ends = |c: u8| c.is_ascii_whitespace() || b"\"'<>`\\/".contains(&c);
    let host = find(b, from, NEAR, ends).unwrap_or(b.len().min(from + NEAR));
    let last = from + b[from..host].iter().rposition(|c| *c == b'@')?;
    let colon = from + b[from..last].iter().position(|c| *c == b':')?;
    Some((colon + 1..last, at - scheme))
}

/// The hash of a password as crypt writes it, by where its first `$` stands.
fn hashed(b: &[u8], at: usize) -> Option<Range<usize>> {
    const KINDS: [&[u8]; 11] =
        [b"$2y$", b"$2a$", b"$2b$", b"$argon2", b"$6$", b"$5$", b"$1$", b"$y$", b"$apr1$", b"$P$", b"$H$"];
    KINDS.iter().any(|k| b[at..].starts_with(k)).then_some(())?;
    let ends = |c: u8| !c.is_ascii_alphanumeric() && !b"./$,=+-".contains(&c);
    let end = find(b, at, NEAR, ends).unwrap_or(b.len().min(at + NEAR));
    (end - at >= 30).then_some(at..end)
}

/// Every key whose value alone tells what it is.
fn shapes(b: &[u8], tell: &mut dyn FnMut(Kind, Range<usize>, usize)) {
    memmem::find_iter(b, b"PRIVATE KEY").filter_map(|at| block(b, at)).for_each(|at| {
        let from = at.start;
        tell(Kind::PrivateKey, at, from);
    });
    memmem::find_iter(b, b"://")
        .filter_map(|at| in_address(b, at))
        .for_each(|(at, begins)| tell(Kind::Address, at, begins));
    memchr_iter(b'$', b).filter_map(|at| hashed(b, at)).for_each(|at| {
        let from = at.start;
        tell(Kind::Hash, at, from);
    });
    for word in runs(b).filter(|w| w.len() >= 10) {
        let from = word.start;
        if let Some(end) = signed(b, &word) {
            tell(Kind::Signed, from..end, from);
        } else if let Some(kind) = of_service(&b[word.clone()])
            && !(kind == Kind::Google && for_browsers(b, &word))
        {
            tell(kind, word, from);
        }
    }
}

/// Finds what looks like a key in a text, and is not taken. `page` tells that somebody reads it in a browser, and `known`
/// what kind of key a value is that somebody else was seen to use. Gives whether it came to the end.
pub fn find_keys(
    text: &str,
    page: bool,
    taken: &mut Taken,
    known: &dyn Fn(&str) -> Option<Kind>,
    tell: &mut dyn FnMut(Key),
) -> bool {
    let b = text.as_bytes();
    shapes(b, &mut |kind, at, begins| {
        let value = text.get(at.clone()).unwrap_or_default();
        let fine = matches!(kind, Kind::PrivateKey | Kind::Hash) || !value.is_empty() && !placeholder(value);
        if fine && taken.take(&at) {
            tell(Key { kind, name: name_before(b, begins), at });
        }
    });
    let mut may_read = READ_AGAIN * b.len();
    for run in runs(b) {
        let word = b[run.clone()].iter().position(|c| *c != b'-').map_or(run.clone(), |i| run.start + i..run.end);
        let Some(name) = text.get(word.clone()).filter(|name| (3..=64).contains(&name.len())) else { continue };
        let Some(kind) = by_name(name) else { continue };
        let loud = shouts(name);
        let Some((at, how, field)) = behind(b, &word, loud) else { continue };
        may_read = may_read.saturating_sub(at.end.saturating_sub(word.end));
        if may_read == 0 {
            return false;
        }
        let Some(value) = text.get(at.clone()) else { continue };
        if of_service(value.as_bytes()) == Some(Kind::Google) && for_browsers(b, &at) {
            continue;
        }
        let at = at.start + value.len() - value.trim_start().len()..at.end - (value.len() - value.trim_end().len());
        let scheme = ["Bearer ", "Basic "].iter().find(|s| value.trim().starts_with(**s)).map_or(0, |s| s.len());
        let (at, value) = (at.start + scheme..at.end, &value.trim()[scheme..]);
        let kind = match known(value).filter(|_| !placeholder(value)) {
            Some(known) => known,
            None if plausible(kind, value, how, loud, page) => kind,
            None => continue,
        };
        if at.start < at.end && taken.take(&at) {
            let named = field.unwrap_or_else(|| whole_name(b, &word));
            tell(Key { kind, name: plain(&String::from_utf8_lossy(&b[named])), at });
        }
    }
    true
}

/// What kind of key a whole value is that stands behind a name of its own, such as that of a header.
pub fn named(name: &str, value: &str) -> Option<Kind> {
    by_name(name).filter(|kind| plausible(*kind, value, How::Quoted, false, false))
}
