//! uchron-clock: the small helper uchron puts inside a machine. One line in, one line out, over TCP:
//!
//! - `B 0` answers the wall clock now, in seconds since the epoch, to the microsecond.
//! - `T s` sets the clock to `s` and holds it there, so that a replayed request writes the time the original wrote.
//! - `L s` sets the clock to `s` and lets it run again.
//!
//! Holding sets the clock back every 40 ms, so a request replayed under it sees at most that much drift. It needs the
//! right to set the clock (CAP_SYS_TIME), which root inside a virtax machine has.
//!
//! `uchron-clock [PORT]`: the port is 9 unless given. Everybody outside the machine is answered, so nothing but the gate
//! should reach the port: not a neighbour on its network, and not a container in it.

use std::{
    io::{self, BufRead, BufReader, Write},
    net::{IpAddr, TcpListener, TcpStream, UdpSocket},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const KEEP_EVERY: Duration = Duration::from_millis(40);

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn set(secs: f64) -> io::Result<()> {
    let whole = secs.floor();
    let at = libc::timespec { tv_sec: whole as libc::time_t, tv_nsec: ((secs - whole) * 1e9) as libc::c_long };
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

fn serve(s: TcpStream, held: Arc<Mutex<Option<f64>>>) -> io::Result<()> {
    if own(s.peer_addr()?.ip()) {
        return Ok(());
    }
    s.set_nodelay(true)?;
    let mut out = s.try_clone()?;
    for line in BufReader::new(s).lines() {
        let line = line?;
        let mut words = line.split_whitespace();
        let reply = match (words.next(), words.next().map(str::parse::<f64>)) {
            (Some("B"), _) => format!("{:.6}\n", now()),
            (Some(how @ ("T" | "L")), Some(Ok(secs))) => {
                let mut keep = held.lock().unwrap_or_else(|e| e.into_inner());
                *keep = (how == "T").then_some(secs);
                match set(secs) {
                    Ok(()) => "ok\n".to_string(),
                    Err(e) => format!("error {e}\n"),
                }
            }
            _ => "error unknown command\n".to_string(),
        };
        out.write_all(reply.as_bytes())?;
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let port: u16 = match std::env::args().nth(1) {
        Some(p) => p.parse().map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, format!("port {p:?}: {e}")))?,
        None => 9,
    };
    let listener = TcpListener::bind(("0.0.0.0", port))?;
    let held = Arc::new(Mutex::new(None::<f64>));
    let keeper = held.clone();
    thread::spawn(move || {
        loop {
            thread::sleep(KEEP_EVERY);
            if let Some(secs) = *keeper.lock().unwrap_or_else(|e| e.into_inner()) {
                let _ = set(secs);
            }
        }
    });
    for s in listener.incoming().flatten() {
        let held = held.clone();
        thread::spawn(move || {
            let _ = serve(s, held);
        });
    }
    Ok(())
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

    #[test]
    fn a_call_from_inside_ends_without_a_word() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut caller = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let held = Arc::new(Mutex::new(None));
        serve(listener.accept().unwrap().0, held.clone()).unwrap();
        let _ = caller.write_all(b"T 0\n");
        let mut said = String::new();
        let _ = BufReader::new(caller).read_line(&mut said);
        assert!(said.is_empty() && held.lock().unwrap().is_none());
    }
}
