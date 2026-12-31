//! A report as one page for a browser: the same as the text, and the three histories side by side. The page is a file of
//! its own. It loads nothing, runs nothing, and what strangers wrote stands in it as text.

use crate::{
    flow::{inside, stolen},
    points::shown,
};
use serde_json::Value;
use std::collections::BTreeSet;

/// How many ticks a history is drawn with at most. With more requests than that, one tick stands for several.
const TICKS: usize = 500;

const STYLE: &str = "\
:root{--bg:#fbfaf7;--ink:#1d1f23;--soft:#6a6f78;--line:#dcd9d0;--tick:#c3c6cb;--bad:#c8372d;--good:#1f8a5b;--own:#d98a00;--look:#7a4fd0;--card:#fff}\
@media(prefers-color-scheme:dark){:root{--bg:#15171a;--ink:#e9e7e1;--soft:#9aa0a8;--line:#2c3036;--tick:#4a5058;--bad:#ff6b5e;--good:#4cc38a;--own:#f0b03f;--look:#b79bff;--card:#1c1f23}}\
*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--ink);font:16px/1.55 system-ui,sans-serif}\
main{max-width:60rem;margin:0 auto;padding:2.5rem 1.25rem 4rem}h1{font-size:1.7rem;line-height:1.25;margin:.2rem 0 .6rem}\
h2{font-size:1.05rem;margin:2.4rem 0 .7rem}p{margin:.4rem 0}.soft{color:var(--soft)}\
.verdict{border-left:5px solid var(--bad);padding:.1rem 0 .1rem 1.1rem}.verdict.fine{border-color:var(--good)}\
.lane{display:grid;grid-template-columns:11rem 1fr;gap:1rem;align-items:center;padding:.55rem 0}\
.lane+.lane{border-top:1px solid var(--line)}.lane b{display:block}.lane small{color:var(--soft);display:block;line-height:1.35}\
svg{width:100%;height:44px;display:block}.t{fill:var(--tick)}.bad{fill:var(--bad)}.good{fill:var(--good)}.own{fill:var(--own)}.look{fill:var(--look)}\
.gone{fill:none;stroke:var(--soft);stroke-width:1;stroke-dasharray:3 3}\
.key span{margin-right:1.3rem;white-space:nowrap}.key i{display:inline-block;width:.7rem;height:.7rem;border-radius:2px;margin-right:.4rem;vertical-align:-1px}\
.card{background:var(--card);border:1px solid var(--line);border-radius:8px;padding:.9rem 1.1rem;margin:.7rem 0}\
code,pre{font:13px/1.5 ui-monospace,monospace;overflow-wrap:anywhere}pre{white-space:pre-wrap;margin:.4rem 0}\
dl{display:grid;grid-template-columns:11rem 1fr;gap:.35rem 1rem;margin:0}dt{color:var(--soft)}dd{margin:0}\
@media(max-width:40rem){.lane,dl{grid-template-columns:1fr;gap:.2rem}}";

fn text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in crate::mend::plainly(s).chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

fn word(v: &Value) -> String {
    text(v.as_str().unwrap_or("?"))
}

fn numbers(v: &Value) -> BTreeSet<u64> {
    v.as_array().into_iter().flatten().filter_map(Value::as_u64).collect()
}

/// One history as a row of ticks, one for each request in its order. Where a tick stands for several, the most telling
/// of them gives its colour: the first class that has one of them.
fn history(from: u64, count: u64, classes: &[(&str, &BTreeSet<u64>)]) -> String {
    let ticks = (count as usize).clamp(1, TICKS);
    let (wide, each) = (1000.0 / ticks as f64, count as f64 / ticks as f64);
    let mut plain = String::new();
    let mut marked = String::new();
    for i in 0..ticks {
        let first = from + (i as f64 * each).round() as u64;
        let last = from + (((i + 1) as f64 * each).round() as u64).max(first - from + 1);
        let class = classes.iter().find(|(_, set)| set.range(first..last).next().is_some());
        let x = i as f64 * wide;
        match class {
            Some((class, _)) => marked.push_str(&format!(
                "<rect class=\"{class}\" x=\"{x:.1}\" y=\"2\" width=\"{:.1}\" height=\"40\" rx=\"1\"/>",
                (wide * 0.8).max(3.0)
            )),
            None => plain.push_str(&format!("M{x:.1} 12h{:.1}v20h-{:.1}z", wide * 0.7, wide * 0.7)),
        }
    }
    format!("<svg viewBox=\"0 0 1000 44\" preserveAspectRatio=\"none\"><path class=\"t\" d=\"{plain}\"/>{marked}</svg>")
}

fn lane(name: &str, about: &str, row: String) -> String {
    format!("<div class=\"lane\"><div><b>{name}</b><small>{about}</small></div>{row}</div>")
}

/// The histories the twins lived through, one below the other.
fn histories(r: &Value) -> String {
    let from = r["replayed_from"].as_u64().unwrap_or(0);
    let count = r["control"]["replayed"].as_u64().unwrap_or(0) + r["control"]["never_arrived"].as_u64().unwrap_or(0);
    if count == 0 {
        return String::new();
    }
    let groups = |expected: bool| -> BTreeSet<u64> {
        let all = r["candidate"]["groups"].as_array().into_iter().flatten();
        all.filter(|g| (g["expected"] == true) == expected).flat_map(|g| numbers(&g["requests"])).collect()
    };
    let (own, expected) = (groups(false), groups(true));
    let attack = &r["attack"];
    let (blows, unsure) = (numbers(&attack["requests"]), numbers(&attack["unsure"]));
    let fended: BTreeSet<u64> = numbers(&attack["fended"]).difference(&unsure).copied().collect();
    let (healed, shows) = (numbers(&attack["healed"]), numbers(&attack["shows"]));
    let hurt: BTreeSet<u64> = healed.union(&shows).copied().collect();
    let open: BTreeSet<u64> = blows.difference(&fended).copied().filter(|no| !unsure.contains(no)).collect();
    let mut out = String::from("<h2>The same requests, lived through more than once</h2><div class=\"card\">");
    out.push_str(&lane(
        "What happened",
        "the machine as it is",
        history(from, count, &[("bad", &blows), ("bad", &hurt)]),
    ));
    if !attack.is_null() {
        out.push_str(&lane(
            "Without the attack",
            "never patched, and the attack never came",
            history(from, count, &[("gone", &blows), ("good", &hurt)]),
        ));
    }
    out.push_str(&lane(
        "With the patch",
        "the attack came, and met the patch",
        history(
            from,
            count,
            &[
                ("own", &own),
                ("bad", &open),
                ("bad", &shows),
                ("look", &unsure),
                ("good", &fended),
                ("good", &healed),
                ("t", &expected),
            ],
        ),
    ));
    out.push_str(
        "</div><p class=\"key soft\"><span><i style=\"background:var(--tick)\"></i>an answer like the machine's</span>",
    );
    if !attack.is_null() {
        out.push_str(
            "<span><i style=\"background:var(--bad)\"></i>the attack, and answers that show its work</span>\
             <span><i style=\"background:var(--good)\"></i>as if it had never come</span>",
        );
        if !unsure.is_empty() {
            out.push_str("<span><i style=\"background:var(--look)\"></i>the attack, and nobody knows yet whether this is a no</span>");
        }
    }
    out + "<span><i style=\"background:var(--own)\"></i>changed by the patch, and nobody expects it</span></p>"
}

/// Both answers to an attack that still got a 200, for somebody to look at.
fn looks(attack: &Value) -> String {
    let unsure = numbers(&attack["unsure"]);
    let mut out = String::new();
    for b in crate::report::asked_first(attack).into_iter().filter(|b| crate::report::to_look_at(b)) {
        let (no, both) = (b["no"].as_u64().unwrap_or(0), &b["both"]);
        let ask = if unsure.contains(&no) {
            "The patch is refused until you say that this is a no"
        } else {
            "Look whether this is a no"
        };
        let same = match (both["same"].as_u64(), both["words"].as_u64()) {
            (Some(same), Some(words)) => format!("{same} of the {words} words it got then are still told."),
            _ => "Its answers were not kept. Ask for it by hand.".into(),
        };
        out.push_str(&format!("<div class=\"card look\"><b>Request {no}</b><p>{ask}. {same}</p>"));
        for (when, k) in [("Then", "was"), ("Now", "now")] {
            if let Some(said) = both[k].as_str() {
                let said = if said.is_empty() { "(nothing)" } else { said };
                out.push_str(&format!("<p class=\"soft\">{when}</p><pre>{}</pre>", text(said)));
            }
        }
        out.push_str("</div>");
    }
    if out.is_empty() { out } else { format!("<h2>What the attack is told now</h2>{out}") }
}

fn group(g: &Value) -> String {
    let (before, after) = (&g["status"][0], &g["status"][1]);
    let requests = numbers(&g["requests"]);
    let named: Vec<String> = requests.iter().take(8).map(u64::to_string).collect();
    let rest = requests.len().saturating_sub(8);
    let status = if before == after { format!("still {after}") } else { format!("{before} became {after}") };
    let example = match (g["example"][0].as_str(), g["example"][1].as_str()) {
        (Some(a), Some(b)) if before == after => {
            format!("<p>For example <code>{}</code> became <code>{}</code></p>", text(a), text(b))
        }
        _ => String::new(),
    };
    let rule = if g["expected"] == true {
        "<p class=\"soft\">Expected, by your rules.</p>".to_string()
    } else {
        format!("<p class=\"soft\">As expected? <code>--accept &#39;{}&#39;</code></p>", word(&g["accept"]))
    };
    format!(
        "<div class=\"card\"><b>{} × {}</b><p>{status}; requests {}{}</p>{example}{rule}</div>",
        requests.len(),
        word(&g["what"]),
        named.join(", "),
        if rest > 0 { format!(" and {rest} more") } else { String::new() }
    )
}

/// The whole page.
pub fn page(r: &Value) -> String {
    let fine = r["fine"] == true;
    let title = match (r["swapped"] == true, fine) {
        (true, _) => "The patch is in, effective before the attack",
        (_, true) => "Nothing speaks against this patch",
        _ => "This patch is refused",
    };
    let title = if r["swapped"] == true && r["attack"].is_null() { "The patch is in" } else { title };
    let mut out = format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\">\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\">\
         <meta name=\"viewport\" content=\"width=device-width\"><title>{0} run {1}: {title}</title><style>{STYLE}</style>\
         <main><p class=\"soft\">uchron, {0}, run {1}</p><div class=\"verdict{2}\"><h1>{title}</h1>",
        word(&r["machine"]),
        r["run"],
        if fine { " fine" } else { "" },
    );
    let against: Vec<String> = r["against"].as_array().into_iter().flatten().map(word).collect();
    match against.is_empty() {
        true => out.push_str(&format!("<p>{}</p>", text(r["why"].as_str().or(r["error"].as_str()).unwrap_or("")))),
        false => against.iter().for_each(|a| out.push_str(&format!("<p>{a}</p>"))),
    }
    out.push_str("</div>");
    out.push_str(&histories(r));
    out.push_str(&looks(&r["attack"]));
    out.push_str(&stolen::card(&r["stolen"], text));
    let groups = r["candidate"]["groups"].as_array().cloned().unwrap_or_default();
    if !groups.is_empty() {
        out.push_str("<h2>What the patch itself changed</h2>");
        groups.iter().for_each(|g| out.push_str(&group(g)));
    }
    let control = &r["control"];
    let witness = match (control["changed"].as_u64(), control["replayed"].as_u64()) {
        (Some(0), Some(n)) if n > 0 => match control["agreed"].as_array().map_or(0, Vec::len) {
            0 => format!("answered {n} requests exactly as the machine did, so the replay can be trusted"),
            m => format!(
                "answered {n} requests as the machine did, {m} of them not as the journal has it, but as the machine \
                     itself does when it is asked once more, so the replay can be trusted"
            ),
        },
        (Some(0) | None, _) => "had nothing to answer, so nothing shows whether to trust the replay".into(),
        (Some(n), _) => format!("changed {n} answers: do not trust this replay"),
    };
    let inside = r["patch"]["in"].as_str().map(|machine| format!("In {}: ", text(machine))).unwrap_or_default();
    let mut facts = vec![
        ("The unpatched twin", witness),
        ("The point", format!("{}, taken {}", word(&r["point"]), shown(r["point_at"].as_f64().unwrap_or(0.0)))),
        ("The patch", format!("{inside}<pre>{}</pre>", word(&r["patch"]["command"]))),
    ];
    if let Some(said) = r["patch"]["said"].as_str().filter(|s| !s.trim().is_empty()) {
        facts.push(("What it said", format!("<pre>{}</pre>", text(said))));
    }
    let inside = inside::lines(&r["inside"]);
    if !inside.is_empty() {
        facts.push(("Inside the machines", inside.iter().map(|line| text(line)).collect::<Vec<_>>().join("<br>")));
    }
    if let Some(why) = r["restart"]["why"].as_str() {
        facts.push(("After a restart", text(why)));
    }
    if let Some(s) = r["seconds"].as_f64() {
        facts.push(("Took", format!("{s:.0} s")));
    }
    if let Some(ms) = r["visitors_waited_ms"].as_f64() {
        facts.push(("Visitors waited", format!("{ms:.0} ms")));
    }
    out.push_str("<h2>How uchron knows</h2><div class=\"card\"><dl>");
    facts.iter().for_each(|(name, what)| out.push_str(&format!("<dt>{name}</dt><dd>{what}</dd>")));
    out.push_str("</dl></div></main></html>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn report() -> Value {
        json!({"machine": "shop", "run": 4, "fine": false, "swapped": false, "replayed_from": 40, "point": "pnt_1",
            "point_at": 1767225600.0, "against": ["the patch changed 2 answers that nobody expects: requests 47 and 48"],
            "attack": {"named": "45", "requests": [45], "fended": [45], "healed": [46], "shows": [], "undone": 1},
            "control": {"changed": 0, "replayed": 10, "never_arrived": 0},
            "candidate": {"groups": [{"what": "GET /<script>alert(1)</script>", "status": [200, 200], "requests": [47, 48],
                "example": ["</p><img src=x onerror=alert(1)>", "\u{1b}[31mred"], "accept": "47,48", "expected": false}]},
            "patch": {"command": "sh run-4.sh", "said": "<b>done</b>\n"}, "seconds": 9.4})
    }

    #[test]
    fn what_strangers_wrote_is_only_text_and_the_page_loads_nothing() {
        let page = page(&report());
        for raw in ["<script", "<img", "<b>done", "\u{1b}", "://", "url(", "@import", "<a "] {
            assert!(!page.contains(raw), "{raw} in {page}");
        }
        assert!(page.contains("GET /&lt;script&gt;alert(1)&lt;/script&gt;") && page.contains("default-src 'none'"));
        assert!(page.contains("This patch is refused") && page.contains("requests 47 and 48"));
    }

    #[test]
    fn each_history_shows_its_own_course() {
        let page = page(&report());
        let lanes: Vec<&str> = page.split("<div class=\"lane\">").skip(1).collect();
        let count = |lane: &str, class: &str| lane.matches(&format!("<rect class=\"{class}\"")).count();
        assert_eq!(lanes.len(), 3);
        assert_eq!((count(lanes[0], "bad"), count(lanes[0], "good")), (2, 0), "the attack and what it did");
        assert_eq!((count(lanes[1], "gone"), count(lanes[1], "good")), (1, 1));
        assert_eq!((count(lanes[2], "good"), count(lanes[2], "own"), count(lanes[2], "bad")), (2, 2, 0));
    }

    #[test]
    fn an_attack_that_may_still_get_in_is_not_drawn_as_fended_off_and_both_answers_are_shown() {
        let mut r = report();
        r["attack"]["unsure"] = json!([45]);
        r["attack"]["became"] = json!([{"no": 45, "status": [200, 200],
            "both": {"same": 9, "words": 10, "was": "all <b>customers</b>", "now": "Access denied all <b>customers</b>"}}]);
        let page = page(&r);
        let last = page.split("<div class=\"lane\">").last().unwrap();
        assert_eq!(last.matches("<rect class=\"good\"").count(), 1, "only the page that the attack had spoilt");
        assert_eq!(last.matches("<rect class=\"look\"").count(), 1);
        assert_eq!(last.matches("<rect class=\"bad\"").count(), 0);
        for part in
            ["nobody knows yet", "9 of the 10 words", "Access denied all &lt;b&gt;customers", "refused until you say"]
        {
            assert!(page.contains(part), "{part} not in {page}");
        }
    }

    #[test]
    fn a_long_history_is_drawn_with_few_ticks_and_hides_nothing() {
        let one = BTreeSet::from([123_456]);
        let row = history(0, 1_000_000, &[("bad", &one)]);
        assert_eq!(row.matches("<rect").count(), 1);
        assert_eq!(row.matches('M').count(), TICKS - 1);
    }
}
