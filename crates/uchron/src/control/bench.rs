//! What the control socket does for `bench`: a twin of the newest point, or of the first, for as long as the client stays. Each line after
//! the first is a `look` with one command, or a `put` with files of this computer, both as a JSON list of texts. `done`
//! ends it, and is answered when the twin is cleared away.

use super::{Lines, attended, send};
use crate::{
    Res,
    flow::{Bench, Flow},
};
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::net::unix::OwnedWriteHalf;

pub async fn bench(flow: &Arc<Flow>, rest: &str, lines: &mut Lines, wr: &mut OwnedWriteHalf) -> Res<()> {
    let ask: Value = if rest.trim().is_empty() { Value::Null } else { serde_json::from_str(rest)? };
    let slot = flow.slot().await?;
    let run = slot.first;
    let sits = async {
        let opened =
            attended(lines, wr, async |to| flow.bench(ask["in"].as_str(), ask["first"] == true, to).await).await;
        let (bench, brief) = match opened {
            Ok(Ok(opened)) => opened,
            // A birth that was broken off may still come about. One that failed has cleared away after itself.
            failed => {
                flow.clear(run, failed.is_err()).await;
                return Err(failed.and_then(|failed| failed.map(drop)).err().unwrap_or("no bench was opened".into()));
            }
        };
        let sat = looks(&bench, brief, lines, wr).await;
        bench.end(sat.is_err()).await;
        sat
    };
    flow.giving_way(slot, sits).await?;
    let _ = send(wr, &json!({"ended": true})).await; // only now can another flow begin
    Ok(())
}

async fn looks(bench: &Bench, brief: Value, lines: &mut Lines, wr: &mut OwnedWriteHalf) -> Res<()> {
    send(wr, &brief).await?;
    while let Some(line) = lines.next_line().await? {
        let (word, text) = line.split_once(' ').unwrap_or((&line, ""));
        let texts: Vec<String> = serde_json::from_str(text).unwrap_or_default();
        if word == "done" {
            break;
        }
        let answer = match (word, texts.as_slice()) {
            ("look", [command]) => attended(lines, wr, async |_| bench.look(command).await).await?,
            ("put", files @ [_, ..]) => attended(lines, wr, async |_| bench.put(files).await)
                .await?
                .unwrap_or_else(|e| json!({"error": e.to_string()})),
            _ => json!({"error": format!("a bench knows look [\"COMMAND\"] and put [\"FILE\", …], not {word:?}")}),
        };
        send(wr, &answer).await?;
    }
    Ok(())
}
