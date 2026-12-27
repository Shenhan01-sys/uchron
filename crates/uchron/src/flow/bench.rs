//! A bench: one twin of the newest point, to ask what the machine would say, instead of asking the machine. Nothing is
//! replayed into it, nothing is compared, and nothing in here can swap. It is gone when whoever asked for it is.

use super::{BUSY, Flow, Say, say};
use crate::{Res, points, record::Point};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::OwnedMutexGuard;

/// Where the files that are put on the bench are, and where every command runs.
const FOLDER: &str = "/root/uchron-bench";
/// How long one command may take: apt reads all of its lists anew, on a machine that may have a single processor.
const LOOK: Duration = Duration::from_secs(300);
/// How long a newborn twin may take until something can be run in it.
const WAKES: Duration = Duration::from_secs(30);

pub struct Bench {
    flow: Arc<Flow>,
    /// The twin, or the one of its machines that was asked for.
    machine: String,
    run: u64,
    _one: OwnedMutexGuard<()>,
}

/// The right to open a bench: no other flow runs, and its twin is that of this run.
pub struct BenchTurn {
    one: OwnedMutexGuard<()>,
    pub run: u64,
}

/// The newest point of the machine that answers now. One of the machine before the last swap would tell what that lacked.
fn newest<'a>(points: &'a [Point], here: &str, name: &str) -> Res<&'a Point> {
    points.iter().filter(|p| p.of.as_deref() == Some(here)).max_by_key(|p| p.next).ok_or_else(|| {
        format!("there is no point of the machine that answers now to look at: uchron point {name} takes one").into()
    })
}

impl Flow {
    pub async fn bench_turn(&self) -> Res<BenchTurn> {
        let one = self.one.clone().try_lock_owned().map_err(|_| BUSY)?;
        self.count_on().await?;
        Ok(BenchTurn { one, run: self.next_run() })
    }

    /// Opens a bench. It clears nothing away when it fails: that is for [`Flow::clear`].
    pub async fn bench(self: &Arc<Self>, inside: Option<&str>, turn: BenchTurn, to: &Say) -> Res<(Bench, Value)> {
        let up = self.gate.upstream();
        self.virt.one_of(&up.id, inside)?;
        let (point, born) = {
            let _points = self.points.lock().await;
            let point = newest(&self.points().await?, &up.is(), &self.name)?.clone();
            if let Some(full) = self.full().await? {
                return Err(format!("no twin is born: {full}").into());
            }
            *self.in_use.lock().unwrap_or_else(|e| e.into_inner()) = Some(point.id.clone());
            say(to, format!("a twin is born from {}, from {}, shut in by itself", point.id, points::shown(point.at)));
            let born = self.virt.twin(&point.id, &format!("{}-bench-{}", self.name, turn.run)).await?;
            (point, born)
        };
        if !born.shut_in {
            return Err("virtax reads back a way out for the twin, so nothing is asked of it".into());
        }
        let bench = Bench {
            flow: self.clone(),
            machine: self.virt.one_of(&born.id, inside)?.to_string(),
            run: turn.run,
            _one: turn.one,
        };
        bench.awake().await?;
        let name = inside.unwrap_or(&self.name);
        Ok((bench, json!({"machine": name, "point": point.id, "at": point.at})))
    }
}

impl Bench {
    async fn awake(&self) -> Res<()> {
        let until = Instant::now() + WAKES;
        loop {
            let tried = self.exec(&format!("mkdir -p {FOLDER}"), None).await;
            match tried {
                Ok((Some(0), _)) => return Ok(()),
                _ if Instant::now() < until => tokio::time::sleep(Duration::from_millis(200)).await,
                Ok((code, said)) => return Err(format!("nothing runs in the twin (exit {code:?}): {said}").into()),
                Err(e) => return Err(format!("nothing runs in the twin: {e}").into()),
            }
        }
    }

    async fn exec(&self, command: &str, folder: Option<&str>) -> Res<(Option<i32>, String)> {
        tokio::time::timeout(LOOK, self.flow.virt.exec(&self.machine, command, folder))
            .await
            .map_err(|_| format!("it did not end within {} seconds", LOOK.as_secs()))?
    }

    /// Runs a command beside the files that were put here, and gives all it said, as it said it.
    pub async fn look(&self, command: &str) -> Value {
        match self.exec(command, Some(FOLDER)).await {
            Ok((code, said)) => json!({"exit": code, "said": said}),
            Err(e) => json!({"exit": null, "said": format!("it could not be run: {e}")}),
        }
    }

    /// Carries files in, each under its own name.
    pub async fn put(&self, files: &[String]) -> Res<Value> {
        for file in files.iter().map(PathBuf::from) {
            let name = file.file_name().and_then(|n| n.to_str()).ok_or("put needs the name of a file")?;
            let bytes = tokio::fs::read(&file).await.map_err(|e| format!("{}: {e}", file.display()))?;
            self.flow.virt.put(&self.machine, FOLDER, name, &bytes).await?;
        }
        Ok(json!({"put": files.len()}))
    }

    /// Clears the twin away. `broken_off` tells that something may still be at it.
    pub async fn end(self, broken_off: bool) {
        self.flow.clear(self.run, broken_off).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bench_is_of_the_newest_point_of_the_machine_that_answers_now() {
        let point =
            |next: u64, of: &str| Point { id: format!("pnt_{next}"), next, of: Some(of.into()), ..Default::default() };
        let all = [point(4, "new"), point(90, "new"), point(7, "new"), point(95, "old")];
        assert_eq!(newest(&all, "new", "shop").unwrap().id, "pnt_90");
        // Without one nobody can tell what is missing, and it says what to do.
        for none in [&all[3..], &[]] {
            let e = newest(none, "new", "shop").unwrap_err().to_string();
            assert!(e.contains("no point") && e.contains("uchron point shop"), "{e}");
        }
    }
}
