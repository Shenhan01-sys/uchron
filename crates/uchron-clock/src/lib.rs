//! The clock of a machine, for uchron's gate and nobody else. One line in, one line out, over TCP:
//!
//! - `K key` comes first when the helper was given a key. Whoever does not say the right one is hung up on without a word.
//! - `B 0` answers the wall clock now, in seconds since the epoch, to the microsecond.
//! - `T s` sets the clock to `s` and holds it there, so that a replayed request writes the time the original wrote.
//! - `L s` sets the clock to `s` and lets it run again.
//! - `P 1` tells that a point of the machine is about to be taken, and `P 0` that it was. Whoever wakes up between the two
//!   was born from it.
//! - `H ip ip …` ends every connection this machine still has to these addresses, which nobody has any more, and gives them
//!   to the machine itself, so that nobody in it waits for an answer from there. Only on a twin, right after its birth.
//!
//! Holding sets the clock back every 40 ms, so a request replayed under it sees at most that much drift. It needs the
//! right to set the clock (CAP_SYS_TIME), which root inside a virtax machine has.
//!
//! **Why a clock that goes back needs care.** Virtax sets the clock of a machine that carries on from a point to today, and
//! every timer in it that waits for a time of day is due at once. MariaDB's thread for timers then looks at the clock,
//! and goes round until none is due by that look. When the clock goes back to last week in the middle of its round, all
//! that it starts anew stays due for ever: it never comes out, and every INSERT that needs a timer waits for it. So the
//! clock goes back before anybody else has had their turn, as well as this can, and when somebody runs in circles all the
//! same, it shows today once more, and has them go first, until they are out.

#[cfg(target_os = "linux")]
mod away;
mod still;

use std::{
    collections::HashMap,
    io::{self, BufRead, BufReader, Read, Write},
    net::{IpAddr, TcpListener, TcpStream, UdpSocket},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const KEEP_EVERY: Duration = Duration::from_millis(40);
/// The same while a point is being taken: so long may somebody who is born from it see today, before the clock goes back.
const WATCH_EVERY: Duration = Duration::from_millis(5);
/// How long a point may take at most.
const POINT: Duration = Duration::from_secs(60);
/// How long a machine that woke up from a point waits to hear whose it is.
const WHOSE: Duration = Duration::from_secs(10);
/// No line anybody has to say is longer.
const LINE: u64 = 200;
/// How long a caller may take to say the key, and how many may be at it at once: strangers get no more of the machine.
const PATIENCE: Duration = Duration::from_secs(5);
const STRANGERS: usize = 32;
/// A step of the wall clock that nobody here made, in seconds: virtax sets the clock when a machine carries on from a point.
const LEAP: f64 = 1.0;
/// How long ago such a step may have been to come from the machine's birth.
const JUST_NOW: Duration = Duration::from_secs(20);
/// How long everybody in the machine has to come to rest before the gate sets the clock back.
const REST: Duration = Duration::from_millis(3);
/// How long somebody has to have been at work, without ever waiting for anything, to be taken to run in circles. In a
/// machine that was just born there is much to do for a moment, and in one that waits for the next request there is not.
const BORN_BUSY: Duration = Duration::from_millis(1000);
const BUSY: Duration = Duration::from_millis(20);
/// Those who still are after they were let out once, or began only then, are found sooner.
const AGAIN: Duration = Duration::from_millis(250);
/// How often it is looked who is at work, at most, for a look takes a moment too.
const LOOK: Duration = Duration::from_millis(4);
/// And how often at least, however long each takes.
const LOOKS: u32 = 4;
/// How often, and how long at most, the clock shows the later time once more to let them out.
const OUT: usize = 5;
const TURN: Duration = Duration::from_millis(30);
/// The least step back, in seconds, that is worth all this. Holding the clock makes smaller ones all the time.
const STEP: f64 = 0.2;
/// How long a machine that was just born waits for the gate with its clock held.
pub const BIRTH: Duration = Duration::from_secs(60);

pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn set(secs: f64) -> io::Result<()> {
    let whole = secs.floor();
    let at = libc::timespec { tv_sec: whole as _, tv_nsec: ((secs - whole) * 1e9) as libc::c_long };
    // SAFETY: clock_settime only reads the timespec, which lives for the whole call.
    if unsafe { libc::clock_settime(libc::CLOCK_REALTIME, &at) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Whether an address is one of this machine's own, all of 127.0.0.0/8 among them: only such a one can be bound to.
/// The gate asks from outside. Something inside the machine, such as an intruder's shell, has no business here, whichever
/// of the machine's addresses it calls from.
fn own(ip: IpAddr) -> bool {
    UdpSocket::bind((ip, 0)).is_ok()
}

/// Whether two keys are the same, in a time that tells nothing about where they differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |odd, (a, b)| odd | (a ^ b)) == 0
}

/// A step the wall clock made by itself: the last time seen before it, and what it was and when right behind it.
#[derive(Clone, Copy, Debug)]
struct Leap {
    before: f64,
    after: f64,
    at: Instant,
}

#[derive(Default)]
struct Held {
    /// Where the clock is held.
    at: Option<f64>,
    /// Until when, unless the gate says otherwise, and what the clock is set to then.
    until: Option<(Instant, Leap)>,
    /// The last time that was seen, and when.
    seen: Option<(f64, Instant)>,
    leap: Option<Leap>,
    key: Option<String>,
    /// Whether nobody at all is answered before there is a key.
    locked: bool,
    /// Since when a point is being taken.
    point: Option<Instant>,
}

impl Held {
    /// Puts the clock back to where it was before it leapt, until then at most.
    fn back(&mut self, leap: Leap, until: Instant) {
        (self.at, self.until, self.leap) = (Some(leap.before), Some((until, leap)), None);
    }

    /// Lets the clock run on as whoever made it leap had meant it, and gives the time it is.
    fn forward(&mut self, leap: Leap, at: Instant) -> f64 {
        (self.at, self.until, self.leap, self.seen) = (None, None, None, None);
        leap.after + at.duration_since(leap.at).as_secs_f64()
    }
}

/// How the clock is set: tests have none of their own to play with.
type Set = fn(f64) -> io::Result<()>;

#[derive(Clone)]
pub struct Clock {
    held: Arc<Mutex<Held>>,
    strangers: Arc<AtomicUsize>,
    now: fn() -> f64,
    set: Set,
    others: Others,
}

/// What can be told of the others in the machine.
#[derive(Clone, Copy)]
struct Others {
    /// How many are at work right now, where that can be told.
    busy: fn() -> Option<usize>,
    /// Who they are.
    who: fn() -> Vec<i32>,
    /// Whether this one is.
    runs: fn(i32) -> bool,
    /// How often this one waited for something of its own accord.
    waited: fn(i32) -> Option<u64>,
}

impl Default for Clock {
    fn default() -> Self {
        let (busy, who, runs) = (still::others_at_work, still::who_is_at_work, still::runs);
        let others = Others { busy, who, runs, waited: still::waited };
        Clock { held: Arc::default(), strangers: Arc::default(), now, set, others }
    }
}

impl Clock {
    /// One that answers only who says this key.
    pub fn keyed(key: Option<String>) -> Self {
        let clock = Clock::default();
        clock.lock().key = key;
        clock
    }

    /// One that answers nobody before it is told a key.
    pub fn locked() -> Self {
        let clock = Clock::default();
        clock.lock().locked = true;
        clock
    }

    fn lock(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn change_key(&self, key: Option<String>) {
        let mut held = self.lock();
        held.locked &= key.is_none();
        held.key = key;
    }

    /// Goes on for ever: keeps the clock where it is held, and notices when somebody else set it.
    pub fn keep(&self) -> ! {
        if !still::before_others() {
            eprintln!("this helper may not run before others, so somebody may see today for a moment longer");
        }
        let alarm = still::Alarm::new();
        loop {
            // Whoever sets the clock wakes this, so a leap is seen as it happens. The pauses are for a kernel that cannot.
            alarm.sleep(if self.lock().point.is_some() { WATCH_EVERY } else { KEEP_EVERY });
            self.tick(Instant::now());
        }
    }

    /// Puts the clock back to where it was before it leapt, with nobody left behind who saw the later time.
    fn put_back(&self, leap: Leap, busy: Duration) -> io::Result<()> {
        (self.set)(leap.before)?;
        let mut work = Vec::new();
        for turn in 0..OUT {
            let long = if turn == 0 { busy } else { busy.min(AGAIN) };
            let Some(mut lost) = self.in_circles(leap.before, long, &work) else { break };
            lost.retain(|(_, waited)| *waited == 0); // the others may be, and are looked at again
            // One after the other sees the later time, and next to nobody else does: it runs first, and it is over once it
            // waits. Two at once would be in each other's way on one processor.
            still::before_others();
            for (tid, _) in &lost {
                let first = still::First::new(*tid);
                let shown = (self.set)(leap.after + leap.at.elapsed().as_secs_f64());
                let began = Instant::now();
                while began.elapsed() < TURN && (self.others.runs)(*tid) {
                    thread::sleep(Duration::from_micros(50));
                }
                let back = (self.set)(leap.before);
                drop(first);
                shown.and(back)?;
            }
            // Whoever goes on whatever the clock shows has work to do, and is let do it.
            work.extend(lost.into_iter().map(|(tid, _)| tid).filter(|tid| (self.others.runs)(*tid)));
        }
        Ok(())
    }

    /// Who may run in circles: whoever was at work nearly every time it was looked, for so long, and hardly ever waited for
    /// anything in between, with how often they did. Work that comes to an end, or that waits for a disk or an answer, does
    /// not look like that, and one that only waits for the processor waited before. Nobody does when all come to rest, and
    /// nobody counts of whom it is known that they have work. The clock is held at `at` meanwhile.
    fn in_circles(&self, at: f64, long: Duration, work: &[i32]) -> Option<Vec<(i32, u64)>> {
        let (began, every) = (Instant::now(), (long / 20).max(LOOK));
        let mut held = began;
        let (mut seen, mut looks, mut calm) = (HashMap::<i32, (u32, Option<u64>)>::new(), 0, false);
        while began.elapsed() < long || looks < LOOKS {
            match (self.others.busy)() {
                None => return None, // nobody can tell
                Some(0) if calm => return None,
                others => calm = others == Some(0),
            }
            if held.elapsed() >= KEEP_EVERY {
                let _ = (self.set)(at);
                held = Instant::now();
            }
            if began.elapsed() >= every * looks {
                looks += 1;
                for tid in (self.others.who)() {
                    seen.entry(tid).or_insert_with(|| (0, (self.others.waited)(tid))).0 += 1;
                }
            }
            thread::sleep(Duration::from_micros(if calm { 100 } else { 500 }));
        }
        let nearly_always = seen.into_iter().filter(|(tid, (often, _))| often * 10 >= looks * 9 && !work.contains(tid));
        let hardly_waited = nearly_always.filter_map(|(tid, (_, before))| {
            let waited = (self.others.waited)(tid)?.saturating_sub(before?);
            (waited <= u64::from(looks)).then_some((tid, waited))
        });
        Some(hardly_waited.collect()).filter(|all: &Vec<_>| !all.is_empty())
    }

    /// Gives everybody a moment to come to rest.
    fn rest(&self, most: Duration) {
        let began = Instant::now();
        while (self.others.busy)().is_some_and(|others| others > 0) && began.elapsed() < most {
            thread::sleep(Duration::from_micros(100));
        }
    }

    fn tick(&self, at: Instant) {
        let mut held = self.lock();
        if held.point.is_some_and(|since| at.duration_since(since) > POINT) {
            held.point = None;
        }
        if let Some((_, leap)) = held.until.filter(|(until, _)| at >= *until) {
            // The gate never came. So this is somebody's machine after all.
            let _ = (self.set)(held.forward(leap, at));
        }
        let now = (self.now)();
        if let Some(secs) = held.at {
            match now - secs > LEAP {
                // A twin of a twin: it was held already when it was born.
                true => _ = self.put_back(Leap { before: secs, after: now, at: Instant::now() }, BORN_BUSY),
                false => _ = (self.set)(secs),
            }
            held.seen = Some((secs, at));
            return;
        }
        if let Some((before, then)) = held.seen
            && now - before - at.duration_since(then).as_secs_f64() > LEAP
        {
            let leap = Leap { before, after: now, at };
            if held.point.take().is_some() {
                // Born from the point that was just being taken, most likely as one of the gate's. That is told in a moment,
                // and until then nothing in here shall see today.
                held.back(leap, at + WHOSE);
                let _ = self.put_back(leap, BORN_BUSY);
                held.seen = Some((leap.before, at));
                return;
            }
            held.leap = Some(leap);
        }
        held.seen = Some((now, at));
    }

    /// This machine was just born from a point, to live through the past: its clock goes back to where it was at the point,
    /// and is held there until the gate says a time, so that nothing in it ever sees today. A minute at most.
    pub fn born(&self) {
        self.born_at(Instant::now());
    }

    fn born_at(&self, at: Instant) {
        self.tick(at); // whoever tells may be faster than the last look
        let mut held = self.lock();
        let recent = |leap: &Leap| at.duration_since(leap.at) < JUST_NOW;
        if let Some((until, leap)) = &mut held.until {
            *until = leap.at + BIRTH;
        } else if let Some(leap) = held.leap.take().filter(recent).filter(|_| held.at.is_none()) {
            held.back(leap, leap.at + BIRTH);
            let _ = self.put_back(leap, BORN_BUSY);
        }
    }

    /// This machine was born from a point, and is none of the gate's: its clock is its own.
    pub fn not_ours(&self) {
        let mut held = self.lock();
        if let Some((_, leap)) = held.until {
            let _ = (self.set)(held.forward(leap, Instant::now()));
        }
    }

    /// Answers on this port for ever.
    pub fn listen(&self, port: u16) -> io::Result<()> {
        let listener = TcpListener::bind(("0.0.0.0", port))?;
        for s in listener.incoming().flatten() {
            let clock = self.clone();
            thread::spawn(move || {
                let _ = clock.serve(s);
            });
        }
        Ok(())
    }

    /// Whether the caller says the key. Nobody hears why not.
    fn let_in(&self, s: &TcpStream, lines: &mut BufReader<TcpStream>) -> io::Result<bool> {
        let (key, locked) = {
            let held = self.lock();
            (held.key.clone(), held.locked)
        };
        let Some(key) = key else { return Ok(!locked) };
        if self.strangers.fetch_add(1, Ordering::SeqCst) >= STRANGERS {
            self.strangers.fetch_sub(1, Ordering::SeqCst);
            return Ok(false);
        }
        s.set_read_timeout(Some(PATIENCE))?;
        let said = line(lines);
        self.strangers.fetch_sub(1, Ordering::SeqCst);
        let knows = said?.is_some_and(|said| said.strip_prefix("K ").is_some_and(|said| same(said.trim(), &key)));
        s.set_read_timeout(None)?;
        Ok(knows)
    }

    fn serve(&self, s: TcpStream) -> io::Result<()> {
        if own(s.peer_addr()?.ip()) {
            return Ok(());
        }
        self.answer(s)
    }

    fn answer(&self, s: TcpStream) -> io::Result<()> {
        s.set_nodelay(true)?;
        let (mut out, mut lines) = (s.try_clone()?, BufReader::new(s.try_clone()?));
        if !self.let_in(&s, &mut lines)? {
            return Ok(());
        }
        while let Some(line) = line(&mut lines)? {
            let mut words = line.split_whitespace();
            if let Some(gone) = line.strip_prefix("H ") {
                out.write_all(hang_up(gone).as_bytes())?;
                continue;
            }
            let reply = match (words.next(), words.next().map(str::parse::<f64>)) {
                (Some("B"), _) => format!("{:.6}\n", (self.now)()),
                (Some(how @ ("T" | "L")), Some(Ok(secs))) => {
                    let mut held = self.lock();
                    (held.at, held.until, held.leap, held.point) = ((how == "T").then_some(secs), None, None, None);
                    let now = (self.now)();
                    let set = match now - secs > STEP {
                        // The gate asks something again as of a moment ago.
                        true => {
                            self.rest(REST);
                            self.put_back(Leap { before: secs, after: now, at: Instant::now() }, BUSY)
                        }
                        false => (self.set)(secs),
                    };
                    held.seen = Some((secs, Instant::now()));
                    match set {
                        Ok(()) => "ok\n".to_string(),
                        Err(e) => format!("error {e}\n"),
                    }
                }
                (Some("P"), Some(Ok(on))) => {
                    let mut held = self.lock();
                    held.point = (on > 0.0).then(Instant::now);
                    // Who hears that the point was taken is the machine itself, and no twin: only its pause was long.
                    if let Some((_, leap)) = held.until.filter(|_| on <= 0.0) {
                        let _ = (self.set)(held.forward(leap, Instant::now()));
                    }
                    "ok\n".to_string()
                }
                // A gate that has a key, at a helper that was given none.
                (Some("K"), _) => "error this helper has no key\n".to_string(),
                _ => "error unknown command\n".to_string(),
            };
            out.write_all(reply.as_bytes())?;
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn hang_up(gone: &str) -> String {
    let gone: Result<Vec<std::net::Ipv4Addr>, _> = gone.split_whitespace().map(str::parse).collect();
    match gone.map_err(io::Error::other).and_then(|gone| away::hang_up(&gone)) {
        Ok(0) => "ok\n".to_string(),
        Ok(left) => format!("error {left} connections did not end\n"),
        Err(e) => format!("error {e}\n"),
    }
}

#[cfg(not(target_os = "linux"))]
fn hang_up(_: &str) -> String {
    "error only on Linux\n".to_string()
}

/// The next line, when it is not longer than any that makes sense.
fn line(from: &mut BufReader<TcpStream>) -> io::Result<Option<String>> {
    let mut line = String::new();
    let read = from.by_ref().take(LINE).read_line(&mut line)?;
    Ok((read > 0 && line.ends_with('\n')).then_some(line))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_inside_the_machine_is_answered_whatever_address_they_call_from() {
        for inside in ["127.0.0.1", "127.0.0.2", "127.9.8.7"] {
            // A Mac has only the first of these unless it is told of more.
            assert!(own(inside.parse().unwrap()) || cfg!(not(target_os = "linux")), "{inside}");
        }
        assert!(!own("192.0.2.1".parse().unwrap()), "the gate calls from outside");
    }

    /// What is said back to somebody who says all of this, by a helper whose own machine they are not on.
    fn says(clock: &Clock, lines: &str, from_inside: bool) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut caller = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (server, clock) = (listener.accept().unwrap().0, clock.clone());
        let answers = thread::spawn(move || if from_inside { clock.serve(server) } else { clock.answer(server) });
        let _ = caller.write_all(lines.as_bytes());
        let _ = caller.shutdown(std::net::Shutdown::Write);
        let mut said = String::new();
        let _ = caller.read_to_string(&mut said);
        let _ = answers.join().unwrap();
        said
    }

    const NOBODY: Others = Others { busy: || None, who: Vec::new, runs: |_| false, waited: |_| Some(0) };

    fn still(key: Option<&str>) -> Clock {
        let clock = Clock { now: || 1000.5, set: |_| Ok(()), others: NOBODY, ..Clock::default() };
        clock.change_key(key.map(str::to_string));
        clock
    }

    #[test]
    fn a_call_from_inside_ends_without_a_word() {
        let clock = still(None);
        assert_eq!(says(&clock, "T 5\n", true), "");
        assert_eq!(clock.lock().at, None);
        assert_eq!(says(&clock, "T 5\n", false), "ok\n");
        assert_eq!(clock.lock().at, Some(5.0));
    }

    #[test]
    fn who_does_not_say_the_key_is_told_nothing_and_changes_nothing() {
        let clock = still(Some("open sesame"));
        for wrong in [
            "B 0\n",
            "T 5\n",
            "K \nT 5\n",
            "K open\nT 5\n",
            "K open sesam3\nT 5\n",
            "k open sesame\nT 5\n",
            "K open sesame",
            "",
        ] {
            assert_eq!(says(&clock, wrong, false), "", "{wrong:?}");
        }
        let endless = "K".repeat(100_000);
        assert_eq!(says(&clock, &endless, false), "", "and it is not listened to for ever");
        assert_eq!(clock.lock().at, None);
        assert_eq!(says(&clock, "K open sesame\nB 0\nT 5\n", false), "1000.500000\nok\n");
        clock.change_key(Some("another".into()));
        assert_eq!(says(&clock, "K open sesame\nB 0\n", false), "");
        assert_eq!(says(&still(None), "K open sesame\nB 0\n", false), "error this helper has no key\n1000.500000\n");
    }

    #[test]
    fn one_that_waits_for_its_key_answers_nobody() {
        let clock = Clock { now: || 1000.5, set: |_| Ok(()), others: NOBODY, ..Clock::locked() };
        assert_eq!(says(&clock, "B 0\n", false), "");
        clock.change_key(Some("a".into()));
        assert_eq!(says(&clock, "K a\nB 0\n", false), "1000.500000\n");
    }

    thread_local! {
        /// The wall clock of a test, and what it was set to.
        static WALL: std::cell::RefCell<(f64, Vec<f64>)> = const { std::cell::RefCell::new((0.0, Vec::new())) };
    }

    fn walled() -> Clock {
        let set = |secs| {
            WALL.with_borrow_mut(|wall| {
                wall.0 = secs;
                wall.1.push(secs);
            });
            Ok(())
        };
        Clock { now: || WALL.with_borrow(|wall| wall.0), set, others: NOBODY, ..Clock::default() }
    }

    fn wall(secs: f64) {
        WALL.with_borrow_mut(|wall| wall.0 = secs);
    }

    #[test]
    fn a_twin_that_is_born_keeps_the_time_of_its_point_until_the_gate_comes_or_a_minute_is_over() {
        for gate_comes in [true, false] {
            WALL.take();
            let (clock, start) = (walled(), Instant::now());
            wall(500.0);
            clock.tick(start);
            wall(500.04);
            clock.tick(start + KEEP_EVERY);
            // The machine carries on from its point, a week later by the wall.
            wall(900_000.0);
            clock.tick(start + KEEP_EVERY * 2);
            clock.born_at(start + KEEP_EVERY * 5);
            assert_eq!(clock.lock().at, Some(500.04));
            clock.tick(start + Duration::from_secs(30));
            assert_eq!(clock.lock().at, Some(500.04), "still, for the replay may take a while to begin");
            if gate_comes {
                assert_eq!(says_here(&clock, "T 501\n"), "ok\n");
            }
            clock.tick(start + BIRTH + Duration::from_secs(1));
            let (held, set) = (clock.lock().at, WALL.with_borrow(|wall| wall.1.last().copied()).unwrap());
            match gate_comes {
                true => assert_eq!((held, set), (Some(501.0), 501.0)),
                false => assert!(held.is_none() && (set - 900_060.92).abs() < 0.01, "{held:?} {set}"),
            }
        }
    }

    thread_local! {
        /// Until when somebody is at work, and what the clock told them when they began.
        static WORKS: std::cell::Cell<(Option<Instant>, f64)> = const { std::cell::Cell::new((None, 0.0)) };
    }

    /// Somebody as MariaDB's thread for timers: it looks at the clock, works for a while, and is done when the clock is not
    /// before that look.
    const TIMERS: Others = Others {
        busy: || Some(usize::from(at_work())),
        who: || at_work().then_some(7).into_iter().collect(),
        runs: |tid| tid == 7 && at_work(),
        waited: |_| Some(0),
    };

    fn at_work() -> bool {
        let (until, looked) = WORKS.get();
        let done = until.is_none_or(|until| Instant::now() > until && WALL.with_borrow(|wall| wall.0) >= looked);
        if done {
            WORKS.set((None, 0.0));
        }
        !done
    }

    #[test]
    fn nobody_who_looked_at_todays_clock_is_left_running_in_circles() {
        // At rest when the clock leaps; with work that ends by itself, however long ago it looked; and in circles, in a
        // twin and in a twin of a twin.
        let today = 900_000.0;
        for (works, looked, held) in
            [(0, today, false), (300, 500.0, false), (1, today, false), (20, today, false), (20, today, true)]
        {
            WALL.take();
            let (clock, start) = (Clock { others: TIMERS, ..walled() }, Instant::now());
            wall(500.0);
            clock.tick(start);
            assert_eq!(says_here(&clock, if held { "T 500\n" } else { "P 1\n" }), "ok\n");
            wall(today);
            let until = (works > 0).then(|| Instant::now() + Duration::from_millis(works));
            WORKS.set((until, looked));
            clock.tick(start + WATCH_EVERY);
            let (now, set) = WALL.with_borrow(|wall| (wall.0, wall.1.clone()));
            assert_eq!(now, 500.0, "{works}: it is held where the point was: {set:?}");
            assert!(!at_work(), "{works}: and nobody waits for a time that does not come: {set:?}");
            let shown_again = set.iter().filter(|secs| **secs >= today).count();
            let in_circles = works > 0 && looked == today;
            assert_eq!(shown_again, usize::from(in_circles), "{works}: today is shown only when it has to be: {set:?}");
        }
        // The gate asks something again as of a second ago, right when a timer was due.
        WALL.take();
        let (clock, start) = (Clock { others: TIMERS, ..walled() }, Instant::now());
        assert_eq!(says_here(&clock, "T 502\n"), "ok\n");
        WORKS.set((Some(start + Duration::from_millis(10)), 502.0));
        assert_eq!(says_here(&clock, "T 501\n"), "ok\n");
        assert_eq!((WALL.with_borrow(|wall| wall.0), at_work()), (501.0, false));
    }

    #[test]
    fn a_machine_with_work_to_do_is_let_do_it_and_shown_nothing() {
        thread_local! {
            static LOOKS: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
            static LOOKS_AT_WAITS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
        }
        let by_turns = Others {
            busy: || Some(2),
            who: || {
                LOOKS.set(LOOKS.get() + 1);
                vec![LOOKS.get() / 5 % 2]
            },
            runs: |_| true,
            waited: |_| Some(0),
        };
        // One that is at work each time, but had to wait a thousand times in between: only the processor is busy.
        // And one that waited once in every look, as nobody does who is in circles.
        let hardly =
            Others { who: || vec![7], waited: |_| Some(LOOKS_AT_WAITS.replace(LOOKS_AT_WAITS.get() + 1)), ..by_turns };
        let waits = Others {
            who: || vec![7],
            waited: |_| Some(LOOKS_AT_WAITS.replace(LOOKS_AT_WAITS.get() + 1000)),
            ..by_turns
        };
        for (others, once) in
            [(by_turns, false), (waits, false), (hardly, false), (Others { who: || vec![7], ..by_turns }, true)]
        {
            WALL.take();
            let (clock, start) = (Clock { others, ..walled() }, Instant::now());
            wall(500.0);
            clock.tick(start);
            assert_eq!(says_here(&clock, "P 1\n"), "ok\n");
            wall(900_000.0);
            clock.tick(start + WATCH_EVERY);
            let (now, shown) = WALL.with_borrow(|wall| (wall.0, wall.1.iter().filter(|secs| **secs > 500.0).count()));
            // One that never rests looks like one in circles, until it goes on whatever the clock shows.
            assert_eq!((now, shown), (500.0, usize::from(once)));
            assert!(start.elapsed() < Duration::from_secs(4), "{:?}", start.elapsed());
        }
    }

    #[test]
    fn who_wakes_up_from_a_point_that_the_gate_takes_never_sees_today_unless_it_is_somebody_elses() {
        for ours in [true, false] {
            WALL.take();
            let (clock, start) = (walled(), Instant::now());
            wall(500.0);
            clock.tick(start);
            assert_eq!(says_here(&clock, "P 1\n"), "ok\n");
            wall(500.005);
            clock.tick(start + WATCH_EVERY);
            wall(900_000.0);
            clock.tick(start + WATCH_EVERY * 2);
            assert_eq!(WALL.with_borrow(|wall| wall.0), 500.005, "before anybody told whose it is");
            match ours {
                true => clock.born_at(start + Duration::from_secs(2)),
                false => clock.not_ours(),
            }
            clock.tick(start + Duration::from_secs(20));
            let (held, now) = (clock.lock().at, WALL.with_borrow(|wall| wall.0));
            match ours {
                true => assert_eq!((held, now), (Some(500.005), 500.005)),
                false => assert!(held.is_none() && now >= 900_000.0, "{held:?} {now}"),
            }
        }
        // The machine itself may stand still for longer than a moment while its point is taken.
        WALL.take();
        let (clock, start) = (walled(), Instant::now());
        wall(500.0);
        clock.tick(start);
        assert_eq!(says_here(&clock, "P 1\n"), "ok\n");
        wall(503.0);
        clock.tick(start + WATCH_EVERY);
        assert_eq!(clock.lock().at, Some(500.0), "it cannot know yet that it is no twin");
        assert_eq!(says_here(&clock, "P 0\n"), "ok\n");
        let (held, now) = (clock.lock().at, WALL.with_borrow(|wall| wall.0));
        assert!(held.is_none() && (503.0..504.0).contains(&now), "{held:?} {now}");
        // The machine itself goes on, and when it sleeps for a week later, its clock is none of ours.
        WALL.take();
        let (clock, start) = (walled(), Instant::now());
        wall(500.0);
        clock.tick(start);
        assert_eq!(says_here(&clock, "P 1\nP 0\n"), "ok\nok\n");
        wall(900_000.0);
        clock.tick(start + KEEP_EVERY);
        assert_eq!((clock.lock().at, WALL.with_borrow(|wall| wall.0)), (None, 900_000.0));
    }

    /// The same as `says`, on this thread, whose wall clock it is.
    fn says_here(clock: &Clock, lines: &str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut caller = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        caller.write_all(lines.as_bytes()).unwrap();
        caller.shutdown(std::net::Shutdown::Write).unwrap();
        clock.answer(listener.accept().unwrap().0).unwrap();
        let mut said = String::new();
        caller.read_to_string(&mut said).unwrap();
        said
    }

    #[test]
    fn nothing_is_held_where_the_clock_did_not_leap_or_the_gate_holds_it_already() {
        WALL.take();
        let clock = walled();
        wall(500.0);
        let start = Instant::now();
        clock.tick(start);
        clock.born_at(start);
        assert_eq!(clock.lock().at, None, "a machine that was not born just now");
        wall(800.0); // it slept for a while, and somebody copies it an hour after it woke
        clock.tick(start + KEEP_EVERY);
        let later = Duration::from_secs(3600);
        wall(800.0 + later.as_secs_f64());
        clock.born_at(start + later);
        assert_eq!(clock.lock().at, None, "and one that was, of a point from this very moment");
        assert_eq!(says_here(&clock, "T 700\n"), "ok\n");
        wall(900_000.0); // a twin became a point, and another was born from it
        clock.born();
        assert_eq!(clock.lock().at, Some(700.0));
        clock.tick(Instant::now());
        assert_eq!(WALL.with_borrow(|wall| wall.0), 700.0);
    }
}

/// The same with the kernel's own threads and turns, and a wall clock that is nobody's but the test's. It needs the right
/// to run before others, and tells most on one processor.
#[cfg(all(test, target_os = "linux"))]
mod threads {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64};

    static WALL: AtomicU64 = AtomicU64::new(0);
    static ASKS: AtomicI32 = AtomicI32::new(0);

    fn wall() -> f64 {
        f64::from_bits(WALL.load(Ordering::SeqCst))
    }

    fn set_wall(secs: f64) -> io::Result<()> {
        WALL.store(secs.to_bits(), Ordering::SeqCst);
        Ok(())
    }

    /// How many nanoseconds this thread had the processor so far.
    fn worked() -> u64 {
        let mut at = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        // SAFETY: it only writes to the timespec, which lives for the whole call.
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut at) };
        at.tv_sec as u64 * 1_000_000_000 + at.tv_nsec as u64
    }

    /// The threads of this very process play the application, but for the one that asks.
    fn who() -> Vec<i32> {
        let all = std::fs::read_dir("/proc/self/task").unwrap().flatten();
        let all = all.filter_map(|entry| entry.file_name().to_str()?.parse().ok());
        all.filter(|tid| *tid != ASKS.load(Ordering::SeqCst) && still::runs(*tid)).collect()
    }

    fn until(stop: &Arc<AtomicBool>, mut works: impl FnMut() + Send + 'static) -> thread::JoinHandle<()> {
        let stop = stop.clone();
        thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                works();
            }
        })
    }

    #[test]
    #[ignore = "it needs the right to run before others"]
    fn whoever_runs_in_circles_is_let_out_beside_others_and_they_hardly_see_today() {
        let today = 900_000.0;
        for turn in 0..12 {
            let (stop, seen) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)));
            let shown = seen.clone();
            // One works without a pause and never looks at the clock. Another one answers: 3 ms of work, and a rest.
            let mut others = vec![until(&stop, move || {
                let (began, mut last) = (Instant::now(), worked());
                while began.elapsed() < Duration::from_millis(3) {
                    let now = worked();
                    let took = if wall() >= today { now - last } else { 0 };
                    shown.fetch_add(took, Ordering::SeqCst);
                    last = now;
                }
                thread::sleep(Duration::from_micros(500));
            })];
            if turn % 2 == 0 {
                others.push(until(&stop, std::hint::spin_loop));
            }
            let lost = thread::spawn(move || {
                while wall() < today {
                    std::hint::spin_loop();
                }
            });
            let asks = thread::spawn(move || {
                // SAFETY: it takes no pointers.
                ASKS.store(unsafe { libc::syscall(libc::SYS_gettid) } as i32, Ordering::SeqCst);
                let busy = || Some(who().len());
                let others = Others { busy, who, runs: still::runs, waited: still::waited };
                let clock = Clock { now: wall, set: set_wall, others, ..Clock::default() };
                clock.put_back(Leap { before: 500.0, after: today, at: Instant::now() }, BORN_BUSY)
            });
            asks.join().unwrap().unwrap();
            thread::sleep(Duration::from_millis(50));
            assert!(lost.is_finished(), "{turn}: it is still in circles");
            assert_eq!(wall(), 500.0);
            // On one processor nobody else has a turn before it is out, and then only until this one wakes up. On more,
            // somebody may be looking right then.
            let one = thread::available_parallelism().is_ok_and(|all| all.get() == 1);
            assert!(!one || seen.load(Ordering::SeqCst) < 2_000_000, "{turn}: seen for {seen:?} ns");
            stop.store(true, Ordering::SeqCst);
            others.into_iter().for_each(|other| other.join().unwrap());
        }
    }
}
