//! An exam goes on for as long as an agent thinks, and some things do not wait for that: somebody who wants to undo a swap,
//! the end of the time for which the agent was hired, and a disk that runs full. Whoever sits in an exam is told so here, and leaves.

use super::{BUSY, Flow};
use crate::{Res, gate::now, points::cramped};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};
use tokio::sync::MutexGuard;

/// How often it is looked whether an exam has to end.
const LOOKS: Duration = Duration::from_millis(200);
/// For how long ahead it is reckoned what the copies write. Clearing them away takes a moment, too.
const AHEAD: Duration = Duration::from_secs(5);
/// Over how long that is measured.
const OVER: Duration = Duration::from_secs(2);
/// How long somebody waits for an exam that was ended to be gone, with its twins.
const GONE: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct End {
    why: Mutex<Option<String>>,
    /// Until when the agent in it is hired, when it is.
    hired: Mutex<Option<f64>>,
}

/// Held by whoever holds an exam, for as long as it lasts.
pub struct Sitting {
    flow: Arc<Flow>,
    end: Arc<End>,
}

impl Drop for Sitting {
    fn drop(&mut self) {
        *self.flow.sits.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

impl Sitting {
    /// The agent in it is a hired one, until then.
    pub fn hired_until(&self, at: f64) {
        *self.end.hired.lock().unwrap_or_else(|e| e.into_inner()) = Some(at);
    }

    /// Waits until the exam has to end, and tells why.
    pub async fn over(&self) -> String {
        loop {
            if let Some(why) = self.end.why.lock().unwrap_or_else(|e| e.into_inner()).clone() {
                return why;
            }
            if self.end.hired.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|until| until <= now()) {
                return "the time for which the agent was hired is over".into();
            }
            tokio::time::sleep(LOOKS).await;
        }
    }
}

/// Does the work, unless the pool runs full over it. While `last` is set a machine is being put in another one's place: what
/// is broken off there would leave nobody to say which of them answers, and that moment is short.
pub(super) async fn but_for<T, F: Future<Output = String>>(
    work: impl Future<Output = Res<T>>,
    last: &AtomicBool,
    full: impl Fn() -> F,
) -> Res<T> {
    let watch = async {
        loop {
            let why = full().await;
            if !last.load(SeqCst) {
                return why;
            }
            tokio::time::sleep(LOOKS).await;
        }
    };
    tokio::select! {
        biased; // the work first: it may be about to say that this is the last moment
        done = work => done,
        why = watch => Err(why.into()),
    }
}

/// How much of the pool is used in a while, when it goes on as it did since the last look. What was let go of counts for
/// nothing.
fn used_soon(used: u128, before: u128, since: Duration) -> u128 {
    let grew = used.saturating_sub(before) as f64;
    used + (grew / since.as_secs_f64().max(0.05) * AHEAD.as_secs_f64()) as u128
}

impl Flow {
    /// Waits until what runs in the copies has nearly filled virtax's pool, and tells so. All machines share it, and when it
    /// is full the writes of the one that answers visitors wait as well.
    pub async fn overflow(&self) -> String {
        // Held against how it was two seconds ago: a birth writes a lot, and only for a moment.
        let mut looks: VecDeque<(Instant, u128)> = VecDeque::new();
        loop {
            if let Ok((size, used, reserve)) = self.virt.room().await {
                let looked = Instant::now();
                while looks.get(1).is_some_and(|(then, _)| looked - *then >= OVER) {
                    looks.pop_front();
                }
                let first = looks.front().filter(|(then, _)| looked - *then >= OVER);
                let soon = first.map_or(used, |(then, before)| used_soon(used, *before, looked - *then));
                if cramped(size, soon, reserve) {
                    return format!(
                        "what runs in the copies was filling virtax's pool, {} GiB of {} were taken, and then the server \
                         itself could write no more: so they are cleared away",
                        used >> 30,
                        size >> 30
                    );
                }
                looks.push_back((looked, used));
            }
            tokio::time::sleep(LOOKS * 2).await;
        }
    }

    pub fn sitting(self: &Arc<Self>) -> Sitting {
        let end = Arc::<End>::default();
        *self.sits.lock().unwrap_or_else(|e| e.into_inner()) = Some(end.clone());
        Sitting { flow: self.clone(), end }
    }

    /// Ends the exam that goes on, if one does. With `hired` only one with a hired agent in it.
    pub fn break_off(&self, why: &str, hired: bool) -> bool {
        let sits = self.sits.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(end) = sits.filter(|end| !hired || end.hired.lock().unwrap_or_else(|e| e.into_inner()).is_some())
        else {
            return false;
        };
        end.why.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(|| why.to_string());
        true
    }

    /// The turn for somebody who does not wait for an exam.
    pub(super) async fn turn_before_an_exam(&self, why: &str) -> Res<(MutexGuard<'_, ()>, MutexGuard<'_, ()>)> {
        if !self.break_off(why, false) {
            return self.turn().await;
        }
        let one = tokio::time::timeout(GONE, self.one.lock()).await.map_err(|_| BUSY)?;
        self.count_on().await?;
        Ok((one, self.points.lock().await))
    }

    /// Clears the twins of an exam away that was broken off, and looks again later for one that was only being born. Nobody
    /// waits for that.
    pub async fn clear_at_once(self: &Arc<Self>, first: u64) {
        *self.in_use.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.clear_behind(first).await;
    }

    /// Clears away what is there of these twins now, and looks again later for one that was only being born.
    pub(super) async fn clear_behind(self: &Arc<Self>, first: u64) {
        let (flow, runs) = (self.clone(), first..=self.runs.load(SeqCst));
        self.sweep(runs.clone(), &[0]).await;
        tokio::spawn(async move { flow.sweep(runs, &[3, 10]).await });
    }
}

#[cfg(test)]
mod tests {
    use super::super::review::{closed, watched};
    use super::*;
    use std::time::Instant;

    #[test]
    fn a_copy_that_writes_without_end_is_stopped_before_the_pool_is_full() {
        const GIB: u128 = 1 << 30;
        let second = Duration::from_secs(1);
        assert_eq!(used_soon(3 * GIB, 3 * GIB, second), 3 * GIB);
        assert_eq!(used_soon(2 * GIB, 3 * GIB, second), 2 * GIB, "somebody cleared up");
        assert_eq!(used_soon(4 * GIB, 3 * GIB, second), 9 * GIB);
        // Of 16 GiB virtax keeps 8 for itself. At 1 GiB a second there are not three seconds left at 5.
        assert!(cramped(16 * GIB, used_soon(5 * GIB, 4 * GIB, second), 8 * GIB));
        assert!(
            !cramped(16 * GIB, used_soon(5 * GIB, 5 * GIB - (GIB >> 4), second), 8 * GIB),
            "a birth writes a little"
        );
    }

    #[tokio::test]
    async fn a_pool_that_runs_full_ends_the_work_but_for_the_moment_in_which_a_twin_is_put_in() {
        let (last, put_in) = (AtomicBool::new(false), AtomicBool::new(false));
        let full = || async { "the pool is full".to_string() };
        let long = async || tokio::time::sleep(Duration::from_secs(60)).await;
        let began = Instant::now();
        let work = async {
            long().await;
            Ok(())
        };
        assert!(but_for(work, &last, full).await.unwrap_err().to_string().contains("full"));
        // It has set out to put the twin in: that comes to its end, whatever the pool says.
        let work = async {
            last.store(true, SeqCst);
            tokio::time::sleep(LOOKS * 3).await;
            put_in.store(true, SeqCst);
            Ok(7)
        };
        assert_eq!(but_for(work, &last, full).await.unwrap(), 7);
        assert!(put_in.load(SeqCst));
        // Nothing came of that moment, and there is the pool again.
        let work = async {
            tokio::time::sleep(LOOKS * 2).await;
            last.store(false, SeqCst);
            long().await;
            Ok(())
        };
        assert!(but_for(work, &last, full).await.is_err());
        assert!(began.elapsed() < Duration::from_secs(20));
    }

    #[tokio::test]
    async fn a_twin_that_is_only_born_when_the_work_is_broken_off_does_not_stay() {
        let dir = std::env::temp_dir().join(format!("uchron-behind-{}", std::process::id()));
        let (_gate, mut flow) = watched(&closed().await, &dir).await;
        let machine = |name: &str| (format!("mch_{name}"), name.to_string());
        let there: Vec<_> = ["shop", "shop-room-6", "shop-control-7", "shop-second-8"].map(machine).into();
        let there = Arc::new(std::sync::Mutex::new(there));
        flow.virt.pretended = Some(there.clone());
        flow.runs.store(9, SeqCst);
        let flow = Arc::new(flow);
        flow.clear_behind(7).await;
        assert_eq!(*there.lock().unwrap(), [machine("shop"), machine("shop-room-6")]);
        // This one was being born, and the other belongs to whoever has the turn by then.
        there.lock().unwrap().extend([machine("shop-second-9"), machine("shop-control-10")]);
        tokio::time::sleep(Duration::from_secs(4)).await;
        assert_eq!(*there.lock().unwrap(), [machine("shop"), machine("shop-room-6"), machine("shop-control-10")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn an_exam_ends_when_somebody_undoes_a_swap_and_when_the_agent_in_it_is_hired_no_more() {
        let dir = std::env::temp_dir().join(format!("uchron-sitting-{}", std::process::id()));
        let (_gate, flow) = watched(&closed().await, &dir).await;
        let flow = Arc::new(flow);
        assert!(!flow.break_off("nobody sits there", false));
        // One without a hired agent does not end by a dismissal, and has no time.
        let sitting = flow.sitting();
        assert!(!flow.break_off("dismissed", true));
        assert!(tokio::time::timeout(LOOKS * 3, sitting.over()).await.is_err());
        sitting.hired_until(now() + 0.5);
        let began = Instant::now();
        assert!(sitting.over().await.contains("is over") && began.elapsed() >= Duration::from_millis(400));
        drop(sitting);
        let sitting = flow.sitting();
        sitting.hired_until(now() + 1e6);
        assert!(flow.break_off("dismissed", true) && flow.break_off("and undone", false));
        assert_eq!(sitting.over().await, "dismissed", "the first word is the one that counts");
        drop(sitting);
        // Whoever undoes a swap waits only until the exam has cleared up behind it.
        let (sitting, one) = (flow.sitting(), flow.one.clone().try_lock_owned().unwrap());
        let sits = tokio::spawn(async move {
            let why = sitting.over().await;
            tokio::time::sleep(Duration::from_millis(300)).await;
            drop((sitting, one));
            (why, Instant::now())
        });
        assert_eq!(
            flow.turn().await.map(drop).map_err(|e| e.to_string()),
            Err(BUSY.to_string()),
            "nobody else does that"
        );
        let _turn = flow.turn_before_an_exam("undo").await;
        let (came, (why, left)) = (Instant::now(), sits.await.unwrap());
        assert_eq!(why, "undo");
        assert!(came >= left, "it began before the exam was over");
        assert!(!flow.break_off("undo", false), "nobody sits there any more");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
