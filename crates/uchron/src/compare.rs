//! Tells apart a twin that answered differently from one whose answer differs only because the moment differs: a
//! fresh random token, or a timestamp that falls inside the time the original request took. What an application makes
//! anew for every answer, such as how long it worked on the page, is told apart by its label and its shape: a
//! [`Habit`], which a twin has when its own two answers to one question differ there.
//!
//! The status, the body and the headers are compared, but for the few headers that differ between any two answers or
//! only tell which software gave them.

use crate::{
    align::{self, Change as InPlace},
    http1::Response,
    pairs::{Calls, lengths},
};
use jiff::{civil::DateTime, fmt::temporal::DateTimeParser, tz::TimeZone};
use std::{
    borrow::Cow,
    cmp::Ordering,
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
    sync::{Arc, RwLock},
};

pub const SHOWN: usize = 120;
/// A word this long that mixes letters and digits may be a code drawn by lot.
pub const CODE: usize = 16;
/// No code is longer. What is may be a picture inside the page.
const LONGEST: usize = 8192;
/// Where the words of the headers are counted from: behind those of any page.
const HEADERS: usize = 1 << 40;
/// Headers of the connection and of the moment, and the names and versions of what a patch is meant to change.
const LEFT_OUT: [&str; 20] = [
    "date",
    "age",
    "etag",
    "expires",
    "last-modified",
    "content-length",
    "content-encoding",
    "connection",
    "keep-alive",
    "transfer-encoding",
    "trailer",
    "alt-svc",
    "server",
    "x-powered-by",
    "x-runtime",
    "x-response-time",
    "server-timing",
    "x-request-id",
    "x-correlation-id",
    "traceparent",
];
/// The machine's clock is sometimes set back a few milliseconds by virtax itself, so each span is widened a little.
const EDGE: f64 = 0.03;

/// The spans of every request, from going in to its answer, by the machine's clock.
///
/// The original server wrote its timestamp somewhere inside its request's span, while a twin's clock is held at the
/// start of it. Two timestamps are the same moment only when one request's span holds both.
///
/// A clone sees the same spans: the reader of the journal adds to them while the twins' answers are compared.
#[derive(Default, Clone)]
pub struct Window {
    reach: Arc<RwLock<HashMap<i64, i64>>>,
    /// Texts whose lines are compared on no machine: the operator says that the application decides them by chance.
    unseen: Arc<Vec<Vec<u8>>>,
}

impl Window {
    pub fn add(&self, t0: f64, t1: f64) {
        let (a, b) = ((t0 - EDGE).floor() as i64, (t1 + EDGE).floor() as i64);
        let mut reach = self.reach.write().unwrap_or_else(|e| e.into_inner());
        for s in a..=b {
            let r = reach.entry(s).or_insert(s);
            *r = (*r).max(b);
        }
    }

    /// From now on, lines with one of these texts are compared no more.
    pub fn overlook(&mut self, texts: impl Iterator<Item = String>) {
        self.unseen = Arc::new(texts.map(String::into_bytes).collect());
    }

    /// The page without the lines that are not compared.
    fn compared<'a>(&self, page: Cow<'a, [u8]>) -> Cow<'a, [u8]> {
        let holds = |line: &[u8], text: &Vec<u8>| line.windows(text.len()).any(|part| part == text);
        match self.unseen.iter().any(|text| holds(&page, text)) {
            true => {
                let lines = page.split_inclusive(|b| *b == b'\n');
                Cow::Owned(
                    lines.filter(|line| !self.unseen.iter().any(|text| holds(line, text))).flatten().copied().collect(),
                )
            }
            false => page,
        }
    }

    pub fn same(&self, u: i64, v: i64) -> bool {
        let (u, v) = (u.min(v), u.max(v));
        v <= *self.reach.read().unwrap_or_else(|e| e.into_inner()).get(&u).unwrap_or(&u)
    }

    fn explains(&self, x: Moment, y: Moment) -> bool {
        match (x, y) {
            (Moment::Exact(u), Moment::Exact(v)) => self.same(u, v),
            // Whichever zone the application tells its time in, that is a quarter of an hour's multiple off.
            (Moment::Local(u), Moment::Local(v)) => {
                (u - v).abs() < QUARTER && (-56..=56).any(|q| self.same(u + q * QUARTER, v + q * QUARTER))
            }
            _ => false,
        }
    }
}

/// A time as an application writes it.
#[derive(Clone, Copy)]
enum Moment {
    /// Seconds since the epoch.
    Exact(i64),
    /// The same, but by a clock on some wall.
    Local(i64),
}

const QUARTER: i64 = 900;
/// So many words in a row are not all changed where they stand: signs, tags and blanks between them stay.
const SHIFTED: usize = 4;

/// The label a value stands behind, and the value's shape with what it counts: `Page:` and `#ms` for
/// `Page: <strong>13ms</strong>`, `Inbox` and `# new` for `Inbox 3 new`.
pub type Habit = (Vec<u8>, Vec<u8>);

/// Some words of an answer: the first of them, and how many.
type Words = (usize, usize);

/// Which words of the original's answer a difference is about. Two differences are the same wherever they stand.
#[derive(Default, Debug, Clone, Copy)]
pub struct Place(pub Option<Words>);

impl Place {
    /// Whether both are about the same part, when that is known.
    pub fn touches(self, other: Place) -> Option<bool> {
        let ((a, long), (b, wide)) = self.0.zip(other.0)?;
        Some(a == b || a < b + wide && b < a + long)
    }
}

impl PartialEq for Place {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Place {}

impl PartialOrd for Place {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Place {
    fn cmp(&self, _: &Self) -> Ordering {
        Ordering::Equal
    }
}

impl Hash for Place {
    fn hash<H: Hasher>(&self, _: &mut H) {}
}

/// One difference nothing explains: the original's part and the twin's, cut short when they are long.
#[derive(Default, Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Diff {
    pub was: String,
    pub now: String,
    pub habit: Option<Habit>,
    /// What both are numbers of: `KiB` for `28 KiB`, `ms` for `13ms`.
    pub unit: Option<String>,
    /// Of two codes: the label they stand behind.
    pub code: Option<Vec<u8>>,
    pub at: Place,
    pub stays: Stays,
}

/// What a value has around it in both answers. A habit is that of the first answer, and where an icon with its number changed
/// places with another one that is not the name of the number which stands there now. Two differences are not other ones for
/// that.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stays {
    /// Whether it goes by the same name in both, which other values may go by as well.
    pub named: bool,
    /// Whether it stands between the same words and numbers in both.
    pub in_place: bool,
}

impl PartialEq for Stays {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Stays {}

impl PartialOrd for Stays {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Stays {
    fn cmp(&self, _: &Self) -> Ordering {
        Ordering::Equal
    }
}

impl Hash for Stays {
    fn hash<H: Hasher>(&self, _: &mut H) {}
}

impl Diff {
    pub fn of_code(c: &Code) -> Self {
        let text = |code: &[u8]| String::from_utf8_lossy(code).into_owned();
        Diff {
            was: text(&c.was),
            now: text(&c.now),
            code: Some(c.label.clone().unwrap_or_default()),
            at: c.at,
            ..Diff::default()
        }
    }
}

/// Two codes in one place, and the label they stand behind.
#[derive(Debug, Clone)]
pub struct Code {
    pub was: Vec<u8>,
    pub now: Vec<u8>,
    pub label: Option<Vec<u8>>,
    /// Two things may have one code, and one of them another somewhere else.
    pub at: Place,
}

/// What one comparison found.
#[derive(Default, Debug, Clone)]
pub struct Outcome {
    /// What looks like a random code in the original, and the twin's in its place.
    pub codes: Vec<Code>,
    pub diffs: Vec<Diff>,
    /// Timestamps that differ only inside a request's span.
    pub times: u64,
    /// Whether one answer has parts the other lacks, so that what stands where is a guess.
    pub reshaped: bool,
}

impl Outcome {
    fn add(&mut self, other: Outcome) {
        self.codes.extend(other.codes);
        self.diffs.extend(other.diffs);
        self.times += other.times;
        self.reshaped |= other.reshaped;
    }
}

fn word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

/// How long the date with a time of day at the start of `b` is, if there is one, fraction and zone included.
fn date_length(b: &[u8]) -> Option<usize> {
    const FORM: &[u8] = b"0000-00-00T00:00:00";
    let fits = |(have, form): (&u8, &u8)| match form {
        b'0' => have.is_ascii_digit(),
        b'T' => *have == b'T' || *have == b' ',
        _ => have == form,
    };
    if b.len() < FORM.len() || !b.iter().zip(FORM).all(fits) {
        return None;
    }
    let digits = |from: usize| b[from..].iter().take_while(|d| d.is_ascii_digit()).count();
    let mut end = FORM.len();
    if b.get(end) == Some(&b'.') && digits(end + 1) > 0 {
        end += 1 + digits(end + 1);
    }
    match b.get(end) {
        Some(b'Z') => end += 1,
        Some(b'+' | b'-') if digits(end + 1) == 2 && b.get(end + 3) == Some(&b':') && digits(end + 4) == 2 => end += 6,
        Some(b'+' | b'-') if digits(end + 1) == 4 => end += 5,
        _ => {}
    }
    Some(end).filter(|end| !b.get(*end).is_some_and(|b| word_byte(*b)))
}

/// How long the date at the start of `b` is, when it is one as headers tell it: `Fri, 25 Dec 2026 18:24:35 GMT`.
fn http_date_length(b: &[u8]) -> Option<usize> {
    const FORM: &[u8] = b"Aaa, 00 Aaa 0000 00:00:00 GMT";
    let fits = |(have, form): (&u8, &u8)| match form {
        b'0' => have.is_ascii_digit(),
        b'A' => have.is_ascii_uppercase(),
        b'a' => have.is_ascii_lowercase(),
        b' ' => matches!(have, b' ' | b'-'),
        _ => have == form,
    };
    (b.len() >= FORM.len() && b.iter().zip(FORM).all(fits)).then_some(FORM.len())
}

/// How long the code at the start of `b` is, when it is one in base 64: that may hold signs which otherwise end a word,
/// and in a cookie or a link they are written as `%2B`. When it is none, how far no code begins either. One in ninety
/// thousand of 16 bytes has no small letter. Such a one is known by what it is filled up with, to a length of fours.
fn base64_length(b: &[u8]) -> Result<usize, usize> {
    let escaped = |at: usize, signs: [&[u8]; 2]| {
        signs.iter().any(|s| b[at..].len() >= 3 && b[at..at + 3].eq_ignore_ascii_case(s))
    };
    let (mut i, mut signs, mut long) = (0, 0, 0);
    while i < b.len().min(LONGEST) {
        match b[i] {
            c if word_byte(c) => i += 1,
            b'+' => (i, signs) = (i + 1, signs + 1),
            b'/' => i += 1,
            b'%' if escaped(i, [b"%2B", b"%2F"]) => (i, signs) = (i + 3, signs + 1),
            _ => break,
        }
        long += 1;
    }
    let body = &b[..i];
    let mut filled = long;
    for _ in 0..2 {
        match b.get(i) {
            Some(b'=') => (i, signs) = (i + 1, signs + 1),
            Some(b'%') if escaped(i, [b"%3D", b"%3D"]) => (i, signs) = (i + 3, signs + 1),
            _ => break,
        }
        filled += 1;
    }
    let has = |kind: fn(&u8) -> bool| body.iter().any(kind);
    let mixed = has(u8::is_ascii_lowercase) && has(u8::is_ascii_uppercase);
    let ends = filled > long && filled % 4 == 0 && !b.get(i).is_some_and(|c| word_byte(*c));
    let one_case = ends && has(u8::is_ascii_digit) && has(u8::is_ascii_alphabetic);
    if long >= 20 && signs > 0 && (mixed || one_case) { Ok(i) } else { Err(body.len()) }
}

/// Whether a code in base 64 may begin here: with a letter or a digit, or right behind a sign that opens a value.
fn begins_code(b: &[u8], at: usize) -> bool {
    let opened = || at == 0 || matches!(b[at - 1], b'=' | b':' | b'"' | b'\'' | b' ');
    word_byte(b[at]) || matches!(b[at], b'%' | b'+' | b'/') && opened()
}

/// Dates with their time of day, codes, runs of letters, digits, `_` and `-`, with a full stop between two digits, and every
/// other byte on its own.
pub fn words(b: &[u8]) -> Vec<&[u8]> {
    let (mut out, mut i, mut no_code) = (Vec::new(), 0, 0);
    while i < b.len() {
        let start = i;
        if let Some(n) = b[i].is_ascii_digit().then(|| date_length(&b[i..])).flatten() {
            i += n;
        } else if let Some(n) = b[i].is_ascii_uppercase().then(|| http_date_length(&b[i..])).flatten() {
            i += n;
        } else if let Some(n) = (i >= no_code && begins_code(b, i))
            .then(|| base64_length(&b[i..]).map_err(|none| no_code = i + none).ok())
            .flatten()
        {
            i += n;
        } else if word_byte(b[i]) {
            let digit = |at: usize| b.get(at).is_some_and(u8::is_ascii_digit);
            while i < b.len() && (word_byte(b[i]) || (b[i] == b'.' && digit(i - 1) && digit(i + 1))) {
                i += 1;
            }
        } else {
            i += 1;
        }
        out.push(&b[start..i]);
    }
    out
}

/// What a value looks like when only its numbers change: a number with at most a short unit, or a short code.
fn shape(value: &[u8]) -> Option<Vec<u8>> {
    let number = value.iter().take_while(|b| b.is_ascii_digit() || **b == b'.').count();
    let unit = &value[number..];
    if number > 0 && unit.len() <= 3 && unit.iter().all(|b| b.is_ascii_alphabetic() || *b >= 0x80) {
        return Some([b"#", unit].concat());
    }
    let mixed = value.iter().any(u8::is_ascii_digit) && value.iter().any(u8::is_ascii_alphabetic);
    (mixed && value.len() >= 6 && value.iter().all(|b| word_byte(*b))).then(|| format!("~{}", value.len()).into_bytes())
}

/// A word of a label, without a value that may be another next time.
fn plain(word: &[u8]) -> &[u8] {
    match word {
        w if w[0].is_ascii_digit() => b"#",
        w if w.len() >= CODE && w.iter().any(u8::is_ascii_digit) => b"~",
        w => w,
    }
}

/// The label of a code: the name it is given to, as in `csrf_token=`, wherever that stands. A name that says nothing of
/// what the value is needs the whole tag.
fn code_label(words: &[&[u8]], at: usize) -> Option<Vec<u8>> {
    const VAGUE: [&[u8]; 7] = [b"value", b"content", b"href", b"src", b"action", b"id", b"data"];
    let quoted = at > 0 && matches!(words[at - 1], b"\"" | b"'");
    let sign = at.checked_sub(1 + usize::from(quoted))?;
    let name = sign.checked_sub(1).map(|i| words[i]).filter(|w| words[sign] == b"=" && w[0].is_ascii_alphabetic());
    name.filter(|w| !VAGUE.contains(w)).map(|w| [w, b"="].concat()).or_else(|| label(words, at))
}

/// The nearest word before `at` that a person would read as a name for what stands there, with the signs between the
/// two. Another number or code on the way is only told to be one, for its value may change as well. Tags are looked through, or every cell of a table would have the same label. What stands inside a tag has the
/// tag up to there for its label: `value="` alone would be the name of every field of every form.
fn label(words: &[&[u8]], at: usize) -> Option<Vec<u8>> {
    let near = at.saturating_sub(199);
    let sign = words[near..at].iter().rposition(|w| matches!(*w, b"<" | b">")).map(|i| near + i);
    if let Some(tag) = sign.filter(|i| words[*i] == b"<") {
        return Some(words[tag..at].iter().flat_map(|w| plain(w)).copied().collect());
    }
    let (mut signs, mut in_tag) = (Vec::new(), false);
    for w in words[..at].iter().rev().take(200) {
        match *w {
            b">" => in_tag = true,
            b"<" => in_tag = false,
            _ if in_tag || w.iter().all(u8::is_ascii_whitespace) => {}
            w if w.len() >= 2 && w[0].is_ascii_alphabetic() => {
                let mut label = w.to_vec();
                signs.iter().rev().for_each(|sign: &&[u8]| label.extend_from_slice(sign));
                return Some(label);
            }
            w => signs.push(plain(w)),
        }
    }
    None
}

/// What stands around a value on the page somebody reads: the nearest words before and after it, tags looked through.
/// Only for a value with a label, which tells which of several places is meant.
pub fn around(page: &[u8], d: &Diff) -> Option<String> {
    let (words, wanted) = (words(page), d.habit.as_ref()?);
    let at =
        (0..words.len()).find(|i| words[*i] == d.now.as_bytes() && label(&words, *i).as_ref() == Some(&wanted.0))?;
    let (mut before, mut after, mut in_tag) = (Vec::new(), Vec::new(), false);
    let near = 120;
    for w in words[..at].iter().rev().take(near) {
        match *w {
            b">" => in_tag = true,
            b"<" => in_tag = false,
            w if !in_tag && before.len() < 2 && w[0].is_ascii_alphabetic() => before.push(w),
            _ => {}
        }
    }
    in_tag = false;
    for w in words[at + 1..].iter().take(near) {
        match *w {
            b"<" => in_tag = true,
            b">" => in_tag = false,
            w if !in_tag && after.len() < 2 && w[0].is_ascii_alphabetic() => after.push(w),
            _ => {}
        }
    }
    before.reverse();
    before.push(words[at]);
    let all: Vec<_> = before.into_iter().chain(after).map(String::from_utf8_lossy).collect();
    (all.len() > 1).then(|| all.join(" "))
}

/// Tags within a line of text.
const INLINE: [&[u8]; 8] = [b"b", b"strong", b"em", b"i", b"span", b"a", b"code", b"small"];
/// And those between the cells of a row.
const CELLS: [&[u8]; 2] = [b"td", b"th"];
/// And those that surely end one.
const ROWS: [&[u8]; 2] = [b"li", b"tr"];

/// All that stands beside a value in its row, as it is there: before it up to the word that a person would read as its name,
/// and behind it to the end of the row. Unlike in a label a number is told in full, for rows may be known by one, such as
/// `#1042: 2 items`, and unlike in a unit so is what follows it, as in `2 items for ana`. A card may tell its name in a box
/// of its own, in a picture or in a link, so what is written in tags counts, and so does the next box with a text.
fn beside<'a>(words: &[&'a [u8]], at: usize) -> (Vec<&'a [u8]>, Vec<&'a [u8]>) {
    const NEAR: usize = 200;
    let first = at.saturating_sub(NEAR);
    let sign = words[first..at].iter().rposition(|w| matches!(*w, b"<" | b">")).map(|i| first + i);
    let inside = sign.filter(|i| words[*i] == b"<");
    let (mut before, mut in_tag) = (Vec::new(), false);
    match inside {
        Some(tag) => before.extend(&words[tag..at]),
        None => {
            for w in words[first..at].iter().rev() {
                match *w {
                    b">" => in_tag = true,
                    b"<" => in_tag = false,
                    w if w.iter().all(u8::is_ascii_whitespace) => {}
                    w => {
                        before.push(w);
                        if !in_tag && w.len() >= 2 && w[0].is_ascii_alphabetic() {
                            break;
                        }
                    }
                }
            }
        }
    }
    let (mut after, mut rest) = (Vec::new(), &words[at + 1..words.len().min(at + 1 + NEAR)]);
    if inside.is_some() {
        let end = rest.iter().position(|w| *w == b">").unwrap_or(rest.len());
        after.extend(&rest[..end]);
        rest = &rest[end..];
    }
    // Behind a value that stands alone in its row the next one begins, and that tells where it stands as well.
    let (mut text, mut marked, mut boxes) = (false, inside.is_some(), 0);
    while let [w, more @ ..] = rest {
        rest = more;
        match *w {
            b"<" => {
                marked = true;
                let name = more.iter().find(|w| **w != b"/");
                if text && !name.is_some_and(|name| INLINE.contains(name) || CELLS.contains(name)) {
                    boxes += 1;
                    if boxes == 2 || name.is_some_and(|name| ROWS.contains(name)) {
                        break;
                    }
                    text = false;
                }
                let end = more.iter().position(|w| *w == b">").unwrap_or(more.len());
                after.extend(more[..end].iter().filter(|w| !w.iter().all(u8::is_ascii_whitespace)));
                rest = more.get(end + 1..).unwrap_or_default();
            }
            b"\n" | b"}" if text && !marked => break,
            b">" => {}
            w if w.iter().all(u8::is_ascii_whitespace) => {}
            w => (text, _) = (true, after.push(w)),
        }
    }
    (before, after)
}

/// A word without the `s` that many of a thing have: `1 time` and `7 times` count the same.
pub fn singular(word: &[u8]) -> &[u8] {
    word.strip_suffix(b"s").filter(|one| one.len() >= 3).unwrap_or(word)
}

/// What a number at `at` counts: what is written on to it, or the word after it. A number in bold ends before its unit
/// does, as in `<b>30</b> KiB`.
fn unit(words: &[&[u8]], at: usize) -> Option<String> {
    let own = shape(words[at]).filter(|s| s[0] == b'#')?;
    let after = || {
        let mut rest = &words[at + 1..];
        loop {
            match rest {
                [b"<", b"/", tag, b">", more @ ..] if INLINE.contains(tag) => rest = more,
                [blank, more @ ..] if blank.iter().all(u8::is_ascii_whitespace) => rest = more,
                _ => return rest.first().copied(),
            }
        }
    };
    let unit = if own.len() > 1 { &own[1..] } else { after()? };
    (unit == b"%" || !unit[0].is_ascii_digit() && unit.iter().all(|b| word_byte(*b) || *b >= 0x80))
        .then(|| String::from_utf8_lossy(unit).into_owned())
}

/// Two different words of the same length, at least 16: random codes, not content. Codes mix letters and digits, but one
/// in two thousand of 16 hex digits has no letter, so it is enough that one of the two mixes them, and some of 20 letters
/// and digits have no digit. Numbers are never codes.
fn random_like(x: &[u8], y: &[u8]) -> bool {
    // In base 64 some signs are written as three.
    let long = |s: &[u8]| s.len().saturating_sub(2 * s.iter().filter(|b| **b == b'%').count());
    let word = |s: &[u8]| s.iter().all(|b| word_byte(*b)) || base64_length(s) == Ok(s.len());
    let mixed = |s: &[u8]| s.iter().any(u8::is_ascii_digit) && s.iter().any(u8::is_ascii_alphabetic);
    let letters = |s: &[u8]| s.iter().all(u8::is_ascii_alphabetic);
    long(x) == long(y) && long(x) >= CODE && word(x) && word(y) && (mixed(x) || mixed(y) || letters(x) && letters(y))
}

/// Seconds since the epoch, with a fraction or in milliseconds, or a date with its time of day.
fn moment(s: &[u8]) -> Option<Moment> {
    let digits = s.iter().take_while(|b| b.is_ascii_digit()).count();
    let text = std::str::from_utf8(s).ok()?;
    match (digits, s.len()) {
        (10, 10) => text.parse().ok().map(Moment::Exact),
        (10, 12..) if s[10] == b'.' => text[..10].parse().ok().map(Moment::Exact),
        (13, 13) => text.parse::<i64>().ok().map(|ms| Moment::Exact(ms / 1000)),
        (0, 29) if http_date_length(s).is_some() => {
            const MONTHS: &str = "JanFebMarAprMayJunJulAugSepOctNovDec";
            let month = MONTHS.find(&text[8..11]).filter(|at| at % 3 == 0)? / 3 + 1;
            let part = |range: std::ops::Range<usize>| text[range].parse::<i8>().ok();
            let date = DateTime::new(
                text[12..16].parse().ok()?,
                month as i8,
                part(5..7)?,
                part(17..19)?,
                part(20..22)?,
                part(23..25)?,
                0,
            );
            Some(Moment::Exact(TimeZone::UTC.to_timestamp(date.ok()?).ok()?.as_second()))
        }
        (4, 19..) => {
            const PARSER: DateTimeParser = DateTimeParser::new();
            if let Ok(t) = PARSER.parse_timestamp(s) {
                return Some(Moment::Exact(t.as_second()));
            }
            let local: DateTime = PARSER.parse_datetime(s).ok()?;
            Some(Moment::Local(TimeZone::UTC.to_timestamp(local).ok()?.as_second()))
        }
        _ => None,
    }
}

/// Whether both are times, and no further apart than that many seconds.
pub fn as_time_goes(d: &Diff, secs: f64) -> bool {
    earlier_by(d).is_some_and(|by| by.abs() as f64 <= secs)
}

/// Whether both tell for how long something lasts, and the original's lasts less, by no more than that many seconds: an
/// application that settles until when a cookie is good, and then says for how long, has lost one when the second turned
/// between the two.
pub fn as_time_runs_out(d: &Diff, secs: f64) -> bool {
    let lasts = |(label, _): &Habit| {
        let label = label.to_ascii_lowercase();
        label.windows(7).any(|w| matches!(w, b"max-age" | b"expires"))
    };
    let left = d.was.parse::<u64>().ok().zip(d.now.parse::<u64>().ok());
    d.habit.as_ref().is_some_and(lasts) && left.is_some_and(|(was, now)| was < now && (now - was) as f64 <= secs)
}

/// Whether both are right about a request in which the second turned so many times. Every part of an answer is made in one of
/// its seconds, and the twins' clocks are held at one of them, which need not be the same.
pub fn as_it_turned(d: &Diff, turned: f64) -> bool {
    turned > 0.0 && (as_time_goes(d, turned) || as_time_runs_out(d, turned))
}

/// By how many seconds a twin told an earlier time than the original, where both told one.
pub fn earlier_by(d: &Diff) -> Option<i64> {
    match (moment(d.was.as_bytes()), moment(d.now.as_bytes())) {
        (Some(Moment::Exact(u)), Some(Moment::Exact(v))) | (Some(Moment::Local(u)), Some(Moment::Local(v))) => {
            Some(u - v)
        }
        _ => None,
    }
}

/// Whether two short codes are the beginnings of a pair of long ones that is known: git tells a commit both ways.
pub fn shortened(x: &[u8], y: &[u8], tokens: &dyn Calls) -> bool {
    x.len() == y.len() && tokens.call(x) == Some(y)
}

/// The pairs of beginnings of a pair of hashes, as long as they are usually told.
pub fn beginnings(x: &[u8], y: &[u8]) -> impl Iterator<Item = (Vec<u8>, Vec<u8>)> {
    lengths(x, y).map(|n| (x[..n].to_vec(), y[..n].to_vec()))
}

/// A part of a page as it is told and held against others. One that is too long is cut off, and what it ends with instead
/// tells it from every other one that begins like it.
fn shown(b: &[u8]) -> String {
    const MARK: usize = "…01234567".len();
    if b.len() <= SHOWN {
        return String::from_utf8_lossy(b).into_owned();
    }
    let mut out = String::from_utf8_lossy(&b[..SHOWN - MARK]).into_owned();
    while out.len() > SHOWN - MARK {
        out.pop();
    }
    let mut whole = DefaultHasher::new();
    whole.write(b);
    out + &format!("…{:08x}", whole.finish() as u32)
}

/// Whether a value stands in a drawing inside the page, where numbers are strokes and nobody reads them.
/// `signs` are the places of all the `<` and `>`.
fn drawn(words: &[&[u8]], signs: &[usize], at: usize) -> bool {
    const SHAPES: [&[u8]; 8] = [b"path", b"polygon", b"polyline", b"circle", b"ellipse", b"rect", b"line", b"svg"];
    let last = signs[..signs.partition_point(|sign| *sign < at)].last();
    last.is_some_and(|i| words[*i] == b"<" && words.get(i + 1).is_some_and(|name| SHAPES.contains(name)))
}

/// The same for a stretch in which nothing but blanks is left between the parts that changed, as in `now 3v5uk` and
/// `thing of ey4p7`. Any blank could be any other one there, and which is taken depends on what else is on the page. So
/// words are held against each other from both ends as long as they are of a kind, and what is left is one difference: two
/// twins that tell the same are heard to tell the same.
fn between_blanks(a: &[&[u8]], b: &[&[u8]], stretch: &InPlace) -> Vec<InPlace> {
    let parts = |words: &[&[u8]], all: &Range<usize>| {
        let blanks = all.clone().filter(|i| blank(words[*i]));
        let ends = blanks.clone().chain([all.end]);
        [all.start].into_iter().chain(blanks.map(|i| i + 1)).zip(ends).map(|(from, to)| from..to).collect::<Vec<_>>()
    };
    let (old, new) = (parts(a, &stretch.0), parts(b, &stretch.1));
    let of_a_kind = |(x, y): &(&Range<usize>, &Range<usize>)| {
        let (x, y) = (a[(*x).clone()].concat(), b[(*y).clone()].concat());
        let shapes = shape(&x).is_some_and(|s| shape(&y) == Some(s));
        old.len() == new.len()
            || x == y
            || shapes
            || random_like(&x, &y)
            || moment(&x).is_some() && moment(&y).is_some()
    };
    let end = old.iter().rev().zip(new.iter().rev()).take_while(of_a_kind).count();
    let start = old.iter().zip(&new).take(old.len().min(new.len()) - end).take_while(of_a_kind).count();
    let (last, there) = (old.len() - end, new.len() - end);
    let left = |parts: &[Range<usize>], from: usize, to: usize, whole: &Range<usize>| match &parts[from..to] {
        [] => parts.get(from).map_or(whole.end..whole.end, |next| next.start..next.start),
        [first, .., last] => first.start..last.end,
        [one] => one.clone(),
    };
    let left = (left(&old, start, last, &stretch.0), left(&new, start, there, &stretch.1));
    let mut out: Vec<InPlace> = old[..start].iter().cloned().zip(new[..start].iter().cloned()).collect();
    out.extend((start < last.max(there)).then_some(left));
    out.extend(old[last..].iter().cloned().zip(new[there..].iter().cloned()));
    out
}

fn blank(word: &[u8]) -> bool {
    word.iter().all(u8::is_ascii_whitespace)
}

/// What changed between two answers in which words may have come or gone. Changes with nothing but blanks between them
/// are one stretch.
fn changed(a: &[&[u8]], b: &[&[u8]]) -> Vec<InPlace> {
    let mut stretches: Vec<(InPlace, usize)> = Vec::new();
    for (x, y) in align::changes(a, b) {
        match stretches.last_mut() {
            Some(((old, new), parts)) if a[old.end..x.start].iter().all(|w| blank(w)) => {
                *parts += usize::from(old.end < x.start);
                (old.end, new.end) = (x.end, y.end);
            }
            _ => stretches.push(((x, y), 1)),
        }
    }
    let mut out: Vec<InPlace> = Vec::new();
    for (stretch, parts) in stretches {
        match parts {
            1 => out.push(stretch),
            _ => out.extend(between_blanks(a, b, &stretch)),
        }
    }
    out.retain(|(x, y)| a[x.clone()] != b[y.clone()]);
    out
}

/// Whether so many words in a row differ that it looks as if some came and others went, though there are as many.
fn shifted(a: &[&[u8]], b: &[&[u8]]) -> bool {
    a.windows(SHIFTED).zip(b.windows(SHIFTED)).any(|(x, y)| x.iter().zip(y).all(|(x, y)| x != y))
}

/// Compares two byte strings word by word.
pub fn bytes(orig: &[u8], twin: &[u8], window: &Window) -> Outcome {
    let mut out = Outcome::default();
    if orig == twin {
        return out;
    }
    let (a, b) = (words(orig), words(twin));
    // Which words of the original's answer, and what the twin has in their place, and where.
    let mut pairs: Vec<(Words, usize, Vec<u8>, Vec<u8>)> = Vec::new();
    let one_by_one = |x: Range<usize>, y: Range<usize>| {
        let both = x.zip(y).filter(|(i, j)| a[*i] != b[*j]);
        both.map(|(i, j)| ((i, 1), j, a[i].to_vec(), b[j].to_vec())).collect::<Vec<_>>()
    };
    if a.len() == b.len() {
        pairs = one_by_one(0..a.len(), 0..b.len());
    }
    if a.len() != b.len() || shifted(&a, &b) {
        let changed = changed(&a, &b);
        let less = changed.iter().map(|(x, y)| x.len().max(y.len())).sum::<usize>() < pairs.len();
        if a.len() != b.len() || less {
            (out.reshaped, pairs) = (true, Vec::new());
            for (x, y) in changed {
                match x.len() == y.len() {
                    true => pairs.extend(one_by_one(x, y)),
                    false => pairs.push(((x.start, x.len()), y.start, a[x].concat(), b[y].concat())),
                }
            }
        }
    }
    let signs: Vec<usize> = (0..a.len()).filter(|i| !pairs.is_empty() && matches!(a[*i], b"<" | b">")).collect();
    for ((at, long), there, x, y) in pairs {
        let place = Place(Some((at, long)));
        let times = moment(&x).zip(moment(&y));
        if times.is_some_and(|(u, v)| window.explains(u, v)) {
            out.times += 1;
        } else if times.is_none() && random_like(&x, &y) {
            out.codes.push(Code { was: x, now: y, label: code_label(&a, at), at: place });
        } else if drawn(&a, &signs, at) {
            out.diffs.push(Diff { was: shown(&x), now: shown(&y), at: place, ..Diff::default() });
        } else {
            let both = shape(&x).filter(|s| shape(&y).as_ref() == Some(s));
            let unit = |words: &[&[u8]], at| both.as_ref().filter(|s| s[0] == b'#').and_then(|_| unit(words, at));
            let habit = |words: &[&[u8]], at| {
                let (s, unit) = (both.clone()?, unit(words, at));
                let counts = unit.filter(|_| s == b"#").map(|u| [b"# ", singular(u.as_bytes())].concat());
                Some((label(words, at)?, counts.unwrap_or(s)))
            };
            let (unit, habit, then) = (unit(&a, at), habit(&a, at), habit(&b, there));
            let named = habit.is_some() && habit == then;
            let stays = Stays { named, in_place: named && beside(&a, at) == beside(&b, there) };
            out.diffs.push(Diff { was: shown(&x), now: shown(&y), habit, unit, code: None, at: place, stays });
        }
    }
    out
}

fn compared_headers(r: &Response) -> Vec<u8> {
    let mut lines: Vec<(String, String)> = r
        .headers
        .iter()
        .map(|(k, v)| (k.to_ascii_lowercase(), String::from_utf8_lossy(v).into_owned()))
        .filter(|(k, _)| !LEFT_OUT.contains(&k.as_str()))
        .collect();
    lines.sort_by(|a, b| a.0.cmp(&b.0)); // the order of headers of different names means nothing
    lines.iter().map(|(k, v)| format!("{k}: {v}\n")).collect::<String>().into_bytes()
}

/// Compares the original's answer with a twin's. Two answers of different status are not the same page, so nothing in
/// them is matched word for word, and no token is learned from them.
pub fn answers(orig: &Response, twin: &Response, window: &Window) -> Outcome {
    let mut out = Outcome::default();
    if orig.status != twin.status {
        let status = |r: &Response| format!("status {}", r.status);
        out.diffs.push(Diff { was: status(orig), now: status(twin), ..Diff::default() });
        return out;
    }
    let mut headers = bytes(&compared_headers(orig), &compared_headers(twin), window);
    for at in headers.diffs.iter_mut().map(|d| &mut d.at).chain(headers.codes.iter_mut().map(|c| &mut c.at)) {
        at.0 = at.0.map(|(at, long)| (at + HEADERS, long));
    }
    out.add(headers);
    out.add(bytes(&window.compared(orig.plain()), &window.compared(twin.plain()), window));
    out
}

/// Swaps every known random token for the one a machine gave in its place.
pub fn substitute(map: &dyn Calls, b: &[u8]) -> Vec<u8> {
    if map.is_empty() {
        return b.to_vec();
    }
    let mut out = Vec::with_capacity(b.len());
    for word in words(b) {
        out.extend_from_slice(map.call(word).unwrap_or(word));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The third of three pages that were read in different places tells what the others do.
    #[test]
    fn words_with_nothing_but_blanks_between_them_are_held_against_each_other_the_same_wherever_they_stand() {
        let told = |was: &str, now: &str| {
            let all = bytes(was.as_bytes(), now.as_bytes(), &Window::default()).diffs;
            all.into_iter().map(|d| (d.was, d.now)).collect::<Vec<_>>()
        };
        let of = |all: &[(&str, &str)]| all.iter().map(|(x, y)| (x.to_string(), y.to_string())).collect::<Vec<_>>();
        for (before, after) in [("", ""), ("<li>new thing 7</li>", "<li>new 5</li>"), ("a b", "a of b c"), ("of", "")] {
            let was = format!("{before}<li>now 3v5uk</li>{before}");
            let all = told(&was, &format!("{after}<li>thing of ey4p7</li>{after}"));
            assert!(all.contains(&of(&[("now 3v5uk", "thing of ey4p7")])[0]), "{all:?}");
        }
        assert_eq!(told("now 12", "thing of 13"), of(&[("now", "thing of"), ("12", "13")]));
        assert_eq!(told("thing of a 13", "now 12"), of(&[("thing of a", "now"), ("13", "12")]));
        assert_eq!(told("a b c", "a x y"), of(&[("b", "x"), ("c", "y")]));
        assert_eq!(told("a b c<b>1</b>", "a x y<b>1</b><i>"), of(&[("b", "x"), ("c", "y"), ("", "<i>")]));
    }

    #[test]
    fn what_came_before_others_is_told_to_stand_there() {
        let at = |one: &str, other: &str| {
            let out = bytes(one.as_bytes(), other.as_bytes(), &Window::default());
            out.diffs.iter().map(|d| (d.at.0.unwrap().0, d.was.clone(), d.now.clone())).collect::<Vec<_>>()
        };
        let told = |at: usize, was: &str, now: &str| (at, was.to_string(), now.to_string());
        assert_eq!(at("<p>5 7</p>", "<p>zz 6 8</p>"), [told(3, "", "zz"), told(3, "5", "6"), told(5, "7", "8")]);
    }

    #[test]
    fn two_long_changes_that_begin_alike_are_two() {
        let row = |last: &str| format!("<p>{}{last}</p>", "it is all gone, ".repeat(20));
        let now = |other: &str| bytes(b"<p></p>", row(other).as_bytes(), &Window::default()).diffs;
        let (one, other) = (now("and so are you"), now("but not for you"));
        assert_ne!(one[0].now, other[0].now);
        assert_eq!(one[0].now, now("and so are you")[0].now);
        assert_eq!(one[0].now.len(), SHOWN);
        let shorter = "ä".repeat(SHOWN);
        assert!((SHOWN - 3..=SHOWN).contains(&shown(shorter.as_bytes()).len()));
    }

    #[test]
    fn an_answer_may_end_wherever_it_likes() {
        let out = bytes(b"the answer is <", b"the answer is <b>", &Window::default());
        assert_eq!(out.diffs.len(), 1, "{:?}", out.diffs);
    }

    #[test]
    fn a_large_answer_takes_no_longer_for_what_is_in_it() {
        let began = std::time::Instant::now();
        let numbers = |more: usize| (0..200_000).map(|i| format!("{},", (i * 7 + more) % 1000)).collect::<String>();
        assert_eq!(bytes(numbers(0).as_bytes(), numbers(1).as_bytes(), &Window::default()).diffs.len(), 200_000);
        let slashes = "a/".repeat(500_000);
        assert_eq!(words(slashes.as_bytes()).len(), 1_000_000);
        let code = "Zm9vYmFyMTIzNDU2Nzg5MA==";
        let page = format!("{slashes}?key={code}\"");
        assert!(words(page.as_bytes()).contains(&code.as_bytes()), "and a code behind it is found");
        let soon = if cfg!(debug_assertions) { 60 } else { 5 };
        assert!(began.elapsed().as_secs() < soon, "{:?}", began.elapsed());
    }

    #[test]
    fn a_line_the_operator_names_is_compared_on_no_machine_and_the_next_one_is() {
        let page = |bell: &str, title: &str| {
            let text = format!("<a>\n<span class=\"bell{bell}\">\n<h1>{title}</h1>\n");
            Response::own(200, "OK", &text)
        };
        let mut window = Window::default();
        let diffs = |window: &Window, a: &Response, b: &Response| answers(a, b, window).diffs.len();
        assert_eq!(diffs(&window, &page(" hidden", "Shop"), &page("", "Shop")), 1);
        window.overlook(["class=\"bell".to_string()].into_iter());
        assert_eq!(diffs(&window, &page(" hidden", "Shop"), &page("", "Shop")), 0);
        assert_eq!(diffs(&window, &page(" hidden", "Shop"), &page("", "Closed")), 1);
        // Where the line is missing altogether, nothing tells either.
        assert_eq!(diffs(&window, &page("", "Shop"), &Response::own(200, "OK", "<a>\n<h1>Shop</h1>\n")), 0);
    }

    #[test]
    fn tokens_are_learned_and_times_inside_a_span_explained() {
        let w = Window::default();
        w.add(1_767_225_600.7, 1_767_225_601.2);
        let orig = b"<input value=\"a1b2c3d4e5f6g7h8\"> made 1767225601 by ana";
        let twin = b"<input value=\"z9y8x7w6v5u4t3s2\"> made 1767225600 by ana";
        let out = bytes(orig, twin, &w);
        let Code { was, now, label, .. } = &out.codes[0];
        assert_eq!((was.as_slice(), now.as_slice()), (&b"a1b2c3d4e5f6g7h8"[..], &b"z9y8x7w6v5u4t3s2"[..]));
        assert_eq!(label.as_deref(), Some(&b"<input value=\""[..]));
        assert_eq!((out.times, out.diffs.len()), (1, 0));
    }

    /// It is one code whatever letters it happened to be drawn with, and a path or a name before a value is none.
    #[test]
    fn a_code_in_base_64_without_a_small_letter_is_a_code() {
        let odd = b"sid=0GOQ9BPDDXZI2U%2FKWPEFR4KR4GCPQV0%3D; path=/";
        let out = bytes(b"sid=FWc5j6BZFM8jUyvtsJHWjf1uOjm5tb8%3D; path=/", odd, &Window::default());
        assert_eq!((out.codes.len(), out.diffs.len()), (1, 0), "{out:?}");
        assert_eq!(out.codes[0].now, b"0GOQ9BPDDXZI2U%2FKWPEFR4KR4GCPQV0%3D");
        for none in ["thenumberofthething2026=17", "/a/long/way/to/the/thing/20=17"] {
            assert!(!words(none.as_bytes()).iter().any(|w| w.len() > 24), "{none}");
        }
    }

    #[test]
    fn compressed_answers_are_compared_as_somebody_reads_them() {
        let pack = |page: &str| {
            let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            std::io::Write::write_all(&mut gz, page.as_bytes()).unwrap();
            let headers = vec![("Content-Encoding".into(), b"gzip".to_vec())];
            Response { status: 200, reason: "OK".into(), headers, body: gz.finish().unwrap() }
        };
        let page = |code: &str, tasks: u8| pack(&format!("<input value=\"{code}\"> {tasks} tasks"));
        let out = answers(&page("a1b2c3d4e5f6g7h8", 3), &page("z9y8x7w6v5u4t3s2", 4), &Window::default());
        assert_eq!((out.codes.len(), out.diffs.len()), (1, 1));
        assert_eq!((out.diffs[0].was.as_str(), out.diffs[0].now.as_str()), ("3", "4"));
    }

    #[test]
    fn a_random_code_that_happens_to_have_no_letter_is_one_all_the_same() {
        assert!(!random_like(b"%", b"%%"));
        let told = |x: &str, y: &str| bytes(x.as_bytes(), y.as_bytes(), &Window::default());
        let out = told("i_like_gitea=7788138244053833; Path=/", "i_like_gitea=8db01b40a0d58dbb; Path=/");
        assert_eq!((out.codes.len(), out.diffs.len()), (1, 0));
        assert_eq!(told("order 1234567890123456", "order 1234567890123457").diffs.len(), 1, "two numbers are content");
    }

    #[test]
    fn a_real_change_is_a_difference() {
        let out = bytes(b"<p>3 tasks</p>", b"<p>4 tasks</p><p>extra</p>", &Window::default());
        assert!(!out.diffs.is_empty());
    }

    #[test]
    fn a_time_outside_every_span_is_a_difference() {
        let w = Window::default();
        w.add(1_767_225_600.1, 1_767_225_600.2);
        assert_eq!(bytes(b"t=1767225600", b"t=1767225609", &w).diffs.len(), 1);
    }

    #[test]
    fn dates_are_times_too_in_whatever_zone() {
        let w = Window::default();
        w.add(1_767_225_600.9, 1_767_225_601.1); // 2026-01-01 00:00:00 UTC
        let told = |a: &str, b: &str| bytes(a.as_bytes(), b.as_bytes(), &w);
        for (a, b) in [
            ("2026-01-01T07:00:00+07:00", "2026-01-01T07:00:01+07:00"),
            ("2026-01-01T00:00:01Z", "2026-01-01T00:00:00Z"),
            ("2025-12-31 19:00:00.25", "2025-12-31 19:00:01.5"),
            ("1767225600.75", "1767225601.01"),
            ("1767225600750", "1767225601010"),
        ] {
            let out = told(&format!("made=\"{a}\""), &format!("made=\"{b}\""));
            assert_eq!((out.times, out.diffs.len()), (1, 0), "{a} {b}: {:?}", out.diffs);
        }
        for (a, b) in [
            ("2026-01-01T07:00:00+07:00", "2026-01-01T07:00:03+07:00"),
            ("2026-01-01T07:00:00+07:00", "2026-01-01T06:00:00+07:00"),
            ("2026-01-01", "2026-01-02"),
        ] {
            assert_eq!(told(a, b).diffs.len(), 1, "{a} {b}");
        }
    }

    #[test]
    fn a_value_is_known_by_its_label_and_its_shape() {
        let habit = |a: &str, b: &str| {
            let d = bytes(a.as_bytes(), b.as_bytes(), &Window::default()).diffs.remove(0);
            d.habit.map(|(l, s)| (String::from_utf8(l).unwrap(), String::from_utf8(s).unwrap()))
        };
        let of = |l: &str, s: &str| Some((l.to_string(), s.to_string()));
        assert_eq!(habit("Page: <strong>13ms</strong>", "Page: <strong>9ms</strong>"), of("Page:", "#ms"));
        assert_eq!(habit("Page: <b>1.5s</b>", "Page: <b>12s</b>"), of("Page:", "#s"));
        assert_eq!(habit(r#"{"seed":12}"#, r#"{"seed":7}"#), of("seed\":", "#"));
        assert_eq!(habit("<p data-in=\"3ms\">", "<p data-in=\"4ms\">"), of("<p data-in=\"", "#ms"));
        assert_ne!(
            habit("<input name=nonce value=\"48\">", "<input name=nonce value=\"49\">"),
            habit("<input name=qty value=\"3\">", "<input name=qty value=\"4\">"),
            "a field is known by its name"
        );
        assert_eq!(
            habit(
                "<td class=\"n\">Total</td><td class=\"n\">3</td>",
                "<td class=\"n\">Total</td><td class=\"n\">4</td>"
            ),
            of("Total", "#"),
            "each row of a table has its own label"
        );
        assert_eq!(
            habit("<td>Total</td><td>3</td><td>8</td>", "<td>Total</td><td>4</td><td>8</td>"),
            of("Total", "#"),
            "the first number of the row"
        );
        assert_eq!(habit("<b>Total</b> 3 <b>8</b>", "<b>Total</b> 3 <b>9</b>"), of("Total#", "#"), "and the second");
        assert_eq!(habit("id a8f3k2", "id b9g4l3"), of("id", "~6"));
        assert_eq!(habit("made by ana", "made by bob"), None, "words are content");
        assert_eq!(habit("<svg><path d=\"M7 16h8\"/>", "<svg><path d=\"M9 16h8\"/>"), None, "strokes of a drawing");
        assert_eq!(habit("took 3ms", "took 3s"), None);
    }

    #[test]
    fn a_code_is_known_by_its_name_whatever_else_stands_in_the_link() {
        let label = |before: &str| {
            let page = |code: &str| format!("<p>Total</p>{before}{code}\">");
            let out =
                bytes(page("a1b2c3d4e5f6g7h8").as_bytes(), page("z9y8x7w6v5u4t3s2").as_bytes(), &Window::default());
            String::from_utf8(out.codes[0].label.clone().unwrap()).unwrap()
        };
        assert_eq!(label("<a href=\"/?action=check&amp;timestamp=1798223068&amp;csrf_token="), "csrf_token=");
        assert_eq!(label("<form data-token=\""), "data-token=");
        assert_eq!(
            label("<input name=\"slip\" tabindex=\"3\" value=\""),
            "<input name=\"slip\" tabindex=\"#\" value=\""
        );
        assert_eq!(label("<img src=\"/avatar/12/q1w2e3r4t5y6u7i8/"), "<img src=\"/avatar/#/~/");
    }

    #[test]
    fn a_code_in_base_64_is_one_word_and_the_path_of_a_file_is_none() {
        let told = |x: &str, y: &str| {
            let page = |code: &str| format!("laravel_session={code}; expires=Fri, 25 Dec 2026 18:24:35 GMT; path=/");
            bytes(page(x).as_bytes(), page(y).as_bytes(), &Window::default())
        };
        let out = told("eyJpdiI6IkFh%2BZz09IiwidmFsdWUi%3D", "eyJpdiI6Ikaa9Zz09Iiwid%2FFsdWUi%3D");
        assert_eq!(
            (out.codes.len(), out.diffs.len(), out.codes[0].label.as_deref()),
            (1, 0, Some(&b"laravel_session="[..]))
        );
        for (x, y) in [
            ("%2BJpdiI6IkFhZz09IiwidmFsdWUi%3D", "eyJpdiI6Ikaa9Zz09IiwidFFsdW%3D"),
            ("/BI0VniavN7+BI0VniaZZxQ=", "+q83vEjRWeJCrzeASNFzQxA="),
        ] {
            assert_eq!(told(x, y).codes.len(), 1, "{x} {y}");
        }
        let plain = told("q83vEjRWeJCrze+/ASNFZ4mrze8=", "ze8BI0VniavN7/+BI0VniasN7w8=");
        assert_eq!((plain.codes.len(), plain.diffs.len()), (1, 0));
        let paths =
            bytes(b"src=\"Img2/shop/logo-big-1234.png\"", b"src=\"Img2/shop/logo-red-1234.png\"", &Window::default());
        assert_eq!((paths.codes.len(), paths.diffs.len()), (0, 1));
    }

    #[test]
    fn the_date_of_a_cookie_is_a_time_too() {
        let w = Window::default();
        w.add(1_798_223_068.9, 1_798_223_069.1);
        let cookie = |s: &str| format!("sid=1; expires=Fri, 25 Dec 2026 {s} GMT");
        let at = 1_798_223_068 % 86_400;
        let clock = |s: i64| format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
        let out = bytes(cookie(&clock(at)).as_bytes(), cookie(&clock(at + 1)).as_bytes(), &w);
        assert_eq!((out.times, out.diffs.len()), (1, 0), "{:?}", out.diffs);
        assert_eq!(bytes(cookie(&clock(at)).as_bytes(), cookie(&clock(at + 9)).as_bytes(), &w).diffs.len(), 1);
    }

    #[test]
    fn a_number_is_known_by_what_it_counts() {
        let unit = |a: &str, b: &str| bytes(a.as_bytes(), b.as_bytes(), &Window::default()).diffs.remove(0).unit;
        assert_eq!(unit("<b>18 KiB</b>", "<b>19 KiB</b>").as_deref(), Some("KiB"));
        assert_eq!(unit("<b>1.4 MiB</b>", "<b>12 MiB</b>").as_deref(), Some("MiB"));
        assert_eq!(unit("took 13ms here", "took 9ms here").as_deref(), Some("ms"));
        assert_eq!(unit("97%", "98%").as_deref(), Some("%"));
        assert_eq!(unit("<b>30</b> KiB", "<b>29</b> KiB").as_deref(), Some("KiB"), "only the number is in bold");
        assert_eq!(unit("<td>3</td><td>open", "<td>4</td><td>open"), None, "that stands in another cell");
        assert_eq!(unit("<b>3</b><b>open", "<b>4</b><b>open"), None);
        assert_eq!(unit("3 4 5", "3 5 5"), None);
        assert_eq!(unit("18 KiB", "18 MiB"), None, "that is another unit, not another number");
        assert_eq!(unit("last 3", "last 4"), None);
    }

    #[test]
    fn what_stands_beside_a_number_is_all_of_its_row_that_tells_which_one_it_is() {
        // Each asks for the 7.
        for (page, before, after) in [
            ("<p>all</p><li>#1042: 7 items</li><li>#1049: 3 items</li>", "all / p li # 1042 :", "items"),
            ("<p>all</p><li>2026-12-11 7 items</li><li>2026-12-12 3 items</li>", "all / p li 2026-12-11", "items"),
            ("<li>ana has 7</li><li>bob has 3</li>", "has", "/ li li bob has 3"),
            (
                "<li><b>7</b> for <a href=x>#1042</a>, late</li><li>3</li>",
                "li b",
                "/ b for a href = x # 1042 / a , late",
            ),
            ("<li>7<br>ana</li><li>3</li>", "li", "br ana"),
            ("<tr>\n<td>7</td>\n<td>items</td>\n<td>1042</td>\n</tr>", "tr td", "/ td td items / td td 1042 / td"),
            ("<div>7 items</div><div>ana</div><div>3 items</div>", "div", "items / div div ana"),
            ("<li><img src=\"/u/ana.png\"> 7 items</li>", "li img src = \" / u / ana . png \"", "items"),
            ("<li>7 items</li><li>ana</li>", "li", "items"),
            (
                "<li data-n=7 data-id=1042>it</li><li data-n=3 data-id=1049>it</li>",
                "< li data-n =",
                "data-id = 1042 it",
            ),
            ("[{\"n\":7,\"id\":1042},{\"n\":3,\"id\":1049}]", "[ { \" n \" :", ", \" id \" : 1042"),
            ("ana 7 of 9\nbob 3 of 9\n", "ana", "of 9"),
        ] {
            let words = words(page.as_bytes());
            let at = words.iter().position(|w| *w == b"7").unwrap();
            let (mut left, right) = beside(&words, at);
            // Inside a tag it is told from the front.
            if !before.starts_with('<') {
                left.reverse();
            }
            let told = |mut all: Vec<&[u8]>| {
                all.retain(|w| *w != b" ");
                String::from_utf8(all.join(&b' ')).unwrap()
            };
            assert_eq!((told(left).as_str(), told(right).as_str()), (before, after), "{page}");
        }
    }

    #[test]
    fn a_number_is_shown_with_the_words_around_it() {
        let page =
            |n: u8| format!("<a href=\"/x\">Code <b>7</b> tags</a><a><i></i> <b>{n}</b> commits</a><p>on main</p>");
        let d = bytes(page(44).as_bytes(), page(45).as_bytes(), &Window::default()).diffs.remove(0);
        assert_eq!(around(page(45).as_bytes(), &d).as_deref(), Some("Code tags 45 commits on"));
    }

    #[test]
    fn every_header_counts_but_those_of_the_moment() {
        let told = |headers: &[(&str, &str)]| {
            let headers = headers.iter().map(|(k, v)| (k.to_string(), v.as_bytes().to_vec())).collect();
            Response { status: 200, reason: "OK".into(), headers, body: b"x".to_vec() }
        };
        let was = told(&[("Date", "now"), ("Server", "nginx/1.27.0"), ("X-Frame-Options", "DENY"), ("ETag", "a")]);
        let same = told(&[("x-frame-options", "DENY"), ("date", "then"), ("server", "nginx/1.27.4")]);
        assert!(answers(&was, &same, &Window::default()).diffs.is_empty());
        assert_eq!(answers(&was, &told(&[("Date", "now")]), &Window::default()).diffs.len(), 1, "one was dropped");
    }

    #[test]
    fn a_version_is_one_word() {
        let out = bytes(b"js?v=28.4.0 of 1.2.3.4.", b"js?v=28.5.0 of 1.2.3.4.", &Window::default());
        assert_eq!((out.diffs[0].was.as_str(), out.diffs[0].now.as_str()), ("28.4.0", "28.5.0"));
    }

    #[test]
    fn a_short_hash_is_known_by_the_long_one() {
        let (x, y) = ("740552893e4b86d8477f4027b51e42d07b787249", "545e509300aabbccddeeff00112233445566778a");
        let tokens: HashMap<Vec<u8>, Vec<u8>> = beginnings(x.as_bytes(), y.as_bytes()).collect();
        assert!(shortened(b"740552893e", b"545e509300", &tokens) && !shortened(b"740552893e", b"545e509301", &tokens));
        assert_eq!(beginnings(b"a1b2c3d4e5f6g7h8", b"z9y8x7w6v5u4t3s2").count(), 0);
    }

    #[test]
    fn substitution_swaps_whole_words_only() {
        let map = HashMap::from([(b"a1b2c3d4e5f6g7h8".to_vec(), b"Z".to_vec())]);
        assert_eq!(substitute(&map, b"sid=a1b2c3d4e5f6g7h8; x=a1b2c3d4e5f6g7h8x"), b"sid=Z; x=a1b2c3d4e5f6g7h8x");
    }
}
