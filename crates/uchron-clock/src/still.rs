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

/// From now on this thread runs before the application's. It sleeps nearly all the time. Without the right to, it does as
/// well as it can.
#[cfg(target_os = "linux")]
pub fn before_others() {
    // SAFETY: a parameter of nothing but zeros is one, and the call only reads it.
    unsafe {
        let mut first: libc::sched_param = std::mem::zeroed();
        first.sched_priority = 1;
        libc::sched_setscheduler(0, libc::SCHED_FIFO, &first);
    }
}

#[cfg(not(target_os = "linux"))]
pub fn before_others() {}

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
            if libc::timerfd_settime(timer.as_raw_fd(), how, &never, std::ptr::null_mut()) != 0 {
                return std::thread::sleep(most);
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
    fn an_alarm_that_nobody_rings_sleeps_its_time() {
        let (alarm, began) = (Alarm::new(), std::time::Instant::now());
        for _ in 0..3 {
            alarm.sleep(Duration::from_millis(20));
        }
        assert!((60..500).contains(&began.elapsed().as_millis()), "{:?}", began.elapsed());
    }
}
