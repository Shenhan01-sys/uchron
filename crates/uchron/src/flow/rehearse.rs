//! A rehearsal nobody waits for, such as one of the night, and a bench: whoever wants something else of this gate goes first. Whoever
//! finds out about a break-in at three in the morning must not hear that a job is running.

use super::{BUSY, Flow, PatchAsk, Say};
use crate::Res;
use serde_json::Value;
use std::{
    sync::{Arc, atomic::Ordering::SeqCst},
    time::Duration,
};
use tokio::sync::{Notify, OwnedMutexGuard};

/// How long somebody waits for a flow that gives way to be gone, with its twins.
const GONE: Duration = Duration::from_secs(30);
/// How long somebody waits for a flow that only has its twins to clear away: one whose client just went, as a rule.
const CLEARS: Duration = Duration::from_secs(3);
/// What a rehearsal ends with that gave way.
pub const GAVE_WAY: &str = "it gave way to somebody who wanted something else of this gate";

/// The right to rehearse, and the first run that is the rehearsal's.
pub struct Slot {
    pub first: u64,
    wanted: Arc<Notify>,
    _open: Open,
    one: OwnedMutexGuard<()>,
}

/// Nobody is told to go first by a flow that is over, however it ended.
struct Open(Arc<Flow>);

impl Drop for Open {
    fn drop(&mut self) {
        *self.0.gives_way.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

impl Flow {
    /// Waits for the turn when the flow that has it gives way, and else says that there is one.
    pub(super) async fn after_who_gives_way<T>(&self, turn: impl Future<Output = T>) -> Res<T> {
        let wanted = self.gives_way.lock().unwrap_or_else(|e| e.into_inner()).clone();
        wanted.ok_or(BUSY)?.notify_one();
        Ok(tokio::time::timeout(GONE, turn).await.map_err(|_| BUSY)?)
    }

    pub async fn slot(self: &Arc<Self>) -> Res<Slot> {
        let one = tokio::time::timeout(CLEARS, self.one.clone().lock_owned()).await.map_err(|_| BUSY)?;
        self.count_on().await?;
        Ok(self.opened(one))
    }

    fn opened(self: &Arc<Self>, one: OwnedMutexGuard<()>) -> Slot {
        let wanted = Arc::<Notify>::default();
        *self.gives_way.lock().unwrap_or_else(|e| e.into_inner()) = Some(wanted.clone());
        Slot { first: self.runs.load(SeqCst) + 1, wanted, _open: Open(self.clone()), one }
    }

    /// Rehearses a patch. When somebody else wants the turn, it breaks off, clears its twins away, and lets them.
    pub async fn rehearse(self: &Arc<Self>, ask: PatchAsk, slot: Slot, to: &Say) -> Res<Value> {
        if ask.swap {
            return Err("a rehearsal swaps nothing".into());
        }
        let work = async {
            let _points = self.points.lock().await;
            self.patched(ask, to).await
        };
        self.giving_way(slot, work).await
    }

    /// What the work comes to, unless somebody else wants the turn meanwhile. Then it is dropped, with its twins.
    pub async fn giving_way<T>(self: &Arc<Self>, slot: Slot, work: impl Future<Output = Res<T>>) -> Res<T> {
        if let Some(done) = unless(&slot.wanted, work).await {
            return done;
        }
        // One may only just be being born, and nobody shall wait for that.
        let (flow, runs) = (self.clone(), slot.first..=self.runs.load(SeqCst));
        self.sweep(runs.clone(), &[0]).await;
        tokio::spawn(async move { flow.sweep(runs, &[3, 10]).await });
        drop(slot.one);
        Err(GAVE_WAY.into())
    }
}

/// What the work comes to, or nothing when somebody else is wanted first. It is dropped before this returns, and lets go
/// of all it held.
async fn unless<T>(wanted: &Notify, work: impl Future<Output = T>) -> Option<T> {
    tokio::select! {
        done = work => Some(done),
        _ = wanted.notified() => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::review::{closed, watched};
    use super::*;
    use std::time::Instant;

    async fn flow(name: &str) -> (Arc<Flow>, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("uchron-rehearse-{}-{name}", std::process::id()));
        let (_gate, flow) = watched(&closed().await, &dir).await;
        (Arc::new(flow), dir)
    }

    #[tokio::test]
    async fn a_rehearsal_gives_way_to_whoever_wants_something_else() {
        let (flow, dir) = flow("gives-way").await;
        let slot = flow.opened(flow.one.clone().try_lock_owned().unwrap());
        let rehearsal = tokio::spawn({
            let flow = flow.clone();
            async move {
                let work = async {
                    let _points = flow.points.lock().await;
                    std::future::pending::<Res<()>>().await
                };
                flow.giving_way(slot, work).await.map_err(|e| e.to_string())
            }
        });
        while flow.points.try_lock().is_ok() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let came = Instant::now();
        let turn = flow.after_who_gives_way(flow.one.lock()).await.expect("the rehearsal is over");
        let points = tokio::time::timeout(Duration::from_secs(1), flow.points.lock()).await;
        assert!(points.is_ok(), "the points are still held");
        assert!(came.elapsed() < GONE, "it took {:?}", came.elapsed());
        assert_eq!(rehearsal.await.unwrap(), Err(GAVE_WAY.to_string()));
        // Whoever has the turn now does not give way.
        let busy = flow.after_who_gives_way(flow.one.lock()).await.map(drop).map_err(|e| e.to_string());
        assert_eq!(busy, Err(BUSY.to_string()));
        drop(turn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn whoever_comes_while_the_last_twins_are_cleared_away_waits_for_that() {
        let (flow, dir) = flow("clears").await;
        let last = flow.one.clone().try_lock_owned().unwrap();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            drop(last);
        });
        let slot = flow.slot().await.map(drop).map_err(|e| e.to_string());
        assert_ne!(slot, Err(BUSY.to_string()));
        // A flow that goes on is another matter.
        let _long = flow.one.clone().try_lock_owned().unwrap();
        assert_eq!(flow.slot().await.map(drop).map_err(|e| e.to_string()), Err(BUSY.to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_rehearsal_that_nobody_disturbs_comes_to_its_end() {
        let (flow, dir) = flow("undisturbed").await;
        // Somebody wanted the turn of the last one just when that was over.
        for _ in 0..2 {
            let slot = flow.opened(flow.one.clone().try_lock_owned().expect("the last one let go of the turn"));
            let wanted = slot.wanted.clone();
            let done = flow.giving_way(slot, async { Ok(7) }).await;
            assert_eq!(done.map_err(|e| e.to_string()), Ok(7));
            wanted.notify_one();
            assert!(flow.gives_way.lock().unwrap().is_none(), "somebody would wait for a flow that is over");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
