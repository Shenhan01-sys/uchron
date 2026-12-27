//! A machine that was born from a point still holds the connections it had to the others of its application, at addresses
//! that nobody has on its new network. Who waits for a word there waits for minutes, or for ever. This hangs up on all of
//! them, as the other side would if it had just started anew:
//!
//! 1. The machine is given those addresses itself, on its loopback device. Whoever sends to one of them is told at once
//!    that nobody there knows of the connection. Those it was given in an earlier life are taken away before.
//! 2. Who only listens never sends, and would never hear of it. So each such connection is sent a word that makes no
//!    sense, a SYN in the middle of it. The kernel asks back what that was supposed to mean (RFC 5961), and now it did
//!    send something, to an address where nobody knows of it.

use std::{
    collections::HashSet,
    io,
    net::{Ipv4Addr, Ipv6Addr},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    thread,
    time::{Duration, Instant},
};

/// What the addresses are labelled that this put there: nobody else's are touched.
const LABEL: &str = "lo:uchron";
/// So long the connections have to end.
const END: Duration = Duration::from_millis(1500);

/// The states of /proc/net/tcp in which nobody is on the other side: closed, gone and only remembered, and waiting for
/// somebody to call.
const NOBODY: [&str; 3] = ["06", "07", "0A"];

/// One end of a connection and the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Line {
    own: (Ipv4Addr, u16),
    other: (Ipv4Addr, u16),
}

/// Ends every connection to these addresses, and gives how many are left that did not end.
pub fn hang_up(gone: &[Ipv4Addr]) -> io::Result<usize> {
    let lo = Loopback::open()?;
    for old in lo.ours()? {
        lo.change(libc::RTM_DELADDR, old)?;
    }
    for ip in gone {
        lo.change(libc::RTM_NEWADDR, *ip)?;
    }
    let (began, raw, mut none) = (Instant::now(), raw()?, false);
    loop {
        let left = lines(gone)?;
        // It may leave one out as well, so it has to tell twice that there is none.
        if left.is_empty() && none || began.elapsed() > END {
            return Ok(left.len());
        }
        none = left.is_empty();
        for line in &left {
            confuse(&raw, *line)?;
        }
        thread::sleep(Duration::from_millis(if none { 5 } else { 50 }));
    }
}

/// The connections to one of these addresses. The list may tell of one twice while others come and go.
fn lines(gone: &[Ipv4Addr]) -> io::Result<HashSet<Line>> {
    let mut all = std::fs::read_to_string("/proc/net/tcp")?;
    // A kernel may do without the newer protocol.
    all += &std::fs::read_to_string("/proc/net/tcp6").unwrap_or_default();
    Ok(all.lines().filter_map(line).filter(|line| gone.contains(&line.other.0)).collect())
}

/// A row of /proc/net/tcp or tcp6: `1: 0200400A:0CEA 0300400A:D431 01 …`.
fn line(row: &str) -> Option<Line> {
    let mut words = row.split_whitespace().skip(1);
    let (own, other, state) = (end(words.next()?)?, end(words.next()?)?, words.next()?);
    (!NOBODY.contains(&state)).then_some(Line { own, other })
}

/// An address and a port as the kernel writes them: the address in words of four bytes, each as a number of this machine.
fn end(text: &str) -> Option<(Ipv4Addr, u16)> {
    let (ip, port) = text.split_once(':')?;
    let mut bytes = Vec::with_capacity(16);
    for at in (0..ip.len()).step_by(8) {
        bytes.extend(u32::from_str_radix(ip.get(at..at + 8)?, 16).ok()?.to_ne_bytes());
    }
    let ip = match <[u8; 4]>::try_from(bytes.as_slice()) {
        Ok(ip) => Ipv4Addr::from(ip),
        Err(_) => Ipv6Addr::from(<[u8; 16]>::try_from(bytes.as_slice()).ok()?).to_ipv4_mapped()?,
    };
    Some((ip, u16::from_str_radix(port, 16).ok()?))
}

fn done(code: libc::c_int) -> io::Result<libc::c_int> {
    if code < 0 { Err(io::Error::last_os_error()) } else { Ok(code) }
}

fn socket(family: libc::c_int, kind: libc::c_int, protocol: libc::c_int) -> io::Result<OwnedFd> {
    // SAFETY: socket takes no pointers, and what it gives is ours alone.
    Ok(unsafe { OwnedFd::from_raw_fd(done(libc::socket(family, kind | libc::SOCK_CLOEXEC, protocol))?) })
}

/// Sends whole packets, with whatever address of a sender they carry.
fn raw() -> io::Result<OwnedFd> {
    socket(libc::AF_INET, libc::SOCK_RAW, libc::IPPROTO_RAW)
}

/// The sum that IP and TCP check their headers by.
fn sum(bytes: &[u8]) -> u16 {
    let word = |pair: &[u8]| u32::from(u16::from_be_bytes([pair[0], pair.get(1).copied().unwrap_or(0)]));
    let mut sum: u32 = bytes.chunks(2).map(word).sum();
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

/// A SYN from the other end of a connection to this one.
fn syn(line: Line) -> [u8; 40] {
    let mut p = [0; 40];
    p[0] = 0x45; // version 4, five words of header
    p[2..4].copy_from_slice(&40u16.to_be_bytes());
    (p[8], p[9]) = (64, libc::IPPROTO_TCP as u8);
    p[12..16].copy_from_slice(&line.other.0.octets());
    p[16..20].copy_from_slice(&line.own.0.octets());
    let ip = sum(&p[..20]);
    p[10..12].copy_from_slice(&ip.to_be_bytes());
    p[20..22].copy_from_slice(&line.other.1.to_be_bytes());
    p[22..24].copy_from_slice(&line.own.1.to_be_bytes());
    (p[32], p[33]) = (5 << 4, 2); // five words of header, and SYN
    p[34..36].copy_from_slice(&1024u16.to_be_bytes());
    let mut checked = [0; 32];
    checked[..8].copy_from_slice(&p[12..20]);
    (checked[9], checked[11]) = (libc::IPPROTO_TCP as u8, 20);
    checked[12..].copy_from_slice(&p[20..]);
    let tcp = sum(&checked);
    p[36..38].copy_from_slice(&tcp.to_be_bytes());
    p
}

fn confuse(raw: &OwnedFd, line: Line) -> io::Result<()> {
    let packet = syn(line);
    let to = libc::sockaddr_in {
        sin_family: libc::AF_INET as libc::sa_family_t,
        sin_port: 0,
        sin_addr: libc::in_addr { s_addr: u32::from(line.own.0).to_be() },
        sin_zero: [0; 8],
    };
    let (data, address) = (packet.as_ptr().cast(), std::ptr::from_ref(&to).cast());
    // SAFETY: both point to values of these lengths that live for the whole call.
    let sent = unsafe {
        libc::sendto(raw.as_raw_fd(), data, packet.len(), 0, address, size_of::<libc::sockaddr_in>() as libc::socklen_t)
    };
    if sent < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// The loopback device's addresses, by rtnetlink.
struct Loopback {
    talk: OwnedFd,
    index: u32,
}

const HEADER: usize = 16;
const ADDRESS: usize = 8;

fn aligned(len: usize) -> usize {
    len.div_ceil(4) * 4
}

fn attribute(kind: u16, value: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend((4 + value.len() as u16).to_ne_bytes());
    out.extend(kind.to_ne_bytes());
    out.extend(value);
    out.resize(aligned(out.len()), 0);
    out
}

/// The attributes in these bytes, by their kind.
fn attributes(mut from: &[u8]) -> Vec<(u16, &[u8])> {
    let mut all = Vec::new();
    while from.len() >= 4 {
        let len = usize::from(u16::from_ne_bytes([from[0], from[1]]));
        let Some(value) = from.get(4..len) else { break };
        all.push((u16::from_ne_bytes([from[2], from[3]]), value));
        from = from.get(aligned(len)..).unwrap_or_default();
    }
    all
}

/// The address in a message about one, when this put it there.
fn ours(message: &[u8]) -> Option<Ipv4Addr> {
    let told = attributes(message.get(ADDRESS..)?);
    let of = |kind| told.iter().find(|(k, _)| *k == kind).map(|(_, value)| *value);
    let label = of(libc::IFA_LABEL)?;
    let ip = <[u8; 4]>::try_from(of(libc::IFA_LOCAL)?).ok()?;
    (label.strip_suffix(&[0]).unwrap_or(label) == LABEL.as_bytes()).then(|| ip.into())
}

impl Loopback {
    fn open() -> io::Result<Self> {
        let talk = socket(libc::AF_NETLINK, libc::SOCK_RAW, libc::NETLINK_ROUTE)?;
        // SAFETY: the name is a text that ends with a zero.
        match unsafe { libc::if_nametoindex(c"lo".as_ptr()) } {
            0 => Err(io::Error::last_os_error()),
            index => Ok(Loopback { talk, index }),
        }
    }

    fn say(&self, kind: u16, flags: libc::c_int, prefix: u8, attributes: &[u8]) -> io::Result<()> {
        let mut m = Vec::new();
        m.extend(((HEADER + ADDRESS + attributes.len()) as u32).to_ne_bytes());
        m.extend(kind.to_ne_bytes());
        m.extend(((libc::NLM_F_REQUEST | flags) as u16).to_ne_bytes());
        m.extend([0; 8]); // its number, and who asks
        m.extend([libc::AF_INET as u8, prefix, 0, 0]);
        m.extend(self.index.to_ne_bytes());
        m.extend(attributes);
        // SAFETY: the message lives for the whole call, and is as long as said.
        let sent = unsafe { libc::send(self.talk.as_raw_fd(), m.as_ptr().cast(), m.len(), 0) };
        if sent < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    /// Hears the answer to the end: every message of `kind`, or how it failed.
    fn hear(&self, kind: u16) -> io::Result<Vec<Vec<u8>>> {
        let (mut all, mut buffer) = (Vec::new(), vec![0u8; 1 << 16]);
        loop {
            // SAFETY: the buffer is as long as said.
            let read = unsafe { libc::recv(self.talk.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len(), 0) };
            let mut left = &buffer[..usize::try_from(read).map_err(|_| io::Error::last_os_error())?];
            while left.len() >= HEADER {
                let len = u32::from_ne_bytes([left[0], left[1], left[2], left[3]]) as usize;
                let Some(body) = left.get(HEADER..len) else { return Err(io::ErrorKind::InvalidData.into()) };
                match i32::from(u16::from_ne_bytes([left[4], left[5]])) {
                    libc::NLMSG_DONE => return Ok(all),
                    libc::NLMSG_ERROR => {
                        let code = body.first_chunk().map_or(0, |code| i32::from_ne_bytes(*code));
                        return if code == 0 { Ok(all) } else { Err(io::Error::from_raw_os_error(-code)) };
                    }
                    other if other == i32::from(kind) => all.push(body.to_vec()),
                    _ => {}
                }
                left = left.get(aligned(len)..).unwrap_or_default();
            }
        }
    }

    /// The addresses that this put there.
    fn ours(&self) -> io::Result<Vec<Ipv4Addr>> {
        self.say(libc::RTM_GETADDR, libc::NLM_F_DUMP, 0, &[])?;
        Ok(self.hear(libc::RTM_NEWADDR)?.iter().filter_map(|m| ours(m)).collect())
    }

    /// Adds an address or takes it away. One that is there already, or is gone, is as it should be.
    fn change(&self, how: u16, ip: Ipv4Addr) -> io::Result<()> {
        let label = [LABEL.as_bytes(), &[0]].concat();
        let ip = ip.octets();
        let said =
            [attribute(libc::IFA_LOCAL, &ip), attribute(libc::IFA_ADDRESS, &ip), attribute(libc::IFA_LABEL, &label)];
        let flags = if how == libc::RTM_NEWADDR { libc::NLM_F_CREATE | libc::NLM_F_EXCL } else { 0 };
        self.say(how, libc::NLM_F_ACK | flags, 32, &said.concat())?;
        match self.hear(how) {
            Err(e) if matches!(e.raw_os_error(), Some(libc::EEXIST | libc::EADDRNOTAVAIL)) => Ok(()),
            told => told.map(drop),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::{SocketAddr, TcpListener, TcpStream},
    };

    #[test]
    fn the_kernels_list_of_connections_is_read_in_both_protocols() {
        let own = |at: usize| u32::from_ne_bytes([10, 64, 0, at as u8]);
        let (shop, db) = (format!("{:08X}:9C40", own(3)), format!("{:08X}:0CEA", own(2)));
        let line = |own, other| Line { own, other };
        let (s, d) = ((Ipv4Addr::new(10, 64, 0, 3), 40000), (Ipv4Addr::new(10, 64, 0, 2), 3306));
        assert_eq!(super::line(&format!("   1: {shop} {db} 01 00000000:00000000 00:00000000")), Some(line(s, d)));
        // A server that listens in the newer protocol has its callers there, in the older one's addresses.
        let mapped = format!("{:08X}{:08X}{:08X}", 0, 0, u32::from_ne_bytes([0, 0, 0xff, 0xff]));
        assert_eq!(super::line(&format!("   1: {mapped}{db} {mapped}{shop} 01 0:0 0:0")), Some(line(d, s)));
        for nobody in NOBODY {
            assert_eq!(super::line(&format!("   1: {shop} {db} {nobody} 0:0 0:0")), None);
        }
        assert_eq!(super::line("  sl  local_address rem_address   st tx_queue rx_queue"), None);
        let newer = "00000000000000000000000001000000";
        assert_eq!(
            super::line(&format!("   1: {newer}:0CEA {newer}:9C40 01 0:0 0:0")),
            None,
            "nobody comes from there"
        );
    }

    #[test]
    fn a_word_out_of_place_has_sums_that_a_kernel_accepts() {
        let line = Line { own: (Ipv4Addr::new(10, 64, 0, 3), 40000), other: (Ipv4Addr::new(10, 64, 0, 2), 3306) };
        let p = syn(line);
        assert_eq!((&p[12..16], &p[16..20], p[33]), (&[10, 64, 0, 2][..], &[10, 64, 0, 3][..], 2));
        assert_eq!((&p[20..22], &p[22..24]), (&3306u16.to_be_bytes()[..], &40000u16.to_be_bytes()[..]));
        assert_eq!(sum(&p[..20]), 0);
        assert_eq!(sum(&[&p[12..20], &[0, 6, 0, 20], &p[20..]].concat()), 0);
    }

    /// Closes one end of a connection without a word to the other, as a machine does that is not there any more.
    fn vanish(s: TcpStream) {
        let on: libc::c_int = 1;
        // SAFETY: the option is a number of this length.
        let told = unsafe {
            let len = size_of::<libc::c_int>() as libc::socklen_t;
            libc::setsockopt(s.as_raw_fd(), libc::IPPROTO_TCP, libc::TCP_REPAIR, std::ptr::from_ref(&on).cast(), len)
        };
        done(told).unwrap();
    }

    /// `unshare -n`, with the loopback device up: this changes the addresses of the machine it runs on.
    #[test]
    #[ignore = "needs root, in a network of its own"]
    fn who_waits_for_a_machine_that_is_gone_is_told_so() {
        let (shop, db) = (Ipv4Addr::new(10, 64, 0, 3), Ipv4Addr::new(10, 64, 0, 2));
        let lo = Loopback::open().unwrap();
        lo.change(libc::RTM_NEWADDR, db).unwrap();
        let listener = TcpListener::bind((db, 0)).unwrap();
        let open = || {
            let s = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            vanish(listener.accept().unwrap().0);
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            s
        };
        let (mut listens, mut speaks) = (open(), open());
        assert_eq!(listens.peer_addr().unwrap().ip(), db);
        lo.change(libc::RTM_DELADDR, db).unwrap();
        let open = (0..10).map(|_| lines(&[db]).unwrap().len()).max();
        assert_eq!(open, Some(2), "both are open still, and nobody is there");
        let waits = thread::spawn(move || listens.read(&mut [0]).unwrap_err().raw_os_error());
        thread::sleep(Duration::from_millis(300));
        assert!(!waits.is_finished());

        assert_eq!(hang_up(&[shop, db]).unwrap(), 0);
        assert_eq!(waits.join().unwrap(), Some(libc::ECONNRESET), "who listens hears of it as well");
        assert!(speaks.write_all(b"still there?").and_then(|()| speaks.read(&mut [0])).is_err());
        assert_eq!(lo.ours().unwrap(), [shop, db]);
        let refused = TcpStream::connect_timeout(&SocketAddr::from((shop, 1)), Duration::from_secs(1)).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::ConnectionRefused, "at once");

        // In its next life the machine has others to forget, and these addresses may be somebody's again.
        let next = Ipv4Addr::new(10, 64, 0, 9);
        assert_eq!(hang_up(&[next]).unwrap(), 0);
        assert_eq!(lo.ours().unwrap(), [next]);
        assert_eq!(hang_up(&[]).unwrap(), 0);
        assert_eq!(lo.ours().unwrap(), Vec::<Ipv4Addr>::new());
    }
}
