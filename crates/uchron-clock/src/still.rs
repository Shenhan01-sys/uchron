//! What the machine is doing at this moment, and being there first when its clock is set.

use std::time::Duration;

/// How many others can run or do run right now: the fourth word of /proc/loadavg is `2/71`, this one among the two.
pub fn others_at_work() -> Option<usize> {
    let said = std::fs::read_to_string("/proc/loadavg").ok()?;
    running(&said).map(|all| all.saturating_sub(1))
}

fn running(loadavg: &str) -> Option<usize> {
    loadavg.split_whitespace().nth(3)?.split('/').next()?.parse().ok()
}

/// The threads of others that can run or do run right now, by their numbers. The kernel's own do not count.
pub fn who_is_at_work() -> Vec<i32> {
    let entries = |path: &str| std::fs::read_dir(path).into_iter().flatten().flatten();
    let number = |entry: std::fs::DirEntry| entry.file_name().to_str().and_then(|name| name.parse::<i32>().ok());
    let mine = std::process::id() as i32;
    let programs = entries("/proc").filter_map(number).filter(|pid| *pid != mine);
    programs.flat_map(|pid| entries(&format!("/proc/{pid}/task")).filter_map(number)).filter(|tid| runs(*tid)).collect()
}

/// Whether this thread can run or does run right now.
pub fn runs(tid: i32) -> bool {
    std::fs::read_to_string(format!("/proc/{tid}/stat")).is_ok_and(|stat| at_work(&stat))
}

/// The state is the first word behind the name, which may hold anything, and the flags are the seventh behind that.
fn at_work(stat: &str) -> bool {
    const KERNEL: u32 = 0x0020_0000;
    let Some((_, rest)) = stat.rsplit_once(')') else { return false };
    let mut words = rest.split_whitespace();
    let (state, flags) = (words.next(), words.nth(5).and_then(|flags| flags.parse::<u32>().ok()));
    state == Some("R") && flags.is_some_and(|flags| flags & KERNEL == 0)
}

/// From now on this thread runs before the application's, and before those that are let go first. It sleeps nearly all
/// the time. Without the right to, it does as well as it can.
pub fn before_others() {
    schedule(0, REAL_TIME, 2);
}

/// Has these threads run before everybody else, but not before this one, or no longer.
pub fn go_first(tids: &[i32], first: bool) {
    for tid in tids {
        match first {
            // Whatever they start meanwhile gets no such right.
            true => schedule(*tid, REAL_TIME | RESET_ON_FORK, 1),
            false => schedule(*tid, 0, 0),
        }
    }
}

const REAL_TIME: i32 = 1;
const RESET_ON_FORK: i32 = 0x4000_0000;

#[cfg(target_os = "linux")]
fn schedule(tid: i32, how: i32, priority: i32) {
    // SAFETY: a parameter of nothing but zeros is one, and the call only reads it.
    unsafe {
        let mut wanted: libc::sched_param = std::mem::zeroed();
        wanted.sched_priority = priority;
        libc::sched_setscheduler(tid, how, &wanted);
    }
}

#[cfg(not(target_os = "linux"))]
fn schedule(_: i32, _: i32, _: i32) {}

/// Sleeps until its time is over or somebody sets the wall clock, whichever comes first.
pub struct Alarm {
    #[cfg(target_os = "linux")]
    timer: Option<std::os::fd::OwnedFd>,
}

#[cfg(not(target_os = "linux"))]
impl Alarm {
    pub fn new() -> Self {
        Alarm {}
    }

    pub fn sleep(&self, most: Duration) {
        std::thread::sleep(most);
    }
}

#[cfg(target_os = "linux")]
impl Alarm {
    pub fn new() -> Self {
        use std::os::fd::FromRawFd;
        // SAFETY: it takes no pointers, and what it gives is ours alone.
        let timer = unsafe {
            let fd = libc::timerfd_create(libc::CLOCK_REALTIME, libc::TFD_CLOEXEC | libc::TFD_NONBLOCK);
            (fd >= 0).then(|| std::os::fd::OwnedFd::from_raw_fd(fd))
        };
        Alarm { timer }
    }

    pub fn sleep(&self, most: Duration) {
        use std::os::fd::AsRawFd;
        let Some(timer) = &self.timer else { return std::thread::sleep(most) };
        // It rings at a time that never comes, or when the clock is set, which is what it is for.
        let never = libc::itimerspec {
            it_interval: libc::timespec { tv_sec: 0, tv_nsec: 0 },
            it_value: libc::timespec { tv_sec: 1 << 33, tv_nsec: 0 },
        };
        let mut wait = libc::pollfd { fd: timer.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: both only touch these two, which live for the whole call.
        unsafe {
            let how = libc::TFD_TIMER_ABSTIME | libc::TFD_TIMER_CANCEL_ON_SET;
            let arm = || libc::timerfd_settime(timer.as_raw_fd(), how, &never, std::ptr::null_mut()) == 0;
            // The first try tells of a clock that was set since the last sleep, as whoever holds it does all the time.
            if !arm() && !arm() {
                return match std::io::Error::last_os_error().raw_os_error() {
                    Some(libc::ECANCELED) => {} // and it was set again just now
                    _ => std::thread::sleep(most),
                };
            }
            libc::poll(&mut wait, 1, most.as_millis() as libc::c_int);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kernel_tells_how_many_are_at_work() {
        assert_eq!(running("0.53 0.15 0.05 2/71 11633\n"), Some(2));
        assert_eq!(running(""), None);
        assert_eq!(others_at_work().is_some(), cfg!(target_os = "linux"));
    }

    #[test]
    fn a_thread_that_runs_is_told_from_one_that_waits_whatever_it_is_called() {
        let stat = |name: &str, state: &str, flags: u32| {
            format!("12 ({name}) {state} 1 12 12 0 -1 {flags} 5 0 0 0 99 1 0 0 20")
        };
        for (name, state, flags, works) in [
            ("mariadbd", "R", 0x40_0140, true),
            ("a) S 1 (b", "R", 0x40_0140, true),
            ("a) R 1 (b", "S", 0x40_0140, false),
            ("kworker/0:1", "R", 0x0420_8060, false),
            ("mariadbd", "D", 0x40_0140, false),
        ] {
            assert_eq!(at_work(&stat(name, state, flags)), works, "{name} {state}");
        }
        assert!(!at_work("") && !at_work("12 (a) R"));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn whoever_runs_in_circles_is_found_among_all() {
        use std::process::{Command, Stdio};
        let mut circles = Command::new("sh").args(["-c", "while :; do :; done"]).stdin(Stdio::null()).spawn().unwrap();
        let mut waits = Command::new("sleep").arg("60").spawn().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let all = who_is_at_work();
        assert!(all.contains(&(circles.id() as i32)) && runs(circles.id() as i32), "{all:?}");
        assert!(!all.contains(&(waits.id() as i32)), "{all:?}");
        go_first(&[circles.id() as i32], true);
        go_first(&[circles.id() as i32], false);
        for one in [&mut circles, &mut waits] {
            one.kill().unwrap();
            one.wait().unwrap();
        }
    }

    /// Sets the wall clock, to the time it is: `sudo -E cargo test -p uchron-clock -- --ignored`.
    #[test]
    #[ignore = "it needs the right to set the clock"]
    #[cfg(target_os = "linux")]
    fn an_alarm_rings_whenever_somebody_sets_the_clock_also_right_after_they_did() {
        let (alarm, long) = (Alarm::new(), Duration::from_secs(2));
        for turn in 0..4 {
            crate::set(crate::now()).unwrap(); // as the one who holds the clock does before every sleep
            let sets = std::thread::spawn(|| {
                std::thread::sleep(Duration::from_millis(50));
                crate::set(crate::now()).unwrap();
            });
            let began = std::time::Instant::now();
            alarm.sleep(long);
            assert!((40..500).contains(&began.elapsed().as_millis()), "{turn}: {:?}", began.elapsed());
            sets.join().unwrap();
        }
    }

    #[test]
    fn an_alarm_that_nobody_rings_sleeps_its_time() {
        let (alarm, began) = (Alarm::new(), std::time::Instant::now());
        for _ in 0..3 {
            alarm.sleep(Duration::from_millis(20));
        }
        assert!((60..500).contains(&began.elapsed().as_millis()), "{:?}", began.elapsed());
    }
}
