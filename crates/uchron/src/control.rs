//! The control socket, next to the journal: how every other command reaches a running `uchron watch`. One command per
//! line. A command that takes a while sends `{"say": ...}` lines as it goes; the last line is the answer. Only the
//! gate's owner may use it.

mod bench;

use crate::{
    Res,
    flow::{AT_ONCE, BlameAsk, Exam, Flow, Page, PatchAsk, Say, Sign, Sitting, Start},
    gate::{Gate, now},
    lease,
    mend::plainly,
    rules::Rule,
};
use serde_json::{Value, json};
use std::{fs, io, os::unix::fs::PermissionsExt, path::Path, sync::Arc, thread, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{
        UnixListener, UnixStream,
        unix::{OwnedReadHalf, OwnedWriteHalf},
    },
    runtime::Handle,
    sync::{mpsc, oneshot},
};

const LONGEST_HOLD_MS: u64 = 60_000;
fn undo_request(text: &str) -> Res<(bool, Option<(String, String)>)> {
    match text.trim() {
        "" => return Ok((false, None)),
        "anyway" => return Ok((true, None)),
        _ => {}
    }
    let v: Value = serde_json::from_str(text)?;
    let object = v.as_object().ok_or("guarded undo needs two machine identities")?;
    if object.len() != 2 {
        return Err("guarded undo needs two machine identities".into());
    }
    let id = |name: &str| -> Res<String> {
        let value = object.get(name).and_then(Value::as_str).ok_or("missing machine identity")?;
        if value.is_empty() || value.len() > 200 || value.chars().any(char::is_control) {
            return Err("invalid machine identity".into());
        }
        Ok(value.into())
    };
    Ok((false, Some((id("current")?, id("previous")?))))
}
/// How many patches are tried side by side at most, each in a twin of its own.
pub const ABREAST: usize = 3;

/// How much a flow may have on the stack of its thread. The usual 2 MiB were nearly used up, and a gate whose thread needs
/// more is gone, with every visitor in it. Only what is used takes memory.
const STACK: usize = 16 << 20;

/// Does work on a thread of its own. A flow that holds thousands of answers against each other thinks for seconds without
/// a pause, and while one of the threads that serve visitors does that, the others may not hear of anything new.
fn aside<T: Send + 'static>(work: impl Future<Output = T> + Send + 'static) -> oneshot::Receiver<T> {
    let ((tx, rx), runtime, work) = (oneshot::channel(), Handle::current(), Box::pin(work));
    let work = move || {
        let _ = tx.send(runtime.block_on(work)); // nobody has to wait for it
    };
    thread::Builder::new().stack_size(STACK).spawn(work).expect("a thread for a command");
    rx
}

pub fn listen(gate: Arc<Gate>, flow: Option<Arc<Flow>>, path: &Path) -> io::Result<()> {
    if path.exists() {
        fs::remove_file(path)?;
    }
    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    tokio::spawn(async move {
        while let Ok((s, _)) = listener.accept().await {
            let (gate, flow) = (gate.clone(), flow.clone());
            drop(aside(async move { answer(gate, flow, s).await }));
        }
    });
    Ok(())
}

async fn send(wr: &mut OwnedWriteHalf, v: &Value) -> io::Result<()> {
    wr.write_all(format!("{v}\n").as_bytes()).await
}

async fn answer(gate: Arc<Gate>, flow: Option<Arc<Flow>>, s: UnixStream) -> io::Result<()> {
    let (rd, mut wr) = s.into_split();
    let mut lines = BufReader::new(rd).lines();
    while let Some(line) = lines.next_line().await? {
        let line = line.trim();
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        let reply = match (word, &flow) {
            ("status", flow) => {
                let mut status = gate.status();
                status["points_trouble"] = json!(flow.as_ref().and_then(|f| f.trouble()));
                status
            }
            ("hold", _) => hold(&gate, rest).await,
            (
                "point" | "points" | "requests" | "patch" | "patch-identified" | "patch-restart" | "rehearse" | "blame"
                | "exam" | "bench" | "undo" | "keep" | "undo-identified" | "keep-identified" | "dismiss" | "identity",
                None,
            ) => {
                json!({"error":
                "this gate watches a machine virtax does not know here, so it can only hold and tell its status"})
            }
            ("points", Some(flow)) => flow.list().await.unwrap_or_else(|e| json!({"error": e.to_string()})),
            ("identity", Some(flow)) => {
                flow.identity_snapshot().await.unwrap_or_else(|e| json!({"error": e.to_string()}))
            }
            ("requests", Some(flow)) => requests(flow, rest).await.unwrap_or_else(|e| json!({"error": e.to_string()})),
            ("exam", Some(flow)) => match exam(flow, rest, &mut lines, &mut wr).await {
                Ok(()) => return Ok(()),
                Err(e) => json!({"error": e.to_string()}),
            },
            ("dismiss", Some(flow)) => json!({"stopped": flow.break_off("the agent was dismissed", true)}),
            ("rehearse", Some(flow)) => {
                rehearse(flow, rest, &mut lines, &mut wr).await.unwrap_or_else(|e| json!({"error": e.to_string()}))
            }
            ("bench", Some(flow)) => match bench::bench(flow, rest, &mut lines, &mut wr).await {
                Ok(()) => return Ok(()),
                Err(e) => json!({"error": e.to_string()}),
            },
            (
                "point" | "patch" | "patch-identified" | "patch-restart" | "blame" | "undo" | "keep"
                | "undo-identified" | "keep-identified",
                Some(flow),
            ) => long(flow.clone(), word, rest, &mut wr).await,
            _ => json!({"error": format!("unknown command {line:?}")}),
        };
        send(&mut wr, &reply).await?;
    }
    Ok(())
}

async fn hold(gate: &Gate, ms: &str) -> Value {
    match ms.trim().parse::<u64>() {
        Ok(ms) if ms <= LONGEST_HOLD_MS => {
            let ((), held) = gate.hold(|| tokio::time::sleep(Duration::from_millis(ms))).await;
            json!({"waited_ms": held.waited.as_secs_f64() * 1e3, "held_ms": held.held.as_secs_f64() * 1e3})
        }
        _ => json!({"error": format!("hold takes milliseconds, at most {LONGEST_HOLD_MS}")}),
    }
}

async fn requests(flow: &Flow, text: &str) -> Res<Value> {
    let v: Value = serde_json::from_str(text)?;
    flow.asked(v["since"].as_f64().unwrap_or(0.0), &Rule::attack(v["only"].as_str().unwrap_or("none"))?).await
}

fn patch_ask(text: &str) -> Res<PatchAsk> {
    let v: Value = serde_json::from_str(text)?;
    let words = |k: &str| v[k].as_str().unwrap_or("none").to_string();
    let (accepting, attacking) = (words("accept"), words("attack"));
    Ok(PatchAsk {
        from: match (v["before"].as_f64(), v["from"].as_str()) {
            (Some(at), _) => Start::Before(at),
            (None, None | Some("now")) => Start::Now,
            (None, Some(id)) => Start::Id(id.to_string()),
        },
        swap: v["swap"].as_bool().unwrap_or(false),
        accept: Rule::parse(&accepting)?,
        attack: Rule::attack(&attacking)?,
        attacking,
        with: v["with"].as_array().into_iter().flatten().filter_map(Value::as_str).map(Into::into).collect(),
        accepting,
        inside: v["in"].as_str().map(str::to_string),
        anew: v["anew"] == true,
        baseline: v["baseline"].as_str().map(str::to_string),
        until: v["until"].as_u64(),
        event: match v["event"].as_str() {
            Some(e) if e.len() == 32 && e.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) => Some(e.into()),
            Some(_) => return Err("the number of a patch has to be 32 signs of 0 to 9 and a to f".into()),
            None => None,
        },
        restart: v["restart"] == true,
        at_once: at_once(&v),
        command: v["command"].as_str().filter(|c| !c.trim().is_empty()).ok_or("patch needs a command")?.to_string(),
    })
}

fn blame_ask(text: &str) -> Res<BlameAsk> {
    let v: Value = serde_json::from_str(text)?;
    let sign = match (v["shows"].as_str(), v["lacks"].as_str()) {
        (Some(text), None) => Sign::new(true, text),
        (None, Some(text)) => Sign::new(false, text),
        _ => return Err("blame takes a text that a page --shows, or one that it --lacks".into()),
    };
    Ok(BlameAsk {
        sign,
        page: match (v["page"].as_u64(), v["page"].as_str()) {
            (Some(no), _) => Page::Of(no),
            (None, Some(target)) => Page::Target(target.to_string()),
            _ => Page::Any,
        },
        since: v["since"].as_f64().unwrap_or(0.0),
        at_once: at_once(&v),
    })
}

fn at_once(v: &Value) -> usize {
    v["at_once"].as_u64().map_or(AT_ONCE, |n| n.clamp(1, 64) as usize)
}

type Lines = tokio::io::Lines<BufReader<OwnedReadHalf>>;

/// Does something that takes a while for a client that stays: what is said on the way is passed on, and when the client
/// goes away, or has more to say than its turn, it is left undone.
async fn attended<T>(lines: &mut Lines, wr: &mut OwnedWriteHalf, work: impl AsyncFnOnce(&Say) -> T) -> Res<T> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let to = Say::new(tx);
    let work = work(&to);
    tokio::pin!(work);
    loop {
        tokio::select! {
            done = &mut work => {
                while let Ok(said) = rx.try_recv() {
                    send(wr, &json!({ "say": said })).await?;
                }
                return Ok(done);
            }
            Some(said) = rx.recv() => send(wr, &json!({ "say": said })).await?,
            gone = lines.next_line() => return Err(format!("the client went away ({gone:?})").into()),
        }
    }
}

/// A patch without a swap, for a client that nobody waits for. It is over when the client goes away, and when somebody
/// else wants something of this gate.
async fn rehearse(flow: &Arc<Flow>, rest: &str, lines: &mut Lines, wr: &mut OwnedWriteHalf) -> Res<Value> {
    let ask = patch_ask(rest)?;
    let slot = flow.slot().await?;
    let first = slot.first;
    match attended(lines, wr, async |to| flow.rehearse(ask, slot, to).await).await {
        Ok(done) => done,
        Err(e) => {
            flow.clear(first, true).await;
            Err(e)
        }
    }
}

/// An exam lasts for as long as its client stays. After the brief, each line is a `look` with a command or an `attempt`
/// with patches to try side by side, both as a JSON list of texts, and each gets an answer. `done` ends it, and is
/// answered when every twin is cleared away.
async fn exam(flow: &Arc<Flow>, rest: &str, lines: &mut Lines, wr: &mut OwnedWriteHalf) -> Res<()> {
    let ask = patch_ask(rest)?;
    let turn = flow.turn_for(&ask).await?;
    let (run, _one, sitting) = (turn.run, turn.one.clone(), flow.sitting());
    let mut opened = false;
    let sits = async {
        let (mut exam, brief) = attended(lines, wr, async |to| flow.sit(ask, turn, to).await).await??;
        opened = true;
        questions(&mut exam, brief, &sitting, lines, wr).await
    };
    let over = tokio::select! {
        sat = sits => Ok(sat),
        why = sitting.over() => Err(why),
        why = flow.overflow() => Err(why),
    };
    let sat = match over {
        Ok(sat) => sat,
        Err(why) => {
            flow.clear_at_once(run).await;
            return Err(why.into()); // which is the answer to whatever is asked now
        }
    };
    flow.clear(run, sat.is_err()).await;
    if opened {
        let _ = send(wr, &json!({"ended": true})).await; // only now can another flow begin
    }
    sat
}

/// What a room is to be made of. That of a hired agent stands in the paper it is hired by, and not in what is asked.
fn room(flow: &Flow, text: &str, sitting: &Sitting) -> Res<crate::flow::room::Plan> {
    let mut v: Value = serde_json::from_str(text)?;
    if v["hired"] == true {
        // First of all: whoever dismisses it while its files are read would find nobody to stop.
        sitting.hired_until(f64::INFINITY);
        let mut paper = lease::plan(flow.dir(), flow.name(), now())?;
        paper["dir"] = v["dir"].clone();
        sitting.hired_until(paper["until"].as_f64().unwrap_or(0.0));
        v = paper;
    }
    crate::flow::room::Plan::read(&v)
}

async fn questions(
    exam: &mut Exam,
    brief: Value,
    sitting: &Sitting,
    lines: &mut Lines,
    wr: &mut OwnedWriteHalf,
) -> Res<()> {
    send(wr, &brief).await?;
    while let Some(line) = lines.next_line().await? {
        let (word, text) = line.split_once(' ').unwrap_or((&line, ""));
        let texts: Vec<String> = serde_json::from_str(text).unwrap_or_default();
        if word == "done" {
            break;
        }
        let answer = match (word, texts.as_slice()) {
            ("look", [command]) => attended(lines, wr, async |_| exam.look(command).await).await?,
            ("attempt", patches @ [_, ..]) if patches.len() <= ABREAST => {
                match attended(lines, wr, async |to| exam.attempt(patches, to).await).await? {
                    Ok(tried) => json!({"tried": tried}),
                    Err(e) => json!({"error": e.to_string()}),
                }
            }
            ("room", _) => match room(exam.flow(), text, sitting) {
                Err(e) => json!({"error": e.to_string()}),
                Ok(plan) => match attended(lines, wr, async |_| exam.open_room(&plan).await).await? {
                    Ok(()) => json!({"open": true}),
                    Err(e) => json!({"error": format!("the agent has no room: {e}")}),
                },
            },
            ("ask", [told]) => attended(lines, wr, async |_| exam.ask(told).await).await?,
            _ => json!({"error": format!("an exam knows look [\"COMMAND\"] and attempt [\"PATCH\", …], not {word:?}")}),
        };
        send(wr, &answer).await?;
    }
    Ok(())
}

/// What a command that takes a while is asked for, when that is more than a word.
enum Ask {
    Patch(PatchAsk),
    Blame(BlameAsk),
    Nothing,
}

/// A command that takes a while. It runs on its own, so a client that goes away does not stop it halfway, and what it
/// says on the way is passed on as it comes.
async fn long(flow: Arc<Flow>, word: &str, rest: &str, wr: &mut OwnedWriteHalf) -> Value {
    let (anyway, expected) = match word {
        "undo" | "keep" | "undo-identified" | "keep-identified" => match undo_request(rest) {
            Ok((_, None)) if word.ends_with("-identified") => return json!({"error": "both identities are required"}),
            Ok((true, _)) if word == "keep" || word == "keep-identified" => {
                return json!({"error": "keep does not take anyway"});
            }
            Ok(request) => request,
            Err(e) => return json!({"error": e.to_string()}),
        },
        _ => (false, None),
    };
    let ask = match word {
        "patch" | "patch-restart" => patch_ask(rest).map(Ask::Patch),
        "patch-identified" => patch_ask(rest)
            .and_then(|ask| ask.event.is_some().then_some(ask).ok_or("it needs a number of its own".into()))
            .map(Ask::Patch),
        "blame" => blame_ask(rest).map(Ask::Blame),
        _ => Ok(Ask::Nothing),
    };
    let ask = match ask {
        Ok(ask) => ask,
        Err(e) => return json!({"error": e.to_string()}),
    };
    let word = word.to_string();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let job = aside(async move {
        let to = Say::new(tx);
        match (word.as_str(), ask) {
            (_, Ask::Patch(ask)) => flow.patch(ask, &to).await,
            (_, Ask::Blame(ask)) => flow.blame(ask, &to).await,
            ("point", _) => flow.point(false, &to).await,
            ("undo" | "undo-identified", _) => match expected.as_ref() {
                Some((current, previous)) => flow.undo_when(anyway, Some((current, previous)), &to).await,
                None => flow.undo(anyway, &to).await,
            },
            _ => match expected.as_ref() {
                Some((current, previous)) => flow.keep_when(Some((current, previous)), &to).await,
                None => flow.keep(&to).await,
            },
        }
    });
    while let Some(said) = rx.recv().await {
        let _ = send(wr, &json!({ "say": said })).await; // a client that left misses the news; the flow goes on
    }
    match job.await {
        Ok(Ok(done)) => done,
        Ok(Err(e)) => json!({"error": e.to_string()}),
        Err(_) => json!({"error": "the flow broke off: the gate's own output says why"}),
    }
}

/// A line to a running gate.
pub struct Line {
    lines: Lines,
    wr: OwnedWriteHalf,
}

impl Line {
    pub async fn open(path: &Path) -> io::Result<Self> {
        let s = UnixStream::connect(path)
            .await
            .map_err(|e| io::Error::new(e.kind(), format!("no gate answers at {}: {e}", path.display())))?;
        let (rd, wr) = s.into_split();
        Ok(Line { lines: BufReader::new(rd).lines(), wr })
    }

    /// Sends one command. What the gate says on the way goes to `heard`; the last line is its answer.
    pub async fn ask(&mut self, command: &str, mut heard: impl FnMut(&str)) -> io::Result<Value> {
        self.wr.write_all(format!("{command}\n").as_bytes()).await?;
        while let Some(line) = self.lines.next_line().await? {
            let v: Value = serde_json::from_str(&line).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            match v.get("say").and_then(Value::as_str) {
                Some(said) => heard(&plainly(said)),
                None => return Ok(v),
            }
        }
        Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the gate went away before it answered"))
    }
}

/// How long whoever leaves an exam in the middle waits for the gate to clear up behind it.
const CLEARED: Duration = Duration::from_secs(60);

impl Line {
    /// Says that nothing more is asked, and waits until the gate is done with whatever it was at. What an agent did goes on
    /// being written down until then.
    pub async fn leave(self) {
        let Line { mut lines, wr } = self;
        drop(wr);
        let _ = tokio::time::timeout(CLEARED, async { while let Ok(Some(_)) = lines.next_line().await {} }).await;
    }
}

/// Sends one command to a running gate, on a line of its own.
pub async fn ask(path: &Path, command: &str, heard: impl FnMut(&str)) -> io::Result<Value> {
    Line::open(path).await?.ask(command, heard).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use tokio::net::{TcpListener, TcpStream};

    #[test]
    fn guarded_undo_requires_two_nonempty_identities_and_keeps_old_forms() {
        assert_eq!(undo_request("").unwrap(), (false, None));
        assert_eq!(undo_request("anyway").unwrap(), (true, None));
        assert_eq!(
            undo_request(r#"{"current":"new","previous":"old"}"#).unwrap(),
            (false, Some(("new".into(), "old".into())))
        );
        for bad in [r#"{"current":"new"}"#, r#"{"current":"","previous":"old"}"#, "other"] {
            assert!(undo_request(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_patch_takes_a_number_of_its_own_and_nothing_else_in_its_place() {
        let number = "0123456789abcdef0123456789abcdef";
        let ask = |event: Value| patch_ask(&json!({"command": "true", "event": event}).to_string());
        assert_eq!(ask(json!(number)).unwrap().event.as_deref(), Some(number));
        assert_eq!(ask(Value::Null).unwrap().event, None);
        for bad in ["", "0123", &number.to_uppercase(), &format!("{number}0"), &number.replace('0', "/")] {
            assert!(ask(json!(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_restart_is_only_tried_when_somebody_asks_for_it() {
        let ask = |more: Value| {
            let mut ask = json!({"command": "true"});
            ask.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            patch_ask(&ask.to_string()).unwrap().restart
        };
        assert!(!ask(json!({})), "an older client does not know of it");
        assert!(!ask(json!({"restart": false})) && ask(json!({"restart": true})));
        assert!(!ask(json!({"restart": "systemctl restart nginx"})), "that is what an audit calls the command for it");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_flow_that_thinks_hard_keeps_no_visitor_waiting() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                tokio::spawn(async move { s.write_all(b"ok").await });
            }
        });
        // Whoever comes is in the hands of the runtime's threads, like a visitor of the gate.
        let visitor = tokio::spawn(async move {
            let mut longest = Duration::ZERO;
            for _ in 0..100 {
                let came = Instant::now();
                TcpStream::connect(addr).await.unwrap().readable().await.unwrap();
                tokio::time::sleep(Duration::from_millis(10)).await;
                longest = longest.max(came.elapsed());
            }
            longest
        });
        let thought = aside(async {
            for _ in 0..5 {
                tokio::time::sleep(Duration::from_millis(20)).await;
                thread::sleep(Duration::from_millis(400)); // as good as thinking
            }
            "done"
        });
        let longest = visitor.await.unwrap();
        assert!(longest < Duration::from_millis(200), "somebody waited {longest:?}");
        assert_eq!(thought.await, Ok("done"));
        assert!(aside::<()>(async { panic!("a flow that breaks off") }).await.is_err());
    }

    #[tokio::test]
    async fn whoever_leaves_an_exam_in_the_middle_waits_until_the_gate_is_done_with_it() {
        let path = std::env::temp_dir().join(format!("uchron-leave-{}", std::process::id()));
        let _ = fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let gate = tokio::spawn(async move {
            let (rd, mut wr) = listener.accept().await.unwrap().0.into_split();
            let mut lines = BufReader::new(rd).lines();
            while lines.next_line().await.unwrap().is_some() {}
            tokio::time::sleep(Duration::from_millis(300)).await; // it clears up
            let _ = send(&mut wr, &json!({"ended": true})).await;
            Instant::now()
        });
        let mut line = Line::open(&path).await.unwrap();
        let asked = tokio::time::timeout(Duration::from_millis(50), line.ask("ask", |_| ())).await;
        assert!(asked.is_err(), "somebody pressed Ctrl-C while the agent thought");
        line.leave().await;
        let left = Instant::now();
        assert!(gate.await.unwrap() <= left, "it left before the gate was done");
        fs::remove_file(&path).unwrap();
    }
}
