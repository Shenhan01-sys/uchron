//! The server's own clock, asked through the small helper inside the machine (`uchron-clock`, port 9), which may want a
//! key before it answers.
//!
//! The gate never writes its own clock down as the server's: a virtax capture pauses the machine, and its clock comes
//! back tens of milliseconds off. Only the machine can say what time it wrote into its data.

use futures_util::future::{join_all, try_join_all};
use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufStream},
    net::TcpStream,
    sync::Mutex,
    time::timeout,
};

const WAIT: Duration = Duration::from_secs(5);
/// The same while the gate is shut.
const AT_ONCE: Duration = Duration::from_secs(2);
/// The year 2200. No clock that can be believed tells a later time.
const LAST: f64 = 7_258_118_400.0;
/// No answer is longer.
const LINE: u64 = 200;

/// A few open lines to the helper, used in turn, so that requests side by side do not queue for the time. Where several
/// machines belong together, the first one's clock is read, and all of them are set.
pub struct Clock {
    addr: SocketAddr,
    lines: Vec<Mutex<Option<BufStream<TcpStream>>>>,
    next: AtomicUsize,
    key: Option<Arc<str>>,
    others: Vec<Clock>,
}

impl Clock {
    pub fn new(addr: SocketAddr, lines: usize) -> Self {
        let lines = (0..lines.max(1)).map(|_| Mutex::new(None)).collect();
        Clock { addr, lines, next: AtomicUsize::new(0), key: None, others: Vec::new() }
    }

    pub fn keyed(mut self, key: Option<Arc<str>>) -> Self {
        self.key = key;
        self
    }

    /// The clock of another machine with the same helper in it, and of those that belong to it: a twin has everything the
    /// machine had.
    pub fn like(&self, ip: IpAddr, others: &[IpAddr], lines: usize) -> Self {
        let one = |ip: &IpAddr| Clock::new(SocketAddr::new(*ip, self.addr.port()), lines).keyed(self.key.clone());
        Clock { others: others.iter().map(one).collect(), ..one(&ip) }
    }

    /// The same clocks, by so many lines of their own.
    pub fn again(&self, lines: usize) -> Self {
        let others: Vec<IpAddr> = self.others.iter().map(|c| c.addr.ip()).collect();
        self.like(self.addr.ip(), &others, lines)
    }

    fn all(&self) -> impl Iterator<Item = &Clock> {
        [self].into_iter().chain(&self.others)
    }

    /// Seconds since the epoch, by the machine's wall clock.
    pub async fn read(&self) -> io::Result<f64> {
        let answer = self.ask("B 0").await?;
        let secs = answer.trim().parse().ok().filter(|secs: &f64| (0.0..LAST).contains(secs));
        secs.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, format!("the clock said {answer:?}")))
    }

    /// The same, once every one of the helpers answers.
    pub async fn all_answer(&self) -> io::Result<f64> {
        try_join_all(self.others.iter().map(Clock::read)).await?;
        self.read().await
    }

    /// Sets the machine's wall clock; with `hold` it stays there until the next call.
    pub async fn set(&self, secs: f64, hold: bool) -> io::Result<()> {
        let line = format!("{} {secs:.6}", if hold { "T" } else { "L" });
        let said = try_join_all(self.all().map(|clock| clock.ask(&line))).await?;
        match said.iter().find(|answer| answer.trim() != "ok") {
            None => Ok(()),
            Some(answer) => Err(io::Error::new(io::ErrorKind::InvalidData, format!("the clock said {answer:?}"))),
        }
    }

    /// Ends every connection that is open in these machines to one of these addresses, where nobody is any more. Without
    /// any, only asks whether they answer.
    pub async fn hang_up(&self, gone: &[Ipv4Addr]) -> io::Result<()> {
        if gone.is_empty() {
            return self.all_answer().await.map(drop);
        }
        let line = gone.iter().fold("H".to_string(), |line, ip| format!("{line} {ip}"));
        let said = try_join_all(self.all().map(|clock| clock.ask(&line))).await?;
        match said.iter().find(|answer| answer.trim() != "ok") {
            None => Ok(()),
            Some(answer) => Err(io::Error::other(format!(
                "connections from before the point cannot be ended: the helper on port {}, which may be an older one, said \
                 {answer:?}",
                self.addr.port()
            ))),
        }
    }

    /// Tells the helper that a point of its machine is about to be taken, or that it was. An older one does not know what
    /// that is, and can do without.
    pub async fn point(&self, begins: bool) {
        join_all(self.all().map(|clock| clock.ask(if begins { "P 1" } else { "P 0" }))).await;
    }

    /// The same as [`Clock::read`], and [`Clock::point`], for visitors who wait for it. A helper that says nothing, in a
    /// machine that somebody broke into, holds them up only so long.
    pub async fn read_at_once(&self) -> Option<f64> {
        timeout(AT_ONCE, self.read()).await.ok()?.ok()
    }

    pub async fn point_at_once(&self, begins: bool) {
        let _ = timeout(AT_ONCE, self.point(begins)).await;
    }

    async fn ask(&self, line: &str) -> io::Result<String> {
        let mut slot = self.lines[self.next.fetch_add(1, Ordering::Relaxed) % self.lines.len()].lock().await;
        let mut last = io::Error::from(io::ErrorKind::NotConnected);
        for _ in 0..2 {
            // Taken out while it is asked: when nobody waits for the answer any more, nobody else shall read it as theirs.
            let mut s = match slot.take() {
                Some(s) => s,
                None => self.line().await?,
            };
            match timeout(WAIT, exchange(&mut s, line)).await {
                Ok(Ok(answer)) => {
                    *slot = Some(s);
                    return Ok(answer);
                }
                Ok(Err(e)) => last = e,
                Err(_) => last = io::ErrorKind::TimedOut.into(),
            }
        }
        Err(last)
    }

    async fn line(&self) -> io::Result<BufStream<TcpStream>> {
        let s = timeout(WAIT, TcpStream::connect(self.addr)).await.map_err(|_| io::ErrorKind::TimedOut)??;
        let _ = s.set_nodelay(true);
        let mut s = BufStream::new(s);
        if let Some(key) = &self.key {
            s.write_all(format!("K {key}\n").as_bytes()).await?; // goes out with the first question
        }
        Ok(s)
    }
}

async fn exchange(s: &mut BufStream<TcpStream>, line: &str) -> io::Result<String> {
    s.write_all(line.as_bytes()).await?;
    s.write_all(b"\n").await?;
    s.flush().await?;
    // Whoever broke into the machine may answer in the helper's place, and go on for ever.
    let mut answer = String::new();
    if s.take(LINE).read_line(&mut answer).await? == 0 {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "it hung up: is the key another one?"));
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as Slot;
    use tokio::net::TcpListener;

    /// A helper that writes down what it is told, and tells this time.
    async fn helper(ip: &str, port: u16, tells: &'static str) -> (SocketAddr, Arc<Slot<Vec<String>>>) {
        let (at, told) = (TcpListener::bind((ip, port)).await.unwrap(), Arc::<Slot<Vec<String>>>::default());
        let (addr, says) = (at.local_addr().unwrap(), told.clone());
        tokio::spawn(async move {
            while let Ok((s, _)) = at.accept().await {
                let (mut s, says) = (BufStream::new(s), says.clone());
                tokio::spawn(async move {
                    let mut line = String::new();
                    while s.read_line(&mut line).await.is_ok_and(|n| n > 0) {
                        let asked = std::mem::take(&mut line).trim().to_string();
                        let answer = if asked.starts_with('B') { tells } else { "ok" };
                        if !asked.starts_with('K') {
                            s.write_all(format!("{answer}\n").as_bytes()).await.unwrap();
                            s.flush().await.unwrap();
                        }
                        says.lock().unwrap().push(asked);
                    }
                });
            }
        });
        (addr, told)
    }

    #[tokio::test]
    async fn the_clocks_of_machines_that_belong_together_are_set_together_and_the_first_is_read() {
        let (shop, by_shop) = helper("127.0.0.1", 0, "100.5").await;
        let here = Clock::new(shop, 2).keyed(Some("secret".into()));
        here.set(7.0, true).await.unwrap();
        assert_eq!(*by_shop.lock().unwrap(), ["K secret", "T 7.000000"], "one that is alone");
        // Another address of this machine, where there is one. Elsewhere nothing can be tried.
        let Ok(there) = TcpListener::bind(("127.0.0.2", shop.port())).await else { return };
        drop(there);
        let (db, by_db) = helper("127.0.0.2", shop.port(), "200.5").await;
        let both = here.like(shop.ip(), &[db.ip()], 1).again(1);
        assert_eq!((both.read().await.unwrap(), both.all_answer().await.unwrap()), (100.5, 100.5));
        both.set(9.5, false).await.unwrap();
        both.point(true).await;
        assert_eq!(*by_db.lock().unwrap(), ["K secret", "B 0", "L 9.500000", "P 1"]);
        assert!(by_shop.lock().unwrap().ends_with(&["L 9.500000".into(), "P 1".into()]));
    }

    #[tokio::test]
    async fn a_helper_that_says_nothing_holds_nobody_up_for_long_and_is_not_heard_too_late() {
        let at = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let clock = Clock::new(at.local_addr().unwrap(), 1);
        tokio::spawn(async move {
            let mut turn = 0;
            while let Ok((s, _)) = at.accept().await {
                turn += 1;
                tokio::spawn(async move {
                    // The first one answers when nobody waits any more.
                    tokio::time::sleep(if turn == 1 { AT_ONCE + Duration::from_millis(200) } else { Duration::ZERO })
                        .await;
                    let mut s = BufStream::new(s);
                    while s.read_line(&mut String::new()).await.is_ok_and(|n| n > 0) {
                        let _ = s.write_all(format!("{turn}.0\n").as_bytes()).await;
                        let _ = s.flush().await;
                    }
                });
            }
        });
        let began = std::time::Instant::now();
        assert_eq!(clock.read_at_once().await, None);
        assert!(began.elapsed() < AT_ONCE * 2, "{:?}", began.elapsed());
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(clock.read_at_once().await, Some(2.0), "what the first one said too late is nobody's answer");
    }

    #[tokio::test]
    async fn every_helper_ends_the_connections_to_who_is_gone_and_one_that_cannot_is_heard() {
        let (shop, shop_told) = helper("127.0.0.1", 0, "5.0").await;
        let clock = Clock::new(shop, 1);
        clock.hang_up(&[]).await.unwrap();
        clock.hang_up(&["10.64.0.3".parse().unwrap(), "10.64.0.2".parse().unwrap()]).await.unwrap();
        assert_eq!(*shop_told.lock().unwrap(), ["B 0", "H 10.64.0.3 10.64.0.2"]);

        let at = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let old = Clock::new(at.local_addr().unwrap(), 1);
        tokio::spawn(async move {
            let mut s = BufStream::new(at.accept().await.unwrap().0);
            s.read_line(&mut String::new()).await.unwrap();
            s.write_all(b"error unknown command\n").await.unwrap();
            s.flush().await.unwrap();
        });
        let e = old.hang_up(&["10.64.0.3".parse().unwrap()]).await.unwrap_err();
        assert!(e.to_string().contains("unknown command"), "{e}");
    }
}
