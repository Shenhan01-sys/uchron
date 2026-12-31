//! uchron: patch today, effective before the break-in.
//!
//! `uchron watch` puts a gate in front of a virtax machine. Every request goes through it in an order that makes the
//! server's changes certain, and goes into a journal with the machine's own clock around it. `uchron patch` gives
//! birth to two twins from a point of the machine, patches one, replays the journal into both, compares their
//! answers with the machine's, and swaps the patched twin in. `uchron undo` swaps back.

mod align;
mod arrive;
mod audit;
mod book;
mod clock;
mod compare;
mod control;
mod explain;
mod flow;
mod gate;
mod html;
mod http1;
mod journal;
mod judge;
mod lease;
mod mend;
mod names;
mod nights;
mod pairs;
mod points;
mod record;
mod relay;
mod report;
mod rules;
mod secrets;
mod serving;
mod twin;
mod updates;
mod virt;
mod ways;

use serde_json::{Value, json};
use std::{
    collections::HashMap,
    error::Error,
    io::{Read, Write},
    net::{IpAddr, SocketAddr},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

type Res<T> = Result<T, Box<dyn Error + Send + Sync>>;

const USAGE: &str = "\
usage:
  uchron watch <machine> [--with MACHINE]... [--listen 127.0.0.1:8080] [--port 80] [--address IP] [--clock-port 9]
                         [--clock-key FILE] [--twins-net uchron-twins] [--max-body MIB] [--writes RULES] [--beside]
                         [--every 1h|never] [--keep-all 1d] [--keep-daily 14d]
  uchron points <machine> [--json]
  uchron point <machine>
  uchron requests <machine> [--since TIME] [--only RULES] [--json]
  uchron blame <machine> --shows TEXT|--lacks TEXT [--page TARGET|NUMBER] [--since TIME] [--at-once 4] [--json]
  uchron patch <machine> [--from now|TIME|POINT] [--attack RULES] [--accept RULES] [--swap] [--with FILE]...
                         [--baseline COMMAND] [--in MACHINE] [--at-once 4] [--anew] [--restart] [--json] -- COMMAND...
  uchron mend <machine> --attack RULES --agent COMMAND|--hired [--from now|TIME|POINT] [--accept RULES]
                        [--with FILE]... [--in MACHINE] [--tries 5] [--looks 20] [--json] [ROOM]
  uchron audit <machine> [--updates FOLDER] [--restart COMMAND] [--from TIME|POINT] [--accept RULES]
                         [--agent COMMAND|--hired] [--looks 10] [--in MACHINE] [--at-once 4] [--json] [ROOM]
  uchron audit <machine> --nightly [--tell COMMAND] [--updates FOLDER] [--restart COMMAND] [--accept RULES] [--in MACHINE]
                         [--at-once 4] [--json]
  uchron seen <machine> [REQUEST,REQUEST...|UPDATE]
  uchron hire <machine> --agent-image NAME@sha256:SUM --agent COMMAND --until TIME [--agent-with FILE]...
                        [--model-at URL --model NAME [--model-key-file FILE] [--answer-tokens 16000] [--asks 200]]
                        [--looks 20] [--tries 5]
  uchron hired <machine> [--check [--known SUM]] [--json]
  uchron dismiss <machine>
  uchron undo <machine> [--anyway | --expect-current ID --expect-previous ID]
  uchron keep <machine> [--expect-current ID --expect-previous ID]
  uchron report <machine> [--run N] [--json|--html FILE]
  uchron updates <machine> --into FOLDER [--in MACHINE] [--json]
  uchron hold <machine> --for MS
  uchron status <machine>
  uchron version

Every command takes --data DIR: the machine's journal, control socket and reports, ~/.uchron/<machine>
unless given. Every command but watch, report, hire and hired asks the running watch.

watch goes on with the journal an earlier watch of the same machine left, so points from before stay good.
Before it lets anybody in it takes a point of a machine that has none, and then one every hour in which somebody came.
It keeps those of the last day, and of the two weeks before that the first of each day. A point taken with uchron point is never let go of.

An application whose database runs in another machine is watched with --with DATABASE: points are taken of both in the
same instant, twins are born as pairs on a network of their own, and both are swapped and undone together. The one must
look for the other by a name that its network knows, not by an address. COMMAND runs in the machine that visitors reach,
or in the one that --in names.

The clock helper in the machine answers whoever says its key. When the cluster offers the guest service uchron-clock,
watch gives it to the machine with a new key, and there is nothing to do. For one that was put there by hand with a key
of its own, --clock-key names a file with the same.

Requests that may write pass the gate one at a time, and wait until nobody reads. Those are all but GET, HEAD and
OPTIONS, and whatever --writes names: some applications write when they are only asked for a page. With --beside, reads
run beside a write and do not hold it up, and a busy server gets far more done. It is for an application with a database
server. With SQLite, a reader can make a writer fail.

--from takes a time as GNU date does, such as 'yesterday 14:00' or 'last tuesday', and starts from the newest point
from before it. uchron points shows them all.

blame finds the request that made a page show a text that should not be there, or lack one that should. It reads in the
journal when an answer had that first. Then a twin lives through the requests before that one after the other, and is
asked for the page after each that may write; and another one, which is spared the request that did it, has to come
through without. When several did it, each by itself, all of them are found, up to five. --page says which page it is
about, by its target or by the number of a request that was shown it: without it, any page counts. What nobody was ever
shown cannot be found, and what did not come through the gate has no number.

patch runs COMMAND inside a twin born from the point, then replays every request since the point into it and
into a twin left as it was. A twin has no way out, so what COMMAND needs is given with --with, and COMMAND
then runs beside it. With --swap, the patched twin takes the machine's place when the unpatched one answered
exactly as the machine did, and every answer the patch changed is one --accept names. --at-once is how many reads are
replayed at once. A point from before an earlier swap holds none of the patches that went in since: --swap refuses it,
unless --anew says that COMMAND puts in all of them.

The machine a swap replaced keeps running until undo puts it back or keep clears it away. undo passes on to it every
request it missed, and stops at a write it does not take; with --anyway it passes over those. When the old machine does
not take a write, or answers it otherwise than visitors were told, the patched one is kept, shut in, for it holds what
they were told.
For automation, --expect-current and --expect-previous together undo only the swap with those machine IDs. A successful
patch --swap --json reports them in swap_identity. A missing or changed identity stops the undo before it changes anything.
The same two options on keep finalize only that swap. patch --identified NUMBER, with 32 signs of 0 to 9 and a to f made up
beforehand, puts that number into the report of the run, where what became of it can be read when the answer was lost.
uchron identity tells which machine answers, which one waits for undo, whether that undo is still possible and that
machine shut in, and the number of the swap. It refuses while something else is at work.

--attack names the requests of a break-in, which uchron requests helps to find. A third twin, unpatched, then lives
through the same history without them, and the patched one, which gets them, must answer as that one does: the hole is
closed, nothing the attack did still shows, and the patch broke nothing. Every request --attack names must be answered
otherwise than it was, so leave out those that did no harm. If one is answered alike whether it works or not, name it
in --accept as well: then only what it left behind is looked at. What follows from the attack never having
happened then needs no --accept.

--baseline names what has to be done along with the patch and is none of it, such as starting a service again. It runs in
a twin nobody patched, before the replay, and what comes of it there needs no --accept. The files of --with are there as well.

--restart tries whether the patch is still there after the server is started again, for one that is only in memory is gone
then, and nobody notices that the hole is open again. The disks of the patched twin and of the unpatched one are copied, two
machines start from nothing on them, shut in, and both are asked for a few pages and for the attack again. When the patch
is gone by then, or the server does not come up with it, it is refused. When the unpatched one does not come up either, as
where something outside the machine starts the application, or no answer tells the two apart, the report says that it could
not tell, and nothing is refused for that. It takes a minute or two, and visitors do not wait for it. It does not go with
machines that are watched together.

mend lets an agent write the patch. COMMAND reads a text and writes its answer, as claude -p does. The agent sees the
attack and what it did, may run commands on a copy nobody patched, and gets a report on every patch it tries. It never
touches the machine, it is told no password that came through the gate, and mend never swaps: it ends with a file, and
with the command by which a person puts it in.

ROOM is for an agent that you do not trust: --agent-image IMAGE [--agent-with FILE]... [--model-at URL
--model NAME [--model-key-file FILE] [--answer-tokens 16000] [--asks 200]]. It then lives in a machine of its own, made of that image, without any network
device, and COMMAND runs there beside the files. What it asks http://127.0.0.1:8080, which is $UCHRON_MODEL and
$ANTHROPIC_BASE_URL in there, uchron passes on to URL when it is a question to a model and nothing else, so many times at
most, with the headers in the key file, such as \"x-api-key: ...\". The agent never sees them. Whoever runs that model
reads what the agent does: pages of the copy, and what stands on its disk.

hire writes down that somebody else's agent may work here, and mend --hired and audit --hired then have it do that. It
always lives in a ROOM. The gate starts only the image and the files that were hired, until the time is over, and --asks
counts for all of that time. dismiss ends it at once: what the agent is at is broken off, and its machine goes. So does an
undo, which waits for no agent. hired tells who it is, what is left, and who reads what it sees. All that a hired agent was
told, said and asked is written down with its sums, and hired --check finds a letter that was changed since. Uchron takes no
money.

audit tells what would have been otherwise, had the security updates that the machine lacks been in since a day ago, or
since --from. It gets them as uchron updates does, or takes the .deb files in FOLDER. It puts them into a twin, sends
every request since again, and looks for the few requests that everything else follows from. When several updates change
more than that, it tells which of them it is. It never swaps: it ends with a report, and with the command that puts them
in. Whoever wants something else of the gate meanwhile goes first, and then the audit is over, so it can run every
night. An update does nothing until what runs the old code is started again. Where systemd runs the services audit does
that by itself, and elsewhere --restart is the command for it. When something still runs the old code, there is no
verdict. audit exits with 0 when no answer would have been otherwise, with 3 when there is something to look at, and
with 1 when it could not tell. --agent asks an agent, as mend does, what it makes of the requests that all of it began
with: its opinion stands below the verdict and changes nothing.

--nightly is for an audit that a timer starts. It starts a day back like any other, and by itself it would tell of a break-in
once and then no more, for the night after starts behind it. So what a night found stays open and comes first, until the
machine that answers is one that never got those requests, or until uchron seen names them. When more changed than comes down
to a few requests it is the update that stays open, until uchron seen names that, or another night has those requests and
finds nothing. Updates that went in close neither. --tell gives the report to COMMAND, when there is something in it that COMMAND was not told, and once a week when there
is not. It counts as told when COMMAND ends with 0 within a minute. It exits as audit does, but with 3 for as long as
something is open.

updates fills FOLDER with the security updates that the machine lacks, each file checked against the archive's signed list,
and an updates.json that tells what they are. It is for Ubuntu and Debian. A twin of the newest point is asked, not the
machine, and this computer fetches the files with curl, from the addresses the machine uses. When a list cannot be
fetched or believed, or is older than two weeks, it exits with 1, for then nobody can tell what is missing.

RULES are separated by commas: all, none (the default), request numbers, header:NAME, path:/PREFIX; and for --accept
change:WAS=>NOW, that change on whichever page it shows, and blanks, changes of nothing but blanks. Two more say what an
application does by chance, patched or not, and count for every machine: number:UNIT, such as number:KiB for sizes that
come out a little different each time, and line:TEXT for whatever stands on a line with that text.

patch exits with 0 when the patch is in, or, without --swap, when nothing speaks against it, as mend does when a patch
passed; with 3 when uchron refused it; and with 1 when something went wrong.

Every twin gets a network to itself, called as --twins-net says and the twin behind it.

The virtax API is reached as vx reaches it, with VIRTAX_API and VIRTAX_API_KEY.";

/// The exit code of a patch that uchron refused, or would refuse.
const REFUSED: i32 = 3;

/// The file beside the journal with the key of the clock helper.
const KEY: &str = "clock-key";
/// How long a clock helper may take to start that virtax was just given to run: its files may have to be fetched first.
const STARTS: Duration = Duration::from_secs(60);

/// How long a gate that is asked to stop waits for the requests inside.
const PATIENCE: Duration = Duration::from_secs(10);

/// Flags that take no value.
const SWITCHES: [&str; 8] = ["swap", "json", "anew", "anyway", "beside", "hired", "check", "nightly"];

const WATCHING: [&str; 13] = [
    "with",
    "listen",
    "port",
    "clock-port",
    "clock-key",
    "address",
    "twins-net",
    "max-body",
    "writes",
    "beside",
    "every",
    "keep-all",
    "keep-daily",
];
const PATCHING: [&str; 12] =
    ["from", "attack", "accept", "swap", "with", "baseline", "in", "at-once", "anew", "json", "identified", "restart"];
const MENDING: [&str; 18] = [
    "attack",
    "agent",
    "hired",
    "agent-image",
    "agent-with",
    "model-at",
    "model-key-file",
    "model",
    "answer-tokens",
    "asks",
    "from",
    "accept",
    "with",
    "in",
    "tries",
    "looks",
    "json",
    "at-once",
];

struct Args {
    words: Vec<String>,
    flags: HashMap<String, String>,
    /// Everything after `--`.
    rest: Vec<String>,
}

impl Args {
    /// `known` are the flags the command takes besides --data, `words` how many words, and `rest` whether anything may
    /// follow `--`. What nobody asked for is an error: a flag that is misspelt must not be passed over in silence.
    fn parse(raw: &[String], known: &[&str], words: usize, rest: bool) -> Res<Self> {
        let a = Self::split(raw, known)?;
        if let Some(flag) = a.flags.keys().find(|f| *f != "data" && !known.contains(&f.as_str())) {
            let known: Vec<String> = known.iter().chain(&["data"]).map(|f| format!("--{f}")).collect();
            return Err(format!("there is no --{flag} here, only {}", known.join(", ")).into());
        }
        if let Some(word) = a.words.get(words) {
            return Err(format!("nothing is known to do with {word:?}\n\n{USAGE}").into());
        }
        if !rest && !a.rest.is_empty() {
            return Err(format!("only patch takes a command after --\n\n{USAGE}").into());
        }
        Ok(a)
    }

    fn split(raw: &[String], known: &[&str]) -> Res<Self> {
        // An audit is told the command that starts the services again. A patch is only asked whether it survives that.
        let switch = |flag: &str| SWITCHES.contains(&flag) || flag == "restart" && known.contains(&"swap");
        let (mut words, mut flags, mut rest, mut it) = (Vec::new(), HashMap::new(), Vec::new(), raw.iter());
        while let Some(arg) = it.next() {
            if arg == "--" {
                rest.extend(it.by_ref().cloned());
                break;
            }
            match arg.strip_prefix("--") {
                Some(flag) if switch(flag) => {
                    flags.insert(flag.to_string(), String::new());
                }
                Some(flag) => {
                    let (k, v) = match flag.split_once('=') {
                        Some((k, _)) if switch(k) => return Err(format!("--{k} takes no value").into()),
                        Some((k, v)) => (k.to_string(), v.to_string()),
                        None => (flag.to_string(), it.next().ok_or(format!("--{flag} needs a value"))?.clone()),
                    };
                    // Given again, a flag adds a value: --with a --with b.
                    flags.entry(k).and_modify(|had: &mut String| *had = format!("{had}\n{v}")).or_insert(v);
                }
                None => words.push(arg.clone()),
            }
        }
        Ok(Args { words, flags, rest })
    }

    fn word(&self, i: usize, what: &str) -> Res<&str> {
        self.words.get(i).map(String::as_str).ok_or_else(|| format!("missing <{what}>\n\n{USAGE}").into())
    }

    fn flag(&self, k: &str) -> Option<&str> {
        self.flags.get(k).map(String::as_str)
    }

    fn data(&self, machine: &str) -> PathBuf {
        match self.flag("data") {
            Some(dir) => PathBuf::from(dir),
            None => PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join(".uchron").join(machine),
        }
    }
}

/// The command after `--`, as a shell inside the twin gets it. One word is a line of shell, as with sh -c. Several are
/// a program and its arguments, and stay apart.
fn command(rest: &[String]) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c);
    match rest {
        [line] => line.clone(),
        words => {
            let word = |w: &String| if !w.is_empty() && w.chars().all(plain) { w.clone() } else { quoted(w) };
            words.iter().map(word).collect::<Vec<_>>().join(" ")
        }
    }
}

fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The same for what hardly ever needs it.
fn named(s: &str) -> String {
    let plain = !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if plain { s.to_string() } else { quoted(s) }
}

/// Asks the running watch and passes on what it says on the way. The watch does the work, so that a lost connection never
/// leaves it half done; whoever stops waiting is told so.
async fn asked(dir: &Path, command: &str) -> Res<Value> {
    let sock = dir.join("control.sock");
    tokio::select! {
        answer = control::ask(&sock, command, |said| eprintln!("uchron: {said}")) => Ok(answer?),
        _ = tokio::signal::ctrl_c() => {
            eprintln!("\nuchron: this only stopped looking. The watch goes on with it, and a swap that was asked for may \
                       still happen: uchron status and uchron report tell what became of it");
            std::process::exit(130)
        }
    }
}

/// Has large pieces of memory given back as soon as they are free. The C library takes more and more of them out of its own
/// stock otherwise, one for each thread, and a gate that once held a few large answers never gets smaller again.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn give_memory_back() {
    // SAFETY: it only sets a number, and nothing else runs yet.
    unsafe { libc::mallopt(libc::M_MMAP_THRESHOLD, 1 << 20) };
}

fn main() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    give_memory_back();
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build();
    runtime.expect("the threads that serve visitors").block_on(run());
}

async fn run() {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let rest = raw.get(1..).unwrap_or_default();
    let done = match raw.first().map(String::as_str) {
        Some("watch") => watch(rest).await,
        Some("patch") => patch(rest).await,
        Some("mend") => mend(rest).await,
        Some("audit") => audit(rest).await,
        Some("seen") => seen(rest).await,
        Some("hire") => hire(rest).await,
        Some("hired") => hired(rest),
        Some("dismiss") => dismiss(rest).await,
        Some("updates") => updates(rest).await,
        Some("hold") => hold(rest).await,
        Some("report") => report(rest),
        Some("points") => list(rest).await,
        Some("requests") => requests(rest).await,
        Some("blame") => blame(rest).await,
        Some(command @ ("point" | "undo" | "keep" | "status" | "identity")) => simple(command, rest).await,
        Some("version" | "--version") => {
            println!("uchron {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        _ => {
            eprintln!("{USAGE}");
            std::process::exit(2);
        }
    };
    // Not by coming to an end here, or a flow that is still at work would be waited for.
    std::process::exit(match done {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("uchron: {}", mend::plainly(&e.to_string()));
            1
        }
    });
}

async fn watch(raw: &[String]) -> Res<()> {
    let a = Args::parse(raw, &WATCHING, 1, false)?;
    let machine = a.word(0, "machine")?.to_string();
    let listen: SocketAddr = a.flag("listen").unwrap_or("127.0.0.1:8080").parse()?;
    let port: u16 = a.flag("port").unwrap_or("80").parse()?;
    let clock_port: u16 = a.flag("clock-port").unwrap_or("9").parse()?;
    let max_body = a.flag("max-body").unwrap_or("64").parse::<usize>()? << 20;
    let also = rules::Rule::requests("--writes", a.flag("writes").unwrap_or("none"))?;
    let twins_net = a.flag("twins-net").unwrap_or("uchron-twins").to_string();
    let plan = points::Plan {
        every: match a.flag("every").unwrap_or("1h") {
            "never" => None,
            every => Some(points::span(every)?).filter(|e| !e.is_zero()),
        },
        all: points::span(a.flag("keep-all").unwrap_or("1d"))?,
        daily: points::span(a.flag("keep-daily").unwrap_or("14d"))?,
    };
    // Points and twins need virtax. A gate given its machine's address does without, and then it can only hold.
    let mut virt = virt::Virt::connect(&twins_net).await;
    let (dir, given) = (a.data(&machine), a.flag("address").is_some());
    let names: Vec<String> = [machine.as_str()]
        .into_iter()
        .chain(a.flag("with").into_iter().flat_map(str::lines))
        .map(String::from)
        .collect();
    if names.len() > 1 {
        virt.as_mut().map_err(|e| format!("--with needs the virtax API: {e}"))?.belong_together(names.clone());
    }
    same_machines(&dir, &names)?;
    let serving = serving::Serving::at(&dir);
    let mut last = if given { None } else { serving.last()? };
    let running = async |v: &virt::Virt| -> Res<Vec<virtax::Machine>> {
        let mut all = Vec::new();
        for name in &names {
            all.push(v.running(name).await?);
        }
        Ok(all)
    };
    let found = match (&virt, &last) {
        (Ok(v), Some(l)) => match v.runs(&l.answers.id).await {
            Ok(all) if all.len() != names.len() => {
                let was = all.len();
                return Err(format!(
                    "an earlier watch of {machine} swapped {was} machines together, and this one names {}: give the \
                     same --with",
                    names.len()
                )
                .into());
            }
            Ok(all) => Ok(all),
            Err(_) if l.answers.name == machine => {
                last = None; // the machine of this name is a new one
                running(v).await
            }
            Err(e) => {
                return Err(format!(
                    "an earlier swap put {0} in the place of {machine}, and it does not run: {e}. Start {0}. To watch \
                     {machine} as it was before the swap, without anything written since, remove {1}",
                    l.answers.name,
                    serving.path().display()
                )
                .into());
            }
        },
        (Ok(v), None) => running(v).await,
        (Err(e), _) => Err(format!("the virtax API does not answer: {e}").into()),
    };
    let ip: IpAddr = match a.flag("address") {
        Some(ip) => ip.parse()?,
        None => virt::address(&found.as_ref().map_err(|e| e.to_string())?[0])?,
    };
    let (id, name) =
        found.as_ref().map_or((String::new(), machine.clone()), |all| (virt::id(all), all[0].name.clone()));
    let addr = SocketAddr::new(ip, port);
    let others = found.iter().flatten().skip(1).map(virt::address).collect::<Res<Vec<IpAddr>>>()?;
    let (key, given) = match (a.flag("clock-key"), &virt, &found) {
        (Some(file), ..) => (Some(key_in(Path::new(file))?.ok_or(format!("{file} is not there, or empty"))?), false),
        (None, Ok(v), Ok(all)) => {
            let (mut key, mut given) = (None, false);
            for ((m, name), ip) in all.iter().zip(&names).zip([ip].iter().chain(&others)) {
                let (its, now) = clock_service(v, m, name, SocketAddr::new(*ip, clock_port), &dir).await?;
                (key, given) = (its, given || now);
            }
            (key, given)
        }
        _ => (key_in(&dir.join(KEY))?, false),
    };
    let clock = clock::Clock::new(SocketAddr::new(ip, clock_port), 4).keyed(key.map(Arc::from)).like(ip, &others, 4);
    // One that virtax has only just been asked to start needs a moment.
    let until = Instant::now() + if given { STARTS } else { Duration::ZERO };
    let read = loop {
        match clock.all_answer().await {
            Err(_) if Instant::now() < until => tokio::time::sleep(Duration::from_millis(200)).await,
            read => break read,
        }
    };
    let skew = read.map_err(|e| format!("the clock helper in {machine} does not answer on port {clock_port}: {e}"))?
        - gate::now();
    let of_old = clock.again(4);
    let up = gate::Upstream::new(name.clone(), id, addr, clock);
    let (journal, tail) = journal::Journal::open(&dir, &name, &up.is(), &addr.to_string())?;
    std::fs::write(dir.join(MACHINES), names.join("\n"))?;
    if let Ok(v) = &mut virt {
        v.remember_in(&dir)?;
    }
    let mut kept = None;
    if let (Ok(v), Some(l)) = (&virt, last) {
        *up.tokens.lock().unwrap_or_else(|e| e.into_inner()) = l.answers.tokens;
        if name != machine {
            eprintln!("uchron: {name} answers in the place of {machine} since an earlier swap");
        }
        let mut waits = None;
        if let Some(old) = l.replaced {
            // Not to know how it is must not look like a swap that is final. Whoever starts this again asks again.
            let how = v.waited_for(&old.id, PATIENCE).await.map_err(|e| {
                format!(
                    "{} waits for undo or keep since an earlier swap, and virtax does not tell how it is: {e}. Start this \
                     again when it does",
                    old.name
                )
            })?;
            waits = match how.0.is_empty() {
                false => Some((old, how)),
                true => {
                    eprintln!("uchron: {} is gone, so nothing waits for undo any more", old.name);
                    None
                }
            };
        }
        if let Some((old, (all, runs))) = waits {
            // One that does not run cannot be undone to, but it is there, and keep clears it away.
            let from =
                l.from.filter(|_| runs).filter(|from| tail.swapped.is_some_and(|at| at <= *from) && *from <= tail.next);
            match runs {
                true => eprintln!("uchron: {} waits for undo or keep", old.name),
                false => {
                    let (left, of) = (all.len(), virt::each(&old.id).count());
                    let how = match left == of {
                        true => "does not run".to_string(),
                        false => format!("is only there in part, {left} machine of {of}"),
                    };
                    eprintln!("uchron: {} {how}, so only keep is possible: it clears it away", old.name);
                }
            }
            let ips = match all.iter().map(virt::address).collect::<Res<Vec<IpAddr>>>() {
                Err(_) if !runs => vec![ip],
                ips => ips?,
            };
            let addr = SocketAddr::new(ips[0], port);
            let clock = of_old.like(ips[0], &ips[1..], 4);
            let tokens = old.tokens;
            let old = Arc::new(gate::Upstream::new(old.name, old.id, addr, clock));
            *old.tokens.lock().unwrap_or_else(|e| e.into_inner()) = tokens;
            // The machine that took its place got its way out, and it got none itself. Any other net it has stays shut.
            let has = v.ways_left(&old.id).await?;
            let ways = virt::open_as(has.clone(), &v.ways_out(&up.id).await?);
            // A gate that went away right after a swap may not have come to this, and whoever broke in may still be there.
            // Until virtax does it, whoever asks is told, and it is asked again and again.
            let open = v.let_out(&old.id, virt::shut(&has)).await.err().map(|e| e.to_string());
            if let Some(e) = &open {
                eprintln!("uchron: {} MAY STILL HAVE A WAY OUT: {e}", old.name);
            }
            kept = Some(flow::Kept { old, from, ways, owed: l.owed, event: l.event, open });
        }
    }
    if tail.next > 0 {
        let (requests, points) = (tail.next, tail.points.len());
        eprintln!("uchron: the journal goes on after {requests} requests, and its {points} points can be used");
    }
    let gate =
        Arc::new(gate::Gate::new(up, journal, tail.next, max_body).writing(also).beside(a.flag("beside").is_some()));
    let flow = match (virt, &found) {
        (Ok(v), Ok(_)) => Some(Arc::new(flow::Flow::new(machine.clone(), gate.clone(), v, tail, &dir, kept))),
        (_, Err(e)) => {
            eprintln!("uchron: {e}; this gate can hold and tell its status, but cannot patch");
            None
        }
        (Err(_), Ok(_)) => None, // no machine is found without the API
    };
    // The place is taken now, and nobody is let in there before the gate opens.
    let socket = if listen.is_ipv4() { tokio::net::TcpSocket::new_v4() } else { tokio::net::TcpSocket::new_v6() }?;
    socket.set_reuseaddr(true)?;
    socket.bind(listen)?;
    control::listen(gate.clone(), flow.clone(), &dir.join("control.sock"))?;
    eprintln!(
        "uchron {}: watching {name} at {addr}{}, gate on {listen}, journal {}, its clock {skew:+.3} s from ours{}",
        env!("CARGO_PKG_VERSION"),
        names[1..].iter().map(|other| format!(" with {other}")).collect::<String>(),
        gate.journal_path().display(),
        if flow.is_some() { format!(", each twin on a network of its own, {twins_net}-…") } else { String::new() }
    );
    let (first, opens) = tokio::sync::oneshot::channel();
    if let Some(flow) = flow.clone() {
        tokio::spawn(flow.clear_leftovers());
        tokio::spawn(flow.clone().keep_shut());
        tokio::spawn(async move { flow.keep_points(plan, first).await });
    } else {
        drop(first);
    }
    let open = async {
        let _ = opens.await;
        gate.clone().serve(socket.listen(1024)?).await;
        Ok::<(), std::io::Error>(())
    };
    tokio::select! {
        shut = open => shut?,
        () = stop_signal() => {
            // A machine that is gone answers nobody, and must not keep the gate from stopping: the journal can do
            // without those answers.
            let closed = tokio::time::timeout(PATIENCE, gate.close()).await;
            match &closed {
                Ok(_) => eprintln!("uchron: stopped cleanly after {} requests", gate.requests()),
                Err(_) => eprintln!("uchron: stopped after {} requests, some without an answer", gate.requests()),
            }
            // A flow that this ends leaves its twins running. What is not cleared away now, the next gate clears.
            if let Some(flow) = flow {
                let _ = tokio::time::timeout(PATIENCE, flow.clear_leftovers()).await;
            }
        }
    }
    Ok(())
}

/// The file beside the journal that names the machines it is of.
const MACHINES: &str = "machines";

/// A journal is of certain machines, and so are its points. A gate that starts again without one of them, or with one
/// more, would find none of its points of use, and begin anew without a word.
fn same_machines(dir: &Path, names: &[String]) -> Res<()> {
    let file = dir.join(MACHINES);
    let was = match std::fs::read_to_string(&file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        read => read.map_err(|e| format!("{}: {e}", file.display()))?,
    };
    if was.lines().eq(names) {
        return Ok(());
    }
    let with = |names: &mut dyn Iterator<Item = &str>| {
        let first = names.next().unwrap_or_default().to_string();
        names.fold(first, |all, name| format!("{all} --with {name}"))
    };
    Err(format!(
        "the journal in {} and its points are of: uchron watch {}. This one is: uchron watch {}. Go on with the same \
         machines, or give this one a folder of its own with --data",
        dir.display(),
        with(&mut was.lines()),
        with(&mut names.iter().map(String::as_str))
    )
    .into())
}

/// The key of the clock helper in this file, when there is one.
fn key_in(file: &Path) -> Res<Option<String>> {
    match std::fs::read_to_string(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        read => {
            let key = read.map_err(|e| format!("{}: {e}", file.display()))?;
            Ok(Some(key.trim().to_string()).filter(|key| !key.is_empty()))
        }
    }
}

/// Where the cluster offers the clock helper as a guest service, gives it to the machine: its key, and whether virtax was
/// only now asked to start it. A twin inherits both. Otherwise somebody put the helper in by hand, and one that answers
/// without a key stays, for the points that there are have it in them, too.
async fn clock_service(
    v: &virt::Virt,
    m: &virtax::Machine,
    name: &str,
    at: SocketAddr,
    dir: &Path,
) -> Res<(Option<String>, bool)> {
    let (file, has) = (dir.join(KEY), key_in(&dir.join(KEY))?);
    if !v.offers_clock(m).await {
        return Ok((has, false));
    }
    if has.is_none() && clock::Clock::new(at, 1).read().await.is_ok() {
        eprintln!(
            "uchron: the clock helper in {} was put there by hand, and whoever reaches port {} can set the machine's \
             clock. This cluster offers one with a key: stop that one and start this gate again, and it is used",
            m.name,
            at.port()
        );
        return Ok((None, false));
    }
    let key = match has {
        Some(key) => key,
        None => {
            let mut drawn = [0u8; 24];
            std::fs::File::open("/dev/urandom")?.read_exact(&mut drawn)?;
            let key: String = drawn.iter().map(|b| format!("{b:02x}")).collect();
            std::fs::create_dir_all(dir)?;
            let mut to = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&file)?;
            to.write_all(key.as_bytes())?;
            key
        }
    };
    let given = v.give_clock(m, &json!({"port": at.port(), "key": key, "twins": name})).await?;
    if given {
        eprintln!("uchron: virtax starts the clock helper in {}, which answers nobody but this gate", m.name);
    }
    Ok((Some(key), given))
}

async fn stop_signal() {
    use tokio::signal::unix::{SignalKind, signal};
    match signal(SignalKind::terminate()) {
        Ok(mut term) => {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
        }
        Err(_) => {
            let _ = tokio::signal::ctrl_c().await;
        }
    }
}

/// One command to the running watch: what it says on the way goes to stderr, its answer to stdout.
async fn talk(dir: &Path, command: &str) -> Res<()> {
    let answer = asked(dir, command).await?;
    println!("{answer}");
    match answer.get("error").and_then(Value::as_str) {
        Some(e) => Err(e.into()),
        None => Ok(()),
    }
}

async fn simple(command: &str, raw: &[String]) -> Res<()> {
    let a = Args::parse(
        raw,
        match command {
            "undo" => &["anyway", "expect-current", "expect-previous"],
            "keep" => &["expect-current", "expect-previous"],
            _ => &[],
        },
        1,
        false,
    )?;
    if matches!(command, "undo" | "keep") {
        match (a.flag("expect-current"), a.flag("expect-previous")) {
            (Some(current), Some(previous))
                if !current.is_empty() && !previous.is_empty() && a.flag("anyway").is_none() =>
            {
                return talk(
                    &a.data(a.word(0, "machine")?),
                    &format!("{command}-identified {}", json!({"current": current, "previous": previous})),
                )
                .await;
            }
            (None, None) => {}
            _ => return Err("guarded undo needs both identities, without --anyway".into()),
        }
    }
    let anyway = if command == "undo" && a.flag("anyway").is_some() { " anyway" } else { "" };
    talk(&a.data(a.word(0, "machine")?), &format!("{command}{anyway}")).await
}

/// The newest report, for a person to read: as text, as a page of its own with --html, or as it is with --json.
fn report(raw: &[String]) -> Res<()> {
    let a = Args::parse(raw, &["run", "json", "html"], 1, false)?;
    let run = a.flag("run").map(str::parse::<u64>).transpose()?;
    let r = report::read(&a.data(a.word(0, "machine")?).join("reports"), run)?;
    match a.flag("html").map(Path::new) {
        _ if a.flag("json").is_some() => println!("{r}"),
        Some(file) => std::fs::write(file, html::page(&r)).map_err(|e| format!("{}: {e}", file.display()))?,
        None => println!("{}", report::text(&r)),
    }
    Ok(())
}

/// Every point there is to go back to, the newest last.
async fn list(raw: &[String]) -> Res<()> {
    let a = Args::parse(raw, &["json"], 1, false)?;
    let r = control::ask(&a.data(a.word(0, "machine")?).join("control.sock"), "points", |_| ()).await?;
    if a.flag("json").is_some() {
        println!("{r}");
    }
    if let Some(e) = r.get("error").and_then(Value::as_str) {
        return Err(e.into());
    }
    if a.flag("json").is_none() {
        println!("{}", report::points(&r));
    }
    Ok(())
}

/// The requests in the journal, to find those that were the attack.
async fn requests(raw: &[String]) -> Res<()> {
    let a = Args::parse(raw, &["since", "only", "json"], 1, false)?;
    let only = a.flag("only").unwrap_or("none");
    rules::Rule::attack(only)?;
    let since = a.flag("since").map(|at| points::moment(at, gate::now())).transpose()?;
    let ask = format!("requests {}", json!({"since": since, "only": only}));
    let r = control::ask(&a.data(a.word(0, "machine")?).join("control.sock"), &ask, |_| ()).await?;
    if let Some(e) = r.get("error").and_then(Value::as_str) {
        return Err(e.into());
    }
    println!("{}", if a.flag("json").is_some() { r.to_string() } else { report::requests(&r) });
    Ok(())
}

/// Which requests made a page show something, or lack it.
async fn blame(raw: &[String]) -> Res<()> {
    let a = Args::parse(raw, &["shows", "lacks", "page", "since", "at-once", "json"], 1, false)?;
    let machine = a.word(0, "machine")?;
    let text = |flag: &str| a.flag(flag).filter(|text| !text.is_empty());
    let (shows, lacks) = (text("shows"), text("lacks"));
    if shows.is_some() == lacks.is_some() {
        return Err("blame needs a text that a page --shows and should not, or one that it --lacks".into());
    }
    let page = a.flag("page").map(|page| page.parse::<u64>().map_or(json!(page), |no| json!(no)));
    let since = a.flag("since").map(|at| points::moment(at, gate::now())).transpose()?;
    let at_once = a.flag("at-once").map(str::parse::<u64>).transpose()?;
    let ask = json!({"shows": shows, "lacks": lacks, "page": page, "since": since, "at_once": at_once});
    let mut r = asked(&a.data(machine), &format!("blame {ask}")).await?;
    let numbers: Vec<String> = r["blamed"].as_array().into_iter().flatten().map(|b| b["no"].to_string()).collect();
    let data = a.flag("data").map(|data| format!(" --data {}", quoted(data))).unwrap_or_default();
    if !numbers.is_empty() {
        let (from, attack) = (r["point"].as_str().unwrap_or("?"), numbers.join(","));
        r["patch"] = json!(format!("uchron patch {}{data} --from {from} --attack {attack} -- COMMAND", named(machine)));
    }
    if a.flag("json").is_some() {
        println!("{r}");
    }
    if let Some(e) = r.get("error").and_then(Value::as_str) {
        return Err(e.into());
    }
    if a.flag("json").is_none() {
        println!("\n{}", report::blamed(&r));
    }
    Ok(())
}

async fn hold(raw: &[String]) -> Res<()> {
    let a = Args::parse(raw, &["for"], 1, false)?;
    let ms: u64 = a.flag("for").ok_or("hold needs --for MS")?.parse()?;
    talk(&a.data(a.word(0, "machine")?), &format!("hold {ms}")).await
}

/// What `patch` and `mend` ask of the running watch: from where, by which rules, and with what.
fn asking(a: &Args) -> Res<Value> {
    let (accept, attack) = (a.flag("accept").unwrap_or("none"), a.flag("attack").unwrap_or("none"));
    rules::Rule::parse(accept)?;
    rules::Rule::attack(attack)?;
    let with: Vec<PathBuf> =
        a.flag("with").into_iter().flat_map(str::lines).map(std::fs::canonicalize).collect::<Result<_, _>>()?;
    // A time is read here, where it was typed, for this shell may have a time zone of its own.
    let from = a.flag("from").unwrap_or("now");
    let before = match from {
        "now" => None,
        id if id.starts_with("pnt_") => None,
        time => Some(points::moment(time, gate::now())?),
    };
    Ok(json!({
        "from": from, "before": before, "swap": a.flag("swap").is_some(), "accept": accept, "attack": attack,
        "anew": a.flag("anew").is_some(), "command": command(&a.rest), "with": with, "in": a.flag("in"),
        "at_once": a.flag("at-once").map(str::parse::<u64>).transpose()?, "baseline": a.flag("baseline"),
        "event": a.flag("identified"),
    }))
}

async fn patch(raw: &[String]) -> Res<()> {
    let a = Args::parse(raw, &PATCHING, 1, true)?;
    let machine = a.word(0, "machine")?;
    if a.rest.is_empty() {
        return Err(format!("patch needs the command that patches, after --\n\n{USAGE}").into());
    }
    let mut ask = asking(&a)?;
    ask["restart"] = json!(a.flag("restart").is_some());
    // An older watch that does not know what is asked of it must not do the rest: it would swap in what nobody tried.
    let verb = match (a.flag("restart"), a.flag("identified")) {
        (Some(_), _) => "patch-restart",
        (None, Some(_)) => "patch-identified",
        (None, None) => "patch",
    };
    let command = format!("{verb} {ask}");
    let r = asked(&a.data(machine), &command).await?;
    if a.flag("json").is_some() {
        println!("{r}");
    }
    if let Some(e) = r.get("error").and_then(Value::as_str) {
        return Err(e.into());
    }
    if a.flag("json").is_none() {
        println!("\n{}", report::text(&r));
    }
    if r["fine"] != true {
        std::process::exit(REFUSED);
    }
    Ok(())
}

/// The flags of a machine for an agent.
const ROOM: [&str; 7] = ["agent-image", "agent-with", "model-at", "model-key-file", "model", "answer-tokens", "asks"];

/// The hired agent, by what stands on its paper. That is only what this side has to know: the gate reads the paper itself.
fn on_paper(a: &Args, data: &Path) -> Res<(mend::Agent, usize, usize)> {
    if let Some(flag) = ROOM.iter().chain(&["agent"]).find(|f| a.flag(f).is_some()) {
        return Err(format!("--{flag} stands on the paper of an agent that is --hired already").into());
    }
    let paper = lease::read(data)?.ok_or("no agent is hired here: uchron hire does that")?;
    let number = |k: &str| paper[k].as_u64().unwrap_or(0) as usize;
    let command = paper["agent"].as_str().unwrap_or_default().to_string();
    Ok((mend::Agent { command, room: Some(json!({"hired": true})) }, number("looks"), number("tries")))
}

/// Whatever comes of this, or nothing when somebody presses Ctrl-C. What a hired agent did until then has to be written down as
/// well. One that runs beside uchron is ended where it was started.
async fn unless_interrupted<T>(a: &Args, work: impl Future<Output = Res<T>>) -> Res<T> {
    tokio::select! {
        done = work => done,
        _ = tokio::signal::ctrl_c(), if a.flag("hired").is_some() => Err("it was interrupted".into()),
    }
}

/// Writes into the book what a hired agent did, when it was one, and whatever came of it.
fn written_down(a: &Args, data: &Path, work: &str, paper: &Option<Value>, dir: &Path) -> Res<()> {
    if a.flag("hired").is_none() {
        return Ok(());
    }
    let name = dir.file_name().and_then(|n| n.to_str()).ok_or("a piece of work without a folder")?;
    book::write(data, &format!("{work}s/{name}"), json!({"work": work, "paper": paper}), gate::now())
}

/// Writes down that an agent may work for this gate.
async fn hire(raw: &[String]) -> Res<()> {
    let known: Vec<&str> = ROOM.iter().copied().chain(["agent", "until", "looks", "tries"]).collect();
    let a = Args::parse(raw, &known, 1, false)?;
    let machine = a.word(0, "machine")?;
    let agent = a.flag("agent").ok_or("hire needs --agent COMMAND, which reads a text and writes its answer")?;
    let until = a.flag("until").ok_or("hire needs --until, the time when the agent's work here ends")?;
    a.flag("agent-image").ok_or("a hired agent lives in a machine of its own: give --agent-image NAME@sha256:SUM")?;
    let mut paper = living(&a, agent)?.room.ok_or("a hired agent needs a room")?;
    let number = |flag: &str, usual: u64| a.flag(flag).map_or(Ok(usual), str::parse::<u64>);
    paper["gate"] = json!(machine);
    paper["agent"] = json!(agent);
    paper["until"] = json!(points::deadline(until, gate::now())?);
    paper["looks"] = json!(number("looks", 20)?);
    paper["tries"] = json!(number("tries", 5)?.max(1));
    let data = a.data(machine);
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&data)?;
    // The one before is hired no more, and what it is at ends as with a dismissal.
    if lease::dismiss(&data)? {
        let _ = control::ask(&data.join("control.sock"), "dismiss", |_| ()).await;
    }
    println!("{}", lease::text(&lease::hire(&data, paper, gate::now())?, 0, gate::now()));
    Ok(())
}

/// Tells who is hired. It exits with 3 when nobody is, or the time is over.
fn hired(raw: &[String]) -> Res<()> {
    let a = Args::parse(raw, &["json", "check", "known"], 1, false)?;
    let data = a.data(a.word(0, "machine")?);
    if a.flag("check").is_some() || a.flag("known").is_some() {
        let r = book::check(&data, a.flag("known"))?;
        println!("{}", if a.flag("json").is_some() { r.to_string() } else { book::text(&r) });
        if r["wrong"].as_array().is_some_and(|wrong| !wrong.is_empty()) {
            std::process::exit(REFUSED);
        }
        return Ok(());
    }
    let (paper, asked, now) = (lease::read(&data)?, lease::asked(&data), gate::now());
    let holds = paper.as_ref().is_some_and(|p| p["until"].as_f64().is_some_and(|until| until > now));
    match (a.flag("json").is_some(), &paper) {
        (true, _) => println!("{}", json!({"paper": paper, "asked": asked, "holds": holds})),
        (_, Some(paper)) => println!("{}", lease::text(paper, asked, now)),
        (_, None) => println!("nobody is hired here"),
    }
    if !holds {
        std::process::exit(REFUSED);
    }
    Ok(())
}

/// Ends it at once. The paper goes first, so nothing can begin any more, and then the gate breaks off what is going on.
async fn dismiss(raw: &[String]) -> Res<()> {
    let a = Args::parse(raw, &[], 1, false)?;
    let data = a.data(a.word(0, "machine")?);
    let hired = lease::dismiss(&data)?;
    let stopped = match control::ask(&data.join("control.sock"), "dismiss", |_| ()).await {
        Ok(r) => r["stopped"] == true,
        Err(e) if hired => {
            println!("nobody is hired here any more. What an agent may have been at could not be asked: {e}");
            return Ok(());
        }
        Err(e) => return Err(e.into()),
    };
    println!(
        "{}{}",
        if hired { "nobody is hired here any more" } else { "nobody was hired here" },
        if stopped { ", and what the agent was at is broken off. What it had found stays" } else { "" }
    );
    Ok(())
}

/// Who the agent is and where it lives: beside uchron, or with --agent-image in a machine of its own.
fn living(a: &Args, agent: &str) -> Res<mend::Agent> {
    let command = agent.to_string();
    let Some(image) = a.flag("agent-image") else {
        let needs = ROOM.into_iter().find(|f| a.flag(f).is_some());
        return match needs {
            Some(flag) => {
                Err(format!("--{flag} is for an agent in a machine of its own: give --agent-image as well").into())
            }
            None => Ok(mend::Agent { command, room: None }),
        };
    };
    let there = |file: &str| std::fs::canonicalize(file).map_err(|e| format!("{file}: {e}"));
    let with = a.flag("agent-with").into_iter().flat_map(str::lines).map(there).collect::<Result<Vec<_>, _>>()?;
    let key = a.flag("model-key-file").map(there).transpose()?;
    if let Some(at) = a.flag("model-at") {
        relay::Model::new(at, key.clone())?;
        // Some search the web whatever they are asked, and some run elsewhere than the address says.
        a.flag("model").ok_or("--model-at needs --model NAME: which one is asked is not for the agent to choose")?;
    } else if key.is_some() {
        return Err("--model-key-file needs --model-at, the address it is for".into());
    }
    let asks = a.flag("asks").map_or(Ok(200), str::parse::<u64>)?;
    let longest = a.flag("answer-tokens").map(str::parse::<u64>).transpose()?;
    let room = json!({"image": image, "with": with, "model": a.flag("model-at"), "key": key, "asks": asks,
        "model_name": a.flag("model"), "longest": longest});
    Ok(mend::Agent { command, room: Some(room) })
}

/// Lets an agent write the patch. What comes out is a file and the command that puts it in, for a person.
async fn mend(raw: &[String]) -> Res<()> {
    let a = Args::parse(raw, &MENDING, 1, false)?;
    let machine = a.word(0, "machine")?;
    if a.flag("swap").is_some() {
        return Err("mend never swaps: read the patch it ends with, and put it in with uchron patch --swap".into());
    }
    let data = a.data(machine);
    let (agent, looks, tries) = match a.flag("hired") {
        Some(_) => on_paper(&a, &data)?,
        None => {
            let agent =
                a.flag("agent").ok_or("mend needs --agent COMMAND, which reads a text and writes its answer")?;
            (living(&a, agent)?, usize::MAX, usize::MAX)
        }
    };
    let mut ask = asking(&a)?;
    ask["command"] = json!("true");
    let number = |flag: &str, usual: usize| a.flag(flag).map_or(Ok(usual), str::parse::<usize>);
    let dir = data.join("mends").join(format!("{:.0}", gate::now()));
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    let plan = mend::Plan {
        ask,
        agent,
        tries: number("tries", 5)?.max(1).min(tries),
        looks: number("looks", 20)?.min(looks),
        dir: std::fs::canonicalize(&dir)?,
    };
    let paper = lease::read(&data)?;
    let mut line = control::Line::open(&data.join("control.sock")).await?;
    let r = unless_interrupted(&a, mend::mend(&mut line, &plan)).await;
    line.leave().await;
    written_down(&a, &data, "mend", &paper, &plan.dir)?;
    let r = r?;
    let told = plan.dir.display().to_string();
    let Some(script) = r["script"].as_str() else {
        if a.flag("json").is_some() {
            println!("{}", json!({"fine": false, "told": told}));
        } else {
            println!("no patch passed. What the agent was told and said is in {told}");
        }
        std::process::exit(REFUSED);
    };
    let name = Path::new(script).file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let mut put_in = format!("uchron patch {} --from {}", named(machine), r["point"].as_str().unwrap_or("?"));
    for flag in ["data", "attack", "accept", "in", "at-once"] {
        if let Some(v) = a.flag(flag) {
            put_in.push_str(&format!(" --{flag} {}", quoted(v)));
        }
    }
    for file in a.flag("with").into_iter().flat_map(str::lines).chain([script]) {
        put_in.push_str(&format!(" --with {}", quoted(file)));
    }
    put_in.push_str(&format!(" --swap -- 'sh {name}'"));
    let patch = std::fs::read_to_string(script)?;
    let unseen = mend::unseen(&patch);
    if a.flag("json").is_some() {
        println!(
            "{}",
            json!({"fine": true, "script": script, "told": told, "put_in": put_in, "run": r["run"], "unseen": unseen})
        );
    } else {
        println!("\n{}\n", r["report"].as_str().unwrap_or_default());
        println!("The patch, which nobody has read yet:\n\n{}", mend::plainly(&patch));
        unseen.iter().for_each(|what| println!("LOOK TWICE: {what}"));
        println!(
            "\nIt changes no answer that anybody got so far, and a door that nobody knocked at yet would not show. So read it \
             first: {script}. What the agent was told and said is in {told}. The patch goes in with:\n\n  {put_in}"
        );
    }
    Ok(())
}

async fn gathered(ask: &updates::Ask<'_>) -> Res<Value> {
    tokio::select! {
        v = updates::gather(ask, &|said| eprintln!("uchron: {said}")) => v,
        _ = tokio::signal::ctrl_c() => Err("it was interrupted, and nothing of it is kept".into()),
    }
}

/// How long the files of an audit are kept, for the command that puts them in.
const KEPT: Duration = Duration::from_secs(14 * 86_400);

/// Fetches what the machine lacks now, for this audit alone: what an earlier one ended with goes on meaning its own files.
async fn newest_updates(data: &Path, inside: Option<&str>, audits: &Path, dir: &Path) -> Res<PathBuf> {
    let folder = dir.join("updates");
    gathered(&updates::Ask { socket: &data.join("control.sock"), inside, into: &folder }).await?;
    for old in std::fs::read_dir(audits)?.flatten().map(|audit| audit.path().join("updates")) {
        let age = std::fs::metadata(&old).and_then(|m| m.modified()).ok().and_then(|at| at.elapsed().ok());
        if age.is_some_and(|age| age > KEPT) {
            std::fs::remove_dir_all(old)?;
        }
    }
    Ok(folder)
}

/// Rehearses one audit: what it was about, a line to the gate that is still open, what it came to, and the requests that
/// it began with.
async fn audited(a: &Args, data: &Path, dir: &Path) -> Res<(audit::Plan, control::Line, Value, Value)> {
    let (machine, audits) = (a.word(0, "machine")?, data.join("audits"));
    let ask = asking(a)?;
    let updates = match a.flag("updates") {
        Some(folder) => audit::updates(Path::new(folder), gate::now())?,
        None => audit::updates(&newest_updates(data, a.flag("in"), &audits, dir).await?, gate::now())?,
    };
    let mut line = control::Line::open(&data.join("control.sock")).await?;
    let script = std::fs::canonicalize(dir)?.join(audit::SCRIPT_NAME);
    std::fs::write(&script, audit::SCRIPT)?;
    let mut patch = format!("uchron patch {}", named(machine));
    for flag in ["data", "in", "at-once"] {
        if let Some(v) = a.flag(flag) {
            patch.push_str(&format!(" --{flag} {}", quoted(v)));
        }
    }
    let mut plan = audit::Plan { ask, restart: a.flag("restart").map(str::to_string), updates, script, patch };
    let mut to_gate = async |ask: Option<Value>| match ask {
        Some(ask) => Ok(line.ask(&format!("rehearse {ask}"), |said| eprintln!("uchron: {said}")).await?),
        None => Ok(line.ask("points", |_| ()).await?),
    };
    let (mut r, points) = match a.flag("from") {
        Some(_) => (audit::audit(&plan, async |ask| to_gate(Some(ask)).await).await?, Value::Null),
        None => audit::from_start(&mut plan, to_gate).await?,
    };
    r["next"] = points["next"].clone();
    let roots: Vec<String> = audit::roots(&r).iter().map(u64::to_string).collect();
    let began = match roots.is_empty() {
        true => Value::Null,
        false => line.ask(&format!("requests {}", json!({"only": roots.join(",")})), |_| ()).await?,
    };
    Ok((plan, line, r, began))
}

/// Flags of an audit that a nightly one does without.
const BY_DAY: [&str; 4] = ["from", "agent", "hired", "looks"];

/// One audit of many. What earlier ones found stays with it, and only what is new is told.
async fn nightly(a: &Args) -> Res<()> {
    if let Some(flag) = BY_DAY.iter().chain(&ROOM).find(|f| a.flag(f).is_some()) {
        return Err(format!("--{flag} does not go with --nightly: ask for that audit by day").into());
    }
    let machine = a.word(0, "machine")?;
    let data = a.data(machine);
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(data.join("audits"))?;
    let _alone = nights::alone(&data)?;
    let now = gate::now();
    // One that ends at once may be asked for again within the same second.
    let mut second = now.round();
    let dir = loop {
        let dir = data.join("audits").join(format!("{second:.0}"));
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => second += 1.0,
            made => break made.map(|()| dir)?,
        }
    };
    let mut night = tokio::select! {
        done = audited(a, &data, &dir) => match done {
            Ok((plan, line, mut r, began)) => {
                line.leave().await;
                (r["asked"], r["files"]) = (began["requests"].clone(), json!(plan.files(&plan.updates.all)));
                r
            }
            // Why nobody could tell may be what somebody has to hear of.
            Err(e) => json!({"verdict": "not known", "why": e.to_string()}),
        },
        () = stop_signal() => return Err("it was stopped, and this night tells nothing".into()),
    };
    night["night"] = json!(now);
    let before = nights::Nights::read(&data, machine)?;
    nights::keep(&dir, &night)?;
    let nights = before.and(night.clone());
    let open = nights.open();
    let points = control::ask(&data.join("control.sock"), "points", |_| ()).await.ok();
    let there = points.as_ref().and_then(here);
    let line = nights.line(&open, there.as_ref());
    let text = nights.text(machine, &open, &line);
    let mut told = None;
    if let (Some(command), Some(news)) = (a.flag("tell"), nights.news(&data, &open, now)) {
        told = Some(match nights::tell(command, &text).await {
            Ok(()) => nights::told_of(&data, &news).map(|()| true)?,
            Err(e) => {
                eprintln!(
                    "uchron: this night was not told: {e}. What is still open the next one tells again, and the rest is in {}",
                    dir.display()
                );
                false
            }
        });
    }
    let exit = nights.exit(&open);
    match a.flag("json").is_some() {
        true => {
            let roots: Vec<u64> = open.roots.iter().map(|r| r.no).collect();
            let updates: Vec<&str> = open.broke.iter().map(nights::Broke::update).collect();
            let night = nights::withheld(&night, &open);
            println!(
                "{}",
                json!({"night": night, "still_open": roots, "open_updates": updates, "text": text, "told": told, "exit": exit})
            );
        }
        false => println!("{text}"),
    }
    std::process::exit(exit);
}

/// The points that the machine which answers can be put back to.
fn here(points: &Value) -> Option<std::collections::BTreeSet<String>> {
    let here = |p: &&Value| p["here"] == true;
    Some(
        points["points"]
            .as_array()?
            .iter()
            .filter(here)
            .filter_map(|p| p["point"].as_str())
            .map(String::from)
            .collect(),
    )
}

/// Tells what earlier nights found and is still open, or writes down that somebody has looked at some of it.
async fn seen(raw: &[String]) -> Res<()> {
    let a = Args::parse(raw, &[], 2, false)?;
    let machine = a.word(0, "machine")?;
    let data = a.data(machine);
    if let Some(what) = a.words.get(1) {
        nights::seen(&data, &nights::Nights::read(&data, machine)?.open(), what, gate::now())?;
    }
    let nights = nights::Nights::read(&data, machine)?;
    let open = nights.open();
    if open.roots.is_empty() && open.broke.is_empty() {
        println!("nothing is open here");
        if let Some(text) = nights.ready(&open) {
            println!("{}", mend::plainly(&text));
        }
        return Ok(());
    }
    if !open.roots.is_empty() {
        let points = control::ask(&data.join("control.sock"), "points", |_| ()).await.ok();
        let line = nights.line(&open, points.as_ref().and_then(here).as_ref());
        println!("{}", mend::plainly(&nights::standing(&named(machine), &open, &line)));
    }
    if let Some(text) = nights::changed(&named(machine), open.broke.iter()) {
        println!("{}", mend::plainly(&text));
    }
    std::process::exit(REFUSED);
}

/// What would have been otherwise, had these updates been in. It asks the gate for one rehearsal after the other.
async fn audit(raw: &[String]) -> Res<()> {
    let known = [
        "updates",
        "restart",
        "from",
        "accept",
        "agent",
        "hired",
        "agent-image",
        "agent-with",
        "model-at",
        "model-key-file",
        "model",
        "answer-tokens",
        "asks",
        "looks",
        "in",
        "at-once",
        "json",
        "nightly",
        "tell",
    ];
    let a = Args::parse(raw, &known, 1, false)?;
    if a.flag("nightly").is_some() {
        return nightly(&a).await;
    }
    if a.flag("tell").is_some() {
        return Err("--tell is for an audit that a timer starts: give --nightly as well".into());
    }
    let machine = a.word(0, "machine")?;
    let data = a.data(machine);
    let dir = data.join("audits").join(format!("{:.0}", gate::now()));
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    let looks = a.flag("looks").unwrap_or("10").parse::<usize>()?;
    let (plan, mut line, mut r, began) = audited(&a, &data, &dir).await?;
    let roots: Vec<String> = r["roots"].as_array().into_iter().flatten().map(Value::to_string).collect();
    let (paper, file) = (lease::read(&data)?, dir.join("audit.json"));
    // The verdict is there before anybody is asked for an opinion, and stays as it is.
    // Whether the agent is still hired is found out only now: when it is not, there is a verdict all the same.
    let agent = match (a.flag("hired"), a.flag("agent")) {
        (Some(_), _) => Some(on_paper(&a, &data).map(|(agent, may, _)| (agent, looks.min(may)))),
        (None, Some(agent)) => Some(living(&a, agent).map(|agent| (agent, looks))),
        _ => None,
    };
    if let (Some(agent), false) = (agent, roots.is_empty()) {
        let mut ask = plan.ask.clone();
        ask["from"] = r["point"].clone();
        ask["before"] = Value::Null;
        ask["attack"] = json!(roots.join(","));
        ask["command"] = json!("true");
        ask["with"] = json!([]);
        let updates = plan.updates.all.iter().map(|u| u.name.clone()).collect();
        let dir = std::fs::canonicalize(&dir)?;
        let asks = async |(agent, looks)| {
            let plan = explain::Plan { ask, updates, agent, looks, dir };
            unless_interrupted(&a, explain::explain(&mut line, &plan)).await
        };
        // An agent may take long, and nobody shall lose the verdict over it.
        std::fs::write(&file, serde_json::to_vec_pretty(&r)?)?;
        eprintln!("uchron: the verdict is there, in {}. Now the agent is asked", file.display());
        let told = match agent {
            Ok(agent) => asks(agent).await,
            Err(e) => Err(e),
        };
        r["agent"] = told.unwrap_or_else(|e| json!({"error": e.to_string()}));
    }
    line.leave().await;
    std::fs::write(&file, serde_json::to_vec_pretty(&r)?)?;
    written_down(&a, &data, "audit", &paper, &dir)?;
    match a.flag("json").is_some() {
        true => println!("{r}"),
        false => println!("\n{}", audit::text(machine, &r, &began)),
    }
    std::process::exit(audit::exit(&r));
}

/// Fills a folder with the security updates that the machine lacks.
async fn updates(raw: &[String]) -> Res<()> {
    let a = Args::parse(raw, &["into", "in", "json"], 1, false)?;
    let socket = a.data(a.word(0, "machine")?).join("control.sock");
    let into = Path::new(a.flag("into").ok_or("updates needs --into FOLDER, one that is not there yet")?);
    let ask = updates::Ask { socket: &socket, inside: a.flag("in"), into };
    let v = gathered(&ask).await?;
    println!("{}", if a.flag("json").is_some() { v.to_string() } else { updates::text(&v, into) });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn identity_command_asks_the_running_watcher() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::net::UnixListener;
        let dir = std::env::temp_dir().join(format!("uchron-identity-wire-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("control.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let gate = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (reader, mut writer) = stream.into_split();
            let mut line = String::new();
            BufReader::new(reader).read_line(&mut line).await.unwrap();
            writer.write_all(b"{\"current\":\"new\",\"previous\":\"old\"}\n").await.unwrap();
            line
        });
        let args = ["shop", "--data", dir.to_str().unwrap()].map(String::from);
        simple("identity", &args).await.unwrap();
        assert_eq!(gate.await.unwrap(), "identity\n");
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[tokio::test]
    async fn identified_patch_cannot_start_on_an_old_watcher() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::net::UnixListener;
        let dir = std::env::temp_dir().join(format!("uchron-old-watcher-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("control.sock");
        let args = [
            "shop",
            "--data",
            dir.to_str().unwrap(),
            "--identified",
            "0123456789abcdef0123456789abcdef",
            "--swap",
            "--from",
            "pnt_1",
            "--",
            "true",
        ]
        .map(String::from);
        assert!(Args::parse(&args, &PATCHING, 1, true).is_ok());
        let listener = UnixListener::bind(&path).unwrap();
        let gate = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (reader, mut writer) = stream.into_split();
            let mut line = String::new();
            BufReader::new(reader).read_line(&mut line).await.unwrap();
            assert!(line.starts_with("patch-identified "), "old watcher would execute: {line}");
            writer.write_all(b"{\"error\":\"unknown command\"}\n").await.unwrap();
        });
        assert!(patch(&args).await.is_err());
        gate.await.unwrap();
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[tokio::test]
    async fn a_patch_that_has_to_survive_a_restart_cannot_go_in_by_an_old_watcher() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let dir = std::env::temp_dir().join(format!("uchron-old-watcher-restart-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let listener = tokio::net::UnixListener::bind(dir.join("control.sock")).unwrap();
        let line = format!("shop --data {} --restart --swap --from pnt_1 -- true", dir.display());
        let line: Vec<String> = line.split(' ').map(String::from).collect();
        let gate = tokio::spawn(async move {
            let (reader, mut writer) = listener.accept().await.unwrap().0.into_split();
            let mut asked = String::new();
            BufReader::new(reader).read_line(&mut asked).await.unwrap();
            writer.write_all(b"{\"error\":\"unknown command\"}\n").await.unwrap();
            asked
        });
        assert!(patch(&line).await.is_err());
        let asked = gate.await.unwrap();
        let ask: Value = serde_json::from_str(asked.strip_prefix("patch-restart ").expect("it would swap")).unwrap();
        assert_eq!((&ask["restart"], &ask["swap"], &ask["command"]), (&json!(true), &json!(true), &json!("true")));
        std::fs::remove_dir_all(dir).unwrap();
        // An audit is told the command that starts the services again by the same word.
        let audit = args(&["shop", "--restart", "service nginx restart"], &["restart", "from"], false).unwrap();
        assert_eq!(audit.flag("restart"), Some("service nginx restart"));
    }

    #[tokio::test]
    async fn guarded_undo_sends_both_identities_to_the_gate() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::net::UnixListener;
        let dir = std::env::temp_dir().join(format!("uchron-guarded-undo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("control.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let gate = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (reader, mut writer) = stream.into_split();
            let mut line = String::new();
            BufReader::new(reader).read_line(&mut line).await.unwrap();
            writer.write_all(b"{\"undone\":true}\n").await.unwrap();
            line
        });
        let args =
            ["shop", "--data", dir.to_str().unwrap(), "--expect-current", "new-id", "--expect-previous", "old-id"]
                .map(String::from);
        simple("undo", &args).await.unwrap();
        let line = gate.await.unwrap();
        let value: Value = serde_json::from_str(line.strip_prefix("undo-identified ").unwrap()).unwrap();
        assert_eq!(value, json!({"current":"new-id", "previous":"old-id"}));
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[tokio::test]
    async fn guarded_keep_sends_both_identities_to_the_gate() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::net::UnixListener;
        let dir = std::env::temp_dir().join(format!("uchron-guarded-keep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("control.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let gate = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (reader, mut writer) = stream.into_split();
            let mut line = String::new();
            BufReader::new(reader).read_line(&mut line).await.unwrap();
            writer.write_all(b"{\"kept\":true}\n").await.unwrap();
            line
        });
        let args =
            ["shop", "--data", dir.to_str().unwrap(), "--expect-current", "new-id", "--expect-previous", "old-id"]
                .map(String::from);
        simple("keep", &args).await.unwrap();
        let line = gate.await.unwrap();
        let value: Value = serde_json::from_str(line.strip_prefix("keep-identified ").unwrap()).unwrap();
        assert_eq!(value, json!({"current":"new-id", "previous":"old-id"}));
        assert!(simple("keep", &args[..4]).await.is_err());
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[tokio::test]
    async fn identified_undo_and_keep_cannot_start_on_an_old_watcher() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::net::UnixListener;
        for command in ["undo", "keep"] {
            let dir = std::env::temp_dir().join(format!("uchron-old-{command}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("control.sock");
            let listener = UnixListener::bind(&path).unwrap();
            let gate = tokio::spawn(async move {
                let (stream, _) = listener.accept().await.unwrap();
                let (reader, mut writer) = stream.into_split();
                let mut line = String::new();
                BufReader::new(reader).read_line(&mut line).await.unwrap();
                let old_would_execute = line.starts_with("undo ") || line.starts_with("keep ");
                if old_would_execute {
                    writer.write_all(b"{\"executed\":true}\n").await.unwrap();
                } else {
                    writer.write_all(b"{\"error\":\"unknown command\"}\n").await.unwrap();
                }
                old_would_execute
            });
            let args =
                ["shop", "--data", dir.to_str().unwrap(), "--expect-current", "new-id", "--expect-previous", "old-id"]
                    .map(String::from);
            let outcome = simple(command, &args).await;
            let executed = gate.await.unwrap();
            assert!(!executed && outcome.is_err(), "old watcher executed guarded {command}");
            std::fs::remove_file(path).unwrap();
            std::fs::remove_dir(dir).unwrap();
        }
    }

    fn args(line: &[&str], known: &[&str], rest: bool) -> Res<Args> {
        Args::parse(&line.iter().map(|w| w.to_string()).collect::<Vec<_>>(), known, 1, rest)
    }

    #[tokio::test]
    async fn a_nightly_audit_takes_no_agent_and_no_point_and_only_that_one_is_told() {
        let run = |more: &'static str| async move {
            let line: Vec<String> =
                format!("shop --data /nowhere/at/all {more}").split(' ').map(String::from).collect();
            audit(&line).await.unwrap_err().to_string()
        };
        for more in ["--from now", "--hired", "--agent x", "--looks 3", "--agent-image x", "--model-at x"] {
            let e = run(Box::leak(format!("--nightly {more}").into_boxed_str())).await;
            assert!(e.contains(more.split(' ').next().unwrap()) && e.contains("does not go with --nightly"), "{e}");
        }
        assert!(run("--tell mail").await.contains("give --nightly as well"));
    }

    /// The command that an audit ends with is for somebody to copy: a shell and `uchron patch` have to take it as meant.
    #[tokio::test]
    async fn the_line_that_an_audit_ends_with_is_one_that_uchron_takes() {
        let restart = "svc 'nginx' && svc php";
        let plan = audit::Plan {
            ask: json!({"from": "pnt_1", "accept": "change:it's=>its,path:/x", "attack": "none"}),
            restart: Some(restart.into()),
            updates: audit::Updates {
                all: vec![audit::Update { name: "a".into(), files: vec!["/u/it's a.deb".into()], note: None }],
                ..Default::default()
            },
            script: "/a/uchron-update.sh".into(),
            patch: format!("uchron patch {} --data {}", named("a shop"), quoted("/tmp/a b")),
        };
        let r = json!({"run": 1, "fine": true, "point": "pnt_1", "patch": {"exit": 0, "said": ""}, "candidate": {"replayed": 9}});
        let line = audit::audit(&plan, async |_| Ok(r.clone())).await.unwrap()["put_in"].as_str().unwrap().to_string();
        let shell = format!("set -- {line}\nfor word; do printf '%s\\0' \"$word\"; done");
        let words = std::process::Command::new("sh").args(["-c", &shell]).output().unwrap().stdout;
        let words: Vec<String> = String::from_utf8(words).unwrap().split_terminator('\0').map(String::from).collect();
        assert_eq!(words[..3], ["uchron", "patch", "a shop"]);
        let a = Args::parse(&words[2..], &PATCHING, 1, true).map_err(|e| e.to_string()).unwrap();
        let again = format!("UCHRON_RESTART={} sh uchron-update.sh again", quoted(restart));
        assert_eq!((a.flag("baseline"), a.flag("data")), (Some(again.as_str()), Some("/tmp/a b")), "{line}");
        assert_eq!(a.flag("with"), Some("/u/it's a.deb\n/a/uchron-update.sh"));
        assert_eq!((a.flag("accept"), a.flag("swap")), (Some("change:it's=>its,path:/x"), Some("")));
        assert_eq!(a.rest, [format!("UCHRON_RESTART={} sh uchron-update.sh", quoted(restart))]);
    }

    #[test]
    fn a_gate_that_leaves_a_machine_out_does_not_begin_anew_without_a_word() {
        let dir = std::env::temp_dir().join(format!("uchron-machines-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let same = |names: &str| {
            let names: Vec<String> = names.split(' ').map(String::from).collect();
            same_machines(&dir, &names).map_err(|e| e.to_string())
        };
        assert!(same("shop").is_ok(), "nothing was watched here before");
        std::fs::write(dir.join(MACHINES), "shop\ndb\nmail").unwrap();
        assert!(same("shop db mail").is_ok());
        for other in ["shop", "shop db", "shop mail db", "shop db mail queue"] {
            let e = same(other).unwrap_err();
            assert!(e.contains("uchron watch shop --with db --with mail."), "{e}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_a_command_does_not_know_is_not_passed_over() {
        let known = ["keep-daily", "swap"];
        let a = args(&["shop", "--keep-daily", "30d", "--swap", "--data=/x"], &known, false).unwrap();
        assert_eq!((a.flag("keep-daily"), a.flag("swap"), a.flag("data")), (Some("30d"), Some(""), Some("/x")));
        for wrong in [
            &["shop", "--keep-dayly", "30d"][..], // misspelt
            &["shop", "--swap=false"],            // would have swapped
            &["shop", "sh", "fix.sh"],            // the -- is missing
            &["shop", "--", "ls"],                // it takes no command
            &["shop", "--keep-daily"],            // its value is missing
        ] {
            assert!(args(wrong, &known, false).is_err(), "{wrong:?}");
        }
        assert!(args(&["shop", "--", "ls"], &known, true).is_ok());
    }

    #[test]
    fn the_command_reaches_the_twin_as_it_was_typed() {
        let typed = |words: &[&str]| command(&words.iter().map(|w| w.to_string()).collect::<Vec<_>>());
        assert_eq!(
            typed(&["apt-get install -y ./*.deb && nginx -s reload"]),
            "apt-get install -y ./*.deb && nginx -s reload"
        );
        assert_eq!(typed(&["sh", "fix.sh"]), "sh fix.sh");
        assert_eq!(typed(&["sh", "-c", "echo a  b; it's"]), r"sh -c 'echo a  b; it'\''s'");
        let line = typed(&["printf", "%s|", "a b", "", "$HOME", "it's"]);
        let out = std::process::Command::new("sh").arg("-c").arg(line).output().unwrap();
        assert_eq!(String::from_utf8(out.stdout).unwrap(), "a b||$HOME|it's|");
    }
}
