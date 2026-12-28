//! What is asked while the gate is shut, and everybody waits for it.

use super::*;
use std::sync::atomic::AtomicUsize;

/// How many requests there were, how many are being answered, and how many were at once at most.
#[derive(Default)]
struct Busy {
    asked: AtomicUsize,
    now: AtomicUsize,
    most: AtomicUsize,
}

/// A server that takes a moment for each page, and any number of requests at once. Both it and `all` count them.
async fn serves(changes: u64, own: Arc<Busy>, all: Arc<Busy>) -> SocketAddr {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = server.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((s, _)) = server.accept().await {
            let both = [own.clone(), all.clone()];
            tokio::spawn(async move {
                let (rd, mut wr) = s.into_split();
                let mut rd = Reader::new(rd);
                let Ok(Some(head)) = rd.request_head().await else { return };
                rd.request_body(head, 1 << 20).await.unwrap();
                for busy in &both {
                    busy.asked.fetch_add(1, SeqCst);
                    busy.most.fetch_max(busy.now.fetch_add(1, SeqCst) + 1, SeqCst);
                }
                tokio::time::sleep(Duration::from_millis(40)).await;
                for busy in &both {
                    busy.now.fetch_sub(1, SeqCst);
                }
                let _ = wr.write_all(&page("1.0", ANA, changes).encode(false, true)).await;
            });
        }
    });
    addr
}

/// Five visitors were shown a page twice that the machine tells otherwise by now, and so does the witness. Gives which of
/// the ten are settled, how often the machine was asked, and how many requests both had at once, with the gate shut or not.
async fn settled(name: &str, shut: bool, machine: u64) -> (usize, usize, usize) {
    let day = Day::new(name);
    for no in 0..10 {
        let headers =
            vec![("Host".into(), b"shop".to_vec()), ("Cookie".into(), format!("sid=v{}", no % 5).into_bytes())];
        let req =
            Request { method: "GET".into(), target: "/".into(), version: 1, headers, body: Vec::new(), framed: false };
        day.journal.request(no, Some(AT + no as f64 / 1000.0), 0.0, false, &req, "shop").unwrap();
        day.told(no, &page("1.0", ANA, 1), None);
    }
    let (until, helper, own, all) =
        (day.whole().await, open(plain).await, Arc::<Busy>::default(), Arc::<Busy>::default());
    let window = day.tail.lock().await.window.clone();
    let (shop, twin) =
        (serves(machine, own.clone(), all.clone()).await, serves(2, Default::default(), all.clone()).await);
    let twin = Twin::new("control", "control".into(), String::new(), twin, helper.clock, 0).at_once(4);
    let mut unpatched = Unpatched::new(twin.going_by(&day.shown), None, window.clone());
    unpatched.catch_up(&day.tail, until).await.unwrap();
    assert_eq!(unpatched.control.changed.len(), 10, "{name}: what the visitors were told is not told any more");
    all.most.store(0, SeqCst);
    let up = || {
        let clock = crate::clock::Clock::new(SocketAddr::new(shop.ip(), helper.clock), 1);
        Upstream::new("shop".into(), String::new(), shop, clock)
    };
    let (journal, _) = Journal::open(&day.journal.path().with_file_name("gate"), name, "mch", "ip").unwrap();
    let gate = Gate::new(up(), journal, 0, 1 << 20);
    let same = unpatched.control.ask_both(&up(), (!shut).then_some(&gate), &window, &Sways::default()).await.unwrap();
    assert_eq!(unpatched.control.changed.len(), 10 - same.len());
    (same.len(), own.asked.load(SeqCst), all.most.load(SeqCst))
}

#[tokio::test]
async fn while_visitors_wait_the_machine_and_the_witness_are_asked_several_things_at_once() {
    assert_eq!(settled("hurry-shut", true, 2).await, (10, 5, 8), "each visitor's page once, four and four at once");
    assert_eq!(settled("hurry-open", false, 2).await, (10, 10, 1), "the machine has visitors, too");
}

/// To ask once for a page that somebody opened twice settles both or neither.
#[tokio::test]
async fn what_the_two_do_not_agree_on_stays_open_however_it_is_asked() {
    assert_eq!(settled("hurry-other", true, 3).await, (0, 25, 8), "five pages, five times");
}
