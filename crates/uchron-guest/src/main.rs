//! uchron-guest: the clock helper as a guest service of virtax. The cluster offers it, `uchron watch` gives it to the
//! machine, and virtax's init puts it in, starts it, starts it again should it end, and tells it two things on the socket
//! named last on its command line, as `virtax.init.Guest`:
//!
//! - `Configure` brings `{"port": 9, "key": "…", "twins": "shop"}`. Nobody is answered before there is a key, and only the
//!   callers of virtax's API can give one.
//! - The machine's id, which comes with it, is another one when the machine was born from a point. When it is called like
//!   one of uchron's twins of `twins`, its clock is held at the point's time until the gate comes. Somebody else's copy
//!   of the machine is left alone.
//!
//! Two short answers do not need the whole of gRPC: this speaks HTTP/2 and as much of the protocol as init uses.

use bytes::{Buf, Bytes, BytesMut};
use http::{HeaderMap, HeaderValue, Request, Response};
use serde_json::Value;
use std::{io, sync::Arc, thread};
use tokio::net::{UnixListener, UnixStream};
use uchron_clock::Clock;

const PORT: u16 = 9;
/// The answers of both calls have one field, a truth, and it is 1.
const YES: [u8; 7] = [0, 0, 0, 0, 2, 8, 1];
/// No configuration is longer.
const LONGEST: usize = 1 << 20;

fn bad(why: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.into())
}

/// The next number of a protobuf message, as many bytes as it takes.
fn number(from: &mut Bytes) -> io::Result<u64> {
    let mut n = 0;
    for shift in (0..64).step_by(7) {
        if !from.has_remaining() {
            break;
        }
        let byte = from.get_u8();
        n |= u64::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return Ok(n);
        }
    }
    Err(bad("a number without an end"))
}

/// The texts of a protobuf message, by the number of their field. Other fields are passed over.
fn texts(mut message: Bytes) -> io::Result<Vec<(u64, String)>> {
    let mut all = Vec::new();
    while message.has_remaining() {
        let tag = number(&mut message)?;
        let skip = match tag & 7 {
            0 => {
                number(&mut message)?;
                continue;
            }
            1 => 8,
            2 => number(&mut message)? as usize,
            5 => 4,
            other => return Err(bad(format!("a field of kind {other}"))),
        };
        if skip > message.len() {
            return Err(bad("a message that ends too early"));
        }
        let field = message.split_to(skip);
        if tag & 7 == 2
            && let Ok(text) = String::from_utf8(field.to_vec())
        {
            all.push((tag >> 3, text));
        }
    }
    Ok(all)
}

/// Whether a machine is called as uchron calls the twins of this one: `shop-control-3`.
fn twin_of(name: &str, twins: &str) -> bool {
    let parts = name.strip_prefix(twins).and_then(|rest| rest.strip_prefix('-')).and_then(|rest| rest.rsplit_once('-'));
    parts.is_some_and(|(role, run)| {
        let small = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase());
        small(role) && !run.is_empty() && run.bytes().all(|b| b.is_ascii_digit())
    })
}

type Open = Box<dyn FnOnce(u16) + Send>;

struct Service {
    clock: Clock,
    /// The machine this ran in when it was last told.
    machine: std::sync::Mutex<Option<String>>,
    /// What the machine is called now.
    name: fn() -> String,
    /// Opens the port, once it is known which.
    open: std::sync::Mutex<Option<Open>>,
}

impl Service {
    fn configure(&self, message: Bytes) -> io::Result<()> {
        let mut texts = texts(message)?;
        let mut take = |field: u64| texts.iter().position(|(no, _)| *no == field).map(|at| texts.swap_remove(at).1);
        let (config, machine) = (take(1).unwrap_or_default(), take(2).unwrap_or_default());
        let config: Value = match config.trim() {
            "" => Value::Null,
            text => serde_json::from_str(text).map_err(|e| bad(format!("the configuration: {e}")))?,
        };
        self.clock.change_key(config["key"].as_str().filter(|key| !key.is_empty()).map(str::to_string));
        let was = self.machine.lock().unwrap_or_else(|e| e.into_inner()).replace(machine.clone());
        let twins = config["twins"].as_str().unwrap_or_default();
        if was.is_some_and(|was| was != machine) {
            match !twins.is_empty() && twin_of(&(self.name)(), twins) {
                true => self.clock.born(),
                false => self.clock.not_ours(),
            }
        }
        let port = config["port"].as_u64().and_then(|port| port.try_into().ok()).unwrap_or(PORT);
        if let Some(open) = self.open.lock().unwrap_or_else(|e| e.into_inner()).take() {
            open(port);
        }
        Ok(())
    }

    async fn asked(&self, request: Request<h2::RecvStream>) -> io::Result<()> {
        let path = request.uri().path().to_string();
        let (mut body, mut said) = (request.into_body(), BytesMut::new());
        while let Some(chunk) = body.data().await {
            let chunk = chunk.map_err(io::Error::other)?;
            let _ = body.flow_control().release_capacity(chunk.len());
            said.extend_from_slice(&chunk);
            if said.len() > LONGEST {
                return Err(bad("a message that is too long"));
            }
        }
        // A byte that tells whether it is compressed, the length in four, and the message.
        if said.len() < 5 || said[0] != 0 {
            return Err(bad("no message that this can read"));
        }
        let message = said.split_off(5).freeze();
        match path.as_str() {
            "/virtax.init.Guest/Configure" => self.configure(message),
            "/virtax.init.Guest/Hook" => Ok(()), // what there is to do was done when the new id came
            _ => Err(bad(format!("{path} is not known here"))),
        }
    }
}

async fn serve(service: Arc<Service>, stream: UnixStream) -> Result<(), h2::Error> {
    let mut calls = h2::server::handshake(stream).await?;
    while let Some(call) = calls.accept().await {
        let (request, mut respond) = call?;
        let service = service.clone();
        tokio::spawn(async move {
            let done = service.asked(request).await;
            let status = |headers: &mut HeaderMap, done: &io::Result<()>| {
                headers.insert("grpc-status", HeaderValue::from_static(if done.is_ok() { "0" } else { "3" }));
                if let Err(e) = done {
                    eprintln!("not done: {e}");
                    let why = e.to_string().replace(|c: char| !c.is_ascii_graphic(), "%20");
                    HeaderValue::from_str(&why).map(|why| headers.insert("grpc-message", why)).ok();
                }
            };
            let mut response = Response::new(());
            response.headers_mut().insert("content-type", HeaderValue::from_static("application/grpc"));
            if done.is_err() {
                status(response.headers_mut(), &done);
                return respond.send_response(response, true).map(drop);
            }
            let mut out = respond.send_response(response, false)?;
            out.send_data(Bytes::from_static(&YES), false)?;
            let mut end = HeaderMap::new();
            status(&mut end, &done);
            out.send_trailers(end)
        });
    }
    Ok(())
}

fn name() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default().trim().to_string()
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> io::Result<()> {
    let socket = std::env::args()
        .next_back()
        .filter(|last| last.contains('/'))
        .ok_or_else(|| bad("init names the socket last"))?;
    match std::fs::remove_file(&socket) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let listener = UnixListener::bind(&socket)?;
    let clock = Clock::locked();
    let (keeper, answers) = (clock.clone(), clock.clone());
    thread::spawn(move || keeper.keep());
    let open = move |port| {
        thread::spawn(move || {
            if let Err(e) = answers.listen(port) {
                // Another helper may be there, put in by hand. init starts this again, and tells it why in its log.
                eprintln!("port {port}: {e}");
                std::process::exit(1);
            }
        });
    };
    let service = Arc::new(Service {
        clock,
        machine: Default::default(),
        name,
        open: std::sync::Mutex::new(Some(Box::new(open))),
    });
    loop {
        let (stream, _) = listener.accept().await?;
        let service = service.clone();
        tokio::spawn(async move {
            if let Err(e) = serve(service, stream).await {
                eprintln!("a call broke off: {e}");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `virtax.init.ConfigureRequest`, as init writes it.
    fn configure(config: &str, machine: &str) -> Bytes {
        let mut out = Vec::new();
        for (field, text) in [(1u8, config), (2, machine)] {
            out.push(field << 3 | 2);
            let mut n = text.len();
            while n >= 0x80 {
                out.push(n as u8 | 0x80);
                n >>= 7;
            }
            out.push(n as u8);
            out.extend(text.as_bytes());
        }
        out.extend([3 << 3, 1]); // why: the configuration changed
        out.into()
    }

    #[test]
    fn a_message_is_read_as_it_was_written_and_a_broken_one_is_refused() {
        let long = "x".repeat(300);
        let read = texts(configure(&long, "mch_1")).unwrap();
        assert_eq!(read, [(1, long), (2, "mch_1".to_string())]);
        assert_eq!(texts(Bytes::new()).unwrap(), []);
        let whole = configure("{}", "mch_1");
        assert!(texts(whole.slice(..whole.len() - 6)).is_err());
        assert!(texts(Bytes::from_static(&[0xff; 12])).is_err());
    }

    #[test]
    fn only_uchrons_own_twins_are_called_like_one() {
        for (name, twin) in [
            ("shop-control-3", true),
            ("shop-search-12", true),
            ("shop", false),
            ("shop-2", false),
            ("shop-copy", false),
            ("shop-Copy-2", false),
            ("shop-control-", false),
            ("shop--3", false),
            ("workshop-control-3", false),
            ("shop-control-3b", false),
        ] {
            assert_eq!(twin_of(name, "shop"), twin, "{name}");
        }
    }

    #[tokio::test]
    async fn init_is_answered_as_grpc_and_the_port_is_opened_once_it_is_told_which() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let (told, opened) = std::sync::mpsc::channel();
        let open = Box::new(move |port| told.send(port).unwrap());
        let service = Service {
            clock: Clock::locked(),
            machine: Default::default(),
            name: String::new,
            open: std::sync::Mutex::new(Some(open)),
        };
        tokio::spawn(serve(Arc::new(service), theirs));
        let (send, conn) = h2::client::handshake(ours).await.unwrap();
        tokio::spawn(conn);
        let call = async |path: &str, message: Bytes| {
            let mut send = send.clone().ready().await.unwrap();
            let uri = format!("http://init{path}");
            let request = Request::post(uri)
                .header("content-type", "application/grpc")
                .header("te", "trailers")
                .body(())
                .unwrap();
            let (answer, mut body) = send.send_request(request, false).unwrap();
            let mut framed = vec![0];
            framed.extend((message.len() as u32).to_be_bytes());
            framed.extend(&message);
            body.send_data(framed.into(), true).unwrap();
            let answer = answer.await.unwrap();
            let early = answer.headers().get("grpc-status").cloned();
            let mut body = answer.into_body();
            let mut said = Vec::new();
            while let Some(chunk) = body.data().await {
                said.extend(chunk.unwrap());
            }
            let late = body.trailers().await.unwrap().and_then(|t| t.get("grpc-status").cloned());
            (said, early.or(late).unwrap().to_str().unwrap().to_string())
        };
        let yes = (YES.to_vec(), "0".to_string());
        assert_eq!(call("/virtax.init.Guest/Configure", configure(r#"{"port": 99, "key": "a"}"#, "mch_1")).await, yes);
        assert_eq!(call("/virtax.init.Guest/Hook", Bytes::from_static(&[8, 1])).await, yes);
        assert_eq!(call("/virtax.init.Guest/Configure", configure(r#"{"port": 98, "key": "b"}"#, "mch_1")).await, yes);
        assert_eq!(opened.try_iter().collect::<Vec<_>>(), [99], "a port is not changed under the gate");
        assert_eq!(call("/virtax.init.Guest/Configure", configure("{", "mch_1")).await, (vec![], "3".to_string()));
        assert_eq!(call("/virtax.init.Guest/Else", Bytes::new()).await.1, "3");
    }
}
