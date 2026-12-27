//! uchron-clock: the small helper uchron needs inside a machine, for whoever puts it there by hand. What it answers is
//! told in the library beside this.
//!
//! `uchron-clock [PORT] [--key-file FILE]`: the port is 9 unless given. Without a key everybody outside the machine is
//! answered, so nothing but the gate should reach the port: not a neighbour on its network, and not a container in it.

use std::{io, thread};
use uchron_clock::Clock;

fn main() -> io::Result<()> {
    let bad = |why: String| io::Error::new(io::ErrorKind::InvalidInput, why);
    let (mut port, mut key, mut args) = (9u16, None, std::env::args().skip(1));
    while let Some(arg) = args.next() {
        if arg == "--key-file" {
            let file = args.next().ok_or_else(|| bad("--key-file needs a file".into()))?;
            let said = std::fs::read_to_string(&file).map_err(|e| bad(format!("{file}: {e}")))?;
            key = Some(said.trim().to_string()).filter(|key| !key.is_empty());
            key.as_ref().ok_or_else(|| bad(format!("{file} is empty")))?;
        } else {
            port = arg.parse().map_err(|e| bad(format!("port {arg:?}: {e}")))?;
        }
    }
    let clock = Clock::keyed(key);
    let keeper = clock.clone();
    thread::spawn(move || keeper.keep());
    clock.listen(port)
}
