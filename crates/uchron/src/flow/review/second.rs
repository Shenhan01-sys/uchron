//! The second reading: what the repairs of the first one brought with them, and what they left open.

use super::*;

/// An order that everybody had before the point, and the one that an intruder placed.
const HONEST: &str = "now00000000000000000";
const FRAUD: &str = "now00000000000000001";

/// Asks with a cookie, so that it is known whose request it is.
fn asks_as(day: &Day, no: u64, who: &str, target: &str, body: &str) {
    let writes = !body.is_empty();
    let headers = vec![("Host".into(), b"shop".to_vec()), ("Cookie".into(), format!("sid={who}").into_bytes())];
    let method = if writes { "POST" } else { "GET" }.to_string();
    let (target, body, at) = (target.to_string(), body.as_bytes().to_vec(), AT + no as f64 / 1000.0);
    let req = Request { method, target, version: 1, headers, body, framed: writes };
    day.journal.request(no, Some(at), 0.0, writes, &req, "shop").unwrap();
}

/// Whether somebody asks whom the shop knows. What it keeps in a session is nothing to anybody else.
fn known(req: &Request) -> bool {
    req.headers.iter().any(|(k, _)| k == "Cookie")
}

fn text(text: &str) -> Response {
    Response::own(200, "OK", text)
}

async fn witness_of(day: &Day, shop: &Open) -> Twin {
    let until = day.whole().await;
    let mut twin = day.twin("control", shop).strict();
    twin.catch_up(&day.tail, until).await.unwrap();
    twin
}

// Promises of visitors.

/// An intruder places an order. The owner sees it as the newest one and cancels it. The patched machine never took it, and
/// has an honest one in its place.
async fn a_fraud_is_cancelled(day: &Day) -> (Vec<String>, Twin, Open) {
    day.asks(0, "/newest", "", false);
    day.told(0, &text(&format!("newest order: <b>{HONEST}</b>")), None);
    day.asks(1, "/order", "x", true);
    day.told(1, &text(&format!("your order: <b>{FRAUD}</b>")), None);
    day.asks(2, "/newest", "", false);
    day.told(2, &text(&format!("newest order: <b>{FRAUD}</b>")), None);
    day.asks(3, "/cancel", &format!("order={FRAUD}"), false);
    day.told(3, &text("cancelled"), None);
    let honest = open(|shop, req| orders(shop, req, "wit")).await;
    let spared = open(|shop, req| orders(shop, req, "spa")).await;
    let patched = open(|shop, req| match req.headers.iter().any(|(k, _)| k == "x-guest") {
        true => Response::own(403, "Forbidden", "no"),
        false => orders(shop, req, "new"),
    })
    .await;
    [&honest, &spared, &patched].iter().for_each(|s| s.shop.lock().unwrap().orders.push(HONEST.into()));
    let (until, ask) = (day.whole().await, ask("none"));
    let window = day.tail.lock().await.window.clone();
    let without = day.twin("without", &spared).sparing(ask.spared());
    let mut unpatched = Unpatched::new(day.twin("control", &honest), Some(without), window);
    let mut candidate = day.twin("candidate", &patched);
    tokio::try_join!(unpatched.catch_up(&day.tail, until), candidate.catch_up(&day.tail, until)).unwrap();
    unpatched.teach(&mut candidate);
    unpatched.know_itself(false).await;
    assert!(unpatched.control.changed.is_empty(), "{:?}", told(&unpatched.control));
    unpatched.know(&ask, &mut candidate).await;
    (verdict(&ask, &unpatched, &candidate).against, candidate, patched)
}

#[tokio::test]
async fn whoever_cancels_the_order_of_an_intruder_does_not_cancel_an_honest_one_in_the_patched_machine() {
    let (against, _, patched) = a_fraud_is_cancelled(&Day::new("fraud")).await;
    let cancelled = patched.shop.lock().unwrap().cancelled.clone();
    assert!(cancelled != HONEST, "somebody else's order is cancelled, and uchron says {against:?}");
}

#[tokio::test]
async fn whoever_cancels_an_honest_order_after_a_swap_has_it_cancelled_when_that_is_undone() {
    let (_, candidate, _) = a_fraud_is_cancelled(&Day::new("fraud-swapped")).await;
    let old = open(|shop, req| orders(shop, req, "now")).await;
    old.shop.lock().unwrap().orders.extend([HONEST.to_string(), FRAUD.to_string()]);
    let clock = crate::clock::Clock::new(SocketAddr::new(old.addr.ip(), old.clock), 1);
    let up = Upstream::new("old".into(), String::new(), old.addr, clock);
    let day = Day::new("fraud-undone");
    day.asks(0, "/cancel", &format!("order={HONEST}"), false);
    day.told(0, &text("cancelled"), None);
    let until = day.whole().await;
    let mut twin = Twin::new("old", "old".into(), String::new(), old.addr, old.clock, 0)
        .knowing(&names_for_undo(&up, &candidate.upstream()))
        .passing_on(false);
    twin.catch_up(&day.tail, until).await.unwrap();
    let cancelled = old.shop.lock().unwrap().cancelled.clone();
    assert_eq!(
        cancelled,
        HONEST,
        "reported: {:?}, otherwise {:?}, missed {:?}",
        told(&twin),
        twin.otherwise,
        twin.missed
    );
}

/// A shop that counts its orders. An intruder placed number 1, so somebody honest got number 2, and pays for that.
#[tokio::test]
async fn whoever_was_sent_to_order_two_does_not_pay_for_somebody_elses_without_a_word() {
    fn counts(shop: &mut Shop, req: &Request) -> Response {
        match (req.target.as_str(), req.method.as_str()) {
            ("/order", _) => {
                shop.changes += 1;
                let mut answer = Response::own(303, "See Other", "");
                answer.headers.push(("Location".into(), format!("/order/{}", shop.changes).into_bytes()));
                answer
            }
            (order, "POST") => {
                shop.cancelled = order.to_string();
                text("paid")
            }
            _ => text("orders"),
        }
    }
    let day = Day::new("counted");
    let mut original = Shop::default();
    let mut answer = |target: &str| counts(&mut original, &request("POST", target));
    for (no, target, guest) in [(0, "/order", true), (1, "/order", false), (2, "/order/2", false)] {
        day.asks(no, target, "x", guest);
        day.told(no, &answer(target), None);
    }
    let closes: Rules = |shop, req| match req.headers.iter().any(|(k, _)| k == "x-guest") {
        true => Response::own(403, "Forbidden", "no"),
        false => counts(shop, req),
    };
    let (honest, spared, patched) = (open(counts).await, open(counts).await, open(closes).await);
    let (until, ask) = (day.whole().await, ask("none"));
    let window = day.tail.lock().await.window.clone();
    let without = day.twin("without", &spared).sparing(ask.spared());
    let mut unpatched = Unpatched::new(day.twin("control", &honest), Some(without), window);
    let mut candidate = day.twin("candidate", &patched);
    tokio::try_join!(unpatched.catch_up(&day.tail, until), candidate.catch_up(&day.tail, until)).unwrap();
    assert!(unpatched.control.changed.is_empty(), "{:?}", told(&unpatched.control));
    let against = verdict(&ask, &unpatched, &candidate).against;
    assert_eq!(patched.shop.lock().unwrap().changes, 1, "there is no order 2, and somebody has paid for it");
    assert!(against.iter().any(|why| why.contains("request 1 would have been sent elsewhere")), "{against:?}");
}

/// The first story of an undo once more, in a shop where a hundred thousand requests came between the attack and the swap.
#[tokio::test]
async fn an_undo_remembers_what_an_intruder_wrote_on_a_busy_day_too() {
    let day = Day::new("busy-undo");
    let from = 100_002;
    day.asks(0, "/steal", &format!("account={EVE}"), true);
    day.saved(0, None);
    for no in 1..from {
        day.asks_at(no, AT, "/", "", false);
        day.saved(no, None);
    }
    day.asks(from, "/", "", false);
    day.told(from, &page("1.0", BOB, 1), None);
    day.asks(from + 1, "/account", &format!("account={BOB}"), false);
    day.saved(from + 1, None);
    let old = open(plain).await;
    (old.shop.lock().unwrap().account, old.shop.lock().unwrap().changes) = (EVE.to_string(), 1);
    let twin = undone(&day, &old, from).await;
    let holds = old.shop.lock().unwrap().account.clone();
    assert_eq!(holds, BOB, "reported: {:?}, otherwise {:?}, missed {:?}", told(&twin), twin.otherwise, twin.missed);
}

// A patch that is no good.

/// A patched page is out of date whenever it is asked for the first time after a write. Whoever read it stood in no place
/// alone, so it is held against the witness.
#[tokio::test]
async fn a_page_that_is_stale_at_first_is_looked_into_when_it_was_read_beside_a_write_as_well() {
    let stale: Rules = |shop, req| match req.method.as_str() {
        "GET" => {
            shop.asked += 1;
            let changes = shop.changes.saturating_sub(u64::from(shop.asked == 1));
            counts(&shop.account, changes, changes)
        }
        _ => plain(shop, req),
    };
    let day = Day::new("stale-beside");
    day.asks(0, "/account", &format!("account={ANA}"), false);
    day.saved(0, None);
    day.asks(1, "/note", "x", false);
    day.asks(2, "/", "", false);
    day.told(2, &counts(ANA, 1, 2), Some((1, 2)));
    day.saved(1, Some((2, 3)));
    let (honest, other) = (open(counting).await, open(stale).await);
    let witness = witness_of(&day, &honest).await;
    assert!(witness.changed.is_empty(), "{:?}", told(&witness));
    let mut candidate = day.twin("candidate", &other);
    candidate.catch_up(&day.tail, witness.next).await.unwrap();
    let heard = !candidate.changed.is_empty() || !candidate.again.is_empty() || !candidate.wavered.is_empty();
    assert!(heard, "it told a page that was out of date in both places, and nobody hears of it");
}

// Patches that are good, and an undo, that are turned down for nothing.

/// A page that names a picture drawn for it alone, which the browser asks for at once, in the same second.
#[tokio::test]
async fn a_code_that_a_page_gave_is_no_visitors_own_when_it_comes_back_in_the_same_breath() {
    let draws: Rules = |shop, req| match req.target.strip_prefix("/captcha/") {
        Some(code) if shop.orders.iter().any(|c| c == code) => text("a picture"),
        Some(_) => Response::own(404, "Not Found", "no such picture"),
        None => {
            shop.orders.push(format!("twin{:016}", shop.orders.len()));
            text(&format!("<img src=\"/captcha/{}\">", shop.orders.last().unwrap()))
        }
    };
    let (day, code) = (Day::new("captcha"), "orig7777777777777777");
    asks_as(&day, 0, "ana", "/register", "");
    day.told(0, &text(&format!("<img src=\"/captcha/{code}\">")), None);
    asks_as(&day, 1, "ana", &format!("/captcha/{code}"), "");
    day.told(1, &text("a picture"), None);
    let shop = open(draws).await;
    let witness = witness_of(&day, &shop).await;
    assert!(witness.changed.is_empty(), "the witness is not believed: {:?}", told(&witness));
}

/// A page that says "saved" once. Somebody saves in one tab while their other tab still loads, and then sees it.
#[tokio::test]
async fn a_read_that_is_asked_once_more_behind_a_write_does_not_use_up_what_that_said() {
    let once: Rules = |shop, req| match req.method.as_str() {
        "GET" if !known(req) => text("<p></p><p>shop</p>"),
        "GET" => text(&format!("<p>{}</p><p>shop</p>", std::mem::take(&mut shop.cancelled))),
        _ => {
            shop.cancelled = "your address is saved".into();
            text("see the page")
        }
    };
    let day = Day::new("flash");
    asks_as(&day, 0, "ana", "/", "");
    day.told(0, &text("<p></p><p>shop</p>"), None);
    asks_as(&day, 1, "ana", "/save", "x");
    asks_as(&day, 2, "ana", "/", "");
    day.told(1, &text("see the page"), Some((2, 3)));
    day.told(2, &text("<p></p><p>shop</p>"), Some((0, 2)));
    asks_as(&day, 3, "ana", "/", "");
    day.told(3, &text("<p>your address is saved</p><p>shop</p>"), None);
    let shop = open(once).await;
    let witness = witness_of(&day, &shop).await;
    assert!(witness.changed.is_empty(), "the witness is not believed: {:?}", told(&witness));
}

/// A form whose code is good until the form is opened again, as many an application keeps one in the session.
fn form(shop: &mut Shop, req: &Request) -> Response {
    match req.target.as_str() {
        "/form" if !known(req) => text("<input name=code value=else0000000000000000>"),
        "/form" => {
            shop.asked += 1;
            shop.kept = Some(format!("twin{:016}", shop.asked));
            text(&format!("<input name=code value={}>", shop.kept.as_ref().unwrap()))
        }
        "/save" if shop.kept.as_ref().is_none_or(|code| !req.body.ends_with(code.as_bytes())) => {
            Response::own(403, "Forbidden", "open the form again")
        }
        _ => text("saved"),
    }
}

const FORM: &str = "orig7777777777777777";

fn form_told() -> Response {
    text(&format!("<input name=code value={FORM}>"))
}

#[tokio::test]
async fn a_form_that_is_asked_once_more_behind_a_write_can_still_be_sent() {
    let day = Day::new("form");
    day.asks(0, "/note", "x", false);
    day.saved(0, None);
    asks_as(&day, 1, "budi", "/note", "x");
    asks_as(&day, 2, "ana", "/form", "");
    day.saved(1, Some((2, 3)));
    day.told(2, &form_told(), Some((1, 2)));
    asks_as(&day, 3, "ana", "/save", &format!("code={FORM}"));
    day.saved(3, None);
    let shop = open(form).await;
    let witness = witness_of(&day, &shop).await;
    assert!(witness.changed.is_empty(), "the witness is not believed: {:?}", told(&witness));
}

/// Somebody has a form open when the point is taken, and sends it. Nobody read anything in between.
#[tokio::test]
async fn a_knock_does_not_make_the_form_useless_that_somebody_has_open() {
    let day = Day::new("knock-form");
    asks_as(&day, 0, "ana", "/form", "");
    day.told(0, &form_told(), None);
    asks_as(&day, 1, "ana", "/save", &format!("code={FORM}"));
    day.saved(1, None);
    let (until, shop) = (day.whole().await, open(form).await);
    shop.shop.lock().unwrap().kept = Some(FORM.into());
    let mut candidate = Twin::new("candidate", "c".into(), String::new(), shop.addr, shop.clock, 1);
    candidate.catch_up(&day.tail, until).await.unwrap();
    assert!(candidate.changed.is_empty(), "a good patch is turned down: {:?}", told(&candidate));
}

/// A twin of last week is born today, and its clock is set only when the first request is asked. The shop throws away
/// what has run out whenever somebody opens a page.
#[tokio::test]
async fn a_knock_comes_at_the_time_of_the_visitors_and_not_today() {
    let expires: Rules = |shop, req| match req.method.as_str() {
        "GET" => {
            if shop.now > AT as i64 + 3600 {
                shop.account.clear();
            }
            page("1.0", &shop.account, 0)
        }
        _ => text("saved"),
    };
    let day = Day::new("knock-clock");
    day.asks(0, "/", "", false);
    day.told(0, &page("1.0", ANA, 0), None);
    day.asks(1, "/note", "x", false);
    day.saved(1, None);
    day.asks(2, "/", "", false);
    day.told(2, &page("1.0", ANA, 0), None);
    let (until, shop) = (day.whole().await, open(expires).await);
    (shop.shop.lock().unwrap().account, shop.shop.lock().unwrap().now) = (ANA.into(), AT as i64 + 7 * 86400);
    let mut candidate = Twin::new("candidate", "c".into(), String::new(), shop.addr, shop.clock, 1);
    candidate.catch_up(&day.tail, until).await.unwrap();
    assert!(candidate.changed.is_empty(), "a good patch is turned down: {:?}", told(&candidate));
}

/// Somebody opens a form while somebody else writes, and sends it. At the old machine it has another code.
#[tokio::test]
async fn an_undo_goes_past_a_form_that_was_opened_beside_a_write() {
    let day = Day::new("undo-form");
    asks_as(&day, 0, "budi", "/note", "x");
    asks_as(&day, 1, "ana", "/form", "");
    day.saved(0, Some((1, 2)));
    day.told(1, &form_told(), Some((0, 1)));
    asks_as(&day, 2, "ana", "/save", &format!("code={FORM}"));
    day.saved(2, None);
    let (until, old) = (day.whole().await, open(form).await);
    let mut twin = Twin::new("old", "old".into(), String::new(), old.addr, old.clock, 0).passing_on(false);
    let went = twin.catch_up(&day.tail, until).await;
    assert!(went.is_ok(), "{}", went.unwrap_err());
}

/// A page that tells how often it was opened. Somebody opens it while somebody else writes, and is answered later.
#[tokio::test]
async fn a_page_that_counts_its_visitors_counts_nobody_twice() {
    let visits: Rules = |shop, req| match req.target.as_str() {
        "/" => {
            shop.asked += 1;
            text(&format!("<p>opened <b>{}</b> times</p>", shop.asked))
        }
        _ => text("saved"),
    };
    let seen = |n: u64| text(&format!("<p>opened <b>{n}</b> times</p>"));
    let day = Day::new("visits");
    asks_as(&day, 0, "ana", "/", "");
    day.told(0, &seen(1), None);
    asks_as(&day, 1, "budi", "/note", "x");
    asks_as(&day, 2, "ana", "/", "");
    day.saved(1, Some((2, 3)));
    day.told(2, &seen(2), Some((0, 2)));
    asks_as(&day, 3, "ana", "/", "");
    day.told(3, &seen(3), None);
    let shop = open(visits).await;
    let witness = witness_of(&day, &shop).await;
    assert!(witness.changed.is_empty(), "the witness is not believed: {:?}", told(&witness));
}

/// The application comes up slowly behind a web server that says 502 until then, and the first request is a write.
#[tokio::test]
async fn a_patched_machine_that_starts_slowly_gets_its_first_write_when_it_is_up_and_only_once() {
    let slowly: Rules = |shop, req| {
        shop.asked += 1;
        match shop.asked {
            1..=3 => Response::own(502, "Bad Gateway", "nobody there yet"),
            _ => {
                shop.changes += u64::from(req.method == "POST");
                text("saved")
            }
        }
    };
    let day = Day::new("slowly");
    day.asks(0, "/note", "x", false);
    day.saved(0, None);
    let (until, shop) = (day.whole().await, open(slowly).await);
    let mut candidate = Twin::new("candidate", "c".into(), String::new(), shop.addr, shop.clock, 0);
    candidate.catch_up(&day.tail, until).await.unwrap();
    assert!(candidate.changed.is_empty(), "a good patch is turned down: {:?}", told(&candidate));
    assert_eq!(shop.shop.lock().unwrap().changes, 1);
}

/// A patch has the application start again. The web server before it goes on handing out the style sheet meanwhile, side by
/// side with a page that is asked for at the same moment, or right before a write. It says by itself what is not there, too.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_style_sheet_does_not_tell_that_the_application_is_up() {
    /// When the application began to start.
    static SINCE: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
    let starts: Rules = |shop, req| {
        let css = || Response { headers: vec![("Content-Type".into(), b"text/css".to_vec())], ..text("p {}") };
        if req.target == "/style.css" {
            return css();
        }
        if req.target == "/favicon.ico" {
            return Response::own(404, "Not Found", "no such file");
        }
        if SINCE.lock().unwrap().get_or_insert_with(Instant::now).elapsed() < Duration::from_secs(1) {
            return Response::own(502, "Bad Gateway", "nobody there yet");
        }
        shop.changes += u64::from(req.method == "POST");
        text(if req.method == "POST" { "saved" } else { "<p>hello</p>" })
    };
    let day = Day::new("sheet");
    let css = Response { headers: vec![("Content-Type".into(), b"text/css".to_vec())], ..text("p {}") };
    let hello = text("<p>hello</p>");
    let gone = Response::own(404, "Not Found", "no such file");
    let all = [("/", &hello), ("/style.css", &css), ("/favicon.ico", &gone), ("/", &hello), ("/favicon.ico", &gone)];
    for (no, (target, res)) in all.into_iter().enumerate() {
        day.asks(no as u64, target, "", false);
        day.told(no as u64, res, None);
    }
    day.asks(5, "/note", "x", false);
    day.saved(5, None);
    let until = day.whole().await;
    // From the first on, a page and the files are asked for together. From the fifth on, a file comes alone.
    for from in [0, 4] {
        *SINCE.lock().unwrap() = None;
        let shop = open(starts).await;
        let mut candidate = Twin::new("candidate", "c".into(), String::new(), shop.addr, shop.clock, from).at_once(4);
        candidate.catch_up(&day.tail, until).await.unwrap();
        assert!(candidate.changed.is_empty(), "from {from} a good patch is turned down: {:?}", told(&candidate));
        assert_eq!(shop.shop.lock().unwrap().changes, 1, "from {from}");
    }
}

/// A patch after which nobody answers behind the web server. Many ask in the same second, and not all are answered as fast.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_application_that_never_comes_up_is_waited_for_only_once() {
    let dead: Rules = |shop, _| {
        shop.asked += 1;
        std::thread::sleep(Duration::from_millis(shop.asked * 7 % 5));
        Response::own(502, "Bad Gateway", "nobody there")
    };
    let day = Day::new("dead");
    for no in 0..24 {
        asks_as(&day, no, &format!("v{no}"), "/", "");
        day.told(no, &text("<p>hello</p>"), None);
    }
    let (until, shop) = (day.whole().await, open(dead).await);
    let mut candidate = Twin::new("candidate", "c".into(), String::new(), shop.addr, shop.clock, 0).at_once(4);
    candidate.starts = Duration::from_secs(1);
    let began = Instant::now();
    candidate.catch_up(&day.tail, until).await.unwrap();
    assert!(began.elapsed() < Duration::from_millis(2500), "it was waited for again and again: {:?}", began.elapsed());
    assert_eq!(told(&candidate).len(), 24, "{:?}", told(&candidate));
}

// Going on for ever.

/// Somebody waits half a minute for a report. A flow wants to look into something with the gate shut, and everybody who
/// comes then would wait for that report as well.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nobody_waits_for_somebody_elses_long_request_because_a_flow_shuts_the_gate() {
    let dir = std::env::temp_dir().join(format!("uchron-review-{}-long", std::process::id()));
    let (shop, other) = (
        open_wide(plain).await,
        open(|shop, req| match req.method.as_str() {
            "GET" => page("0.9", &shop.account, shop.changes),
            _ => plain(shop, req),
        })
        .await,
    );
    let (gate, flow) = watched(&shop, &dir).await;
    for (method, target) in [("POST", "/note"), ("GET", "/")] {
        gate.pass(&request(method, target)).await;
    }
    let shown = Shown::from(0);
    let control = Twin::new("control", "c".into(), String::new(), other.addr, other.clock, 0).going_by(&shown);
    let window = flow.tail.lock().await.window.clone();
    let mut unpatched = Unpatched::new(control, None, window);
    flow.all_to(2, &mut unpatched, None).await.unwrap();
    let up = gate.upstream();
    let visit = |target: &'static str| {
        let gate = gate.clone();
        tokio::spawn(async move { gate.pass(&request("GET", target)).await })
    };
    let report = visit("/report");
    while gate.requests() < 3 {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    let looks = tokio::spawn(async move { drop(flow.trust(&up, &mut unpatched, None).await) });
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (came, waits) = (Instant::now(), visit("/"));
    let went = tokio::time::timeout(LAST_LOOK, waits).await;
    let _ = std::fs::remove_dir_all(&dir);
    looks.abort();
    report.abort();
    assert!(went.is_ok(), "somebody still waits after {:?}", came.elapsed());
}

/// Six hundred writes, and at each of them somebody's page was let in before it was answered and was still on its way
/// when the next one began.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn twins_that_can_stop_nowhere_have_not_caught_up() {
    let dir = std::env::temp_dir().join(format!("uchron-review-{}-nowhere", std::process::id()));
    let (shop, honest, patched) = (open(plain).await, open(plain).await, open(plain).await);
    let (gate, flow) = watched(&shop, &dir).await;
    let (n, saved) = (600, text("saved"));
    let ask = |no: u64| {
        let req = request(
            if no.is_multiple_of(2) { "POST" } else { "GET" },
            if no.is_multiple_of(2) { "/note" } else { "/" },
        );
        gate.journal().request(no, Some(AT), 0.0, no.is_multiple_of(2), &req, "shop").unwrap();
    };
    ask(0);
    for i in 0..n {
        let (write, read) = (2 * i, 2 * i + 1);
        ask(read);
        gate.journal().answer(write, Some(AT), 0.0, &saved, Some((read, read + 1)));
        ask(write + 2);
        let since = if i == 0 { 0 } else { write - 1 };
        gate.journal().answer(read, Some(AT), 0.0, &page("1.0", "", i + 1), Some((since, write + 3)));
    }
    let shown = Shown::from(0);
    let twin = |role: &'static str, at: &Open| {
        Twin::new(role, role.into(), String::new(), at.addr, at.clock, 0).at_once(4).going_by(&shown)
    };
    let window = flow.tail.lock().await.window.clone();
    let mut unpatched = Unpatched::new(twin("control", &honest), None, window);
    let mut candidate = twin("candidate", &patched);
    let went = flow.overtake(&mut unpatched, Some(&mut candidate));
    let went = tokio::time::timeout(Duration::from_secs(3), went).await;
    let (behind, _) = (flow.tail.lock().await.next - unpatched.last(), std::fs::remove_dir_all(&dir));
    let done = matches!(went, Ok(Ok(())));
    assert!(!done || behind < STRIDE, "they are taken to have caught up, {behind} requests behind, and the gate shuts");
}

/// A shop that serves everybody at once, and takes half a minute for a report.
async fn open_wide(rules: Rules) -> Open {
    let (inner, server) = (open(rules).await, TcpListener::bind("127.0.0.1:0").await.unwrap());
    let (addr, behind) = (server.local_addr().unwrap(), inner.addr);
    tokio::spawn(async move {
        while let Ok((s, _)) = server.accept().await {
            tokio::spawn(async move {
                let (rd, mut wr) = s.into_split();
                let mut rd = Reader::new(rd);
                let Ok(Some(head)) = rd.request_head().await else { return };
                let Ok(req) = rd.request_body(head, 1 << 20).await else { return };
                if req.target == "/report" {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
                let answer = gate::forward(behind, &req, 1 << 20).await.unwrap();
                let _ = wr.write_all(&answer.encode(false, true)).await;
            });
        }
    });
    Open { addr, ..inner }
}

// A number that comes late, beside others that never do.

/// The front page: two icons with their numbers, and the news, which are written behind the scenes.
/// With `IN_ALL` they stand there twice, and one of the numbers is always the other one's next.
fn front<const IN_ALL: bool>(flipped: bool, stars: u64, cart: u64, news: u64) -> Response {
    let (a, b) = (format!("<i class=star>* {stars}</i>"), format!("<i class=box># {cart}</i>"));
    let icons = if flipped { format!("{b}{a}") } else { format!("{a}{b}") };
    let all = if IN_ALL { format!("<li>{} in all</li>", news + 1) } else { String::new() };
    text(&format!("<h1>shop 1.0</h1><p>{icons}</p><ul><li>{news} new</li>{all}</ul>"))
}

/// Which time it is that the front page is asked for since the last write.
fn time(shop: &mut Shop, req: &Request) -> Option<u64> {
    if req.method != "GET" {
        (shop.changes, shop.asked) = (shop.changes + 1, 0);
        return None;
    }
    shop.asked += 1;
    Some(shop.asked)
}

/// The stars there are. One less than what the news were, when only those stand there, and else as many as came late.
const fn stars(in_all: bool) -> u64 {
    if in_all { 4 } else { 2 }
}

/// What is in the cart, which nobody touches.
const fn cart(in_all: bool) -> u64 {
    if in_all { 7 } else { 3 }
}

/// A patch after which the cart is empty in the first `N` answers after a write.
fn forgets_the_cart<const N: u64, const IN_ALL: bool>(shop: &mut Shop, req: &Request) -> Response {
    let shows = |n| front::<IN_ALL>(false, stars(IN_ALL), if n <= N { 0 } else { cart(IN_ALL) }, 3);
    time(shop, req).map_or(text("saved"), shows)
}

/// The witness that is heard once more has its icons the other way round for a while, and its news come late.
fn late<const IN_ALL: bool>(shop: &mut Shop, req: &Request) -> Response {
    let shows = |flipped, news| front::<IN_ALL>(flipped, stars(IN_ALL), cart(IN_ALL), news);
    match time(shop, req) {
        Some(1) => shows(false, 2),
        Some(2) => shows(true, 2),
        Some(3) => shows(true, 3),
        Some(_) => shows(false, 3),
        None => text("saved"),
    }
}

/// Whether a patch may go in after which the cart is empty for a moment.
async fn excused<const IN_ALL: bool>(name: &str, bad: Rules) -> bool {
    let day = Day::new(name);
    day.asks(0, "/note", "x", false);
    day.saved(0, None);
    day.asks(1, "/", "", false);
    day.told(1, &front::<IN_ALL>(false, stars(IN_ALL), cart(IN_ALL), 3), None);
    let (until, ask) = (day.whole().await, ask("none"));
    let [mine, patched, other] =
        [open(forgets_the_cart::<0, IN_ALL>).await, open(bad).await, open(late::<IN_ALL>).await];
    let window = day.tail.lock().await.window.clone();
    let mut unpatched = Unpatched::new(day.twin("control", &mine), None, window);
    let mut candidate = day.twin("candidate", &patched).expecting(&ask.accept);
    tokio::try_join!(unpatched.catch_up(&day.tail, until), candidate.catch_up(&day.tail, until)).unwrap();
    unpatched.teach(&mut candidate);
    unpatched.know_itself(false).await;
    unpatched.know(&ask, &mut candidate).await;
    assert!(!verdict(&ask, &unpatched, &candidate).against.is_empty(), "{name}");
    let doubt = unpatched.doubt(&ask, &mut candidate, &AT_LAST).await.unwrap().expect("one more is heard");
    let mut second = unpatched.listening(&ask, &candidate, &doubt, day.twin("second", &other));
    second.catch_up(&day.tail, doubt.until).await.unwrap();
    let heard = second.heard();
    unpatched.agree(&ask, &mut candidate, &doubt.told, &heard);
    unpatched.doubt(&ask, &mut candidate, &AT_LAST).await.unwrap();
    verdict(&ask, &unpatched, &candidate).against.is_empty()
}

/// Two became three in two places there, or no single number explains what changed. The cart is not what was late.
#[tokio::test]
async fn a_patch_that_forgets_the_cart_for_a_moment_is_not_excused_by_news_that_come_late() {
    let one: [Rules; 3] = [forgets_the_cart::<1, false>, forgets_the_cart::<4, false>, forgets_the_cart::<8, false>];
    for (i, bad) in one.into_iter().enumerate() {
        assert!(!excused::<false>(&format!("forgets-{i}"), bad).await, "{i}: it may go in");
    }
    let two: [Rules; 3] = [forgets_the_cart::<1, true>, forgets_the_cart::<4, true>, forgets_the_cart::<8, true>];
    for (i, bad) in two.into_iter().enumerate() {
        assert!(!excused::<true>(&format!("forgets-two-{i}"), bad).await, "{i}, two numbers: it may go in");
    }
}

// Rows that are known by a number, a date, or by what stands behind theirs.

/// The number of each row, as people write lists: behind the row's own number or date, in front of its name, or in a card
/// whose name stands in a box of its own or only in a picture or a link.
const ROWS: [fn(usize, u64) -> String; 11] = [
    |i, n| format!("<li>#{}: {n} items</li>", [1042, 1049][i]),
    |i, n| format!("<tr><td>{n}</td><td>{}</td></tr>", ["ana", "bob"][i]),
    |i, n| format!("<li>2026-12-{} {n} items</li>", [11, 12][i]),
    |i, n| format!("<li><b>{n}</b><br>{}</li>", ["ana", "bob"][i]),
    |i, n| format!("<li><b>{n}</b> items for <a>#{}</a></li>", [1042, 1049][i]),
    |i, n| format!("<tr><td>{n}</td><td>items</td><td>{}</td></tr>", [1042, 1049][i]),
    |i, n| format!("<div>{n} items</div><div>{}</div>", ["ana", "bob"][i]),
    |i, n| format!("<dt>{n} items</dt><dd>{}</dd>", ["ana", "bob"][i]),
    |i, n| format!("<li><p>{n} items</p><p>#{}</p></li>", [1042, 1049][i]),
    |i, n| format!("<li><img src=\"/u/{}.png\"> {n} items</li>", ["ana", "bob"][i]),
    |i, n| format!("<li>{n} items <a href=\"/u/{}\">more</a></li>", [1042, 1049][i]),
];

/// Two rows, and a number below them.
fn listed<const KIND: usize>(flipped: bool, first: u64, below: u64) -> Response {
    let (a, b) = (ROWS[KIND](0, first), ROWS[KIND](1, 3));
    let rows = if flipped { format!("{b}{a}") } else { format!("{a}{b}") };
    text(&format!("<h1>shop 1.0</h1><p>who has what</p><ul>{rows}</ul><p>in the cart now: {below} items</p>"))
}

/// A patch after which the first row has nothing in the first `N` answers after a write.
fn forgets_the_row<const KIND: usize, const N: u64>(shop: &mut Shop, req: &Request) -> Response {
    time(shop, req).map_or(text("saved"), |n| listed::<KIND>(false, if n <= N { 0 } else { 2 }, 3))
}

/// The number below comes late, and then the rows stand the other way round for a while.
fn late_below<const KIND: usize>(shop: &mut Shop, req: &Request) -> Response {
    time(shop, req).map_or(text("saved"), |n| listed::<KIND>(n == 3, 2, if n == 1 { 2 } else { 3 }))
}

/// The number below is another one every time, from `FROM` on, and now and then the rows stand the other way round. A patch
/// after which the first one always has nothing leaves them as they are.
fn drawn_below<const KIND: usize, const FIRST: u64, const FROM: u64>(shop: &mut Shop, req: &Request) -> Response {
    let Some(n) = time(shop, req) else { return text("saved") };
    let (flipped, below) = [(false, 2), (true, 3), (true, 1), (false, 4)][(n % 4) as usize];
    listed::<KIND>(flipped && FIRST > 0, FIRST, FROM + below)
}

/// What speaks against a patch of a shop, when nothing else was asked for than its front page.
async fn against(name: &str, told: Response, [right, bad, other]: [Rules; 3]) -> Vec<String> {
    let day = Day::new(name);
    day.asks(0, "/note", "x", false);
    day.saved(0, None);
    day.asks(1, "/", "", false);
    day.told(1, &told, None);
    let (until, ask) = (day.whole().await, ask("none"));
    let [mine, patched, other] = [open(right).await, open(bad).await, open(other).await];
    // No two of them draw the same.
    [&mine, &patched, &other].iter().zip(1..).for_each(|(shop, n)| shop.shop.lock().unwrap().kept_at = 1000 * n);
    let window = day.tail.lock().await.window.clone();
    let mut unpatched = Unpatched::new(day.twin("control", &mine), None, window);
    let mut candidate = day.twin("candidate", &patched).expecting(&ask.accept);
    tokio::try_join!(unpatched.catch_up(&day.tail, until), candidate.catch_up(&day.tail, until)).unwrap();
    unpatched.teach(&mut candidate);
    unpatched.know_itself(false).await;
    unpatched.know(&ask, &mut candidate).await;
    if let Some(doubt) = unpatched.doubt(&ask, &mut candidate, &AT_LAST).await.unwrap() {
        let mut second = unpatched.listening(&ask, &candidate, &doubt, day.twin("second", &other));
        second.catch_up(&day.tail, doubt.until).await.unwrap();
        let heard = second.heard();
        unpatched.agree(&ask, &mut candidate, &doubt.told, &heard);
        unpatched.doubt(&ask, &mut candidate, &AT_LAST).await.unwrap();
    }
    verdict(&ask, &unpatched, &candidate).against
}

/// The rules of each of these shops for every kind of row.
macro_rules! each {
    ($rules:ident $(, $n:literal)*) => {
        each!(Rules: $rules $(, $n)*)
    };
    ($all:ty: $rules:ident $(, $n:literal)*) => {
        [
            $rules::<0 $(, $n)*> as $all,
            $rules::<1 $(, $n)*>,
            $rules::<2 $(, $n)*>,
            $rules::<3 $(, $n)*>,
            $rules::<4 $(, $n)*>,
            $rules::<5 $(, $n)*>,
            $rules::<6 $(, $n)*>,
            $rules::<7 $(, $n)*>,
            $rules::<8 $(, $n)*>,
            $rules::<9 $(, $n)*>,
            $rules::<10 $(, $n)*>,
        ]
    };
}
const LISTED: [fn(bool, u64, u64) -> Response; ROWS.len()] = each!(fn(bool, u64, u64) -> Response: listed);

/// Which kinds of rows such a patch gets through with.
async fn gets_through(
    name: &str,
    right: [Rules; ROWS.len()],
    bad: [Rules; ROWS.len()],
    other: [Rules; ROWS.len()],
    below: u64,
) -> Vec<String> {
    let one = async |kind: usize| {
        let all = [right[kind], bad[kind], other[kind]];
        let said = against(&format!("rows-{name}-{kind}"), LISTED[kind](false, 2, below), all).await;
        said.is_empty().then(|| ROWS[kind](0, 2))
    };
    join_all((0..ROWS.len()).map(one)).await.into_iter().flatten().collect()
}

/// Where two rows change places, no number of theirs is late for that.
#[tokio::test]
async fn a_patch_that_gets_a_numbered_row_wrong_for_a_moment_is_not_excused() {
    let (right, late) = (each!(forgets_the_row, 0), each!(late_below));
    for (n, bad) in [(1, each!(forgets_the_row, 1)), (4, each!(forgets_the_row, 4)), (8, each!(forgets_the_row, 8))] {
        let let_in = gets_through(&format!("moment-{n}"), right, bad, late, 3).await;
        assert!(let_in.is_empty(), "wrong in the first {n}: {let_in:#?}");
    }
}

/// And none is another one every time.
#[tokio::test]
async fn a_patch_that_gets_a_numbered_row_wrong_for_good_is_not_excused() {
    let right = each!(drawn_below, 2, 0);
    let let_in = gets_through("ever", right, each!(drawn_below, 0, 0), right, 4).await;
    assert!(let_in.is_empty(), "{let_in:#?}");
    let right = each!(drawn_below, 2, 10);
    let good = gets_through("good", right, right, right, 14).await;
    assert_eq!(good.len(), ROWS.len(), "only these go in with a good patch: {good:#?}");
}

/// Cards in another order every time, each with a number that is drawn anew.
fn seen(shop: &mut Shop, req: &Request) -> Response {
    let Some(n) = time(shop, req) else { return text("saved") };
    text(&cards(n as usize + shop.kept_at as usize))
}

fn cards(turn: usize) -> String {
    let mut names = ["ana", "bob", "eve", "tom", "kim", "joe"];
    let mut dice = (turn as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let mut drawn = |sides: usize| {
        dice = (dice ^ dice >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        ((dice >> 33) % sides as u64) as usize
    };
    (1..names.len()).for_each(|i| names.swap(i, drawn(i + 1)));
    let cards = names.map(|name| format!("<div><h3>{name}</h3><p>seen {} times</p></div>", 1 + drawn(90)));
    format!("<h1>shop 1.0</h1><p>who</p>{}<p>bye now</p>", cards.concat())
}

/// Of many numbers with one name nobody can say which is which, but that they are others every time.
#[tokio::test]
async fn a_good_patch_gets_in_where_many_rows_tell_a_number_anew() {
    let one = async |turn: usize| (turn, against(&format!("cards-{turn}"), text(&cards(turn * 100)), [seen; 3]).await);
    let said = join_all((1..=12).map(one)).await;
    let refused: Vec<_> = said.into_iter().filter(|(_, said)| !said.is_empty()).collect();
    assert!(refused.is_empty(), "{refused:#?}");
}
