//! What a patch changed, for somebody who must decide within a minute: the changed answers in a few groups, each with
//! what it was, what it is now, whose requests they were, and the rule that accepts exactly that group.
//!
//! Answers are of one group when the same kind of page changed in the same way. When one and the same change shows on
//! different kinds of page, such as a new version number at the bottom of each, that change is one group.

use crate::{points::shown, twin::Change};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// How many request numbers the text names before it only counts the rest.
const NAMED: usize = 5;
const WIDE: usize = 72;

/// The kind of page a target asks for: numbers and codes become `#`, and a file is known by its folder and its ending.
fn kind(target: &str) -> String {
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
type Differences<'a> = Vec<(&'a str, &'a str)>;

#[derive(PartialEq, Eq, Hash, Clone)]
enum Key<'a> {
    /// One kind of page, by its method, kind and status before and after, asked for by one kind of client.
    Page(&'a str, String, (u16, u16), Vec<&'a str>),
    /// One change that shows on several kinds of page.
    Everywhere(Differences<'a>, Vec<&'a str>),
}

fn client(c: &Change) -> Vec<&str> {
    c.marks.iter().map(String::as_str).collect::<BTreeSet<_>>().into_iter().collect()
}

fn differences(c: &Change) -> Differences<'_> {
    c.diffs.iter().map(|d| (d.was.as_str(), d.now.as_str())).collect::<BTreeSet<_>>().into_iter().collect()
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

/// The changed answers in groups, the largest first. Each changed answer is in exactly one.
pub fn groups(changed: &BTreeMap<u64, Change>) -> Vec<Value> {
    let mut pages: HashMap<Differences, BTreeSet<(&str, String)>> = HashMap::new();
    for c in changed.values().filter(|c| c.status.0 == c.status.1) {
        pages.entry(differences(c)).or_default().insert((&c.method, kind(&c.target)));
    }
    let mut groups: HashMap<Key, Vec<(u64, &Change)>> = HashMap::new();
    for (no, c) in changed {
        let everywhere = c.status.0 == c.status.1 && pages.get(&differences(c)).is_some_and(|p| p.len() > 1);
        let key = if everywhere {
            Key::Everywhere(differences(c), client(c))
        } else {
            Key::Page(&c.method, kind(&c.target), c.status, client(c))
        };
        groups.entry(key).or_default().push((*no, c));
    }
    // A header every changed request carries tells nothing about whose request it was.
    let shared: BTreeSet<&str> = changed
        .values()
        .map(|c| client(c).into_iter().collect::<BTreeSet<_>>())
        .reduce(|a, b| a.intersection(&b).copied().collect())
        .unwrap_or_default();
    let mut out: Vec<(usize, u64, Value)> = groups
        .into_iter()
        .map(|(key, members)| {
            let (first, example) = members[0];
            let numbers: Vec<u64> = members.iter().map(|(no, _)| *no).collect();
            let targets: BTreeSet<&str> = members.iter().map(|(_, c)| c.target.as_str()).collect();
            let what = match (&key, targets.len()) {
                (Key::Everywhere(..), _) => {
                    format!(
                        "the same change on {} kinds of page",
                        targets.iter().map(|t| kind(t)).collect::<BTreeSet<_>>().len()
                    )
                }
                (Key::Page(method, ..), 1) => format!("{method} {}", example.target),
                (Key::Page(method, kind, ..), _) => format!("{method} {kind}"),
            };
            let prefix = common(&targets.into_iter().collect::<Vec<_>>());
            let exact =
                changed.iter().all(|(no, c)| !c.target.starts_with(prefix) || numbers.binary_search(no).is_ok());
            let accept = if members.len() > NAMED && prefix.len() > 1 && exact && !prefix.contains([',', '\'']) {
                format!("path:{prefix}")
            } else {
                numbers.iter().map(u64::to_string).collect::<Vec<_>>().join(",")
            };
            let mine: Vec<&str> = client(example).into_iter().filter(|h| !shared.contains(h)).collect();
            let value = json!({
                "what": what, "count": numbers.len(), "status": [example.status.0, example.status.1],
                "only_these_carry": mine, "first": first, "example": example.diffs.first().map(|d| json!([d.was, d.now])),
                "accept": accept, "requests": numbers,
            });
            (members.len(), first, value)
        })
        .collect();
    out.sort_by_key(|(count, first, _)| (std::cmp::Reverse(*count), *first));
    out.into_iter().map(|(_, _, v)| v).collect()
}

fn short(text: &str, n: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= n { flat } else { flat.chars().take(n - 1).chain(['…']).collect() }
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
    out.join("\n")
}

/// A report as somebody reads it.
pub fn text(r: &Value) -> String {
    let word = |v: &Value| v.as_str().unwrap_or("?").to_string();
    let (control, candidate) = (&r["control"], &r["candidate"]);
    let changed = |t: &Value| t["changed"].as_u64().unwrap_or(0);
    let mut out = vec![
        format!(
            "{} run {}: {}",
            word(&r["machine"]),
            r["run"],
            r["why"].as_str().or(r["error"].as_str()).unwrap_or("?")
        ),
        String::new(),
        format!("  patch    {}", short(r["patch"]["command"].as_str().unwrap_or("it did not run"), WIDE)),
        format!(
            "  replay   {} since {}{}, in {:.0} s",
            count(candidate["replayed"].as_u64().unwrap_or(0), "request"),
            word(&r["point"]),
            r["point_at"].as_f64().map(|at| format!(" of {}", shown(at))).unwrap_or_default(),
            r["seconds"].as_f64().unwrap_or(0.0)
        ),
        match changed(control) {
            0 if control["replayed"].as_u64() > control["unknown"].as_u64().or(Some(0)) => {
                "  witness  the unpatched twin answered exactly as the machine did, so the replay can be trusted".into()
            }
            0 => "  witness  nothing was replayed and compared, so nothing shows whether to trust it".into(),
            n => format!("  witness  the unpatched twin changed {}: DO NOT TRUST THIS REPLAY", count(n, "answer")),
        },
    ];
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
    let anew: Vec<&str> = candidate["made_anew"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !anew.is_empty() {
        out.push(format!(
            "  left out what the application makes anew for every answer: {}",
            short(&anew.join(", "), WIDE)
        ));
    }
    let moments = control["moments"].as_u64().unwrap_or(0);
    if moments > 0 {
        out.push(format!(
            "  asked once more, the machine and the unpatched twin agreed on {}: it had answered before it was done",
            count(moments, "answer")
        ));
    }
    let groups = candidate["groups"].as_array().cloned().unwrap_or_default();
    if changed(candidate) == 0 {
        out.push("  patched  the patched twin answered exactly as the machine did".into());
    } else {
        let (n, g) = (count(changed(candidate), "answer"), count(groups.len() as u64, "group"));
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
            out.push(format!("     for example {:?} became {:?}", short(a, 30), short(b, 30)));
        }
        let only: Vec<&str> =
            g["only_these_carry"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        if !only.is_empty() {
            out.push(format!("     not every changed request carries: {}", short(&only.join(", "), WIDE)));
        }
        out.push(format!("     as expected?  --accept '{}'", word(&g["accept"])));
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compare::Diff;

    fn change(method: &str, target: &str, status: (u16, u16), marks: &[&str], diff: (&str, &str)) -> Change {
        Change {
            method: method.into(),
            target: target.into(),
            marks: marks.iter().map(|m| m.to_string()).collect(),
            status,
            diffs: vec![Diff { was: diff.0.into(), now: diff.1.into(), habit: None }],
            question: None,
        }
    }

    fn requests(g: &Value) -> Vec<u64> {
        g["requests"].as_array().unwrap().iter().map(|n| n.as_u64().unwrap()).collect()
    }

    /// Every changed answer is in exactly one group, and each group's rule accepts that group and nothing else.
    fn sound(changed: &BTreeMap<u64, Change>, groups: &[Value]) {
        let mut all: Vec<u64> = groups.iter().flat_map(requests).collect();
        all.sort();
        assert_eq!(all, changed.keys().copied().collect::<Vec<_>>());
        for g in groups {
            assert_eq!(g["count"].as_u64(), Some(requests(g).len() as u64));
            let rules = crate::flow::Rule::parse(g["accept"].as_str().unwrap()).unwrap();
            let accepted: Vec<u64> =
                changed.iter().filter(|(no, c)| rules.iter().any(|r| r.covers(**no, c))).map(|(no, _)| *no).collect();
            assert_eq!(accepted, requests(g), "the rule of {} takes its own group and no other", g["what"]);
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
}
