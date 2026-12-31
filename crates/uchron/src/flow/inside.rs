//! What no answer shows. A program that an intruder left behind, or a file that a cron job wrote, is in no journal: it is
//! in the machines. The same questions are asked inside of every twin, and of the machine that answers visitors, and what
//! they say is held against each other. This only tells. No patch is refused for it, and nobody waits for it.

use super::{Birth, Flow, PATCH_FOLDER, PatchAsk, Say, Unpatched, say};
use crate::{twin::Twin, virt};
use futures_util::future::join_all;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::OnceLock,
    time::Duration,
};

const QUESTIONS: &str = include_str!("inside.sh");
/// How long a look inside may take. The machine that answers visitors is asked with the lowest priority.
const LOOK: Duration = Duration::from_secs(20);
/// How many of a kind a report names.
const NAMED: usize = 12;
/// A run of so many letters and digits is taken for a token: the name of a session's file is the key to it.
const TOKEN: usize = 16;
/// How much of a path or of a program's name is told.
const WIDE: usize = 160;

type Look = Result<Inside, String>;

/// What was seen on the way of one flow.
#[derive(Default)]
pub(super) struct Seen {
    /// Set when nobody looks: an audit rehearses many times over, is about the answers, and swaps nothing.
    pub(super) spared: OnceLock<()>,
    /// The machine that answers visitors, one look for each of those that belong together.
    live: OnceLock<Vec<Look>>,
    pub(super) told: OnceLock<Value>,
}

/// What was found inside one machine.
#[derive(Default, Clone, Debug, PartialEq)]
struct Inside {
    /// The files that changed since the point, and what each of them is: its mode, its owner, its size, and its hash.
    files: BTreeMap<String, String>,
    /// The folders in which something changed.
    folders: BTreeSet<String>,
    programs: BTreeSet<String>,
    ports: BTreeSet<u16>,
    /// Files whose name breaks a line. Nobody needs one, but for hiding.
    hidden: usize,
    /// Its files are told by a time that whoever writes them can set.
    by_mtime: bool,
}

impl Inside {
    /// Reads what the questions gave. Whoever is root in there may have written any of it.
    fn read(said: &str) -> Look {
        let mut found = Inside::default();
        let (mut part, mut hashes) = ("", Vec::new());
        for line in said.lines() {
            if let Some(next) = line.strip_prefix("== ") {
                part = match next {
                    "by mtime" => {
                        found.by_mtime = true;
                        continue;
                    }
                    "files" | "programs" | "ports" | "end" => next,
                    _ => return Err("it answers in a way that is not uchron's".into()),
                };
                continue;
            }
            match part {
                "files" => match line.split_once(' ') {
                    Some(("d", folder)) => drop(found.folders.insert(folder.to_string())),
                    Some(("f", rest)) => {
                        let (is, path) = rest.split_once(' ').unwrap_or_default();
                        found.files.insert(path.to_string(), is.to_string());
                    }
                    Some(_) => hashes.push(line),
                    None => found.hidden += usize::from(line == "!"),
                },
                "programs" => match line.strip_prefix("p ") {
                    Some(program) => drop(found.programs.insert(program.trim_end().to_string())),
                    None => return Err("it answers in a way that is not uchron's".into()),
                },
                "ports" => found.ports.extend(u16::from_str_radix(line, 16)),
                _ => {}
            }
        }
        for line in hashes {
            // A path with a backslash in it is told in a way of its own.
            let (hash, path) = line.trim_start_matches('\\').split_once("  ").unwrap_or_default();
            let path = if line.starts_with('\\') { path.replace("\\\\", "\\") } else { path.to_string() };
            if let Some(is) = found.files.get_mut(&path) {
                *is = format!("{is} {hash}");
            }
        }
        if part == "end" { Ok(found) } else { Err("it stopped in the middle of its answer".into()) }
    }

    /// The files that this machine has and the other has not, each with the folder it stands in that changed in both.
    fn alone<'a>(&'a self, other: &Inside) -> Vec<(&'a str, Option<&'a str>)> {
        let shared = |folder: &str| self.folders.contains(folder) && other.folders.contains(folder);
        let home = |path: &'a str| above(path).find(|folder| shared(folder));
        self.files
            .keys()
            .filter(|path| !other.files.contains_key(*path))
            .map(|path| (path.as_str(), home(path)))
            .collect()
    }
}

/// Every folder that a path is in, the innermost first.
fn above(path: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(path), |path| path.rfind('/').filter(|at| *at > 0).map(|at| &path[..at])).skip(1)
}

/// The files that one machine has and the other has not. Where both have such files in one folder, their names are drawn
/// by lot, as those of sessions are, and tell nothing: how many of them there are.
fn only_in<'a>(one: &'a Inside, other: &'a Inside) -> (Vec<&'a str>, usize) {
    let theirs: BTreeSet<&str> = other.alone(one).into_iter().filter_map(|(_, home)| home).collect();
    let (drawn, real): (Vec<_>, Vec<_>) =
        one.alone(other).into_iter().partition(|(_, home)| home.is_some_and(|home| theirs.contains(home)));
    (real.into_iter().map(|(path, _)| path).collect(), drawn.len())
}

/// What the intruder did and the patched twin still has: it is where the attack came, patched or not, and it is not where
/// the attack never came.
fn still_there(attacked: &Inside, patched: &Inside, spared: &Inside) -> Vec<Value> {
    let mut all = Vec::new();
    let mut add = |what: &str, place: String, how: &str| all.push(json!({"what": what, "where": place, "how": how}));
    for (path, is) in &attacked.files {
        match (patched.files.get(path), spared.files.get(path)) {
            (Some(_), None) => add("file", path.clone(), "new"),
            (Some(p), Some(s)) if p == is && s != is => add("file", path.clone(), "changed"),
            _ => {}
        }
    }
    // Under another name each time, and nothing of the kind without the attack.
    let homes = |one: &Inside, other: &Inside| -> BTreeSet<String> {
        one.alone(other).into_iter().filter_map(|(_, home)| home.map(str::to_string)).collect()
    };
    let (theirs, natural) = (homes(patched, attacked), homes(spared, attacked));
    for home in homes(attacked, patched).intersection(&theirs).filter(|home| !natural.contains(*home)) {
        add("files in", home.clone(), "new, under another name each time");
    }
    // By what it is, and not only by how it was started: that may be another word in every twin.
    let same = attacked.programs.intersection(&patched.programs).filter(|p| !spared.programs.contains(*p));
    let names = |of: &Inside| -> BTreeSet<String> { of.programs.iter().map(|p| called(p)).collect() };
    let (theirs, natural) = (names(patched), names(spared));
    let kind = names(attacked).into_iter().filter(|name| theirs.contains(name) && !natural.contains(name));
    for program in same.map(|p| called(p)).chain(kind).collect::<BTreeSet<String>>() {
        add("program", program, "runs");
    }
    for port in attacked.ports.intersection(&patched.ports).filter(|p| !spared.ports.contains(p)) {
        add("port", port.to_string(), "open");
    }
    let hidden = attacked.hidden.min(patched.hidden);
    if hidden > spared.hidden {
        add("files", format!("{} with a name that breaks a line", hidden - spared.hidden), "new");
    }
    all
}

/// How many files the attack made or changed, and the patched twin has as if it had never come.
fn undone(attacked: &Inside, patched: &Inside, spared: &Inside) -> usize {
    let new = only_in(attacked, spared).0;
    let gone = new.iter().filter(|path| !patched.files.contains_key(**path)).count();
    let healed = |(path, is): &(&String, &String)| {
        let (p, s) = (patched.files.get(*path), spared.files.get(*path));
        p.is_some() && p == s && p != Some(*is)
    };
    gone + attacked.files.iter().filter(healed).count()
}

/// The files that the patch made or changed.
fn by_the_patch(unpatched: &Inside, patched: &Inside, spared: Option<&Inside>) -> Vec<String> {
    let new =
        only_in(patched, unpatched).0.into_iter().filter(|path| !spared.is_some_and(|s| s.files.contains_key(*path)));
    let changed = patched.files.iter().filter(|(path, is)| {
        // Only two that agree tell a change from what is another every time, such as a log.
        let (u, s) = (unpatched.files.get(*path), spared.and_then(|s| s.files.get(*path)));
        u.is_some() && u == s && u != Some(*is)
    });
    let all = new.map(str::to_string).chain(changed.map(|(path, _)| path.clone()));
    all.filter(|path| !passing(path)).collect()
}

/// What is gone with the next start anyway. An intruder may keep something there, but nobody misses the rest.
fn passing(path: &str) -> bool {
    path.starts_with("/run/")
}

/// The files that are the same in both looks: what somebody was only just writing is not.
fn settled(first: &Look, then: &Look) -> Look {
    let (first, then) = (first.as_ref().map_err(String::clone)?, then.as_ref().map_err(String::clone)?);
    let same = |(path, is): &(&String, &String)| then.files.get(*path) == Some(*is) && !passing(path);
    let files = first.files.iter().filter(same).map(|(path, is)| (path.clone(), is.clone())).collect();
    Ok(Inside { files, ..first.clone() })
}

/// How a program is called: which file it is, and what it was told first when that is one, too. The rest may hold a password.
fn called(program: &str) -> String {
    let (first, told) = program.split_once('\t').unwrap_or((program, ""));
    let mut words = told.split_whitespace().skip(1);
    match words.find(|word| !word.starts_with('-')).filter(|word| word.contains('/') && !word.contains(['=', '@', ':']))
    {
        Some(file) => format!("{first} {file}"),
        None => first.to_string(),
    }
}

/// The text without what is written like `7d3f9a1c-55e0-4b2f-8a10-0123456789ab`.
fn without_ids(text: &str) -> String {
    let is_id = |some: &[u8]| {
        some.iter()
            .enumerate()
            .all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { *b == b'-' } else { b.is_ascii_hexdigit() })
    };
    let (mut out, mut rest) = (String::new(), text);
    while let Some(at) = rest.as_bytes().windows(36).position(is_id) {
        out += &format!("{}…", &rest[..at]);
        rest = &rest[at + 36..];
    }
    out + rest
}

/// A path as a report may tell it: what may be a token in it is left out.
fn told(path: &str) -> String {
    let mut out = String::new();
    for word in without_ids(path).split_inclusive(|c: char| !c.is_ascii_alphanumeric()) {
        let run = word.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
        let token = run.len() >= TOKEN && run.bytes().any(|b| b.is_ascii_digit());
        out.push_str(if token { "…" } else { run });
        out.push_str(&word[run.len()..]);
    }
    match out.chars().count() > WIDE {
        true => out.chars().take(WIDE - 1).chain(['…']).collect(),
        false => out,
    }
}

/// What looks into one set of machines tell together. `spared` is the twin that the attack never reached, if any.
fn compared(live: Option<&Look>, unpatched: &Look, patched: &Look, spared: Option<&Look>) -> Value {
    let mut unseen: Vec<String> = Vec::new();
    let mut open = |who: &str, look: Option<&Look>| -> Option<Inside> {
        match look? {
            Ok(inside) => {
                if inside.by_mtime {
                    unseen.push(format!(
                        "{who}: its `find` goes by a time that an intruder can set, so some may be missing"
                    ));
                }
                Some(inside.clone())
            }
            Err(why) => {
                unseen.push(format!("{who}: {why}"));
                None
            }
        }
    };
    let live = open("the machine that answers", live);
    let unpatched = open("the unpatched twin", Some(unpatched));
    let patched = open("the patched twin", Some(patched));
    let without = open("the twin without the attack", spared);
    let mut out = json!({});
    if let (Some(u), Some(p)) = (&unpatched, &patched) {
        out["by_the_patch"] = json!(by_the_patch(u, p, without.as_ref()));
        if let Some(w) = &without {
            (out["still_there"], out["undone"]) = (json!(still_there(u, p, w)), json!(undone(u, p, w)));
        }
    }
    if let (Some(l), Some(u)) = (&live, &unpatched) {
        let (lost, drawn) = only_in(l, u);
        (out["lost"], out["drawn"]) = (json!(lost), json!(drawn));
    }
    out["unseen"] = json!(unseen);
    out
}

/// The parts of a report as they are kept: with the machine's name where there are several, few of each kind, and no token.
fn kept(each: Vec<(Option<String>, Value)>) -> Value {
    let mut out = json!({"unseen": []});
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for (machine, part) in each {
        for kind in ["still_there", "by_the_patch", "lost", "unseen"] {
            let Some(found) = part[kind].as_array() else { continue };
            let list = out[kind].as_array().cloned().unwrap_or_default();
            let at = |place: &str| match &machine {
                Some(machine) => format!("{machine}: {}", told(place)),
                None => told(place),
            };
            let new = found.iter().map(|one| match one.as_str() {
                Some(place) => json!(at(place)),
                None => {
                    json!({"what": one["what"], "where": at(one["where"].as_str().unwrap_or("?")), "how": one["how"]})
                }
            });
            *counts.entry(kind).or_default() += found.len();
            out[kind] = list.into_iter().chain(new).take(NAMED).collect();
        }
        if let Some(n) = part["undone"].as_u64() {
            out["undone"] = json!(out["undone"].as_u64().unwrap_or(0) + n);
        }
    }
    out["found"] = json!(counts);
    out
}

impl Flow {
    /// Asks inside each of the machines behind this id.
    async fn look(&self, machines: &str, since: f64) -> Vec<Look> {
        let command = format!("exec nice -n 19 timeout {} sh -s {} {PATCH_FOLDER}", LOOK.as_secs(), since as u64);
        join_all(virt::each(machines).map(|machine| {
            let command = command.clone();
            async move {
                let asked = self.virt.tell(machine, &command, "/", &[], QUESTIONS.as_bytes());
                match tokio::time::timeout(LOOK + Duration::from_secs(5), asked).await {
                    Ok(Ok((Some(0), said, _))) => Inside::read(&said),
                    Ok(Ok((Some(124 | 143), ..))) | Err(_) => Err(format!("it took more than {} s", LOOK.as_secs())),
                    Ok(Ok((_, said, complains))) => {
                        let why = said.lines().chain(complains.lines()).find(|l| !l.starts_with("== "));
                        Err(told(why.unwrap_or("it gave no answer")))
                    }
                    Ok(Err(e)) => Err(told(&e.to_string())),
                }
            }
        }))
        .await
    }

    /// Looks into the machine that answers visitors. Every request that it has answered until then is replayed into the
    /// twins before those are looked into, so what a visitor did is there as well.
    pub(super) async fn look_at_the_live_one(&self, birth: &Birth) {
        if birth.seen.spared.get().is_some() {
            return;
        }
        let _ = birth.seen.live.set(self.look(&birth.up.id, birth.at).await);
    }

    /// Looks into the twins, once they have replayed what they are judged by.
    pub(super) async fn look_inside(
        &self,
        ask: &PatchAsk,
        birth: &Birth,
        unpatched: &Unpatched,
        candidate: &Twin,
        to: &Say,
    ) {
        if birth.seen.spared.get().is_some() {
            return;
        }
        let spared = async {
            match unpatched.without.as_ref().filter(|_| !ask.attack.is_empty()) {
                Some(twin) => Some(self.look(&twin.id, birth.at).await),
                None => None,
            }
        };
        // The machine that answers is asked once more: what somebody was only just writing is not there twice.
        let (control, patched, spared, again) = tokio::join!(
            self.look(&unpatched.control.id, birth.at),
            self.look(&candidate.id, birth.at),
            spared,
            self.look(&birth.up.id, birth.at)
        );
        let live = birth.seen.live.get().map(|first| first.iter().zip(&again).map(|(a, b)| settled(a, b)).collect());
        let live: Option<Vec<Look>> = live;
        let names = self.virt.called(&birth.up.name);
        let each = control.iter().zip(&patched).enumerate().map(|(i, (control, patched))| {
            let machine = names.get(i).filter(|_| names.len() > 1).cloned();
            let live = live.as_ref().and_then(|all| all.get(i));
            (machine, compared(live, control, patched, spared.as_ref().and_then(|all| all.get(i))))
        });
        let told = kept(each.collect());
        lines(&told).into_iter().for_each(|line| say(to, line));
        let _ = birth.seen.told.set(told);
    }
}

/// What a report says of a look inside, in words.
pub fn lines(inside: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let many = |kind: &str| inside["found"][kind].as_u64().unwrap_or(0) as usize;
    let list = |kind: &str| {
        let one = |v: &Value| match v.as_str() {
            Some(place) => place.to_string(),
            None => {
                let word = |k: &str| v[k].as_str().unwrap_or("?").to_string();
                format!("{} {} ({})", word("what"), word("where"), word("how"))
            }
        };
        let named: Vec<String> = inside[kind].as_array().into_iter().flatten().map(one).collect();
        let rest = many(kind).saturating_sub(named.len());
        format!("{}{}", named.join(", "), if rest > 0 { format!(", and {rest} more") } else { String::new() })
    };
    if many("still_there") > 0 {
        out.push(format!(
            "what the attack left is still in the patched twin, though no answer needs to show it: {}. Look at it before \
             you trust this patch",
            list("still_there")
        ));
    } else if inside["still_there"].is_array() {
        let undone = match inside["undone"].as_u64().unwrap_or(0) {
            0 => String::new(),
            1 => ", and 1 file that the attack made or changed is as if it had never come".into(),
            n => format!(", and {n} files that the attack made or changed are as if it had never come"),
        };
        out.push(format!(
            "nothing that the attack left was found in the patched twin's files, programs and ports{undone}"
        ));
    }
    if many("by_the_patch") > 0 {
        out.push(format!("the patch made or changed {}", list("by_the_patch")));
    }
    if many("lost") > 0 {
        out.push(format!(
            "since the point, somebody who did not come through the gate wrote {}. A swap leaves that behind on the old \
             machine",
            list("lost")
        ));
    }
    if many("unseen") > 0 {
        out.push(format!("could not look inside {}", list("unseen")));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A machine with these files, each `path=content`, and every folder above them changed.
    fn machine(files: &[&str]) -> Inside {
        let mut found = Inside {
            programs: ["/usr/sbin/nginx\tnginx: master".into()].into(),
            ports: [80].into(),
            ..Default::default()
        };
        for file in files {
            let (path, is) = file.split_once('=').unwrap();
            found.files.insert(path.into(), is.into());
            found.folders.extend(above(path).map(str::to_string));
        }
        found
    }

    fn places(all: &[Value]) -> Vec<&str> {
        all.iter().map(|v| v["where"].as_str().unwrap()).collect()
    }

    #[test]
    fn what_the_attack_left_is_found_although_the_patch_says_no() {
        let attacked = machine(&["/var/log/a=1", "/srv/.hidden/door=x", "/srv/index=evil"]);
        let patched = machine(&["/var/log/a=2", "/srv/.hidden/door=x", "/srv/index=evil", "/srv/fix=y"]);
        let spared = machine(&["/var/log/a=3", "/srv/index=good"]);
        assert_eq!(places(&still_there(&attacked, &patched, &spared)), ["/srv/.hidden/door", "/srv/index"]);
        assert_eq!(by_the_patch(&attacked, &patched, Some(&spared)), ["/srv/fix"]);
        assert_eq!(undone(&attacked, &patched, &spared), 0);
    }

    #[test]
    fn a_patch_that_undoes_the_attack_is_blamed_for_nothing() {
        let attacked = machine(&["/var/log/a=1", "/srv/door=x", "/srv/index=evil"]);
        let patched = machine(&["/var/log/a=2", "/srv/index=good"]);
        let spared = machine(&["/var/log/a=3", "/srv/index=good"]);
        assert_eq!(still_there(&attacked, &patched, &spared), Vec::<Value>::new());
        assert_eq!(undone(&attacked, &patched, &spared), 2);
        assert!(by_the_patch(&attacked, &patched, Some(&spared)).is_empty());
    }

    #[test]
    fn names_drawn_by_lot_tell_nothing_unless_only_the_attack_draws_them() {
        let (a, b, c) = (machine(&["/tmp/s/1=x"]), machine(&["/tmp/s/2=x"]), machine(&["/tmp/s/3=x"]));
        assert!(still_there(&a, &b, &c).is_empty(), "everybody has a session there");
        assert_eq!(only_in(&a, &b), (vec![], 1));
        let found = still_there(&a, &b, &machine(&["/var/log/a=1"]));
        assert_eq!(places(&found), ["/tmp/s"]);
        assert_eq!(found[0]["how"], "new, under another name each time");
    }

    #[test]
    fn a_program_and_a_port_of_the_intruder_are_told_without_what_they_were_given() {
        let mut attacked = machine(&[]);
        attacked.programs.insert("/usr/bin/python3.12\tpython3 -u /tmp/miner.py --password=hunter2".into());
        attacked.ports.insert(4444);
        let found = still_there(&attacked, &attacked.clone(), &machine(&[]));
        assert_eq!(places(&found), ["/usr/bin/python3.12 /tmp/miner.py", "4444"]);
        assert_eq!(called("/usr/sbin/mysqld\tmysqld --user=root pass=word"), "/usr/sbin/mysqld");
        // It calls itself something else in every twin, or nothing at all.
        let with = |said: &str| {
            let mut one = machine(&[]);
            one.programs.insert(format!("/tmp/.x\t{said}"));
            one
        };
        assert_eq!(places(&still_there(&with("a 17"), &with("b 4"), &machine(&[]))), ["/tmp/.x"]);
        assert_eq!(places(&still_there(&with(""), &with(""), &machine(&[]))), ["/tmp/.x"]);
        assert!(still_there(&with("a 17"), &with("b 4"), &with("c 5")).is_empty());
    }

    #[test]
    fn what_somebody_is_only_just_writing_is_not_told_to_be_lost_and_neither_is_what_passes() {
        let first = machine(&["/srv/half=1", "/srv/done=x", "/tmp/upload=1", "/run/some.pid=1"]);
        let then = machine(&["/srv/half=2", "/srv/done=x", "/run/some.pid=1"]);
        let live = settled(&Ok(first), &Ok(then));
        assert_eq!(live.as_ref().unwrap().files.keys().collect::<Vec<_>>(), ["/srv/done"]);
        assert!(settled(&live, &Err("gone".into())).is_err());
        let (a, p, s) = (machine(&["/run/lock/x=1"]), machine(&["/run/lock/x=1", "/run/y.pid=2"]), machine(&[]));
        assert_eq!(places(&still_there(&a, &p, &s)), ["/run/lock/x"], "but an intruder may keep something there");
        assert!(by_the_patch(&a, &p, Some(&s)).is_empty());
    }

    #[test]
    fn what_nobody_sent_through_the_gate_is_told_to_be_lost() {
        let live = machine(&["/var/log/a=1", "/root/notes=x", "/tmp/s/1=x"]);
        let twin = machine(&["/var/log/a=2", "/tmp/s/2=x"]);
        let found = compared(Some(&Ok(live)), &Ok(twin.clone()), &Ok(twin), None);
        assert_eq!((&found["lost"], &found["drawn"]), (&json!(["/root/notes"]), &json!(1)));
        assert!(found["still_there"].is_null(), "without an attack nobody can say what it left");
        let told = lines(&kept(vec![(None, found)]));
        assert!(told.len() == 1 && told[0].contains("/root/notes") && told[0].contains("old machine"), "{told:?}");
    }

    #[test]
    fn a_machine_that_cannot_be_looked_into_is_named_and_never_taken_for_clean() {
        let found = compared(None, &Ok(machine(&[])), &Err("it has no find".into()), Some(&Ok(machine(&[]))));
        assert!(found["still_there"].is_null());
        let told = lines(&kept(vec![(Some("db".into()), found)]));
        assert_eq!(told, ["could not look inside db: the patched twin: it has no find"]);
    }

    #[test]
    fn an_answer_is_read_and_one_that_breaks_off_is_not() {
        let said = "== files\nabc  /srv/a b\nd /srv\nf 644:0:0:3 /srv/a b\nf 777:0:0:1 /srv/l\nf 644:0:0:1 /srv/x\\y\n\
                    \\def  /srv/x\\\\y\n!\n== programs\np /bin/sh\tsh -c x  \n== ports\n0050\n1F90\n";
        assert!(Inside::read(said).is_err());
        let found = Inside::read(&format!("{said}== end\n")).unwrap();
        assert_eq!(found.files["/srv/a b"], "644:0:0:3 abc");
        assert_eq!(found.files["/srv/x\\y"], "644:0:0:1 def");
        assert_eq!((found.files.len(), found.hidden, found.ports), (3, 1, [80, 8080].into()));
        assert_eq!(found.programs, ["/bin/sh\tsh -c x".to_string()].into());
        assert!(Inside::read("== nonsense\n== end\n").is_err());
        assert!(Inside::read("== programs\nhalf of one\n== end\n").is_err(), "that is no line of ours");
        let weak = Inside::read("== by mtime\n== files\n== end\n");
        let told = compared(None, &weak, &Ok(machine(&[])), None);
        assert!(told["unseen"][0].as_str().unwrap().contains("an intruder can set"));
    }

    /// The questions themselves, but for the walk through the disk, about a program that hides behind another name.
    #[test]
    #[cfg(target_os = "linux")]
    fn a_program_is_found_by_the_file_it_runs_whatever_it_calls_itself() {
        use std::{os::unix::process::CommandExt, process::Command};
        let hidden = std::env::temp_dir().join(format!(".uchron inside {}", std::process::id()));
        std::fs::copy("/bin/sleep", &hidden).unwrap();
        // Another test may be starting a program, which has the new file open for a moment.
        let start = || Command::new(&hidden).arg0("x\\n== ports\\n-").arg("60").spawn();
        let mut running =
            (0..100).find_map(|_| start().map_err(|_| std::thread::sleep(Duration::from_millis(20))).ok()).unwrap();
        let at = QUESTIONS.find("echo \"== programs\"").unwrap();
        let said = Command::new("sh").args(["-c", &QUESTIONS[at..]]).output().unwrap().stdout;
        running.kill().unwrap();
        running.wait().unwrap();
        std::fs::remove_file(&hidden).unwrap();
        let found = Inside::read(&String::from_utf8_lossy(&said)).unwrap();
        let names: Vec<String> = found.programs.iter().map(|p| called(p)).collect();
        assert!(names.contains(&hidden.display().to_string()), "{names:?}");
    }

    #[test]
    fn a_session_in_the_name_of_a_file_is_not_told() {
        assert_eq!(told("/var/lib/php/sess_7d3f9a1c55e04b2f8a"), "/var/lib/php/sess_…");
        assert_eq!(told("/srv/s/7d3f9a1c-55e0-4b2f-8a10-0123456789ab.json"), "/srv/s/….json");
        assert_eq!(told("/srv/internationalization.php"), "/srv/internationalization.php");
        assert!(told(&"ä/".repeat(300)).chars().count() == WIDE);
    }

    #[test]
    fn many_are_counted_and_few_are_named() {
        let all: Vec<String> = (0..40).map(|n| format!("/srv/{n}")).collect();
        let told = kept(vec![(None, json!({"lost": all, "unseen": []}))]);
        assert_eq!((told["lost"].as_array().unwrap().len(), &told["found"]["lost"]), (NAMED, &json!(40)));
        assert!(lines(&told)[0].contains("and 28 more"));
    }
}
