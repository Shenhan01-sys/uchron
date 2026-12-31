//! Just enough HTTP/1.1 to stand between a visitor and a web server without changing what either of them says.
//!
//! Header names and values keep their case, their order and their repeats. Only the headers that belong to one
//! connection are set by the gate itself (RFC 9110 section 7.6.1), and a body always goes on with a Content-Length,
//! so the journal holds each message exactly as the other side got it.

use flate2::read::MultiGzDecoder;
use std::{
    borrow::Cow,
    io::{self, Read},
    time::Duration,
};
use tokio::io::{AsyncRead, AsyncReadExt};

/// Headers about one connection rather than the message: a proxy sets these itself.
const HOP_BY_HOP: [&str; 9] = [
    "connection",
    "keep-alive",
    "proxy-connection",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "expect",
    "content-length",
];
const MAX_HEAD: usize = 64 * 1024;
const READ: usize = 64 * 1024;
/// How large a body may be out of its compression to be compared.
const LARGEST: usize = 256 << 20;

pub type Headers = Vec<(String, Vec<u8>)>;

/// A head parsed from the start of a buffer: how many bytes it took, and what it said. None until it is all there.
type Parsed<T> = io::Result<Option<(usize, T)>>;

struct ResponseHead {
    status: u16,
    reason: String,
    headers: Headers,
}

pub fn bad(why: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.into())
}

fn named<'a>(headers: &'a Headers, name: &'a str) -> impl Iterator<Item = &'a [u8]> + 'a {
    headers.iter().filter(move |(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_slice())
}

fn tokens(value: &[u8]) -> impl Iterator<Item = String> + '_ {
    value
        .split(|&b| b == b',')
        .map(|t| String::from_utf8_lossy(t).trim().to_ascii_lowercase())
        .filter(|t| !t.is_empty())
}

fn listed_in_connection(headers: &Headers) -> Vec<String> {
    named(headers, "connection").flat_map(tokens).collect()
}

fn chunked(headers: &Headers) -> bool {
    named(headers, "transfer-encoding").flat_map(tokens).last().is_some_and(|t| t == "chunked")
}

fn content_length(headers: &Headers) -> io::Result<Option<usize>> {
    let mut found = None;
    for t in named(headers, "content-length").flat_map(tokens) {
        if !t.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad("content-length is not a number")); // `+5` would be one to Rust, and to no web server
        }
        let n: usize = t.parse().map_err(|_| bad("content-length is not a number"))?;
        if found.is_some_and(|f| f != n) {
            return Err(bad("two different content-lengths"));
        }
        found = Some(n);
    }
    Ok(found)
}

/// Whether a request's body comes in chunks. One that says it both ways, or in a way the gate does not know, is refused,
/// as nginx does: whoever stands before the gate may take its end for somewhere else, and so for another request.
fn in_chunks(head: &RequestHead) -> io::Result<bool> {
    if named(&head.headers, "transfer-encoding").next().is_none() {
        return Ok(false);
    }
    let codings: Vec<String> = named(&head.headers, "transfer-encoding").flat_map(tokens).collect();
    if codings != ["chunked"] || head.version == 0 {
        return Err(bad("a transfer-encoding other than chunked"));
    }
    match named(&head.headers, "content-length").next() {
        None => Ok(true),
        Some(_) => Err(bad("a content-length and a transfer-encoding")),
    }
}

fn line(out: &mut Vec<u8>, name: &str, value: &[u8]) {
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(b": ");
    out.extend_from_slice(value);
    out.extend_from_slice(b"\r\n");
}

/// A request head, read before its body so that a visitor waiting on `Expect: 100-continue` can be told to go on.
pub struct RequestHead {
    pub method: String,
    pub target: String,
    pub version: u8,
    pub headers: Headers,
}

impl RequestHead {
    /// The request, when its body is there.
    pub fn with(self, body: Vec<u8>) -> io::Result<Request> {
        let framed = in_chunks(&self)? || content_length(&self.headers)?.is_some();
        let RequestHead { method, target, version, headers } = self;
        Ok(Request { method, target, version, headers, body, framed })
    }

    /// Whether the visitor waits for a 100 Continue before it sends the body it announced.
    pub fn expects_continue(&self) -> bool {
        let body = chunked(&self.headers) || content_length(&self.headers).ok().flatten().unwrap_or(0) > 0;
        body && self.version == 1 && named(&self.headers, "expect").any(|v| v.eq_ignore_ascii_case(b"100-continue"))
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    pub target: String,
    /// 0 for HTTP/1.0, 1 for HTTP/1.1.
    pub version: u8,
    /// Every header as the visitor sent it, those of the connection too.
    pub headers: Headers,
    pub body: Vec<u8>,
    /// Whether the visitor framed a body at all, an empty one too, with Content-Length or chunked.
    pub framed: bool,
}

impl Request {
    pub fn is_head(&self) -> bool {
        self.method == "HEAD"
    }

    pub fn keep_alive(&self) -> bool {
        let said = listed_in_connection(&self.headers);
        if self.version == 0 { said.iter().any(|t| t == "keep-alive") } else { !said.iter().any(|t| t == "close") }
    }

    /// Every browser asks for answers in whichever compression it knows. Two compressed answers cannot be compared word
    /// by word, so the server is asked for the one compression uchron reads, by visitors that know it, or for none.
    pub fn readable(&mut self) {
        let knows = |v: &[u8]| {
            tokens(v).any(|t| {
                let (name, weight) = t.split_once(';').unwrap_or((&t, ""));
                matches!(name.trim(), "gzip" | "x-gzip" | "*") && !matches!(weight.trim(), "q=0" | "q=0.0" | "q=0.00")
            })
        };
        let gzip = named(&self.headers, "accept-encoding").any(knows);
        self.headers.retain(|(k, _)| !k.eq_ignore_ascii_case("accept-encoding"));
        if gzip {
            self.headers.push(("Accept-Encoding".into(), b"gzip".to_vec()));
        }
    }

    /// The headers the server behind the gate gets, as the journal keeps them: all but those of the connection.
    pub fn forwarded_headers(&self) -> Vec<&(String, Vec<u8>)> {
        let listed = listed_in_connection(&self.headers);
        self.headers
            .iter()
            .filter(|(k, _)| {
                let k = k.to_ascii_lowercase();
                !HOP_BY_HOP.contains(&k.as_str()) && !listed.contains(&k)
            })
            .collect()
    }

    /// The request as the server behind the gate gets it, on a connection of its own.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(512 + self.body.len());
        out.extend_from_slice(format!("{} {} HTTP/1.{}\r\n", self.method, self.target, self.version).as_bytes());
        for (k, v) in self.forwarded_headers() {
            line(&mut out, k, v);
        }
        if self.framed || !self.body.is_empty() {
            line(&mut out, "Content-Length", self.body.len().to_string().as_bytes());
        }
        out.extend_from_slice(b"Connection: close\r\n\r\n");
        out.extend_from_slice(&self.body);
        out
    }
}

#[derive(Clone)]
pub struct Response {
    pub status: u16,
    pub reason: String,
    /// Every header as the server sent it.
    pub headers: Headers,
    pub body: Vec<u8>,
}

impl Response {
    /// An answer of the gate's own, when the server could not be asked.
    pub fn own(status: u16, reason: &str, why: &str) -> Self {
        Response {
            status,
            reason: reason.into(),
            headers: vec![("Content-Type".into(), b"text/plain; charset=utf-8".to_vec())],
            body: format!("uchron: {why}\n").into_bytes(),
        }
    }

    /// The body as somebody reads it: out of its compression, when it is in the one uchron reads.
    pub fn plain(&self) -> Cow<'_, [u8]> {
        let mut out = Vec::new();
        let gzip = named(&self.headers, "content-encoding").flat_map(tokens).eq(["gzip".to_string()]);
        let room = LARGEST as u64 + 1;
        match gzip && MultiGzDecoder::new(self.body.as_slice()).take(room).read_to_end(&mut out).is_ok() {
            true if out.len() <= LARGEST => Cow::Owned(out),
            _ => Cow::Borrowed(&self.body),
        }
    }

    /// Whether this is a stream of events, which lasts for as long as somebody looks at the page. The answer tells, not
    /// what the visitor asked for: nobody can keep a request out of the journal by asking for a stream.
    pub fn streams(&self) -> bool {
        named(&self.headers, "content-type").flat_map(tokens).any(|t| t.starts_with("text/event-stream"))
    }

    /// The head of a stream as the visitor gets it. What follows it is passed on as it comes, so its framing stays.
    pub fn encode_stream(&self) -> Vec<u8> {
        let mut out = format!("HTTP/1.1 {} {}\r\n", self.status, self.reason).into_bytes();
        let kept = |k: &str| {
            k.eq_ignore_ascii_case("transfer-encoding") || !HOP_BY_HOP.iter().any(|h| h.eq_ignore_ascii_case(k))
        };
        self.headers.iter().filter(|(k, _)| kept(k)).for_each(|(k, v)| line(&mut out, k, v));
        out.extend_from_slice(b"Connection: close\r\n\r\n");
        out
    }

    fn bodiless(&self, head: bool) -> bool {
        head || (100..200).contains(&self.status) || self.status == 204 || self.status == 304
    }

    /// The answer as the visitor gets it. A body goes with its Content-Length; the answer to a HEAD, a 204 or a 304
    /// keeps the Content-Length the server gave, since it describes a body that is not sent.
    pub fn encode(&self, head: bool, close: bool) -> Vec<u8> {
        let bodiless = self.bodiless(head);
        let listed = listed_in_connection(&self.headers);
        let mut out = Vec::with_capacity(512 + self.body.len());
        out.extend_from_slice(format!("HTTP/1.1 {} {}\r\n", self.status, self.reason).as_bytes());
        for (k, v) in &self.headers {
            let lower = k.to_ascii_lowercase();
            let kept_length = lower == "content-length" && bodiless;
            if (HOP_BY_HOP.contains(&lower.as_str()) && !kept_length) || listed.contains(&lower) {
                continue;
            }
            line(&mut out, k, v);
        }
        if !bodiless {
            line(&mut out, "Content-Length", self.body.len().to_string().as_bytes());
        }
        if close {
            out.extend_from_slice(b"Connection: close\r\n");
        }
        out.extend_from_slice(b"\r\n");
        if !head {
            out.extend_from_slice(&self.body);
        }
        out
    }
}

/// Reads HTTP messages from one connection, keeping what arrives early for the next message.
pub struct Reader<R> {
    inner: R,
    buf: Vec<u8>,
    pos: usize,
    /// How long the other side may say nothing while it is listened to.
    quiet: Option<Duration>,
}

impl<R: AsyncRead + Unpin> Reader<R> {
    pub fn new(inner: R) -> Self {
        Reader { inner, buf: Vec::with_capacity(READ), pos: 0, quiet: None }
    }

    pub fn quiet_for(self, long: Duration) -> Self {
        Reader { quiet: Some(long), ..self }
    }

    fn pending(&self) -> &[u8] {
        &self.buf[self.pos..]
    }

    fn take(&mut self, n: usize) -> Vec<u8> {
        let taken = self.buf[self.pos..self.pos + n].to_vec();
        self.pos += n;
        taken
    }

    /// Reads more from the connection: how much, 0 at its end.
    async fn fill(&mut self) -> io::Result<usize> {
        if self.pos == self.buf.len() {
            self.buf.clear();
            self.pos = 0;
        } else if self.pos > READ {
            self.buf.drain(..self.pos);
            self.pos = 0;
        }
        let start = self.buf.len();
        self.buf.resize(start + READ, 0);
        let more = self.inner.read(&mut self.buf[start..]);
        let read = match self.quiet {
            Some(long) => tokio::time::timeout(long, more).await.unwrap_or_else(|_| {
                Err(io::Error::new(io::ErrorKind::TimedOut, format!("nothing more came for {} s", long.as_secs())))
            }),
            None => more.await,
        };
        self.buf.truncate(start + *read.as_ref().unwrap_or(&0));
        read
    }

    /// Waits until the other side hangs up. What it still says is read by nobody.
    pub async fn hung_up(&mut self) {
        self.quiet = None;
        loop {
            self.pos = self.buf.len();
            if !matches!(self.fill().await, Ok(1..)) {
                return;
            }
        }
    }

    async fn exact(&mut self, n: usize) -> io::Result<Vec<u8>> {
        self.buf.reserve(n.saturating_sub(self.pending().len()));
        while self.pending().len() < n {
            if self.fill().await? == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
        }
        Ok(self.take(n))
    }

    /// One line, without its CRLF or LF.
    async fn line(&mut self, max: usize) -> io::Result<Vec<u8>> {
        loop {
            if let Some(i) = self.pending().iter().position(|&b| b == b'\n') {
                if i > max {
                    return Err(bad("line too long"));
                }
                let mut l = self.take(i + 1);
                l.pop();
                if l.last() == Some(&b'\r') {
                    l.pop();
                }
                return Ok(l);
            }
            if self.pending().len() > max {
                return Err(bad("line too long"));
            }
            if self.fill().await? == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
        }
    }

    async fn rest(&mut self, max: usize) -> io::Result<Vec<u8>> {
        while self.fill().await? > 0 {
            if self.pending().len() > max {
                return Err(bad("body too large"));
            }
        }
        match self.pending().len() {
            n if n > max => Err(bad("body too large")),
            n => Ok(self.take(n)),
        }
    }

    async fn chunks(&mut self, max: usize) -> io::Result<Vec<u8>> {
        let mut body = Vec::new();
        loop {
            let n = self.chunk_size().await?;
            if n == 0 {
                return Ok(body);
            }
            if n > max - body.len() {
                return Err(bad("body too large"));
            }
            body.extend_from_slice(&self.exact(n).await?);
            self.chunk_end().await?;
        }
    }

    /// How long the next chunk is: nothing at the end, and then what may come after the last one is read as well.
    async fn chunk_size(&mut self) -> io::Result<usize> {
        let size_line = self.line(4096).await?;
        let size_text = String::from_utf8_lossy(&size_line);
        let size = size_text.split(';').next().unwrap_or("").trim();
        if !size.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(bad("bad chunk size"));
        }
        let n = usize::from_str_radix(size, 16).map_err(|_| bad("bad chunk size"))?;
        if n == 0 {
            self.trailers().await?;
        }
        Ok(n)
    }

    /// What may come after the last chunk. It ends at an empty line, and nobody needs it.
    async fn trailers(&mut self) -> io::Result<()> {
        let mut left = MAX_HEAD;
        loop {
            match self.line(left).await?.len() {
                0 => return Ok(()),
                long => left = left.saturating_sub(long),
            }
        }
    }

    async fn chunk_end(&mut self) -> io::Result<()> {
        if self.line(2).await?.is_empty() { Ok(()) } else { Err(bad("chunk without its line end")) }
    }

    async fn head<T>(&mut self, parse: fn(&[u8]) -> Parsed<T>) -> io::Result<Option<T>> {
        loop {
            while self.pending().first().is_some_and(|&b| b == b'\r' || b == b'\n') {
                self.pos += 1; // an empty line before a request is ignored, as RFC 9112 section 2.2 allows
            }
            if !self.pending().is_empty() {
                if let Some((n, head)) = parse(self.pending())? {
                    self.pos += n;
                    return Ok(Some(head));
                }
                if self.pending().len() > MAX_HEAD {
                    return Err(bad("head too large"));
                }
            }
            if self.fill().await? == 0 {
                return if self.pending().is_empty() { Ok(None) } else { Err(io::ErrorKind::UnexpectedEof.into()) };
            }
        }
    }

    /// The next request head, or None when the visitor closed the connection between requests.
    pub async fn request_head(&mut self) -> io::Result<Option<RequestHead>> {
        self.head(parse_request).await
    }

    #[cfg(test)]
    pub async fn request_body(&mut self, head: RequestHead, max: usize) -> io::Result<Request> {
        let mut body = Vec::new();
        self.request_body_into(&head, max, &mut body).await?;
        head.with(body)
    }

    /// Hands on so many bytes as they come.
    async fn hand_on(&mut self, mut n: usize, to: &mut impl io::Write) -> io::Result<()> {
        while n > 0 {
            if self.pending().is_empty() && self.fill().await? == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            let some = n.min(self.pending().len());
            to.write_all(&self.pending()[..some])?;
            self.pos += some;
            n -= some;
        }
        Ok(())
    }

    /// The body of a request goes elsewhere as it comes, and never is in memory as a whole. Gives its length.
    pub async fn request_body_into(
        &mut self,
        head: &RequestHead,
        max: usize,
        to: &mut impl io::Write,
    ) -> io::Result<usize> {
        if !in_chunks(head)? {
            let n = content_length(&head.headers)?.unwrap_or(0);
            if n > max {
                return Err(bad("body too large"));
            }
            return self.hand_on(n, to).await.map(|()| n);
        }
        let mut all = 0;
        loop {
            let n = self.chunk_size().await?;
            if n == 0 {
                return Ok(all);
            }
            if n > max - all {
                return Err(bad("body too large"));
            }
            self.hand_on(n, to).await?;
            self.chunk_end().await?;
            all += n;
        }
    }

    /// What came early for the next message, and the connection.
    pub fn into_parts(self) -> (Vec<u8>, R) {
        (self.pending().to_vec(), self.inner)
    }

    /// The server's final answer; interim 1xx answers are skipped. Of a stream of events only the head is read.
    pub async fn response(&mut self, head: bool, max: usize) -> io::Result<Response> {
        loop {
            let ResponseHead { status, reason, headers } =
                self.head(parse_response).await?.ok_or_else(|| bad("the server closed without an answer"))?;
            if status == 101 {
                return Err(bad("switching protocols is not supported"));
            }
            if (100..200).contains(&status) {
                continue;
            }
            let mut res = Response { status, reason, headers, body: Vec::new() };
            if !res.bodiless(head) && !res.streams() {
                res.body = if chunked(&res.headers) {
                    self.chunks(max).await?
                } else if let Some(n) = content_length(&res.headers)? {
                    if n > max {
                        return Err(bad("body too large"));
                    }
                    self.exact(n).await?
                } else {
                    self.rest(max).await?
                };
            }
            return Ok(res);
        }
    }
}

fn owned(headers: &[httparse::Header<'_>]) -> Headers {
    headers.iter().map(|h| (h.name.to_string(), h.value.to_vec())).collect()
}

fn parse_request(b: &[u8]) -> Parsed<RequestHead> {
    let mut slots = [httparse::EMPTY_HEADER; 128];
    let mut r = httparse::Request::new(&mut slots);
    Ok(match r.parse(b).map_err(|e| bad(format!("bad request: {e}")))? {
        httparse::Status::Partial => None,
        httparse::Status::Complete(n) => Some((
            n,
            RequestHead {
                method: r.method.unwrap_or_default().to_string(),
                target: r.path.unwrap_or_default().to_string(),
                version: r.version.unwrap_or(1),
                headers: owned(r.headers),
            },
        )),
    })
}

fn parse_response(b: &[u8]) -> Parsed<ResponseHead> {
    let mut slots = [httparse::EMPTY_HEADER; 128];
    let mut r = httparse::Response::new(&mut slots);
    Ok(match r.parse(b).map_err(|e| bad(format!("bad answer: {e}")))? {
        httparse::Status::Partial => None,
        httparse::Status::Complete(n) => Some((
            n,
            ResponseHead {
                status: r.code.unwrap_or(0),
                reason: r.reason.unwrap_or_default().to_string(),
                headers: owned(r.headers),
            },
        )),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn request(raw: &[u8]) -> Request {
        let mut r = Reader::new(raw);
        let head = r.request_head().await.unwrap().unwrap();
        r.request_body(head, 1 << 20).await.unwrap()
    }

    #[tokio::test]
    async fn keeps_case_order_and_repeats() {
        let req = request(b"POST /a?b=1 HTTP/1.1\r\nHost: x\r\nX-MiXed: 1\r\nx-mixed: 2\r\nConnection: keep-alive, X-Drop\r\nX-Drop: y\r\nContent-Length: 3\r\n\r\nabc").await;
        let names: Vec<&str> = req.forwarded_headers().iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(names, ["Host", "X-MiXed", "x-mixed"]);
        assert_eq!(
            req.encode(),
            b"POST /a?b=1 HTTP/1.1\r\nHost: x\r\nX-MiXed: 1\r\nx-mixed: 2\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc"
        );
    }

    #[test]
    fn a_server_is_asked_only_for_a_compression_uchron_reads() {
        let asked = |accept: Option<&str>| {
            let headers = accept.map(|a| ("accept-encoding".to_string(), a.as_bytes().to_vec())).into_iter().collect();
            let mut req =
                Request { method: "GET".into(), target: "/".into(), version: 1, headers, body: vec![], framed: false };
            req.readable();
            req.headers.first().map(|(_, v)| String::from_utf8(v.clone()).unwrap())
        };
        assert_eq!(asked(Some("gzip, deflate, br, zstd")).as_deref(), Some("gzip"));
        assert_eq!(asked(Some("br;q=1.0, *;q=0.5")).as_deref(), Some("gzip"));
        for none in [None, Some("br"), Some("identity"), Some("br, gzip;q=0")] {
            assert_eq!(asked(none), None, "{none:?}");
        }
    }

    #[tokio::test]
    async fn chunked_body_goes_on_with_a_length() {
        let req = request(
            b"PUT / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n3;x=y\r\nabc\r\n2\r\nde\r\n0\r\nTrailer-A: 1\r\n\r\n",
        )
        .await;
        assert_eq!(req.body, b"abcde");
        assert!(req.encode().ends_with(b"Content-Length: 5\r\nConnection: close\r\n\r\nabcde"));
    }

    #[tokio::test]
    async fn a_chunk_that_says_it_is_as_long_as_memory_is_refused() {
        let raw = format!("PUT / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n1\r\na\r\n{:x}\r\nb", usize::MAX);
        let mut r = Reader::new(raw.as_bytes());
        let head = r.request_head().await.unwrap().unwrap();
        assert!(r.request_body(head, 1 << 20).await.is_err());
    }

    #[tokio::test]
    async fn a_body_whose_end_others_may_see_elsewhere_is_refused() {
        let (zeros, trailers) = ("0".repeat(5000), "a: b\r\n".repeat(MAX_HEAD / 3));
        for (head, body) in [
            ("Content-Length: +2", "ab"),
            ("Content-Length: 2, 3", "ab"),
            ("Transfer-Encoding: chunked\r\nContent-Length: 5", "0\r\n\r\n"),
            ("Transfer-Encoding: xchunked", ""),
            ("Transfer-Encoding: gzip, chunked", "0\r\n\r\n"),
            ("Transfer-Encoding: chunked, identity", "0\r\n\r\n"),
            ("Transfer-Encoding:", ""),
            ("Transfer-Encoding: chunked", "+1\r\na\r\n0\r\n\r\n"),
            ("Transfer-Encoding: chunked", &format!("{zeros}\r\n\r\n")),
            ("Transfer-Encoding: chunked", &format!("0\r\n{trailers}\r\n")),
        ] {
            let raw = format!("POST / HTTP/1.1\r\n{head}\r\n\r\n{body}");
            let mut r = Reader::new(raw.as_bytes());
            let asked = r.request_head().await.unwrap().unwrap();
            let into = Reader::new(body.as_bytes()).request_body_into(&asked, 1 << 20, &mut Vec::new()).await;
            assert!(into.is_err(), "{head}, of a large one");
            assert!(r.request_body(asked, 1 << 20).await.is_err(), "{head}");
        }
        let mut r = Reader::new(&b"POST / HTTP/1.0\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n"[..]);
        let asked = r.request_head().await.unwrap().unwrap();
        assert!(r.request_body(asked, 1 << 20).await.is_err(), "nobody spoke of chunks in 1.0");
        assert_eq!(request(b"POST / HTTP/1.1\r\nContent-Length: 2, 2\r\n\r\nab").await.body, b"ab");
    }

    #[tokio::test]
    async fn an_answer_that_came_whole_is_measured_as_well() {
        let raw = b"HTTP/1.0 200 OK\r\n\r\nall of it";
        assert!(Reader::new(&raw[..]).response(false, 4).await.is_err());
        assert!(Reader::new(&raw[..]).response(false, 9).await.is_ok());
    }

    #[tokio::test]
    async fn no_body_no_length() {
        let req = request(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n").await;
        assert!(!req.framed);
        assert_eq!(req.encode(), b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n");
    }

    #[tokio::test]
    async fn two_requests_on_one_connection() {
        let mut r = Reader::new(&b"GET /1 HTTP/1.1\r\n\r\nGET /2 HTTP/1.1\r\nConnection: close\r\n\r\n"[..]);
        let one = r.request_head().await.unwrap().unwrap();
        let one = r.request_body(one, 10).await.unwrap();
        let two = r.request_head().await.unwrap().unwrap();
        let two = r.request_body(two, 10).await.unwrap();
        assert_eq!((one.target.as_str(), one.keep_alive()), ("/1", true));
        assert_eq!((two.target.as_str(), two.keep_alive()), ("/2", false));
        assert!(r.request_head().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn answer_is_reframed_but_not_changed() {
        let raw = b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 201 Made\r\nSet-Cookie: a=1\r\nSet-Cookie: b=2\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nwxyz\r\n0\r\n\r\n";
        let res = Reader::new(&raw[..]).response(false, 1 << 20).await.unwrap();
        assert_eq!(
            res.encode(false, false),
            b"HTTP/1.1 201 Made\r\nSet-Cookie: a=1\r\nSet-Cookie: b=2\r\nContent-Length: 4\r\n\r\nwxyz"
        );
    }

    #[tokio::test]
    async fn head_answer_keeps_its_length() {
        let res =
            Reader::new(&b"HTTP/1.1 200 OK\r\nContent-Length: 1234\r\n\r\n"[..]).response(true, 1 << 20).await.unwrap();
        assert_eq!(res.encode(true, false), b"HTTP/1.1 200 OK\r\nContent-Length: 1234\r\n\r\n");
    }

    #[tokio::test]
    async fn answer_to_the_end_of_the_connection() {
        let res =
            Reader::new(&b"HTTP/1.0 200 OK\r\nX-A: 1\r\n\r\nall of it"[..]).response(false, 1 << 20).await.unwrap();
        assert_eq!(res.body, b"all of it");
    }

    #[tokio::test]
    async fn expect_continue_only_with_a_body() {
        let mut r = Reader::new(&b"POST / HTTP/1.1\r\nExpect: 100-continue\r\nContent-Length: 2\r\n\r\nok"[..]);
        assert!(r.request_head().await.unwrap().unwrap().expects_continue());
        let mut r = Reader::new(&b"POST / HTTP/1.1\r\nExpect: 100-continue\r\nContent-Length: 0\r\n\r\n"[..]);
        assert!(!r.request_head().await.unwrap().unwrap().expects_continue());
    }

    #[tokio::test]
    async fn too_large_is_refused() {
        let mut r = Reader::new(&b"POST / HTTP/1.1\r\nContent-Length: 11\r\n\r\nhello world"[..]);
        let head = r.request_head().await.unwrap().unwrap();
        assert!(r.request_body(head, 10).await.is_err());
    }
}
