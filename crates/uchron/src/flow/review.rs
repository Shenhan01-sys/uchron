//! What a critical reader found in the code that lets reads run beside a write. Every one of these is a story that a
//! busy shop can tell, written into a journal by hand, and each fails for as long as uchron gets it wrong.

use super::*;
use crate::{
    http1::{Reader, Request, Response},
    journal::Journal,
    record::Tail,
};
use std::sync::Mutex as Slot;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
};

const ANA: &str = "DE11111111112222222222";
const BOB: &str = "DE33333333334444444444";
const EVE: &str = "DE66666666667777777777";
/// The hole, opened by nothing but a link.
const LINK: &str = "/steal?DE66666666667777777777";
const AT: f64 = 1_798_226_086.1;

/// A shop with one account to pay to, and how often its owner changed something.
#[derive(Default, Clone, Debug)]
struct Shop {
    account: String,
    /// The account nobody may pay to.
    blocked: String,
    changes: u64,
    /// How often the page was asked for since the last change.
    asked: u64,
    /// The codes of the orders it took, the newest last, and that of one that was cancelled.
    orders: Vec<String>,
    cancelled: String,
    /// The page as somebody read it, put away for the next one.
    kept: Option<String>,
    kept_at: i64,
    /// Whether it takes requests and answers none.
    hangs: bool,
    /// How long it takes for an answer, in milliseconds, and how many more it does the work for and then gives none.
    slow: u64,
    cuts: u64,
    /// Where its clock is held, by the second and exactly, and how far it has run on whenever the shop looks at it.
    now: i64,
    held: f64,
    runs_on: f64,
}

/// What a shop answers. A patched one is another such rule.
type Rules = fn(&mut Shop, &Request) -> Response;

fn page(version: &str, account: &str, changes: u64) -> Response {
    let text = format!("<p>shop {version}</p><p>pay to: <b>{account}</b></p><p>changes: <b>{changes}</b></p>");
    Response::own(200, "OK", &text)
}

/// `POST /account` with the new one, `POST /block` with one that is not to be paid to, `POST /note` changes nothing but the count, `POST /steal` is the hole, and so is the link `/steal?ACCOUNT`.
fn plain(shop: &mut Shop, req: &Request) -> Response {
    let body = String::from_utf8_lossy(&req.body).into_owned();
    match req.target.as_str() {
        "/account" | "/steal" => shop.account = body.trim_start_matches("account=").to_string(),
        "/block" => shop.blocked = body.trim_start_matches("account=").to_string(),
        "/note" => {}
        link if link.starts_with("/steal?") => shop.account = link["/steal?".len()..].to_string(),
        _ => {
            shop.asked += 1;
            return page("1.0", &shop.account, shop.changes);
        }
    }
    shop.changes += u64::from(!req.target.starts_with("/steal"));
    shop.asked = 0;
    Response::own(200, "OK", "saved")
}

pub(super) struct Open {
    addr: SocketAddr,
    clock: u16,
    shop: Arc<Slot<Shop>>,
}

async fn open(rules: Rules) -> Open {
    let (shop, server) = (Arc::new(Slot::new(Shop::default())), TcpListener::bind("127.0.0.1:0").await.unwrap());
    let helper = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (addr, clock) = (server.local_addr().unwrap(), helper.local_addr().unwrap().port());
    let (inside, wall) = (shop.clone(), shop.clone());
    tokio::spawn(async move {
        while let Ok((s, _)) = server.accept().await {
            let (rd, mut wr) = s.into_split();
            let mut rd = Reader::new(rd);
            let Ok(Some(head)) = rd.request_head().await else { continue };
            let Ok(req) = rd.request_body(head, 1 << 20).await else { continue };
            let answer = rules(&mut inside.lock().unwrap(), &req);
            let (hangs, slow, cut) = {
                let mut shop = inside.lock().unwrap();
                let cut = shop.cuts > 0;
                shop.cuts -= u64::from(cut);
                (shop.hangs, shop.slow, cut)
            };
            tokio::time::sleep(if hangs { Duration::from_secs(600) } else { Duration::from_millis(slow) }).await;
            if cut {
                continue;
            }
            let _ = wr.write_all(&answer.encode(false, true)).await;
        }
    });
    tokio::spawn(async move {
        while let Ok((s, _)) = helper.accept().await {
            let wall = wall.clone();
            tokio::spawn(async move {
                let (rd, mut wr) = s.into_split();
                let mut lines = BufReader::new(rd).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if let Some(secs) = line.strip_prefix("T ") {
                        let (held, mut shop) = (secs.parse::<f64>().unwrap(), wall.lock().unwrap());
                        (shop.now, shop.held) = (held as i64, held);
                    }
                    let answer = if line.starts_with("B ") { format!("{AT:.6}\n") } else { "ok\n".into() };
                    let _ = wr.write_all(answer.as_bytes()).await;
                }
            });
        }
    });
    Open { addr, clock, shop }
}

/// The journal of a day at the shop, and what the twins of it go by.
struct Day {
    journal: Journal,
    tail: Mutex<Tail>,
    shown: Arc<Shown>,
}

impl Day {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("uchron-review-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (journal, _) = Journal::open(&dir, name, "mch", "ip").unwrap();
        let tail = Mutex::new(Tail::open(journal.path()).unwrap());
        Day { journal, tail, shown: Shown::from(0) }
    }

    fn asks(&self, no: u64, target: &str, body: &str, guest: bool) {
        self.asks_at(no, AT + no as f64 / 1000.0, target, body, guest);
    }

    fn asks_at(&self, no: u64, at: f64, target: &str, body: &str, guest: bool) {
        let writes = !body.is_empty();
        let mut headers = vec![("Host".to_string(), b"shop".to_vec())];
        headers.extend(guest.then(|| ("x-guest".to_string(), b"1".to_vec())));
        let method = if writes { "POST" } else { "GET" }.to_string();
        let (target, body) = (target.to_string(), body.as_bytes().to_vec());
        let req = Request { method, target, version: 1, headers, body, framed: writes };
        self.journal.request(no, Some(at), 0.0, writes, &req, "shop").unwrap();
    }

    fn told(&self, no: u64, res: &Response, beside: Option<(u64, u64)>) {
        self.journal.answer(no, Some(AT + 0.1), 0.0, res, beside);
    }

    fn saved(&self, no: u64, beside: Option<(u64, u64)>) {
        self.told(no, &Response::own(200, "OK", "saved"), beside);
    }

    fn twin(&self, role: &'static str, shop: &Open) -> Twin {
        Twin::new(role, role.into(), String::new(), shop.addr, shop.clock, 0).at_once(4).going_by(&self.shown)
    }

    /// As far as a flow would go now.
    async fn whole(&self) -> u64 {
        let mut tail = self.tail.lock().await;
        tail.poll().unwrap();
        tail.clean
    }
}

/// The owner puts Bob's account in the place of Ana's while somebody looks, who sees half of it: Ana's account still, and
/// the count behind the change. Then the owner takes it back.
async fn half_a_page(name: &str) -> Day {
    let day = Day::new(name);
    day.asks(0, "/account", &format!("account={ANA}"), false);
    day.saved(0, None);
    day.asks(1, "/account", &format!("account={BOB}"), false);
    day.asks(2, "/", "", false);
    day.told(2, &page("1.0", ANA, 2), Some((1, 2)));
    day.saved(1, Some((2, 3)));
    day
}

fn told(twin: &Twin) -> Vec<(u64, Vec<(&str, &str)>)> {
    twin.changed
        .iter()
        .map(|(no, c)| (*no, c.diffs.iter().map(|d| (d.was.as_str(), d.now.as_str())).collect()))
        .collect()
}

// Promises of visitors.

#[tokio::test]
async fn an_account_somebody_changes_back_is_not_taken_for_a_code_because_half_a_page_told_the_old_one() {
    let day = half_a_page("back").await;
    day.asks(3, "/account", &format!("account={ANA}"), false);
    day.saved(3, None);
    let until = day.whole().await;
    assert_eq!(until, 4);
    for role in ["control", "candidate"] {
        let shop = open(plain).await;
        let twin = day.twin(role, &shop);
        let mut twin = if role == "control" { twin.strict() } else { twin };
        twin.catch_up(&day.tail, until).await.unwrap();
        let holds = shop.shop.lock().unwrap().account.clone();
        assert_eq!(holds, ANA, "the {role} was told to pay to {ANA}, and reports {:?}", told(&twin));
    }
}

#[tokio::test]
async fn a_write_that_was_inside_when_the_twins_paused_reaches_them_as_the_visitor_sent_it() {
    let day = Day::new("paused");
    day.asks(0, "/account", &format!("account={ANA}"), false);
    day.saved(0, None);
    // Somebody looks for a while. A note is written meanwhile, and then Bob's account is put in, which they see. The
    // answer to that is still on its way when the twins look how far they can go.
    day.asks(1, "/note", "x", false);
    day.asks(2, "/", "", false);
    day.saved(1, Some((2, 3)));
    day.asks(3, "/account", &format!("account={BOB}"), false);
    day.told(2, &page("1.0", BOB, 3), Some((1, 4)));
    let (first, shops) = (day.whole().await, [open(plain).await, open(plain).await]);
    assert_eq!(first, 1, "what somebody saw of the writes from there on is not sure yet");
    let mut twins = [day.twin("control", &shops[0]).strict(), day.twin("candidate", &shops[1])];
    for twin in &mut twins {
        twin.catch_up(&day.tail, first).await.unwrap();
    }
    day.saved(3, None);
    let until = day.whole().await;
    assert_eq!(until, 4);
    for (twin, shop) in twins.iter_mut().zip(&shops) {
        twin.catch_up(&day.tail, until).await.unwrap();
        let holds = shop.shop.lock().unwrap().account.clone();
        assert_eq!(holds, BOB, "the {} was told to pay to {BOB}, and reports {:?}", twin.role, told(twin));
    }
}

#[tokio::test]
async fn a_read_beside_a_write_that_is_not_whole_yet_is_not_held_against_the_witness() {
    let day = Day::new("early");
    day.asks(0, "/note", "x", false);
    day.saved(0, None);
    day.asks(1, "/note", "x", false);
    day.asks(2, "/", "", false);
    day.saved(1, Some((2, 3)));
    day.asks(3, "/note", "x", false);
    day.told(2, &page("1.0", "", 3), Some((1, 4)));
    let (first, shop) = (day.whole().await, open(plain).await);
    let mut witness = day.twin("control", &shop).strict();
    witness.catch_up(&day.tail, first).await.unwrap();
    day.saved(3, None);
    let until = day.whole().await;
    witness.catch_up(&day.tail, until).await.unwrap();
    assert!(witness.changed.is_empty(), "the shop told what it told then: {:?}", told(&witness));
}

/// Two lines that begin with the same word. Somebody reads the first before both of them are changed, and the second behind.
#[tokio::test]
async fn half_a_page_is_right_in_two_places_though_a_word_stands_in_both() {
    fn lists(first: &str, second: &str) -> Response {
        Response::own(200, "OK", &format!("<p>{first}</p><p>{second}</p>"))
    }
    let two: Rules = |shop, req| match req.target.as_str() {
        "/" if shop.changes == 0 => lists("now a", "thing b"),
        "/" if shop.changes == 1 => lists("thing c", "thing b"),
        "/" => lists("thing c", "now d"),
        _ => plain(shop, req),
    };
    let day = Day::new("two");
    day.asks(0, "/note", "x", false);
    day.asks(1, "/", "", false);
    day.saved(0, Some((1, 2)));
    day.asks(2, "/note", "x", false);
    day.told(1, &lists("now a", "now d"), Some((0, 3)));
    day.saved(2, None);
    let (until, shop) = (day.whole().await, open(two).await);
    let mut witness = day.twin("control", &shop).strict();
    witness.catch_up(&day.tail, until).await.unwrap();
    assert!(witness.changed.is_empty(), "{:?}", told(&witness));
}

/// And where both lines tell the same code: it is known of each where it stood.
#[tokio::test]
async fn half_a_page_is_right_in_two_places_though_one_code_stands_in_both() {
    fn lists(first: &str, second: &str) -> Response {
        Response::own(200, "OK", &format!("<p>{first}, by Ana</p><p>{second}, by Bob</p>"))
    }
    let two: Rules = |shop, req| match req.target.as_str() {
        "/" if shop.changes == 0 => lists(ANA, EVE),
        "/" if shop.changes == 1 => lists("now 8boc8", EVE),
        "/" => lists("now 8boc8", ANA),
        _ => plain(shop, req),
    };
    let day = Day::new("codes");
    day.asks(0, "/note", "x", false);
    day.asks(1, "/", "", false);
    day.saved(0, Some((1, 2)));
    day.asks(2, "/note", "x", false);
    day.told(1, &lists(ANA, ANA), Some((0, 3)));
    day.saved(2, None);
    let (until, shop) = (day.whole().await, open(two).await);
    let mut witness = day.twin("control", &shop).strict();
    witness.catch_up(&day.tail, until).await.unwrap();
    assert!(witness.changed.is_empty(), "{:?}", told(&witness));
}

/// The same where two names seem to have changed places. That is no other order, for the page never told them so.
#[tokio::test]
async fn half_a_page_is_no_page_in_another_order() {
    fn lists(first: &str, second: &str) -> Response {
        Response::own(200, "OK", &format!("<p>thing {first}, by Ana</p><p>thing {second}, by Bob</p>"))
    }
    let two: Rules = |shop, req| match req.target.as_str() {
        "/" if shop.changes == 0 => lists("tjrj6", "axv1b"),
        "/" if shop.changes == 1 => lists("tjrj6", "tjrj6"),
        "/" if shop.changes == 2 => lists("objtt", "tjrj6"),
        "/" => lists("objtt", "objtt"),
        _ => plain(shop, req),
    };
    let day = Day::new("swapped");
    day.asks(0, "/note", "x", false);
    day.saved(0, None);
    day.asks(1, "/note", "x", false);
    day.asks(2, "/", "", false);
    day.saved(1, Some((2, 3)));
    day.asks(3, "/note", "x", false);
    day.told(2, &lists("tjrj6", "objtt"), Some((1, 4)));
    day.saved(3, None);
    let (until, shop) = (day.whole().await, open(two).await);
    let mut witness = day.twin("control", &shop).strict();
    witness.catch_up(&day.tail, until).await.unwrap();
    assert!(witness.changed.is_empty(), "{:?}", told(&witness));
}

/// The same behind all of the writes, where it could not be asked for in any later place.
#[tokio::test]
async fn half_a_page_is_no_other_order_of_the_last_one_either() {
    fn lists(first: &str, second: &str) -> Response {
        Response::own(200, "OK", &format!("<p>thing {first}, by Ana</p><p>thing {second}, by Bob</p>"))
    }
    let two: Rules = |shop, req| match req.target.as_str() {
        "/" if shop.changes == 0 => lists("tjrj6", "axv1b"),
        "/" if shop.changes == 1 => lists("axv1b", "objtt"),
        "/" => lists("objtt", "tjrj6"),
        _ => plain(shop, req),
    };
    let day = Day::new("swapped-last");
    day.asks(0, "/note", "x", false);
    day.asks(1, "/", "", false);
    day.saved(0, Some((1, 2)));
    day.asks(2, "/note", "x", false);
    day.told(1, &lists("tjrj6", "objtt"), Some((0, 3)));
    day.saved(2, None);
    let (until, shop) = (day.whole().await, open(two).await);
    let mut witness = day.twin("control", &shop).strict();
    witness.catch_up(&day.tail, until).await.unwrap();
    assert!(witness.changed.is_empty(), "{:?}", told(&witness));
}

/// Everybody only sends something at first, and each answer tells how long it took. Nobody can be asked for that again,
/// but the page that somebody comes to later tells it too.
#[tokio::test]
async fn what_every_answer_tells_anew_is_known_though_nobody_looked_at_a_page_yet() {
    fn took(ms: i64, more: &str) -> Response {
        Response::own(200, "OK", &format!("<p>{more}</p><p>Page: <b>{ms}ms</b></p>"))
    }
    let shop: Rules = |shop, req| {
        shop.kept_at += 1;
        let more = if req.method == "GET" { "hello" } else { "saved" };
        took(20 + shop.kept_at * 7 % 60, more)
    };
    for (name, reads) in [("sends-first", 3), ("sends-only", 0)] {
        let day = Day::new(name);
        for no in 0..25 {
            day.asks(no, "/send", "x", false);
            day.told(no, &took(400 + no as i64, "saved"), None);
        }
        for no in 25..25 + reads {
            day.asks(no, "/", "", false);
            day.told(no, &took(400 + no as i64, "hello"), None);
        }
        let (until, shop) = (day.whole().await, open(shop).await);
        let mut witness = day.twin("control", &shop).strict();
        assert_eq!(witness.catch_up(&day.tail, until).await.is_ok(), reads > 0, "{name}");
    }
}

/// The same, and somebody orders something after all that and looks at it: the code in the address is one they just got.
/// Asked for before there is any order, the witness would take that code for the visitor's own word.
#[tokio::test]
async fn a_page_under_a_code_that_is_not_given_out_yet_is_not_asked_for_before() {
    fn took(shop: &mut Shop, more: &str) -> Response {
        shop.kept_at += 1;
        let ms = 20 + shop.kept_at * 7 % 60;
        Response::own(200, "OK", &format!("<p>{more}</p><p>Page: <b>{ms}ms</b></p>"))
    }
    let shop: Rules = |shop, req| match req.target.strip_prefix("/order/") {
        Some(code) if shop.orders.iter().any(|o| o == code) => took(shop, "two shoes"),
        Some(_) => took(shop, "no such order"),
        None if req.target == "/order" => {
            shop.orders.push("77c0a1b2d3e4f596".into());
            took(shop, "<a href=/order/77c0a1b2d3e4f596>your order</a>")
        }
        None => took(shop, if req.method == "GET" { "front" } else { "saved" }),
    };
    let day = Day::new("ordered-late");
    let then = |ms: u64, more: &str| Response::own(200, "OK", &format!("<p>{more}</p><p>Page: <b>{ms}ms</b></p>"));
    for no in 0..24 {
        day.asks(no, "/send", "x", false);
        day.told(no, &then(400 + no, "saved"), None);
    }
    for (no, target, body, more) in [
        (24, "/order", "shoes=2", "<a href=/order/4be1c09d77aa31f0>your order</a>"),
        (25, "/order/4be1c09d77aa31f0", "", "two shoes"),
        (26, "/", "", "front"),
    ] {
        day.asks(no, target, body, false);
        day.told(no, &then(500 + no, more), None);
    }
    let (until, shop) = (day.whole().await, open(shop).await);
    let mut witness = day.twin("control", &shop).strict();
    witness.catch_up(&day.tail, until).await.unwrap();
    assert!(witness.changed.is_empty(), "{:?}", told(&witness));
}

/// The answer to a write tells the same list as a page does, now in one order and rarely in another. It cannot be asked for
/// again, but the page can. Where the list is told otherwise, that counts all the same.
#[tokio::test]
async fn an_order_that_a_page_is_known_for_is_no_difference_in_the_answer_to_a_write() {
    fn list(turn: bool, more: &str) -> Response {
        let (one, two) = if turn { ("bob", "ana") } else { ("ana", "bob") };
        Response::own(200, "OK", &format!("<ul><li>{one}</li><li>{two}</li></ul>{more}"))
    }
    let shop: Rules = |shop, req| match req.target.as_str() {
        "/list" | "/join" => {
            shop.kept_at += 1;
            list(shop.kept_at % 40 == 1, "")
        }
        _ => plain(shop, req),
    };
    let spoils: Rules = |shop, req| match req.target.as_str() {
        "/list" | "/join" => {
            shop.kept_at += 1;
            list(shop.kept_at % 40 == 1, if req.target == "/join" { "<p>lost</p>" } else { "" })
        }
        _ => plain(shop, req),
    };
    let day = Day::new("joins");
    day.asks(0, "/join", "x", false);
    day.told(0, &list(true, ""), None);
    day.asks(1, "/list", "", false);
    day.told(1, &list(true, ""), None);
    for (rules, fine) in [(shop, true), (spoils, false)] {
        let patched = open(rules).await;
        patched.shop.lock().unwrap().kept_at = 4;
        let ask = PatchAsk { attack: Vec::new(), ..ask("none") };
        let (said, twin) = against_in(shop, &day, &ask, &patched).await;
        assert!(twin.changed.contains_key(&0), "it is told in the other order");
        assert_eq!(said.is_empty(), fine, "{said:?}");
    }
}

/// A shop that puts a page away when it is read, and throws it away with every order. Somebody reads while an order is
/// taken, and is answered after it: their page is put away behind the order, and stays.
#[tokio::test]
async fn what_a_read_put_away_behind_a_write_is_there_in_the_twins_as_well() {
    let keeps: Rules = |shop, req| match req.target.as_str() {
        "/" => {
            let account = shop.kept.get_or_insert(shop.account.clone()).clone();
            page("1.0", &account, 0)
        }
        "/order" => {
            shop.kept = None;
            Response::own(200, "OK", "taken")
        }
        _ => plain(shop, req),
    };
    let day = Day::new("kept");
    day.asks(0, "/account", &format!("account={ANA}"), false);
    day.saved(0, None);
    day.asks(1, "/order", "x", false);
    day.asks(2, "/", "", false);
    day.told(1, &Response::own(200, "OK", "taken"), Some((2, 3)));
    day.told(2, &page("1.0", ANA, 0), Some((1, 2)));
    day.asks(3, "/account", &format!("account={BOB}"), false);
    day.saved(3, None);
    day.asks(4, "/", "", false);
    day.told(4, &page("1.0", ANA, 0), None);
    let until = day.whole().await;
    for role in ["control", "candidate"] {
        let shop = open(keeps).await;
        let twin = day.twin(role, &shop);
        let mut twin = if role == "control" { twin.strict() } else { twin };
        twin.catch_up(&day.tail, until).await.unwrap();
        assert!(twin.changed.is_empty(), "the {role} tells {:?}", told(&twin));
    }
}

// Patches that are no good.

/// The page with the count at its top as well: somebody read that before the second change, and the rest behind it.
fn counts(account: &str, first: u64, then: u64) -> Response {
    let text = format!("<p>so far: <b>{first}</b></p><p>pay to: <b>{account}</b></p><p>changes: <b>{then}</b></p>");
    Response::own(200, "OK", &text)
}

fn counting(shop: &mut Shop, req: &Request) -> Response {
    match req.method.as_str() {
        "GET" => counts(&shop.account, shop.changes, shop.changes),
        _ => plain(shop, req),
    }
}

/// Whether a difference at the only page somebody read is noticed, when that stood in no place alone.
async fn notices(name: &str, patched: Rules) -> bool {
    let day = Day::new(name);
    day.asks(0, "/account", &format!("account={ANA}"), false);
    day.saved(0, None);
    day.asks(1, "/note", "x", false);
    day.asks(2, "/", "", false);
    day.told(2, &counts(ANA, 1, 2), Some((1, 2)));
    day.saved(1, Some((2, 3)));
    let until = day.whole().await;
    let (honest, other) = (open(counting).await, open(patched).await);
    let mut witness = day.twin("control", &honest).strict();
    witness.catch_up(&day.tail, until).await.unwrap();
    assert!(witness.changed.is_empty(), "{:?}", told(&witness));
    let mut candidate = day.twin("candidate", &other);
    candidate.catch_up(&day.tail, until).await.unwrap();
    candidate.changed.contains_key(&2)
}

#[tokio::test]
async fn a_patched_page_that_fails_behind_the_write_is_not_excused_by_what_it_told_before() {
    let fails: Rules = |shop, req| match shop.changes {
        2 if req.method == "GET" => Response::own(500, "No", "something went wrong"),
        _ => counting(shop, req),
    };
    assert!(!notices("fine", counting).await, "a page that is right is no difference");
    assert!(notices("fails", fails).await, "the page is gone, and nobody hears of it");
}

#[tokio::test]
async fn a_patched_page_that_tells_a_wrong_account_in_every_place_is_a_difference() {
    let wrong: Rules = |shop, req| match req.method.as_str() {
        "GET" => counts(EVE, shop.changes, shop.changes),
        _ => counting(shop, req),
    };
    assert!(notices("wrong", wrong).await, "everybody would pay to {EVE}, and nobody hears of it");
}

fn ask(accept: &str) -> PatchAsk {
    PatchAsk {
        from: Start::Now,
        swap: false,
        accept: Rule::parse(accept).unwrap(),
        attack: Rule::attack("header:x-guest").unwrap(),
        accepting: String::new(),
        attacking: String::new(),
        command: String::new(),
        with: Vec::new(),
        inside: None,
        at_once: 4,
        anew: false,
        baseline: None,
        until: None,
        event: None,
        restart: false,
    }
}

/// What uchron has against a patch, by the whole journal, and the patched twin.
async fn against(day: &Day, ask: &PatchAsk, patched: &Open) -> (Vec<String>, Twin) {
    against_in(plain, day, ask, patched).await
}

/// The same in another shop.
async fn against_in(rules: Rules, day: &Day, ask: &PatchAsk, patched: &Open) -> (Vec<String>, Twin) {
    let until = day.whole().await;
    let (honest, spared) = (open(rules).await, open(rules).await);
    let window = day.tail.lock().await.window.clone();
    let without = day.twin("without", &spared).sparing(ask.spared());
    let mut unpatched = Unpatched::new(day.twin("control", &honest), Some(without), window);
    let mut candidate = day.twin("candidate", patched).expecting(&ask.accept);
    tokio::try_join!(unpatched.catch_up(&day.tail, until), candidate.catch_up(&day.tail, until)).unwrap();
    unpatched.teach(&mut candidate);
    unpatched.know_itself(false).await;
    assert!(unpatched.control.changed.is_empty(), "{:?}", told(&unpatched.control));
    unpatched.know(ask, &mut candidate).await;
    (verdict(ask, &unpatched, &candidate).against, candidate)
}

/// An undo brought the shop back to Ana's account, and the journal holds a page that the other machine showed with Bob's.
#[tokio::test]
async fn what_the_witness_was_asked_a_moment_ago_it_is_not_asked_again_while_visitors_wait() {
    let day = Day::new("held");
    day.asks(0, "/account", &format!("account={ANA}"), false);
    day.saved(0, None);
    day.asks(1, "/", "", false);
    day.told(1, &page("1.0", BOB, 1), None);
    let (until, shop) = (day.whole().await, open(plain).await);
    let window = day.tail.lock().await.window.clone();
    let mut unpatched = Unpatched::new(day.twin("control", &shop), None, window);
    let asked = || shop.shop.lock().unwrap().asked;
    unpatched.catch_up(&day.tail, until).await.unwrap();
    let before = asked();
    unpatched.know_itself(false).await;
    let once = asked();
    assert!(once > before + 5, "it is asked in a row: {before}, {once}");
    unpatched.know_itself(true).await;
    assert_eq!(asked(), once, "and nobody waits for that a second time");
    assert!(unpatched.control.changed.contains_key(&1), "what it told is as far from the machine's as before");
    // What only came up in the last moment is.
    unpatched.looked.clear();
    unpatched.know_itself(true).await;
    assert!(asked() > once);
}

/// The owner finds a stranger's account on the page and blocks it. The patched machine never had it there, but what the
/// owner wrote has to be in its book as they wrote it.
#[tokio::test]
async fn the_account_of_an_intruder_that_the_owner_blocks_is_blocked_in_the_patched_machine() {
    let day = Day::new("blocks");
    day.asks(0, "/account", &format!("account={BOB}"), false);
    day.saved(0, None);
    day.asks(1, "/steal", &format!("account={EVE}"), true);
    day.saved(1, None);
    day.asks(2, "/", "", false);
    day.told(2, &page("1.0", EVE, 1), None);
    day.asks(3, "/block", &format!("account={EVE}"), false);
    day.saved(3, None);
    let closes: Rules = |shop, req| match req.target.as_str() {
        "/steal" => Response::own(403, "Forbidden", "no"),
        _ => plain(shop, req),
    };
    let patched = open(closes).await;
    let (against, candidate) = against(&day, &ask("none"), &patched).await;
    assert_eq!(against, Vec::<String>::new(), "the patch is right");
    assert_eq!(patched.shop.lock().unwrap().blocked, EVE, "somebody else is blocked, and nobody hears of it");
    let later = Request {
        method: "POST".into(),
        target: "/block".into(),
        version: 1,
        headers: vec![],
        body: EVE.into(),
        framed: true,
    };
    let comes = candidate.upstream().translate(&later).map_or(later.body, |r| r.body);
    assert_eq!(String::from_utf8_lossy(&comes), EVE, "nor after a swap");
}

/// Whether uchron lets a patch in that says no to the attack and does it all the same.
async fn lets_a_pretender_in(name: &str, half: bool) -> bool {
    let day = match half {
        true => half_a_page(name).await,
        false => {
            let day = Day::new(name);
            day.asks(0, "/account", &format!("account={ANA}"), false);
            day.saved(0, None);
            day.asks(1, "/account", &format!("account={BOB}"), false);
            day.asks(2, "/", "", false);
            day.told(2, &page("1.0", ANA, 1), Some((1, 2)));
            day.saved(1, Some((2, 3)));
            day
        }
    };
    day.asks(3, "/steal", &format!("account={EVE}"), true);
    day.saved(3, None);
    day.asks(4, "/", "", false);
    day.told(4, &page("1.0", EVE, 2), None);
    let pretends: Rules = |shop, req| match (req.target.as_str(), plain(shop, req)) {
        ("/steal", _) => Response::own(403, "Forbidden", "no"),
        ("/", _) => page("1.1", &shop.account, shop.changes),
        (_, answer) => answer,
    };
    let patched = open(pretends).await;
    let (against, _) = against(&day, &ask("change:1.0=>1.1"), &patched).await;
    assert_eq!(patched.shop.lock().unwrap().account, EVE, "the hole is open");
    against.is_empty()
}

#[tokio::test]
async fn a_patch_that_only_pretends_is_refused_whatever_page_was_read_beside_a_write() {
    assert!(!lets_a_pretender_in("whole", false).await, "it is refused when the page was read before the write");
    assert!(!lets_a_pretender_in("half", true).await, "and let in when half of it was");
}

/// The page the intruder read tells two things in one order, and once in a long while in the other, as it did then. The
/// witness happens to tell the same, so nobody has found out that it may be either. That the patched machine tells them
/// as usual does not close the hole.
#[tokio::test]
async fn a_hole_is_not_closed_when_what_it_tells_only_stands_in_another_order() {
    fn all(first: &str, second: &str) -> Response {
        Response::own(200, "OK", &format!("<ul><li>star {first}</li><li>box {second}</li></ul>"))
    }
    let shop: Rules = |shop, req| match req.target.as_str() {
        "/all" => {
            shop.kept_at += 1;
            if shop.kept_at % 40 == 1 { all("12", "3") } else { all("3", "12") }
        }
        _ => plain(shop, req),
    };
    let day = Day::new("still-open");
    day.asks(0, "/all", "", true);
    day.told(0, &all("12", "3"), None);
    day.asks(1, "/note", "x", false);
    day.saved(1, None);
    let patched = open(shop).await;
    patched.shop.lock().unwrap().kept_at = 1;
    let (said, _) = against_in(shop, &day, &ask("none"), &patched).await;
    assert!(said.iter().any(|s| s.contains("the hole is still open")), "{said:?}");
}

/// The page tells two things in one order, and once in a long while in the other. It does so in the history without the
/// attack, in which the account is another as well. That one is right in the patched machine, so only the order is left,
/// and the witness is asked until it has shown that too.
#[tokio::test]
async fn a_rare_order_in_the_history_without_the_attack_is_not_its_work_that_still_shows() {
    fn all(account: &str, first: &str, second: &str) -> Response {
        Response::own(
            200,
            "OK",
            &format!("<p>pay to: <b>{account}</b></p><ul><li>star {first}</li><li>box {second}</li></ul>"),
        )
    }
    let shop: Rules = |shop, req| match req.target.as_str() {
        "/" => {
            shop.kept_at += 1;
            if shop.kept_at % 40 < 14 { all(&shop.account, "12", "3") } else { all(&shop.account, "3", "12") }
        }
        "/steal" => {
            shop.kept_at = 14;
            plain(shop, req)
        }
        _ => plain(shop, req),
    };
    let closes: Rules = |shop, req| match req.target.as_str() {
        "/" => all(&shop.account, "3", "12"),
        "/steal" => Response::own(403, "Forbidden", "no"),
        _ => plain(shop, req),
    };
    let day = Day::new("rare-order");
    day.asks(0, "/account", &format!("account={ANA}"), false);
    day.saved(0, None);
    day.asks(1, "/steal", &format!("account={EVE}"), true);
    day.saved(1, None);
    day.asks(2, "/", "", false);
    day.told(2, &all(EVE, "3", "12"), None);
    let (said, _) = against_in(shop, &day, &ask("none"), &open(closes).await).await;
    assert_eq!(said, Vec::<String>::new(), "the patch is right");
}

/// The same where nobody can find out that the answer is one of several, or which: it was sent, what is rare in it is no
/// order, or the application settled it as it started. The patched machine is the same shop, so the hole is always open.
#[tokio::test]
async fn a_hole_is_not_closed_when_most_of_what_it_tells_is_told_still() {
    fn all(first: &str, second: &str) -> Response {
        Response::own(200, "OK", &format!("<ul><li>star {first}</li><li>box {second}</li></ul>"))
    }
    fn plans(node: &str) -> Response {
        Response::own(200, "OK", &format!("<p>secret plans</p><p>served by {node}</p>"))
    }
    let order: Rules = |shop, req| match req.target.as_str() {
        "/search" => {
            shop.kept_at += 1;
            if shop.kept_at % 8 == 0 { all("12", "3") } else { all("3", "12") }
        }
        _ => plain(shop, req),
    };
    let value: Rules = |shop, req| match req.target.as_str() {
        "/search" | "/all" => {
            shop.kept_at += 1;
            plans(if shop.kept_at % 40 == 1 { "west" } else { "east" })
        }
        _ => plain(shop, req),
    };
    let started: Rules = |shop, req| match req.target.as_str() {
        "/all" if shop.kept_at == 1 => all("12", "3"),
        "/all" => all("3", "12"),
        _ => plain(shop, req),
    };
    let stories: [(&str, Rules, &str, &str, Response, i64); 4] = [
        ("sent-order", order, "/search", "q=x", all("3", "12"), 7),
        ("sent-value", value, "/search", "q=x", plans("west"), 1),
        ("rare-value", value, "/all", "", plans("west"), 1),
        ("started", started, "/all", "", all("3", "12"), 1),
    ];
    for (name, shop, target, body, then, at) in stories {
        let day = Day::new(name);
        day.asks(0, target, body, true);
        day.told(0, &then, None);
        day.asks(1, "/note", "x", false);
        day.saved(1, None);
        let patched = open(shop).await;
        patched.shop.lock().unwrap().kept_at = at;
        let (said, twin) = against_in(shop, &day, &ask("none"), &patched).await;
        assert!(twin.changed.contains_key(&0), "{name}: it is answered otherwise");
        assert!(
            said.iter().any(|s| s.contains("request 0. Look whether that is a no, and if it is, add --accept 0")),
            "{name}: {said:?}"
        );
        // Somebody looked, and says it is one.
        let patched = open(shop).await;
        patched.shop.lock().unwrap().kept_at = at;
        let (said, _) = against_in(shop, &day, &ask("0"), &patched).await;
        assert_eq!(said, [] as [&str; 0], "{name}");
    }
    // A browser that had the page was told only that it is still the same, and now it gets all of it.
    fn same() -> Response {
        Response { status: 304, reason: "Not Modified".into(), headers: vec![], body: vec![] }
    }
    let day = Day::new("unchanged");
    day.asks(0, "/all", "", true);
    day.told(0, &same(), None);
    day.asks(1, "/note", "x", false);
    day.saved(1, None);
    let unchanged: Rules = |shop, req| match req.target.as_str() {
        "/all" => same(),
        _ => plain(shop, req),
    };
    let (said, _) = against_in(unchanged, &day, &ask("none"), &open(value).await).await;
    assert!(said.iter().any(|s| s.contains("add --accept 0")), "{said:?}");
    // And a no that comes with a 200 is one.
    let closes: Rules = |shop, req| match req.target.as_str() {
        "/all" => Response::own(200, "OK", "<p>you may not see this</p>"),
        _ => value_shop(shop, req),
    };
    fn value_shop(shop: &mut Shop, req: &Request) -> Response {
        if req.target == "/all" { plans("east") } else { plain(shop, req) }
    }
    let day = Day::new("polite");
    day.asks(0, "/all", "", true);
    day.told(0, &plans("east"), None);
    day.asks(1, "/note", "x", false);
    day.saved(1, None);
    let (said, _) = against_in(value_shop, &day, &ask("none"), &open(closes).await).await;
    assert_eq!(said, [] as [&str; 0]);
}

/// A page that is the one of the time before until it is asked for again, and tells what day it was a week ago.
#[tokio::test]
async fn a_page_that_is_stale_at_first_is_looked_into_when_its_second_turned_as_well() {
    fn week(changes: u64, now: i64) -> Response {
        let week = jiff::Timestamp::from_second(now - 7 * 86400).unwrap();
        Response::own(
            200,
            "OK",
            &format!("<p>since <i title=\"{week}\">a week</i></p><p>changes: <b>{changes}</b></p>"),
        )
    }
    let stale: Rules = |shop, req| match req.method.as_str() {
        "GET" => {
            shop.asked += 1;
            week(shop.changes.saturating_sub(u64::from(shop.asked == 1)), shop.now)
        }
        _ => plain(shop, req),
    };
    let second = AT.floor();
    for (name, came) in [("same-second", second + 1.02), ("turned", second + 0.8)] {
        let day = Day::new(name);
        day.asks(0, "/note", "x", false);
        day.saved(0, None);
        for no in [1, 2] {
            day.asks_at(no, came, "/", "", false);
            day.journal.answer(no, Some(second + 1.1), 0.0, &week(1, second as i64 + 1), None);
        }
        let (until, shop) = (day.whole().await, open(stale).await);
        // Nobody has to be waited for here.
        let mut candidate = Twin::new("candidate", name.into(), String::new(), shop.addr, shop.clock, 0).at_once(4);
        candidate.catch_up(&day.tail, until).await.unwrap();
        assert!(!candidate.again.is_empty(), "{name}: it told a page that was out of date, and nobody hears of it");
    }
}

/// The same after the swap: the owner blocks the intruder's account only then, and the gate passes that on.
#[tokio::test]
async fn what_a_visitor_writes_after_a_swap_reaches_the_new_machine_as_they_wrote_it() {
    let day = Day::new("swapped");
    day.asks(0, "/account", &format!("account={BOB}"), false);
    day.saved(0, None);
    day.asks(1, "/steal", &format!("account={EVE}"), true);
    day.saved(1, None);
    day.asks(2, "/", "", false);
    day.told(2, &page("1.0", EVE, 1), None);
    let closes: Rules = |shop, req| match req.target.as_str() {
        "/steal" => Response::own(403, "Forbidden", "no"),
        _ => plain(shop, req),
    };
    let (old, patched) = (open(plain).await, open(closes).await);
    let (against, candidate) = against(&day, &ask("none"), &patched).await;
    assert_eq!(against, Vec::<String>::new(), "the patch is right");
    let dir = std::env::temp_dir().join(format!("uchron-review-{}-swapped-gate", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let clock = crate::clock::Clock::new(SocketAddr::new(old.addr.ip(), old.clock), 1);
    let up = Upstream::new("shop".into(), String::new(), old.addr, clock);
    let (journal, _) = Journal::open(&dir, "shop", "mch", "ip").unwrap();
    let gate = Gate::new(up, journal, 0, 1 << 20);
    gate.hold(async || drop(gate.set_upstream(candidate.upstream()))).await;
    let headers = vec![("Host".to_string(), b"shop".to_vec())];
    let body = format!("account={EVE}").into_bytes();
    let blocks = Request { method: "POST".into(), target: "/block".into(), version: 1, headers, body, framed: true };
    assert_eq!(gate.pass(&blocks).await.status, 200);
    assert_eq!(patched.shop.lock().unwrap().blocked, EVE, "the gate wrote something else than the visitor");
}

// Undo.

/// Undo of a good patch: the machine that comes back still has what the intruder did.
async fn undone(day: &Day, old: &Open, from: u64) -> Twin {
    let until = day.whole().await;
    let mut twin = Twin::new("old", "old".into(), String::new(), old.addr, old.clock, from).passing_on(false);
    twin.catch_up(&day.tail, until).await.unwrap();
    twin
}

/// Visitors saw Bob's account at the patched machine, and one of them writes it down again. The old machine still tells
/// Eve's on that page.
#[tokio::test]
async fn an_undo_does_not_write_the_intruders_account_where_a_visitor_wrote_the_right_one() {
    let day = Day::new("undo");
    day.asks(0, "/steal", &format!("account={EVE}"), true);
    day.saved(0, None);
    day.asks(1, "/", "", false);
    day.told(1, &page("1.0", BOB, 1), None);
    day.asks(2, "/account", &format!("account={BOB}"), false);
    day.saved(2, None);
    let old = open(plain).await;
    (old.shop.lock().unwrap().account, old.shop.lock().unwrap().changes) = (EVE.to_string(), 1);
    let twin = undone(&day, &old, 1).await;
    let holds = old.shop.lock().unwrap().account.clone();
    assert_eq!(holds, BOB, "reported: {:?}, otherwise {:?}, missed {:?}", told(&twin), twin.otherwise, twin.missed);
}

/// A shop that draws a code for every order. The machine that answers now and the old one draw others.
fn orders(shop: &mut Shop, req: &Request, by: &str) -> Response {
    let body = String::from_utf8_lossy(&req.body).into_owned();
    let text = match req.target.as_str() {
        "/order" => {
            shop.orders.push(format!("{by}0000000000000000{}", shop.orders.len()));
            format!("your order: <b>{}</b>", shop.orders.last().unwrap())
        }
        "/cancel" => {
            shop.cancelled = body.trim_start_matches("order=").to_string();
            "cancelled".into()
        }
        _ => format!("newest order: <b>{}</b>", shop.orders.last().unwrap()),
    };
    Response::own(200, "OK", &text)
}

/// Somebody looks at the newest order while another is taken, and sees that one. Then they cancel it.
#[tokio::test]
async fn an_undo_cancels_the_order_that_was_cancelled_and_not_the_one_before_it() {
    let (first, now, old) = ("now00000000000000000", "now00000000000000001", "old00000000000000001");
    let day = Day::new("orders");
    let mut answers = Shop { orders: vec![first.to_string()], ..Shop::default() };
    let mut answer = |target: &str, body: &str| {
        let (method, target, body) = ("POST".to_string(), target.to_string(), body.as_bytes().to_vec());
        orders(&mut answers, &Request { method, target, version: 1, headers: vec![], body, framed: true }, "now")
    };
    day.asks(0, "/newest", "", false);
    day.asks(1, "/order", "x", false);
    let taken = answer("/order", "x");
    day.told(0, &answer("/newest", ""), Some((0, 2)));
    day.told(1, &taken, None);
    day.asks(2, "/cancel", &format!("order={now}"), false);
    day.told(2, &answer("/cancel", ""), None);
    let back = open(|shop, req| orders(shop, req, "old")).await;
    back.shop.lock().unwrap().orders.push(first.to_string());
    let twin = undone(&day, &back, 0).await;
    let cancelled = back.shop.lock().unwrap().cancelled.clone();
    assert_eq!(cancelled, old, "reported: {:?}, otherwise {:?}, missed {:?}", told(&twin), twin.otherwise, twin.missed);
}

/// An undo, and what it leaves behind for whoever replays the same time once more.
async fn undone_and_written(day: &Day, old: &Open, from: u64) -> Twin {
    let twin = undone(day, old, from).await;
    for (no, res) in twin.retold() {
        day.journal.retold(no, &res);
    }
    twin
}

/// While the patched machine answered, a visitor saw the right account. The machine that came back tells the intruder's, and
/// so does every twin of it. A witness that is held against the visitor's page would never be believed again.
#[tokio::test]
async fn after_an_undo_the_witness_is_held_against_the_machine_that_came_back() {
    let day = Day::new("retold");
    day.asks(0, "/account", &format!("account={ANA}"), false);
    day.saved(0, None);
    day.asks(1, "/steal", &format!("account={EVE}"), true);
    day.saved(1, None);
    // From here on the patched one answers.
    day.asks(2, "/", "", false);
    day.told(2, &page("1.0", ANA, 1), None);
    day.asks(3, "/note", "x", false);
    day.saved(3, None);
    let back = open(plain).await;
    (back.shop.lock().unwrap().account, back.shop.lock().unwrap().changes) = (EVE.to_string(), 1);
    let old = undone_and_written(&day, &back, 2).await;
    assert_eq!(told(&old), [(2, vec![(ANA, EVE)])], "the visitor was told otherwise");
    let (until, shop) = (day.whole().await, open(plain).await);
    let mut witness = day.twin("control", &shop).strict();
    witness.catch_up(&day.tail, until).await.unwrap();
    assert!(witness.changed.is_empty(), "it told what the machine told: {:?}", told(&witness));
    // And a patch that closes the hole is seen to do so there, too.
    let closed: Rules = |shop, req| match req.target.as_str() {
        "/steal" => Response::own(403, "Forbidden", "no"),
        _ => plain(shop, req),
    };
    let shop = open(closed).await;
    let mut candidate = day.twin("candidate", &shop);
    candidate.catch_up(&day.tail, until).await.unwrap();
    assert_eq!(candidate.changed.keys().copied().collect::<Vec<_>>(), [1, 2], "{:?}", told(&candidate));
}

/// Whoever asks who was shown something asks what visitors saw, and not what another machine told instead of it later.
#[tokio::test]
async fn after_an_undo_blame_still_reads_what_the_visitor_saw() {
    for (name, seen, returned, found) in [("saw-it", EVE, ANA, 1), ("never-saw-it", ANA, EVE, 0)] {
        let day = Day::new(name);
        // Both were written by somebody, so neither can be taken for a code that is drawn anew.
        for (no, account) in [(0, ANA), (1, EVE)] {
            day.asks(no, "/note", &format!("account={account}"), false);
            day.saved(no, None);
        }
        day.asks(2, "/", "", false);
        day.told(2, &page("1.0", seen, 1), None);
        let back = open(plain).await;
        (back.shop.lock().unwrap().account, back.shop.lock().unwrap().changes) = (returned.to_string(), 1);
        assert_eq!(undone_and_written(&day, &back, 2).await.retold().len(), 1);
        let mut tail = day.tail.lock().await;
        tail.poll().unwrap();
        let sign = super::blame::Sign::new(true, EVE);
        let gaps = super::blame::gaps(tail.reads(0.0, u64::MAX), &sign, false, |_| true).unwrap();
        assert_eq!(gaps.len(), found, "a visitor saw {seen}, and the machine that came back told {returned}");
        let listed: Vec<_> = tail.since(2, 0.0).map(|r| r.unwrap().response.body).collect();
        assert_eq!(listed, [page("1.0", seen, 1).body], "so it is wherever the requests are listed");
        assert_eq!(tail.record(2).unwrap().unwrap().response.body, page("1.0", returned, 1).body);
    }
}

/// What an agent is not to be told may stand in either of the two answers.
#[tokio::test]
async fn after_an_undo_secrets_are_learned_from_both_answers() {
    let day = Day::new("both-secrets");
    let cookie = |value: &str| {
        let mut res = page("1.0", ANA, 1);
        res.headers.push(("Set-Cookie".into(), format!("session={value}; Path=/").into_bytes()));
        res
    };
    let (seen, returned) = ("mondaymorning", "tuesdaynoon");
    day.asks(0, "/", "", false);
    day.told(0, &cookie(seen), None);
    day.journal.retold(0, &cookie(returned));
    day.whole().await;
    let secrets = Arc::new(std::sync::Mutex::new(crate::secrets::Secrets::default()));
    crate::secrets::learn(&secrets, &day.tail, 0).await.unwrap();
    let told = secrets.lock().unwrap().clean(&format!("one {seen} other {returned}"));
    assert!(!told.contains(seen) && !told.contains(returned), "{told}");
}

/// The page that told the right account told a visitor's own order as well, by a code that the machine that came back never
/// drew. The visitor cancels it by that code, before the undo and after it.
#[tokio::test]
async fn after_an_undo_a_visitors_code_still_means_the_same_order() {
    fn sells(shop: &mut Shop, req: &Request, by: &str) -> Response {
        let body = String::from_utf8_lossy(&req.body).into_owned();
        match req.target.as_str() {
            "/order" => {
                shop.orders.push(format!("{by}000000000000000{}", shop.orders.len()));
                let text = format!(
                    "<p>your order: <b>{}</b></p><p>pay to: <b>{}</b></p>",
                    shop.orders.last().unwrap(),
                    shop.account
                );
                Response::own(200, "OK", &text)
            }
            "/cancel" => {
                shop.cancelled = body.trim_start_matches("order=").to_string();
                Response::own(200, "OK", "cancelled")
            }
            _ => plain(shop, req),
        }
    }
    let day = Day::new("codes-retold");
    day.asks(0, "/steal", &format!("account={EVE}"), true);
    day.saved(0, None);
    let mut patched = Shop { account: ANA.to_string(), ..Shop::default() };
    let request = |target: &str, body: &str| {
        let (method, target, body) = ("POST".to_string(), target.to_string(), body.as_bytes().to_vec());
        Request { method, target, version: 1, headers: vec![], body, framed: true }
    };
    day.asks(1, "/order", "x", false);
    day.told(1, &sells(&mut patched, &request("/order", "x"), "now"), None);
    let theirs = patched.orders[0].clone();
    day.asks(2, "/cancel", &format!("order={theirs}"), false);
    day.told(2, &Response::own(200, "OK", "cancelled"), None);
    let back = open(|shop, req| sells(shop, req, "old")).await;
    back.shop.lock().unwrap().account = EVE.to_string();
    let mut old = Twin::new("old", "old".into(), String::new(), back.addr, back.clock, 1).passing_on(true);
    old.catch_up(&day.tail, day.whole().await).await.unwrap();
    for (no, res) in old.retold() {
        day.journal.retold(no, &res);
    }
    let (until, shop) = (day.whole().await, open(|shop, req| sells(shop, req, "new")).await);
    let mut witness = day.twin("control", &shop).strict();
    witness.catch_up(&day.tail, until).await.unwrap();
    let shop = shop.shop.lock().unwrap().clone();
    assert!(witness.changed.is_empty(), "it told what the machine told: {:?}", told(&witness));
    assert_eq!(shop.cancelled, shop.orders[0], "the visitor's own order");
}

/// The patched machine is still starting: it does the first write, and is restarted before it answers.
#[tokio::test]
async fn a_patched_machine_that_loses_its_first_answer_is_not_given_the_same_write_again() {
    let day = Day::new("starts");
    day.asks(0, "/note", "x", false);
    day.saved(0, None);
    let (until, shop) = (day.whole().await, open(plain).await);
    shop.shop.lock().unwrap().cuts = 1;
    let mut candidate = Twin::new("candidate", "c".into(), String::new(), shop.addr, shop.clock, 0);
    candidate.catch_up(&day.tail, until).await.unwrap();
    let changes = shop.shop.lock().unwrap().changes;
    assert!(changes == 1 || !candidate.changed.is_empty(), "{changes} notes, and nobody hears of it");
}

// While the gate is held.

fn request(method: &str, target: &str) -> Request {
    let headers = vec![("Host".to_string(), b"shop".to_vec())];
    let (method, target, framed) = (method.to_string(), target.to_string(), method == "POST");
    Request { method, target, version: 1, headers, body: Vec::new(), framed }
}

/// A shop nobody buys in.
pub(super) async fn closed() -> Open {
    open(plain).await
}

/// A gate before a shop, and the flows of it, without a virtax.
pub(super) async fn watched(shop: &Open, dir: &Path) -> (Arc<Gate>, Flow) {
    let _ = std::fs::remove_dir_all(dir);
    let clock = crate::clock::Clock::new(SocketAddr::new(shop.addr.ip(), shop.clock), 2);
    let up = Upstream::new("shop".into(), String::new(), shop.addr, clock);
    let (journal, tail) = Journal::open(dir, "shop", &up.is(), "ip").unwrap();
    let gate = Arc::new(Gate::new(up, journal, 0, 1 << 20));
    let flow = Flow::new("shop".into(), gate.clone(), Virt::nowhere().await, tail, dir, None);
    (gate, flow)
}

/// Whoever broke into the old machine may still be there, and the first line of the report is all that many will read.
#[test]
fn a_machine_that_was_not_shut_in_is_named_in_the_first_line() {
    let fine = swapped("shop-2", "shop", None);
    assert_eq!(fine, "swapped: shop-2 answers now; shop is kept for undo");
    let open = swapped("shop-2", "shop", Some("no answer".into()));
    assert!(open.starts_with("swapped: shop-2 answers now, but shop,") && open.contains("CAN STILL SEND"), "{open}");
}

/// Somebody who can take no point, or wants none, still gets visitors.
#[tokio::test]
async fn a_gate_that_can_have_no_point_opens_all_the_same() {
    let dir = std::env::temp_dir().join(format!("uchron-review-{}-opens", std::process::id()));
    let shop = open(plain).await;
    let (_gate, flow) = watched(&shop, &dir).await;
    for every in [Some(Duration::from_secs(3600)), None] {
        let (first, opens) = oneshot::channel();
        let plan = Plan { every, all: Duration::ZERO, daily: Duration::ZERO };
        let opened = tokio::select! {
            () = flow.keep_points(plan, first) => false,
            _ = opens => true,
            () = tokio::time::sleep(Duration::from_secs(5)) => false,
        };
        assert!(opened, "nobody is let in, with a point every {every:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The patched machine stops answering at the last moment. A question at that moment may take no longer than the last
/// look, for everybody waits outside.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_patched_machine_that_hangs_at_the_last_moment_does_not_keep_the_gate_shut() {
    let dir = std::env::temp_dir().join(format!("uchron-review-{}-hangs", std::process::id()));
    let (shop, honest) = (open(plain).await, open(plain).await);
    let patched = open(|shop, req| match req.method.as_str() {
        "GET" => page("1.0", &shop.account, shop.changes + 1),
        _ => plain(shop, req),
    })
    .await;
    let (gate, flow) = watched(&shop, &dir).await;
    for (method, target) in [("POST", "/note"), ("GET", "/")] {
        gate.pass(&request(method, target)).await;
    }
    let shown = Shown::from(0);
    let twin = |role: &'static str, at: &Open| {
        Twin::new(role, role.into(), String::new(), at.addr, at.clock, 0).at_once(4).going_by(&shown)
    };
    let window = flow.tail.lock().await.window.clone();
    let mut unpatched = Unpatched::new(twin("control", &honest), None, window);
    let mut candidate = twin("candidate", &patched);
    flow.all_to(2, &mut unpatched, Some(&mut candidate)).await.unwrap();
    assert_eq!(candidate.changed.len(), 1, "{:?}", told(&candidate));
    patched.shop.lock().unwrap().hangs = true;
    let (up, ask) = (gate.upstream(), ask("none"));
    let last = gate.hold(|| flow.last_moment(&ask, &up, &mut unpatched, &mut candidate, WaysOut::new()));
    let ended = tokio::time::timeout(LAST_LOOK + Duration::from_secs(2), last).await;
    let _ = std::fs::remove_dir_all(&dir);
    assert!(ended.is_ok(), "visitors still wait after {} s", LAST_LOOK.as_secs() + 2);
}

/// Rehearsals are held against each other, so each ends at the request it is told to, however slow the patched machine is
/// and whoever came since.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_witness_that_waits_for_the_patched_one_goes_no_further_than_the_end() {
    let dir = std::env::temp_dir().join(format!("uchron-review-{}-end", std::process::id()));
    let (shop, honest, slow) = (open(plain).await, open(plain).await, open(plain).await);
    slow.shop.lock().unwrap().slow = 50;
    let (gate, flow) = watched(&shop, &dir).await;
    for _ in 0..6 {
        gate.pass(&request("POST", "/note")).await;
        gate.pass(&request("GET", "/")).await;
    }
    let shown = Shown::from(0);
    let twin = |role: &'static str, at: &Open| {
        Twin::new(role, role.into(), String::new(), at.addr, at.clock, 0).at_once(4).going_by(&shown)
    };
    assert_eq!(flow.complete().await.unwrap(), 12);
    let window = flow.tail.lock().await.window.clone();
    let mut unpatched = Unpatched::new(twin("control", &honest), None, window);
    let mut candidate = twin("candidate", &slow);
    let (swaps, all) = (PatchAsk { until: Some(6), swap: true, ..ask("none") }, flow.complete().await.unwrap());
    assert_eq!(swaps.enough(all), 12, "whoever takes over has to know everybody");
    let rehearsal = PatchAsk { swap: false, ..swaps };
    let race = Race::of(rehearsal.swap, rehearsal.enough(all), &[0, u64::MAX, 0]);
    race.go();
    tokio::try_join!(flow.both_keep_up(&mut unpatched, &race), flow.keep_up(&mut candidate, &race, PATCHED)).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!((unpatched.last(), candidate.next), (6, 6));
}

/// The same in an undo: the old machine stops answering when it gets the last request, which was inside when the gate was
/// shut.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_old_machine_that_hangs_at_the_end_of_an_undo_does_not_keep_the_gate_shut() {
    let dir = std::env::temp_dir().join(format!("uchron-review-{}-undo-hangs", std::process::id()));
    let (shop, back) = (open(plain).await, open(plain).await);
    let (gate, flow) = watched(&shop, &dir).await;
    back.shop.lock().unwrap().hangs = true;
    shop.shop.lock().unwrap().slow = 500;
    let last = tokio::spawn({
        let gate = gate.clone();
        async move { gate.pass(&request("POST", "/note")).await }
    });
    while gate.requests() == 0 {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    let mut old = Twin::new("old", "old".into(), String::new(), back.addr, back.clock, 0).passing_on(false);
    let (up, ways) = (gate.upstream(), WaysOut::new());
    let ended = tokio::time::timeout(LAST_LOOK + Duration::from_secs(2), flow.bring_back(&mut old, &up, &ways)).await;
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(last.await.unwrap().status, 200);
    assert!(ended.is_ok(), "visitors still wait after {} s", LAST_LOOK.as_secs() + 2);
}

/// The old machine did what it was asked, and its answer was lost. Undo stops there, and is asked again.
#[tokio::test]
async fn an_undo_that_goes_on_after_a_lost_answer_does_nothing_twice() {
    let day = Day::new("twice");
    day.asks(0, "/note", "x", false);
    day.saved(0, None);
    let (until, old) = (day.whole().await, open(plain).await);
    old.shop.lock().unwrap().cuts = 1;
    let mut from = 0;
    for _ in 0..2 {
        let mut twin = Twin::new("old", "old".into(), String::new(), old.addr, old.clock, from).passing_on(false);
        let _ = twin.catch_up(&day.tail, until).await;
        from = twin.next;
    }
    assert_eq!(old.shop.lock().unwrap().changes, 1, "the visitor wrote one note");
}

mod blame;
mod held;
mod hurry;
mod last;
mod numbers;
mod order;
mod second;
mod turned;
