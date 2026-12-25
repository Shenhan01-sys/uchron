//! The server's own clock, asked through the small helper inside the machine (`uchron-clock`, port 9).
//!
//! The gate never writes its own clock down as the server's: a virtax capture pauses the machine, and its clock comes
//! back tens of milliseconds off. Only the machine can say what time it wrote into its data.

use std::{
    io,
    net::SocketAddr,
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufStream},
    net::TcpStream,
    sync::Mutex,
    time::timeout,
};

const WAIT: Duration = Duration::from_secs(5);
/// The year 2200. No clock that can be believed tells a later time.
const LAST: f64 = 7_258_118_400.0;
/// No answer is longer.
const LINE: u64 = 200;

/// A few open lines to the helper, used in turn, so that requests side by side do not queue for the time.
pub struct Clock {
    addr: SocketAddr,
    lines: Vec<Mutex<Option<BufStream<TcpStream>>>>,
    next: AtomicUsize,
}

impl Clock {
    pub fn new(addr: SocketAddr, lines: usize) -> Self {
        Clock { addr, lines: (0..lines.max(1)).map(|_| Mutex::new(None)).collect(), next: AtomicUsize::new(0) }
    }

    /// Seconds since the epoch, by the machine's wall clock.
    pub async fn read(&self) -> io::Result<f64> {
        let answer = self.ask("B 0").await?;
        let secs = answer.trim().parse().ok().filter(|secs: &f64| (0.0..LAST).contains(secs));
        secs.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, format!("the clock said {answer:?}")))
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// Sets the machine's wall clock; with `hold` it stays there until the next call.
    pub async fn set(&self, secs: f64, hold: bool) -> io::Result<()> {
        let answer = self.ask(&format!("{} {secs:.6}", if hold { "T" } else { "L" })).await?;
        if answer.trim() == "ok" {
            Ok(())
        } else {
            Err(io::Error::new(io::ErrorKind::InvalidData, format!("the clock said {answer:?}")))
        }
    }

    async fn ask(&self, line: &str) -> io::Result<String> {
        let mut slot = self.lines[self.next.fetch_add(1, Ordering::Relaxed) % self.lines.len()].lock().await;
        let mut last = io::Error::from(io::ErrorKind::NotConnected);
        for _ in 0..2 {
            if slot.is_none() {
                let s = timeout(WAIT, TcpStream::connect(self.addr))
                    .await
                    .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;
                let _ = s.set_nodelay(true);
                *slot = Some(BufStream::new(s));
            }
            let Some(s) = slot.as_mut() else { continue };
            match timeout(WAIT, exchange(s, line)).await {
                Ok(Ok(answer)) => return Ok(answer),
                Ok(Err(e)) => last = e,
                Err(_) => last = io::ErrorKind::TimedOut.into(),
            }
            *slot = None; // a broken line is made again, once
        }
        Err(last)
    }
}

async fn exchange(s: &mut BufStream<TcpStream>, line: &str) -> io::Result<String> {
    s.write_all(line.as_bytes()).await?;
    s.write_all(b"\n").await?;
    s.flush().await?;
    // Whoever broke into the machine may answer in the helper's place, and go on for ever.
    let mut answer = String::new();
    if s.take(LINE).read_line(&mut answer).await? == 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(answer)
}
