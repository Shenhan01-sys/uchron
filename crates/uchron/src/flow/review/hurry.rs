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

/// Five visitors, each of whom opened the front page twice.
fn five(no: u64) -> (String, String) {
    (format!("sid=v{};", no % 5), "/".into())
}

/// Visitors were shown ten pages that the machine tells otherwise by now, and so does the twin. Gives how many of the ten
/// are settled, how often the machine was asked, and how many requests both had at once, with the gate shut or not. The
/// twin is the witness or, when not `strict`, a patched one.
async fn settled(
    name: &str,
    shut: bool,
    strict: bool,
    machine: u64,
    opened: fn(u64) -> (String, String),
) -> (usize, usize, usize) {
    let day = Day::new(name);
    for no in 0..10 {
        let (cookie, target) = opened(no);
        let headers = vec![("Host".into(), b"shop".to_vec()), ("Cookie".into(), cookie.into_bytes())];
        let req = Request { method: "GET".into(), target, version: 1, headers, body: Vec::new(), framed: false };
        day.journal.request(no, Some(AT + no as f64 / 1000.0), 0.0, false, &req, "shop").unwrap();
        day.told(no, &page("1.0", ANA, 1), None);
    }
    let (until, helper, own, all) =
        (day.whole().await, open(plain).await, Arc::<Busy>::default(), Arc::<Busy>::default());
    let window = day.tail.lock().await.window.clone();
    let (shop, twin) =
        (serves(machine, own.clone(), all.clone()).await, serves(2, Default::default(), all.clone()).await);
    let mut twin = Twin::new("control", "control".into(), String::new(), twin, helper.clock, 0).at_once(4);
    if strict {
        twin = twin.going_by(&day.shown).strict();
    }
    twin.catch_up(&day.tail, until).await.unwrap();
    assert_eq!(twin.changed.len(), 10, "{name}: what the visitors were told is not told any more");
    all.most.store(0, SeqCst);
    let up = || {
        let clock = crate::clock::Clock::new(SocketAddr::new(shop.ip(), helper.clock), 1);
        Upstream::new("shop".into(), String::new(), shop, clock)
    };
    let (journal, _) = Journal::open(&day.journal.path().with_file_name("gate"), name, "mch", "ip").unwrap();
    let gate = Gate::new(up(), journal, 0, 1 << 20);
    let same = twin.ask_both(&up(), (!shut).then_some(&gate), &window, &Sways::default()).await.unwrap();
    assert_eq!(twin.changed.len(), 10 - same.len());
    (same.len(), own.asked.load(SeqCst), all.most.load(SeqCst))
}

#[tokio::test]
async fn while_visitors_wait_the_machine_and_the_witness_are_asked_several_things_at_once() {
    let done = settled("hurry-shut", true, true, 2, five).await;
    assert_eq!(done, (10, 5, 8), "each visitor's page once, four and four at once");
    let done = settled("hurry-open", false, true, 2, five).await;
    assert_eq!(done, (10, 10, 1), "the machine has visitors, too");
}

/// To ask once for a page that somebody opened twice settles both or neither.
#[tokio::test]
async fn what_the_two_do_not_agree_on_stays_open_however_it_is_asked() {
    assert_eq!(settled("hurry-other", true, true, 3, five).await, (0, 25, 8), "five pages, five times");
}

/// A shop that shows what somebody looked at last would show another thing than the twin. A cookie that counts their pages
/// is another one on each.
#[tokio::test]
async fn two_pages_of_one_visitor_are_never_asked_for_at_once() {
    let one = |no| (format!("sid=v1; seen={}", no % 4), format!("/thing-{}", ["a", "b", "c", "d"][no as usize % 4]));
    let done = settled("hurry-one", true, true, 2, one).await;
    assert_eq!(done, (10, 4, 2), "one visitor's four pages, one after the other, of both at once");
    let two = |no| {
        let (who, page) = (no % 2, no / 5);
        (format!("seen={who}{page}; sid=v{who}"), format!("/thing-{}", ["a", "b"][page as usize]))
    };
    let done = settled("hurry-two", true, true, 2, two).await;
    assert_eq!(done, (10, 4, 4), "and two visitors side by side");
}

/// It may be the patch that cannot stand two at once, or tells something else every other time.
#[tokio::test]
async fn a_patched_twin_is_asked_one_thing_after_the_other_and_each_as_often_as_somebody_asked() {
    assert_eq!(settled("hurry-patched", true, false, 2, five).await, (10, 10, 1));
}
