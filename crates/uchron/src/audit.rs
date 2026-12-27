//! `uchron audit`: what would have been otherwise, had the updates been in since then.
//!
//! It is a row of rehearsals and nothing else: every one is a `uchron patch` without a swap, and gives way to whoever wants
//! something else of the gate. The first puts all updates in. When an answer comes out otherwise, the question is what that
//! began with: the first such request is taken away, and if everything else is then as it was, all of it followed from
//! that one. A twin whose services were only started again tells what is not the updates' doing.
//!
//! It is about answers. Uchron cannot tell a thief from the only one who uses a page, and what shows in no answer is not
//! seen here, so it never says that a hole was used, or that it was not.

use crate::{Res, points::shown};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

/// What puts the updates in. It ends with STILL_OLD when somebody goes on running the old code.
pub const SCRIPT: &str = include_str!("uchron-update.sh");
pub const SCRIPT_NAME: &str = "uchron-update.sh";
const STILL_OLD: i64 = 75;
/// How the script begins what it has to say.
const SAYS: &str = "uchron-update: ";
/// With how many requests taken away an audit is content. What has more beginnings than that is a page that changed.
const BEGINNINGS: usize = 3;
/// How many kinds of changed answers, and how many packages, are named.
const NAMED: usize = 5;
/// How far back an audit looks when nobody says.
const BACK: f64 = 86_400.0;

pub struct Plan {
    /// Where to start and how to judge, as `uchron patch` sends it, with the updates and the script among the files.
    pub ask: Value,
    /// Starts the services again, on a machine whose services systemd does not know.
    pub restart: Option<String>,
    /// The packages, for the report.
    pub updates: Vec<String>,
    /// `uchron patch shop --data …`, for whoever puts them in.
    pub patch: String,
}

/// The packages in a folder, as files to give along and as somebody reads them.
pub fn packages(folder: &Path) -> Res<(Vec<PathBuf>, Vec<String>)> {
    let entries = std::fs::read_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let mut files: Vec<PathBuf> = entries
        .map(|e| Ok(e?.path()))
        .collect::<std::io::Result<Vec<_>>>()?
        .into_iter()
        .filter(|p| is_deb(p))
        .collect();
    if files.is_empty() {
        return Err(format!("there is no .deb in {}", folder.display()).into());
    }
    files.sort();
    let names = files.iter().filter_map(|f| f.file_stem()?.to_str()).map(named).collect();
    Ok((files.iter().map(std::fs::canonicalize).collect::<Result<_, _>>()?, names))
}

fn is_deb(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "deb")
}

/// `nginx_1.24.0-2ubuntu7.18_amd64` as `nginx 1.24.0-2ubuntu7.18`.
fn named(stem: &str) -> String {
    match stem.split('_').collect::<Vec<_>>()[..] {
        [package, version, ..] => format!("{package} {}", version.replace("%3a", ":")),
        _ => stem.to_string(),
    }
}

/// The point to start from when nobody names one: the newest that is a day old, or else the oldest there is.
pub fn start(points: &Value, now: f64) -> Res<String> {
    let all: Vec<&Value> = points["points"].as_array().into_iter().flatten().filter(|p| p["here"] == true).collect();
    let old = all.iter().rev().find(|p| p["at"].as_f64().is_some_and(|at| at <= now - BACK));
    let point = old.or(all.first()).and_then(|p| p["point"].as_str());
    Ok(point.ok_or("there is no point to start from: uchron watch takes one every hour in which somebody came")?.into())
}

fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

impl Plan {
    fn command(&self, again: Option<&str>) -> String {
        let restart = self.restart.as_ref().map(|r| format!("UCHRON_RESTART={} ", quoted(r))).unwrap_or_default();
        let again = again.map(|units| format!(" again {units}")).unwrap_or_default();
        format!("{restart}sh {SCRIPT_NAME}{}", again.trim_end())
    }

    /// The command for whoever puts them in: from the point when it is about something that happened since.
    fn put_in(&self, from: &str, attack: &[u64], accept: &str, beside: &Value) -> String {
        let mut line = format!("{} --from {from}", self.patch);
        if !attack.is_empty() {
            line.push_str(&format!(" --attack {}", listed(attack)));
        }
        if accept != "none" {
            line.push_str(&format!(" --accept {}", quoted(accept)));
        }
        // What the restart alone changes stood against nothing here, and must not when it is meant.
        if let Some(beside) = beside.as_str() {
            line.push_str(&format!(" --beside {}", quoted(beside)));
        }
        for file in self.ask["with"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            line.push_str(&format!(" --with {}", quoted(file)));
        }
        format!("{line} --swap -- {}", quoted(&self.command(None)))
    }
}

fn listed(numbers: &[u64]) -> String {
    numbers.iter().map(u64::to_string).collect::<Vec<_>>().join(",")
}

/// What the script said about something, in its last words.
fn said<'a>(r: &'a Value, about: &str) -> Option<&'a str> {
    let lines = r["patch"]["said"].as_str()?.lines().rev();
    lines.filter_map(|l| l.strip_prefix(SAYS)?.strip_prefix(about)).map(str::trim).next()
}

/// Why a rehearsal tells nothing, when it does not.
fn mute(r: &Value) -> Option<String> {
    let number = |v: &Value| v.as_u64().unwrap_or(0);
    if let Some(e) = r["error"].as_str() {
        return Some(e.to_string());
    }
    let exit = &r["patch"]["exit"];
    if *exit == STILL_OLD {
        return Some(format!(
            "the updates are on the disk, but the old code still runs: {}. What answered was not the update. Say with \
             --restart how these are started again",
            said(r, "STILL OLD: ").unwrap_or("nobody knows whose")
        ));
    }
    if *exit != 0 {
        let last = r["patch"]["said"].as_str().unwrap_or("").trim().to_string();
        return Some(format!("the updates did not go in (exit {exit}): {last}"));
    }
    if number(&r["control"]["changed"]) > 0 {
        return Some(format!("the replay cannot be trusted: {}", r["why"].as_str().unwrap_or("?")));
    }
    let candidate = &r["candidate"];
    (number(&candidate["replayed"]) <= number(&candidate["unknown"]))
        .then(|| "no request since the point has an answer to compare with. Give --from an earlier one".to_string())
}

/// The groups of answers that nobody expects.
fn odd(r: &Value) -> Vec<&Value> {
    r["candidate"]["groups"].as_array().into_iter().flatten().filter(|g| g["expected"] != true).collect()
}

fn requests(groups: &[&Value]) -> BTreeSet<u64> {
    groups.iter().flat_map(|g| g["requests"].as_array().into_iter().flatten().filter_map(Value::as_u64)).collect()
}

/// Rehearses until it is known what came of the updates. `rehearse` puts one `uchron patch` to the gate.
pub async fn audit(plan: &Plan, mut rehearse: impl AsyncFnMut(Value) -> Res<Value>) -> Res<Value> {
    let mut out = json!({"updates": plan.updates, "roots": [], "runs": [], "put_in": null, "why": null});
    let mut ask = plan.ask.clone();
    ask["command"] = json!(plan.command(None));
    if plan.restart.is_some() {
        ask["beside"] = json!(plan.command(Some("")));
    }
    let mut asked = async |ask: &Value, out: &mut Value| -> Res<Value> {
        let r = rehearse(ask.clone()).await?;
        if let Some(run) = r["run"].as_u64() {
            out["runs"].as_array_mut().into_iter().for_each(|all| all.push(json!(run)));
        }
        Ok(r)
    };
    let not_known = |mut out: Value, why: String| {
        out["verdict"] = json!("not known");
        out["why"] = json!(why);
        Ok(out)
    };

    let mut r = asked(&ask, &mut out).await?;
    if said(&r, "nothing to put in").is_some() {
        out["verdict"] = json!("nothing");
        return Ok(out);
    }
    if let Some(why) = mute(&r) {
        return not_known(out, why);
    }
    // Every further one starts from the same point, whatever comes in between.
    ask["from"] = r["point"].clone();
    ask["before"] = Value::Null;
    let again = said(&r, "started again: ").filter(|units| *units != "by command").unwrap_or("").to_string();
    if r["fine"] != true && ask["beside"].is_null() && !again.is_empty() {
        ask["beside"] = json!(plan.command(Some(&again)));
        r = asked(&ask, &mut out).await?;
        if let Some(why) = mute(&r) {
            return not_known(out, why);
        }
    }
    let candidate = &r["candidate"];
    out["point"] = r["point"].clone();
    out["since"] = r["point_at"].clone();
    out["requests"] = candidate["replayed"].clone();
    out["unanswered"] = candidate["unanswered"].clone();
    out["unknown"] = candidate["unknown"].clone();
    out["restart_alone"] = json!(r["beside"]["as_well"].as_array().map_or(0, Vec::len));
    out["until_reboot"] = json!(said(&r, "until the machine starts again, the old code is still run by: "));
    let accept = ask["accept"].as_str().unwrap_or("none").to_string();
    if r["fine"] == true {
        out["verdict"] = json!("put in");
        out["put_in"] = json!(plan.put_in("now", &[], &accept, &ask["beside"]));
        return Ok(out);
    }
    let changed = odd(&r);
    let all = requests(&changed);
    if all.is_empty() {
        return not_known(out, r["why"].as_str().unwrap_or("the updates were refused").to_string());
    }
    out["changed"] = json!(all.len());
    let error = |g: &&&Value| g["status"][0].as_u64() < Some(400) && g["status"][1].as_u64() >= Some(400);
    let failed = requests(&changed.iter().filter(error).copied().collect::<Vec<_>>()).len();
    out["failed"] = json!(failed);
    out["groups"] = changed.iter().take(NAMED).map(|g| (*g).clone()).collect();
    out["more_groups"] = json!(changed.len().saturating_sub(NAMED));

    let (mut roots, mut first) = (Vec::<u64>::new(), all.first().copied());
    while let Some(root) = first.filter(|_| roots.len() < BEGINNINGS) {
        roots.push(root);
        ask["attack"] = json!(listed(&roots));
        let without = asked(&ask, &mut out).await?;
        if let Some(why) = mute(&without) {
            return not_known(out, why);
        }
        let rest = requests(&odd(&without));
        if rest.is_empty() {
            out["verdict"] = json!("look");
            out["roots"] = json!(roots);
            out["became"] = without["attack"]["became"].clone();
            match without["fine"] == true {
                true => {
                    out["put_in"] =
                        json!(plan.put_in(ask["from"].as_str().unwrap_or("now"), &roots, &accept, &ask["beside"]))
                }
                false => out["against"] = without["against"].clone(),
            }
            return Ok(out);
        }
        first = rest.first().copied();
    }
    out["verdict"] = json!(if failed > 0 { "breaks" } else { "changes" });
    Ok(out)
}

/// What a script that started the audit needs to know: 0 when nothing is to be looked at, 3 when something is, and 1 when
/// the audit could not tell.
pub fn exit(r: &Value) -> i32 {
    match r["verdict"].as_str() {
        Some("put in" | "nothing") => 0,
        Some("look" | "changes" | "breaks") => 3,
        _ => 1,
    }
}

fn count(n: u64, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

fn some(all: &[String]) -> String {
    let more = all.len().saturating_sub(NAMED);
    let named = all[..all.len() - more].join(", ");
    if more > 0 { format!("{named}, and {more} more") } else { named }
}

/// An audit as somebody reads it in the morning. `asked` are the requests it began with, as `uchron requests` tells them.
pub fn text(machine: &str, r: &Value, asked: &Value) -> String {
    let number = |k: &str| r[k].as_u64().unwrap_or(0);
    let names: Vec<String> =
        r["updates"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
    let mut out = vec![format!("{machine}: {}: {}", count(names.len() as u64, "package"), some(&names))];
    let verdict = r["verdict"].as_str().unwrap_or("?");
    if let Some(at) = r["since"].as_f64() {
        out.push(format!(
            "tried on the {} since {} ({})",
            count(number("requests"), "request"),
            shown(at),
            r["point"].as_str().unwrap_or("?")
        ));
    }
    out.push(String::new());
    let answers = count(number("changed"), "answer");
    match verdict {
        "nothing" => out.push("NOTHING TO DO. The machine has all of them already.".into()),
        "put in" => out.push("PUT THEM IN. No answer in the journal would have been otherwise.".into()),
        "look" => {
            let roots = r["roots"].as_array().map_or(0, Vec::len);
            let these = if roots == 1 { "this request" } else { "these requests" };
            out.push(format!("LOOK FIRST. {answers} would have been otherwise, and all of it begins with {these}:"));
            out.push(String::new());
            out.extend(began(r, asked));
            let them = if roots == 1 { "it" } else { "them" };
            out.push(String::new());
            out.push(format!(
                "Leave {them} out, and everything else is as it was. Is that somebody who should not have been let in?"
            ));
            out.push("Or the only one who uses that page? Uchron cannot tell.".into());
        }
        "breaks" | "changes" => {
            let what = if verdict == "breaks" {
                format!(
                    "THEY BREAK SOMETHING. {answers} would have been otherwise, {} of them an error",
                    number("failed")
                )
            } else {
                format!("PAGES CHANGE. {answers} would have been otherwise")
            };
            out.push(format!("{what}, and that does not come down to {BEGINNINGS} requests:"));
            for g in r["groups"].as_array().into_iter().flatten() {
                let (was, now) = (&g["status"][0], &g["status"][1]);
                let how = match was == now {
                    true => format!("{} became {}", g["example"][0], g["example"][1]),
                    false => format!("{was} became {now}"),
                };
                out.push(format!("  {:>6} × {}: {how}", g["count"], g["what"].as_str().unwrap_or("?")));
            }
            if number("more_groups") > 0 {
                out.push(format!("         and {} more kinds", number("more_groups")));
            }
        }
        _ => out.push(format!("NOT KNOWN: {}", r["why"].as_str().unwrap_or("?"))),
    }
    for against in r["against"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        out.push(format!("  but {against}"));
    }
    if !r["agent"].is_null() {
        out.push(format!("\n{}", crate::explain::text(&r["agent"])));
    }
    let mut notes = Vec::new();
    if number("unknown") > 0 {
        let numbers: Vec<String> = r["unanswered"].as_array().into_iter().flatten().map(Value::to_string).collect();
        notes.push(format!(
            "{} never got an answer, so there is nothing to compare: {}. A hole that brings a server down looks like that",
            count(number("unknown"), "request"),
            some(&numbers)
        ));
    }
    if number("restart_alone") > 0 {
        notes.push(format!(
            "{} other as soon as the services start again, with the updates or without",
            if number("restart_alone") == 1 {
                "1 answer is".into()
            } else {
                format!("{} answers are", number("restart_alone"))
            }
        ));
    }
    if let Some(left) = r["until_reboot"].as_str() {
        notes.push(format!("until the machine itself starts again, the old code is still run by {left}"));
    }
    if verdict == "put in" {
        notes.push("this is about answers: what shows in none of them is not seen here".into());
    }
    if !notes.is_empty() {
        out.push(String::new());
        out.extend(notes.into_iter().map(|n| format!("  note  {n}")));
    }
    let runs: Vec<String> = r["runs"].as_array().into_iter().flatten().map(Value::to_string).collect();
    if let Some(line) = r["put_in"].as_str() {
        out.push(format!("\nThey go in with:\n\n  {line}"));
    } else if !runs.is_empty() && verdict != "nothing" {
        out.push(format!("\nAll that was seen: uchron report {machine} --run {}", runs[0]));
    }
    out.join("\n")
}

/// The requests it began with, each on a line: when it came, what it asked for, and what it would have been told.
fn began(r: &Value, asked: &Value) -> Vec<String> {
    let of = |all: &Value, no: &Value| all.as_array().into_iter().flatten().find(|q| q["no"] == *no).cloned();
    let line = |no: &Value| {
        let (q, b) = (of(&asked["requests"], no).unwrap_or_default(), of(&r["became"], no).unwrap_or_default());
        let how = match b["status"][0] == b["status"][1] {
            true => format!("{} became {}", b["example"][0], b["example"][1]),
            false => format!("{} became {}", b["status"][0], b["status"][1]),
        };
        let when = q["at"].as_f64().map(shown).unwrap_or_default();
        let target: String = q["target"].as_str().unwrap_or("?").chars().take(72).collect();
        format!("  {no:>6}  {when}  {} {target}: {how}", q["method"].as_str().unwrap_or("?"))
    };
    r["roots"].as_array().into_iter().flatten().map(line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(restart: Option<&str>) -> Plan {
        Plan {
            ask: json!({"from": "pnt_1", "before": null, "accept": "none", "attack": "none", "swap": false,
                        "with": ["/u/nginx.deb", "/a/uchron-update.sh"]}),
            restart: restart.map(String::from),
            updates: vec!["nginx 7.18".into()],
            patch: "uchron patch shop".into(),
        }
    }

    fn group(requests: &[u64], status: (u16, u16)) -> Value {
        json!({"what": "GET /x", "count": requests.len(), "status": [status.0, status.1], "expected": false,
               "requests": requests, "example": ["a", "b"]})
    }

    /// What the gate says of a rehearsal in which these answers changed.
    fn report(groups: Vec<Value>) -> Value {
        json!({"run": 7, "fine": groups.is_empty(), "point": "pnt_1", "point_at": 1.0, "why": "changed",
               "patch": {"exit": 0, "said": "uchron-update: put in: nginx"}, "control": {"changed": 0},
               "candidate": {"replayed": 90, "unknown": 1, "unanswered": [12], "groups": groups}})
    }

    /// Runs an audit whose rehearsals end so, one after the other, and gives what was asked of each.
    async fn run(plan: &Plan, reports: Vec<Value>) -> (Value, Vec<Value>) {
        let (mut asked, mut reports) = (Vec::new(), reports.into_iter());
        let r = audit(plan, async |ask| {
            asked.push(ask);
            Ok(reports.next().expect("no further rehearsal is needed"))
        });
        let r = r.await.unwrap();
        assert!(reports.next().is_none(), "it came to {} too early", r["verdict"]);
        (r, asked)
    }

    #[tokio::test]
    async fn updates_that_change_no_answer_go_in_after_one_rehearsal() {
        let (r, asked) = run(&plan(None), vec![report(vec![])]).await;
        assert_eq!((&r["verdict"], exit(&r), asked.len()), (&json!("put in"), 0, 1));
        let line = r["put_in"].as_str().unwrap();
        assert!(line.starts_with("uchron patch shop --from now --with '/u/nginx.deb'"), "{line}");
        assert!(line.ends_with("--swap -- 'sh uchron-update.sh'"), "{line}");
        assert_eq!(asked[0]["swap"], false);
    }

    #[tokio::test]
    async fn what_all_of_it_follows_from_is_found_by_leaving_it_out() {
        let without = json!({"became": [{"no": 40, "status": [200, 403], "example": ["", ""]}]});
        let mut last = report(vec![]);
        last["attack"] = without;
        let reports = vec![report(vec![group(&[52, 60], (200, 200)), group(&[40], (200, 403))]), last];
        let (r, asked) = run(&plan(Some("svc restart")), reports).await;
        assert_eq!((&r["verdict"], &r["roots"], exit(&r)), (&json!("look"), &json!([40]), 3));
        assert_eq!((&r["changed"], &r["failed"]), (&json!(3), &json!(1)));
        assert_eq!(asked[1]["attack"], "40");
        assert_eq!(asked[0]["beside"], "UCHRON_RESTART='svc restart' sh uchron-update.sh again");
        let line = r["put_in"].as_str().unwrap();
        assert!(line.contains(" --from pnt_1 --attack 40 "), "it goes in from before that: {line}");
        let beside = r#" --beside 'UCHRON_RESTART='\''svc restart'\'' sh uchron-update.sh again' "#;
        assert!(line.contains(beside), "or what the restart changes would keep it out: {line}");
        assert!(line.ends_with(r#"--swap -- 'UCHRON_RESTART='\''svc restart'\'' sh uchron-update.sh'"#), "{line}");
    }

    #[tokio::test]
    async fn what_has_many_beginnings_is_a_page_that_changed_or_broke() {
        for (status, verdict) in [((200, 404), "breaks"), ((200, 200), "changes")] {
            let left = |from: u64| report(vec![group(&(from..50).collect::<Vec<_>>(), status)]);
            let (r, asked) = run(&plan(None), vec![left(40), left(41), left(42), left(43)]).await;
            assert_eq!((r["verdict"].as_str(), exit(&r)), (Some(verdict), 3));
            assert_eq!((&r["roots"], &r["put_in"]), (&json!([]), &Value::Null), "nobody is named for it");
            assert_eq!(
                asked.iter().map(|a| a["attack"].as_str().unwrap()).collect::<Vec<_>>(),
                ["none", "40", "40,41", "40,41,42"]
            );
        }
    }

    #[tokio::test]
    async fn services_that_were_started_again_are_so_in_an_unpatched_twin_as_well() {
        // What systemd had to do is known only after the first rehearsal.
        let mut first = report(vec![group(&[40], (200, 200))]);
        first["patch"]["said"] =
            json!("uchron-update: put in: nginx\nuchron-update: started again: nginx.service php.service \n");
        let mut second = report(vec![]);
        second["beside"] = json!({"as_well": [40]});
        let (r, asked) = run(&plan(None), vec![first, second]).await;
        assert_eq!((&r["verdict"], &r["restart_alone"]), (&json!("put in"), &json!(1)));
        assert_eq!(
            (&asked[0]["beside"], &asked[1]["beside"]),
            (&Value::Null, &json!("sh uchron-update.sh again nginx.service php.service"))
        );
        assert!(text("shop", &r, &Value::Null).contains("1 answer is other as soon as the services start again"));
    }

    #[tokio::test]
    async fn without_a_verdict_nothing_is_recommended() {
        let mut old = report(vec![]);
        old["fine"] = json!(false);
        old["patch"] =
            json!({"exit": 75, "said": "uchron-update: put in: nginx\nuchron-update: STILL OLD: nginx php-fpm8.3"});
        let mut fails = report(vec![]);
        fails["patch"] = json!({"exit": 1, "said": "uchron-update: the packages did not go in"});
        let mut lies = report(vec![]);
        lies["control"]["changed"] = json!(2);
        let mut empty = report(vec![]);
        empty["candidate"]["replayed"] = json!(1);
        let gone = json!({"error": "it gave way to somebody who wanted something else of this gate"});
        for (ends, word) in [
            (old, "nginx php-fpm8.3"),
            (fails, "did not go in"),
            (lies, "cannot be trusted"),
            (empty, "no request"),
            (gone, "gave way"),
        ] {
            let (r, _) = run(&plan(None), vec![ends]).await;
            assert_eq!((r["verdict"].as_str(), exit(&r), &r["put_in"]), (Some("not known"), 1, &Value::Null));
            let told = text("shop", &r, &Value::Null);
            assert!(told.contains("NOT KNOWN") && told.contains(word) && !told.contains("PUT THEM IN"), "{told}");
        }
        // And not when only a later rehearsal fails.
        let gone = json!({"error": "gave way"});
        let (r, _) = run(&plan(None), vec![report(vec![group(&[40], (200, 403))]), gone]).await;
        assert_eq!((r["verdict"].as_str(), &r["roots"]), (Some("not known"), &json!([])));
    }

    #[tokio::test]
    async fn a_report_claims_no_more_than_answers_show() {
        let root = json!([{"no": 40, "status": [200, 403], "example": ["", ""]}]);
        let mut last = report(vec![]);
        last["attack"] = json!({"became": root});
        let asked = json!({"requests": [{"no": 40, "at": 1.0, "method": "POST", "target": "/old/rename.php"}]});
        let all = [
            vec![report(vec![])],
            vec![report(vec![group(&[40, 41], (200, 403))]), last],
            (40..44).map(|from| report(vec![group(&(from..50).collect::<Vec<_>>(), (200, 404))])).collect(),
        ];
        for reports in all {
            let (r, _) = run(&plan(None), reports).await;
            let told = text("shop", &r, &asked);
            for word in ["safe", "prove", "nobody", "hacked", "secure"] {
                assert!(!told.to_lowercase().contains(word), "{word}: {told}");
            }
            assert!(told.contains("1 request never got an answer, so there is nothing to compare: 12"), "{told}");
            assert!(told.contains("tried on the 90 requests since"), "{told}");
            if r["verdict"] == "look" {
                assert!(told.contains("POST /old/rename.php: 200 became 403"), "{told}");
            }
        }
    }

    #[test]
    fn an_audit_starts_a_day_back_or_as_far_as_there_are_points_of_this_machine() {
        let point = |id: &str, at: f64, here: bool| json!({"point": id, "at": at, "here": here});
        let day = 86_400.0;
        let of = |all: Vec<Value>| start(&json!({"points": all}), 10.0 * day).map_err(|e| e.to_string());
        let (old, week, night, hour) = (
            point("other", day, false),
            point("week", 3.0 * day, true),
            point("night", 8.9 * day, true),
            point("hour", 9.9 * day, true),
        );
        assert_eq!(of(vec![old.clone(), week, night, hour.clone()]).unwrap(), "night");
        assert_eq!(of(vec![old.clone(), hour]).unwrap(), "hour", "a machine that was swapped in an hour ago");
        assert!(of(vec![old]).unwrap_err().contains("no point"));
    }

    #[test]
    fn packages_are_read_from_the_names_of_the_files() {
        let dir = std::env::temp_dir().join(format!("uchron-updates-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(packages(&dir).unwrap_err().to_string().contains("no .deb"));
        for name in ["libc6_2.39-1_arm64.deb", "git_1%3a2.43.0-1_arm64.deb", "updates.json"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        let (files, names) = packages(&dir).unwrap();
        assert_eq!((files.len(), names), (2, vec!["git 1:2.43.0-1".to_string(), "libc6 2.39-1".to_string()]));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
