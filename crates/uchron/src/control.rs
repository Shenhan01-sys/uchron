//! The control socket, next to the journal: how every other command reaches a running `uchron watch`. One command per
//! line. A command that takes a while sends `{"say": ...}` lines as it goes; the last line is the answer. Only the
//! gate's owner may use it.

use crate::{
    Res,
    flow::{AT_ONCE, Flow, PatchAsk, Say, Start},
    gate::Gate,
    rules::Rule,
};
use serde_json::{Value, json};
use std::{fs, io, os::unix::fs::PermissionsExt, path::Path, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream, unix::OwnedWriteHalf},
    sync::mpsc,
};

const LONGEST_HOLD_MS: u64 = 60_000;

pub fn listen(gate: Arc<Gate>, flow: Option<Arc<Flow>>, path: &Path) -> io::Result<()> {
    if path.exists() {
        fs::remove_file(path)?;
    }
    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    tokio::spawn(async move {
        while let Ok((s, _)) = listener.accept().await {
            let (gate, flow) = (gate.clone(), flow.clone());
            tokio::spawn(async move {
                let _ = answer(gate, flow, s).await;
            });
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
            ("point" | "points" | "requests" | "patch" | "undo" | "keep" | "report", None) => json!({"error":
                "this gate watches a machine virtax does not know here, so it can only hold and tell its status"}),
            ("points", Some(flow)) => flow.list().await.unwrap_or_else(|e| json!({"error": e.to_string()})),
            ("requests", Some(flow)) => requests(flow, rest).await.unwrap_or_else(|e| json!({"error": e.to_string()})),
            ("report", Some(flow)) => flow.last_report().unwrap_or_else(|e| json!({"error": e.to_string()})),
            ("point" | "patch" | "undo" | "keep", Some(flow)) => long(flow.clone(), word, rest, &mut wr).await,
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
        anew: v["anew"] == true,
        at_once: v["at_once"].as_u64().map_or(AT_ONCE, |n| n.clamp(1, 64) as usize),
        command: v["command"].as_str().filter(|c| !c.trim().is_empty()).ok_or("patch needs a command")?.to_string(),
    })
}

/// A command that takes a while. It runs on its own, so a client that goes away does not stop it halfway, and what it
/// says on the way is passed on as it comes.
async fn long(flow: Arc<Flow>, word: &str, rest: &str, wr: &mut OwnedWriteHalf) -> Value {
    let ask = match word {
        "patch" => match patch_ask(rest) {
            Ok(ask) => Some(ask),
            Err(e) => return json!({"error": e.to_string()}),
        },
        _ => None,
    };
    let word = word.to_string();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let job = tokio::spawn(async move {
        let to = Say::new(tx);
        match (word.as_str(), ask) {
            ("patch", Some(ask)) => flow.patch(ask, &to).await,
            ("point", _) => flow.point(false, &to).await,
            ("undo", _) => flow.undo(&to).await,
            _ => flow.keep(&to).await,
        }
    });
    while let Some(said) = rx.recv().await {
        let _ = send(wr, &json!({ "say": said })).await; // a client that left misses the news; the flow goes on
    }
    match job.await {
        Ok(Ok(done)) => done,
        Ok(Err(e)) => json!({"error": e.to_string()}),
        Err(e) => json!({"error": format!("the flow broke off: {e}")}),
    }
}

/// Sends one command to a running gate. What it says on the way goes to `heard`; the last line is its answer.
pub async fn ask(path: &Path, command: &str, mut heard: impl FnMut(&str)) -> io::Result<Value> {
    let s = UnixStream::connect(path)
        .await
        .map_err(|e| io::Error::new(e.kind(), format!("no gate answers at {}: {e}", path.display())))?;
    let (rd, mut wr) = s.into_split();
    wr.write_all(format!("{command}\n").as_bytes()).await?;
    let mut lines = BufReader::new(rd).lines();
    while let Some(line) = lines.next_line().await? {
        let v: Value = serde_json::from_str(&line).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        match v.get("say").and_then(Value::as_str) {
            Some(said) => heard(said),
            None => return Ok(v),
        }
    }
    Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the gate went away before it answered"))
}
