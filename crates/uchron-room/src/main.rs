//! uchron-room: what an agent in a machine without a network device talks to when it asks its model something. It listens
//! on this machine's own address, and what it hears goes out through its standard output and comes back through its
//! standard input, which are uchron's: `uchron-room [PORT]`.
//!
//! It decides nothing and knows no key. Whoever takes it over can say no more than an agent can anyway, and uchron holds
//! every word of it against its rules.
//!
//! Each piece goes as four bytes of the connection's number, four of its length, and that many bytes. A piece without any
//! ends the connection, and the one with number 0 tells that somebody listens now.

use std::{
    collections::HashMap,
    io::{self, Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::{Arc, Mutex, PoisonError},
    thread,
};

const PORT: u16 = 8080;
const PIECE: usize = 32 * 1024;

type Open = Arc<Mutex<HashMap<u32, TcpStream>>>;

fn tell(out: &Mutex<impl Write>, no: u32, piece: &[u8]) -> io::Result<()> {
    let mut out = out.lock().unwrap_or_else(PoisonError::into_inner);
    out.write_all(&no.to_be_bytes())?;
    out.write_all(&(piece.len() as u32).to_be_bytes())?;
    out.write_all(piece)?;
    out.flush()
}

/// Carries what one connection says until it says no more.
fn carry(mut from: impl Read, no: u32, out: &Mutex<impl Write>) -> io::Result<()> {
    let mut piece = vec![0; PIECE];
    loop {
        let n = match from.read(&mut piece) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            read => read.unwrap_or(0),
        };
        tell(out, no, &piece[..n])?;
        if n == 0 {
            return Ok(());
        }
    }
}

/// Hands out what comes back, until uchron goes.
fn hand_out(mut from: impl Read, open: &Open) -> io::Result<()> {
    let mut head = [0; 8];
    loop {
        from.read_exact(&mut head)?;
        let [no, length] = [0, 4].map(|at| u32::from_be_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]));
        let mut piece = vec![0; length as usize];
        from.read_exact(&mut piece)?;
        let mut open = open.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(to) = open.get_mut(&no) else { continue };
        // One that hung up hears nothing any more, and that is its own affair.
        if length == 0 || to.write_all(&piece).is_err() {
            let _ = to.shutdown(Shutdown::Both);
            open.remove(&no);
        }
    }
}

fn main() -> io::Result<()> {
    let port = match std::env::args().nth(1) {
        Some(port) => port.parse().map_err(|e| io::Error::other(format!("port {port:?}: {e}")))?,
        None => PORT,
    };
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    let (out, open) = (Arc::new(Mutex::new(io::stdout())), Open::default());
    tell(&out, 0, &[])?;
    let known = open.clone();
    thread::spawn(move || {
        for (no, came) in (1u32..).zip(listener.incoming()) {
            let Ok(from) = came else { continue };
            let Ok(to) = from.try_clone() else { continue };
            known.lock().unwrap_or_else(PoisonError::into_inner).insert(no, to);
            let out = out.clone();
            // When uchron is gone nobody can be told anything.
            thread::spawn(move || carry(from, no, &out).unwrap_or_else(|_| std::process::exit(0)));
        }
    });
    match hand_out(io::stdin().lock(), &open) {
        Err(e) if e.kind() != io::ErrorKind::UnexpectedEof => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_said_goes_out_in_pieces_and_ends() {
        let out = Mutex::new(Vec::new());
        carry(&b"hello"[..], 7, &out).unwrap();
        assert_eq!(out.into_inner().unwrap(), b"\0\0\0\x07\0\0\0\x05hello\0\0\0\x07\0\0\0\0");
    }

    #[test]
    fn what_comes_back_goes_to_whoever_asked_and_to_nobody_else() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut asks = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let open = Open::default();
        open.lock().unwrap().insert(3, listener.accept().unwrap().0);
        let back = b"\0\0\0\x09\0\0\0\x02no\0\0\0\x03\0\0\0\x03yes\0\0\0\x03\0\0\0\0";
        assert_eq!(hand_out(&back[..], &open).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
        let mut heard = String::new();
        asks.read_to_string(&mut heard).unwrap();
        assert_eq!((heard.as_str(), open.lock().unwrap().len()), ("yes", 0));
    }
}
