//! Tells apart a twin that answered differently from one whose answer differs only because the moment differs: a
//! fresh random token, or a timestamp that falls inside the time the original request took.
//!
//! Only the status, the Location, Content-Type and Set-Cookie headers, and the body are compared. Other headers,
//! such as Date, differ between any two answers.

use crate::http1::Response;
use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};

const SHOWN: usize = 120;
const COMPARED: [&str; 3] = ["location", "content-type", "set-cookie"];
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

    pub fn same(&self, u: i64, v: i64) -> bool {
        let (u, v) = (u.min(v), u.max(v));
        v <= *self.reach.read().unwrap_or_else(|e| e.into_inner()).get(&u).unwrap_or(&u)
    }
}

/// What one comparison found.
#[derive(Default, Debug)]
pub struct Outcome {
    /// Random tokens of the original and the twin's matching ones, to be swapped in later requests.
    pub tokens: Vec<(Vec<u8>, Vec<u8>)>,
    /// Differences nothing explains: the original's part and the twin's.
    pub diffs: Vec<(String, String)>,
    /// Timestamps that differ only inside a request's span.
    pub times: u64,
}

impl Outcome {
    fn add(&mut self, other: Outcome) {
        self.tokens.extend(other.tokens);
        self.diffs.extend(other.diffs);
        self.times += other.times;
    }
}

fn word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

/// Runs of letters, digits, `_` and `-`, and every other byte on its own.
fn words(b: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        if word_byte(b[i]) {
            while i < b.len() && word_byte(b[i]) {
                i += 1;
            }
        } else {
            i += 1;
        }
        out.push(&b[start..i]);
    }
    out
}

/// Two different words of the same length, at least 16, each mixing letters and digits: random codes, not content.
fn random_like(x: &[u8], y: &[u8]) -> bool {
    let mixed = |s: &[u8]| s.iter().any(u8::is_ascii_digit) && s.iter().any(u8::is_ascii_alphabetic);
    x.len() == y.len() && x.len() >= 16 && mixed(x) && mixed(y)
}

fn timestamp(s: &[u8]) -> Option<i64> {
    (s.len() == 10 && s.iter().all(u8::is_ascii_digit)).then(|| std::str::from_utf8(s).ok()?.parse().ok()).flatten()
}

fn shown(b: &[u8]) -> String {
    String::from_utf8_lossy(&b[..b.len().min(SHOWN)]).into_owned()
}

/// Compares two byte strings word by word.
pub fn bytes(orig: &[u8], twin: &[u8], window: &Window) -> Outcome {
    let mut out = Outcome::default();
    if orig == twin {
        return out;
    }
    let (a, b) = (words(orig), words(twin));
    let mut pairs: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    if a.len() == b.len() {
        pairs.extend(a.iter().zip(&b).filter(|(x, y)| x != y).map(|(x, y)| (x.to_vec(), y.to_vec())));
    } else {
        let deadline = Some(Instant::now() + Duration::from_secs(2));
        for op in similar::capture_diff_slices_deadline(similar::Algorithm::Myers, &a, &b, deadline) {
            let (_, old, new) = op.as_tag_tuple();
            let (x, y) = (&a[old.clone()], &b[new.clone()]);
            match op.tag() {
                similar::DiffTag::Equal => {}
                similar::DiffTag::Replace if x.len() == y.len() => {
                    pairs.extend(x.iter().zip(y).filter(|(p, q)| p != q).map(|(p, q)| (p.to_vec(), q.to_vec())))
                }
                _ => pairs.push((x.concat(), y.concat())),
            }
        }
    }
    for (x, y) in pairs {
        if random_like(&x, &y) {
            out.tokens.push((x, y));
        } else if let (Some(u), Some(v)) = (timestamp(&x), timestamp(&y))
            && window.same(u, v)
        {
            out.times += 1;
        } else {
            out.diffs.push((shown(&x), shown(&y)));
        }
    }
    out
}

fn compared_headers(r: &Response) -> Vec<u8> {
    let lines: Vec<String> = r
        .headers
        .iter()
        .filter(|(k, _)| COMPARED.contains(&k.to_ascii_lowercase().as_str()))
        .map(|(k, v)| format!("{}: {}", k.to_ascii_lowercase(), String::from_utf8_lossy(v)))
        .collect();
    lines.join("\n").into_bytes()
}

/// Compares the original's answer with a twin's. Two answers of different status are not the same page, so nothing in
/// them is matched word for word, and no token is learned from them.
pub fn answers(orig: &Response, twin: &Response, window: &Window) -> Outcome {
    let mut out = Outcome::default();
    if orig.status != twin.status {
        out.diffs.push((format!("status {}", orig.status), format!("status {}", twin.status)));
        return out;
    }
    out.add(bytes(&compared_headers(orig), &compared_headers(twin), window));
    out.add(bytes(&orig.body, &twin.body, window));
    out
}

/// Swaps every known random token for the one a machine gave in its place.
pub fn substitute(map: &HashMap<Vec<u8>, Vec<u8>>, b: &[u8]) -> Vec<u8> {
    if map.is_empty() {
        return b.to_vec();
    }
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if word_byte(b[i]) {
            let start = i;
            while i < b.len() && word_byte(b[i]) {
                i += 1;
            }
            let word = &b[start..i];
            out.extend_from_slice(map.get(word).map_or(word, Vec::as_slice));
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_learned_and_times_inside_a_span_explained() {
        let w = Window::default();
        w.add(1_767_225_600.7, 1_767_225_601.2);
        let orig = b"<input value=\"a1b2c3d4e5f6g7h8\"> made 1767225601 by ana";
        let twin = b"<input value=\"z9y8x7w6v5u4t3s2\"> made 1767225600 by ana";
        let out = bytes(orig, twin, &w);
        assert_eq!(out.tokens, vec![(b"a1b2c3d4e5f6g7h8".to_vec(), b"z9y8x7w6v5u4t3s2".to_vec())]);
        assert_eq!((out.times, out.diffs.len()), (1, 0));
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
    fn substitution_swaps_whole_words_only() {
        let map = HashMap::from([(b"a1b2c3d4e5f6g7h8".to_vec(), b"Z".to_vec())]);
        assert_eq!(substitute(&map, b"sid=a1b2c3d4e5f6g7h8; x=a1b2c3d4e5f6g7h8x"), b"sid=Z; x=a1b2c3d4e5f6g7h8x");
    }
}
