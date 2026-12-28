//! What an agent is hired by. Whoever owns the server writes down which agent may work here, until when, how much it may
//! ask, and to which model the server's data goes for that. The gate reads this each time before it starts one, so an
//! agent whose time is over, or that is not the one that was hired, is not started by anybody.
//!
//! No key stands in it, only where the file with the key is. It holds for one gate, and only its owner can read it.

use crate::{Res, points::shown, relay::ANSWER, updates::sha256};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

const PAPER: &str = "hired.json";
/// One line for each time that a hired agent asked its model. It is written before the model is asked. Each paper has its own:
/// an agent that was dismissed a moment ago may still ask, and that is not on the account of the next one.
const ASKED: &str = "hired-asks";

fn tally(dir: &Path, paper: &Value) -> PathBuf {
    dir.join(format!("{ASKED}-{:.0}", paper["since"].as_f64().unwrap_or(0.0) * 1e3))
}

/// Whether an image is named by what is in it. A name alone is whatever its owner puts there tomorrow.
fn pinned(image: &str) -> bool {
    let hex = |sum: &str| sum.len() == 64 && sum.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    image.split_once("@sha256:").is_some_and(|(name, sum)| !name.is_empty() && hex(sum))
}

/// Hires an agent for this gate: from now on the last one is hired no more. `paper` names what it is made of and may do.
pub fn hire(dir: &Path, mut paper: Value, now: f64) -> Res<Value> {
    let image = paper["image"].as_str().unwrap_or("");
    if !pinned(image) {
        return Err(format!(
            "{image:?} is a name, and tomorrow something else may stand behind it. Say NAME@sha256:…, as the registry shows it"
        )
        .into());
    }
    if paper["until"].as_f64().is_none_or(|until| until <= now) {
        return Err("an agent is hired until a time still to come".into());
    }
    let files: Vec<PathBuf> =
        paper["with"].as_array().into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from).collect();
    let sums = files.iter().map(|file| sha256(file)).collect::<Res<Vec<_>>>()?;
    (paper["sums"], paper["since"]) = (json!(sums), json!(now));
    dismiss(dir)?;
    let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(dir.join(PAPER))?;
    file.write_all(&serde_json::to_vec_pretty(&paper)?)?;
    Ok(paper)
}

/// The agent that is hired, whether its time is over or not.
pub fn read(dir: &Path) -> Res<Option<Value>> {
    match fs::read(dir.join(PAPER)) {
        Ok(text) => Ok(Some(serde_json::from_slice(&text)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// How often it asked its model so far.
pub fn asked(dir: &Path) -> u64 {
    let Ok(Some(paper)) = read(dir) else { return 0 };
    fs::read(tally(dir, &paper)).map_or(0, |text| text.iter().filter(|b| **b == b'\n').count() as u64)
}

/// Tells whether somebody was hired. What they found stays where it is.
pub fn dismiss(dir: &Path) -> Res<bool> {
    let tally = read(dir).ok().flatten().map(|paper| tally(dir, &paper));
    let gone = |file: &Path| match fs::remove_file(file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        done => Ok(done.is_ok()),
    };
    // First the paper: without it nobody is started, whatever becomes of the rest.
    let hired = gone(&dir.join(PAPER))?;
    tally.map_or(Ok(false), |tally| gone(&tally))?;
    Ok(hired)
}

/// What a gate has to know to start the hired agent, or why it does not.
pub fn plan(dir: &Path, gate: &str, now: f64) -> Res<Value> {
    let mut paper = read(dir)?.ok_or("no agent is hired here: uchron hire does that")?;
    let (until, named) = (paper["until"].as_f64().unwrap_or(0.0), paper["gate"].as_str().unwrap_or("?"));
    if named != gate {
        return Err(format!("the agent is hired for {named}, and this is {gate}").into());
    }
    if until <= now {
        return Err(format!("the agent was hired until {}, and its time is over", shown(until)).into());
    }
    if !pinned(paper["image"].as_str().unwrap_or("")) {
        return Err("the paper names no image by what is in it".into());
    }
    let texts =
        |v: &Value| v.as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect::<Vec<_>>();
    let (files, sums) = (texts(&paper["with"]), texts(&paper["sums"]));
    if files.len() != sums.len() {
        return Err("the paper does not tell what is in every file".into());
    }
    for (file, sum) in files.iter().zip(&sums) {
        if sha256(Path::new(file)).map_err(|e| format!("{file}: {e}"))? != *sum {
            return Err(format!(
                "{file} is not what it was when the agent was hired: hire it again to say that this is meant"
            )
            .into());
        }
    }
    paper["asks"] = json!(paper["asks"].as_u64().unwrap_or(0).saturating_sub(asked(dir)));
    paper["tally"] = json!(tally(dir, &paper));
    Ok(paper)
}

/// The paper as a person reads it.
pub fn text(paper: &Value, asked: u64, now: f64) -> String {
    let number = |k: &str| paper[k].as_u64().unwrap_or(0);
    let (until, over) =
        (paper["until"].as_f64().unwrap_or(0.0), paper["until"].as_f64().is_none_or(|until| until <= now));
    let mut out = format!(
        "{} is hired for {} until {}{}\n  it runs: {}\n",
        paper["image"].as_str().unwrap_or("?"),
        paper["gate"].as_str().unwrap_or("?"),
        shown(until),
        if over { ", and its time is over: it is not started any more" } else { "" },
        paper["agent"].as_str().unwrap_or("?"),
    );
    for file in paper["with"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        out.push_str(&format!("  beside it: {file}\n"));
    }
    match paper["model"].as_str() {
        Some(at) => {
            let host = at.split("://").nth(1).and_then(|rest| rest.split('/').next()).unwrap_or(at);
            let longest = paper["longest"].as_u64().unwrap_or(ANSWER);
            out.push_str(&format!(
                "  WHO READS YOUR DATA: whoever runs {host}. What the agent looks at goes there, but for secrets that came \
                 through the gate\n  asks: {asked} of {} are gone, of at most {longest} tokens in each answer\n",
                number("asks")
            ));
        }
        None => out.push_str("  it has no model to ask, and no way to anybody\n"),
    }
    out.push_str(&format!("  in one go it may look {} times and try {} patches", number("looks"), number("tries")));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("uchron-lease-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn paper(dir: &Dir) -> Value {
        let file = dir.0.join("agent.py");
        fs::write(&file, "print(1)").unwrap();
        json!({"gate": "shop", "image": format!("x/agent@sha256:{}", "a1".repeat(32)), "agent": "python3 agent.py",
               "with": [file], "model": "https://model.example/v1/messages", "key": "/k", "asks": 3, "looks": 4, "tries": 2,
               "until": 200.0})
    }

    fn why(plan: Res<Value>) -> String {
        plan.map(|plan| panic!("{plan}")).map_err(|e| e.to_string()).unwrap_err()
    }

    #[test]
    fn an_agent_is_started_only_where_and_as_long_as_it_is_hired() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Dir::new("when");
        assert!(why(plan(&dir.0, "shop", 100.0)).contains("no agent is hired"));
        hire(&dir.0, paper(&dir), 100.0).unwrap();
        assert_eq!(fs::metadata(dir.0.join(PAPER)).unwrap().permissions().mode() & 0o777, 0o600);
        let good = plan(&dir.0, "shop", 199.0).unwrap();
        assert_eq!((&good["asks"], &good["agent"]), (&json!(3), &json!("python3 agent.py")));
        assert!(why(plan(&dir.0, "shop", 200.0)).contains("its time is over"));
        assert!(why(plan(&dir.0, "another", 100.0)).contains("hired for shop"));
        assert!(dismiss(&dir.0).unwrap() && !dismiss(&dir.0).unwrap());
        assert!(why(plan(&dir.0, "shop", 100.0)).contains("no agent is hired"));
    }

    #[test]
    fn another_agent_than_the_one_that_was_hired_is_not_started() {
        let dir = Dir::new("which");
        for image in
            ["x/agent", "x/agent:latest", "x/agent@sha256:a1", "@sha256:", &format!("x@sha256:{}", "A1".repeat(32))]
        {
            let named =
                paper(&dir).as_object().unwrap().clone().into_iter().chain([("image".into(), json!(image))]).collect();
            assert!(hire(&dir.0, Value::Object(named), 100.0).is_err(), "{image}");
        }
        hire(&dir.0, paper(&dir), 100.0).unwrap();
        fs::write(dir.0.join("agent.py"), "print(2)").unwrap();
        assert!(why(plan(&dir.0, "shop", 100.0)).contains("is not what it was"));
        fs::write(dir.0.join("agent.py"), "print(1)").unwrap();
        assert!(plan(&dir.0, "shop", 100.0).is_ok());
        // Whoever changes the paper by hand has to change it to something that holds.
        let mut changed = read(&dir.0).unwrap().unwrap();
        changed["image"] = json!("x/agent:latest");
        fs::write(dir.0.join(PAPER), changed.to_string()).unwrap();
        assert!(plan(&dir.0, "shop", 100.0).is_err());
    }

    #[test]
    fn what_it_asked_counts_for_all_of_its_time_and_a_new_one_begins_anew() {
        let dir = Dir::new("asks");
        assert!(hire(&dir.0, paper(&dir), 200.0).is_err(), "until now is no time at all");
        hire(&dir.0, paper(&dir), 100.0).unwrap();
        let paper_of = |at: f64| tally(&dir.0, &json!({"since": at}));
        fs::write(paper_of(100.0), "a\nb\n").unwrap();
        assert_eq!(plan(&dir.0, "shop", 100.0).unwrap()["asks"], 1);
        fs::write(paper_of(100.0), "a\nb\nc\nd\n").unwrap();
        assert_eq!(plan(&dir.0, "shop", 100.0).unwrap()["asks"], 0);
        let told = text(&read(&dir.0).unwrap().unwrap(), asked(&dir.0), 100.0);
        assert!(told.contains("whoever runs model.example.") && told.contains("4 of 3 are gone"), "{told}");
        assert!(text(&read(&dir.0).unwrap().unwrap(), 0, 300.0).contains("its time is over"));
        hire(&dir.0, paper(&dir), 101.0).unwrap();
        // The one before asks once more, for it was only just told that it is dismissed.
        fs::write(paper_of(100.0), "a\n").unwrap();
        assert_eq!((asked(&dir.0), plan(&dir.0, "shop", 101.0).unwrap()["asks"].clone()), (0, json!(3)));
    }
}
