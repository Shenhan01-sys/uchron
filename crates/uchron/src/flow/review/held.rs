//! Repairs that could be taken out without a test noticing, each with a story that needs it.

use super::*;

fn closes(shop: &mut Shop, req: &Request) -> Response {
    match req.target.as_str() {
        "/steal" => Response::own(403, "Forbidden", "no"),
        "/blocked" => Response::own(200, "OK", &format!("<p>blocked: <b>{}</b></p>", shop.blocked)),
        _ => plain(shop, req),
    }
}

fn lists(shop: &mut Shop, req: &Request) -> Response {
    match req.target.as_str() {
        "/steal" => plain(shop, req),
        _ => closes(shop, req),
    }
}

/// What uchron has against a patch when every shop had Bob's account from before.
async fn against_from_before(day: &Day, ask: &PatchAsk, rules: [Rules; 3]) -> (Vec<String>, [Open; 3]) {
    let shops = [open(rules[0]).await, open(rules[1]).await, open(rules[2]).await];
    shops.iter().for_each(|s| s.shop.lock().unwrap().account = BOB.into());
    let until = day.whole().await;
    let window = day.tail.lock().await.window.clone();
    let without = day.twin("without", &shops[1]).sparing(ask.spared());
    let mut unpatched = Unpatched::new(day.twin("control", &shops[0]), Some(without), window);
    let mut candidate = day.twin("candidate", &shops[2]).expecting(&ask.accept);
    tokio::try_join!(unpatched.catch_up(&day.tail, until), candidate.catch_up(&day.tail, until)).unwrap();
    unpatched.teach(&mut candidate);
    unpatched.know_itself(false).await;
    assert!(unpatched.control.changed.is_empty(), "{:?}", told(&unpatched.control));
    unpatched.know(ask, &mut candidate).await;
    (verdict(ask, &unpatched, &candidate).against, shops)
}

/// The owner blocks the intruder's account and looks at the list. Bob's account was there before anybody wrote it down,
/// and the twin that is spared the attack never saw who wrote Eve's.
#[tokio::test]
async fn an_intruders_account_means_the_same_to_the_twin_that_never_saw_the_intruder() {
    let day = Day::new("held-blocked");
    day.asks(0, "/steal", &format!("account={EVE}"), true);
    day.saved(0, None);
    day.asks(1, "/", "", false);
    day.told(1, &page("1.0", EVE, 0), None);
    day.asks(2, "/block", &format!("account={EVE}"), false);
    day.saved(2, None);
    day.asks(3, "/blocked", "", false);
    day.told(3, &Response::own(200, "OK", &format!("<p>blocked: <b>{EVE}</b></p>")), None);
    let (against, shops) = against_from_before(&day, &ask("none"), [lists, lists, closes]).await;
    let blocked = [1, 2].map(|i| shops[i].shop.lock().unwrap().blocked.clone());
    assert_eq!(blocked, [EVE, EVE], "the twin without the attack, and the patched one");
    assert_eq!(against, Vec::<String>::new(), "the patch is right");
}

/// The page tells codes that the server draws and accounts that somebody writes behind the same words.
#[tokio::test]
async fn a_patch_that_only_pretends_is_refused_where_the_server_draws_codes_as_well() {
    fn draws(shop: &mut Shop, req: &Request, by: &str, version: &str) -> Response {
        match req.target.as_str() {
            "/draw" => {
                shop.account = format!("{by}000000000000000001");
                Response::own(200, "OK", "saved")
            }
            "/" => page(version, &shop.account, 0),
            _ => plain(shop, req),
        }
    }
    let day = Day::new("held-drawn");
    day.asks(0, "/draw", "x", false);
    day.saved(0, None);
    day.asks(1, "/", "", false);
    day.told(1, &page("1.0", "orig000000000000000001", 0), None);
    day.asks(2, "/steal", &format!("account={EVE}"), true);
    day.saved(2, None);
    day.asks(3, "/", "", false);
    day.told(3, &page("1.0", EVE, 0), None);
    let pretends: Rules = |shop, req| match (req.target.as_str(), draws(shop, req, "newp", "1.1")) {
        ("/steal", _) => Response::own(403, "Forbidden", "no"),
        (_, answer) => answer,
    };
    let rules: [Rules; 3] = [|s, r| draws(s, r, "witn", "1.0"), |s, r| draws(s, r, "spar", "1.0"), pretends];
    let (against, shops) = against_from_before(&day, &ask("change:1.0=>1.1"), rules).await;
    assert_eq!(shops[2].shop.lock().unwrap().account, EVE, "the hole is open");
    assert!(!against.is_empty(), "and the patch may go in");
}

/// A key has signs that a form writes as `%2B`, and a program sends as they are.
#[tokio::test]
async fn a_key_that_came_in_a_form_is_known_again_where_a_program_sends_it() {
    const HIS: &str = "AAAAB3NzaC1+yc2EAAAADAQABx";
    const OURS: &str = "AAAAC3NzaC1+lZDI1NTE5AAAAy";
    fn keys(shop: &mut Shop, req: &Request) -> Response {
        let mut req = req.clone();
        req.body = String::from_utf8_lossy(&req.body).replace("%2B", "+").into_bytes();
        plain(shop, &req)
    }
    let day = Day::new("held-key");
    day.asks(0, "/steal", &format!("account={}", HIS.replace('+', "%2B")), true);
    day.saved(0, None);
    day.asks(1, "/", "", false);
    day.told(1, &page("1.0", HIS, 0), None);
    day.asks(2, "/block", &format!("account={HIS}"), false);
    day.saved(2, None);
    let closes: Rules = |shop, req| match req.target.as_str() {
        "/steal" => Response::own(403, "Forbidden", "no"),
        _ => keys(shop, req),
    };
    let shop = open(closes).await;
    shop.shop.lock().unwrap().account = OURS.into();
    let honest = open(keys).await;
    honest.shop.lock().unwrap().account = OURS.into();
    let until = day.whole().await;
    let mut witness = day.twin("control", &honest).strict();
    witness.catch_up(&day.tail, until).await.unwrap();
    let mut candidate = day.twin("candidate", &shop);
    candidate.catch_up(&day.tail, until).await.unwrap();
    assert_eq!(shop.shop.lock().unwrap().blocked, HIS, "our own key is blocked");
}

/// Somebody placed an order before the swap, and looks at it afterwards while somebody else writes. So the page that tells
/// the patched machine's code teaches nothing, and only the gate knows which order that is.
#[tokio::test]
async fn an_order_from_before_a_swap_is_still_known_when_that_is_undone() {
    let (first, now) = ("old00000000000000000", "new00000000000000000");
    let old = open(|shop, req| match req.target.as_str() {
        "/note" => Response::own(200, "OK", "saved"),
        _ => orders(shop, req, "old"),
    })
    .await;
    old.shop.lock().unwrap().orders.push(first.into());
    let machine = |name: &str, tokens: Tokens| {
        let clock = crate::clock::Clock::new(SocketAddr::new(old.addr.ip(), old.clock), 1);
        let up = Upstream::new(name.into(), String::new(), old.addr, clock);
        *up.tokens.lock().unwrap() = tokens;
        up
    };
    let patched = machine("new", Tokens::from([(first.into(), now.into())]));
    let day = Day::new("held-swap");
    let found = Response::own(200, "OK", &format!("newest order: <b>{now}</b>"));
    day.asks(0, "/note", "x", false);
    day.asks(1, "/newest", "", false);
    day.told(1, &found, Some((0, 2)));
    day.saved(0, Some((1, 2)));
    day.asks(2, "/cancel", &format!("order={now}"), false);
    day.told(2, &Response::own(200, "OK", "cancelled"), None);
    let until = day.whole().await;
    let mut twin = Twin::new("old", "old".into(), String::new(), old.addr, old.clock, 0)
        .knowing(&names_for_undo(&machine("old", Tokens::new()), &patched))
        .passing_on(false);
    twin.catch_up(&day.tail, until).await.unwrap();
    assert_eq!(old.shop.lock().unwrap().cancelled, first, "missed {:?}", twin.missed);
}

/// Whoever signs in beside somebody else's write is still signed in at the old machine.
#[tokio::test]
async fn whoever_was_let_in_beside_a_write_is_known_when_a_swap_is_undone() {
    const OLD: &str = "sid=oldsession00000000001";
    let door: Rules = |shop, req| {
        let known = req.headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("cookie") && v == OLD.as_bytes());
        match req.target.as_str() {
            "/account" if !known => Response::own(403, "Forbidden", "who are you"),
            "/hello" => {
                let mut res = Response::own(200, "OK", "hello");
                res.headers.push(("Set-Cookie".into(), OLD.into()));
                res
            }
            _ => plain(shop, req),
        }
    };
    let new = OLD.replace("old", "new");
    let day = Day::new("held-door");
    day.asks(0, "/note", "x", false);
    day.asks(1, "/hello", "", false);
    let mut hello = Response::own(200, "OK", "hello");
    hello.headers.push(("Set-Cookie".into(), new.clone().into()));
    day.told(1, &hello, Some((0, 2)));
    day.saved(0, Some((1, 2)));
    let headers = vec![("Host".into(), b"shop".to_vec()), ("Cookie".into(), new.into())];
    let body = format!("account={BOB}").into_bytes();
    let req = Request { method: "POST".into(), target: "/account".into(), version: 1, headers, body, framed: true };
    day.journal.request(2, Some(AT + 0.002), 0.0, true, &req, "shop").unwrap();
    day.saved(2, None);
    let old = open(door).await;
    let twin = undone(&day, &old, 0).await;
    assert_eq!(old.shop.lock().unwrap().account, BOB, "missed {:?}", twin.missed);
}

/// The page as it should be, but the web server says that something went wrong.
#[tokio::test]
async fn a_patched_page_that_only_says_500_is_a_difference_where_it_stood_in_no_place_alone() {
    let fails: Rules = |shop, req| match req.method.as_str() {
        "GET" => Response { status: 500, ..counting(shop, req) },
        _ => counting(shop, req),
    };
    assert!(notices("held-status", fails).await, "no program takes that page, and nobody hears of it");
}

/// Each machine draws a ticket for whoever reads, half before somebody else's write and half behind it. The ticket is
/// used a moment later.
#[tokio::test]
async fn a_ticket_from_a_page_that_stood_in_no_place_alone_is_good_at_the_patched_machine() {
    fn tickets(shop: &mut Shop, req: &Request, by: &str) -> Response {
        let ticket = format!("{by}ticket00000000001");
        match (req.target.as_str(), req.body == format!("ticket={ticket}").into_bytes()) {
            ("/", _) => with_ticket(shop.changes, shop.changes, &ticket),
            ("/use", true) => Response::own(200, "OK", "saved"),
            ("/use", false) => Response::own(403, "Forbidden", "no such ticket"),
            _ => plain(shop, req),
        }
    }
    fn with_ticket(first: u64, then: u64, ticket: &str) -> Response {
        let text = format!("<p>so far: <b>{first}</b></p><p>ticket: <b>{ticket}</b></p><p>changes: <b>{then}</b></p>");
        Response::own(200, "OK", &text)
    }
    let day = Day::new("held-ticket");
    day.asks(0, "/account", &format!("account={ANA}"), false);
    day.saved(0, None);
    day.asks(1, "/note", "x", false);
    day.asks(2, "/", "", false);
    day.told(2, &with_ticket(1, 2, "origticket00000000001"), Some((1, 2)));
    day.saved(1, Some((2, 3)));
    day.asks(3, "/use", "ticket=origticket00000000001", false);
    day.saved(3, None);
    let until = day.whole().await;
    let honest = open(|s, r| tickets(s, r, "witn")).await;
    let patched = open(|s, r| tickets(s, r, "newp")).await;
    let mut witness = day.twin("control", &honest).strict();
    witness.catch_up(&day.tail, until).await.unwrap();
    assert!(witness.changed.is_empty(), "{:?}", told(&witness));
    let mut candidate = day.twin("candidate", &patched);
    candidate.catch_up(&day.tail, until).await.unwrap();
    assert!(candidate.changed.is_empty(), "a good patch is turned down: {:?}", told(&candidate));
}

/// A page that is ready a moment after a write, and asked for too early in both of its places. It is given time there.
#[tokio::test]
async fn a_patched_page_that_is_ready_a_moment_later_is_no_difference_where_it_stood_in_no_place_alone() {
    let late: Rules = |shop, req| match req.method.as_str() {
        "GET" => {
            shop.asked += 1;
            let changes = shop.changes.saturating_sub(u64::from(shop.asked == 1));
            counts(&shop.account, changes, changes)
        }
        _ => plain(shop, req),
    };
    assert!(!notices("held-late", late).await, "a good patch is turned down");
}

/// The old machine writes a note and gives no answer. Whoever undoes a swap hears of it, once, and in the right words.
#[tokio::test]
async fn whoever_undoes_a_swap_hears_of_a_write_that_the_old_machine_did_not_answer() {
    for anyway in [false, true] {
        let day = Day::new("held-unanswered");
        day.asks(0, "/note", "x", false);
        day.saved(0, None);
        let (until, old) = (day.whole().await, open(plain).await);
        old.shop.lock().unwrap().cuts = 1;
        let mut twin = Twin::new("old", "old".into(), String::new(), old.addr, old.clock, 0).passing_on(anyway);
        let went = twin.catch_up(&day.tail, until).await.map_err(|e| e.to_string());
        assert_eq!((&twin.otherwise[..], &twin.missed[..]), (&[0][..], &[][..]), "{went:?}");
        match anyway {
            true => assert_eq!(went, Ok(())),
            false => assert!(went.unwrap_err().contains("did not say whether it took request 0")),
        }
    }
}

/// The same behind a web server, which says 502 for an application that wrote the note and fell over.
#[tokio::test]
async fn an_undo_that_goes_on_after_a_bad_gateway_does_nothing_twice() {
    let falls: Rules = |shop, req| match plain(shop, req) {
        _ if shop.changes == 1 => Response::own(502, "Bad Gateway", "it did not answer"),
        answer => answer,
    };
    let day = Day::new("held-gateway");
    day.asks(0, "/note", "x", false);
    day.saved(0, None);
    let (until, old) = (day.whole().await, open(falls).await);
    let mut from = 0;
    for _ in 0..2 {
        let mut twin = Twin::new("old", "old".into(), String::new(), old.addr, old.clock, from).passing_on(false);
        let _ = twin.catch_up(&day.tail, until).await;
        from = twin.next;
    }
    assert_eq!(old.shop.lock().unwrap().changes, 1, "the visitor wrote one note");
}

/// Uchron was killed while a write was inside, so nobody knows who was let in beside it. The reads that come next were.
#[tokio::test]
async fn a_replay_does_not_stop_behind_a_write_of_a_gate_that_was_killed_when_a_read_goes_across() {
    let day = Day::new("held-killed");
    day.asks(0, "/note", "x", false);
    day.saved(0, None);
    day.asks(1, "/", "", false);
    day.told(1, &page("1.0", "", 1), Some((0, 2)));
    day.asks(2, "/note", "x", false);
    day.saved(2, Some((3, 3)));
    assert_eq!(day.whole().await, 3);
    assert_eq!(day.tail.lock().await.cut(0, 1), 2, "somebody may have read before the first write");
}

/// Half of a page was made before somebody else's order and half behind it: it tells the old order, and the new count.
/// Whoever cancels the old one does not mean the new one of the witness.
#[tokio::test]
async fn an_old_order_on_half_a_page_is_not_taken_for_the_new_one_of_a_twin() {
    fn newest(order: &str, count: usize) -> Response {
        Response::own(200, "OK", &format!("newest order: <b>{order}</b> of <i>{count}</i>"))
    }
    fn counted(shop: &mut Shop, req: &Request, by: &str) -> Response {
        let answer = orders(shop, req, by);
        match req.target.as_str() {
            "/order" => Response::own(200, "OK", "saved"),
            "/newest" => newest(shop.orders.last().unwrap(), shop.orders.len()),
            _ => answer,
        }
    }
    let first = "now00000000000000000";
    let day = Day::new("held-half");
    day.asks(0, "/order", "x", false);
    day.asks(1, "/newest", "", false);
    day.told(1, &newest(first, 2), Some((0, 1)));
    day.saved(0, Some((1, 2)));
    day.asks(2, "/cancel", &format!("order={first}"), false);
    day.told(2, &Response::own(200, "OK", "cancelled"), None);
    let honest = open(|s, r| counted(s, r, "wit")).await;
    let patched = open(|s, r| counted(s, r, "new")).await;
    [&honest, &patched].iter().for_each(|s| s.shop.lock().unwrap().orders.push(first.into()));
    let until = day.whole().await;
    let mut witness = day.twin("control", &honest).strict();
    witness.catch_up(&day.tail, until).await.unwrap();
    let mut candidate = day.twin("candidate", &patched);
    candidate.catch_up(&day.tail, until).await.unwrap();
    let cancelled = [&honest, &patched].map(|s| s.shop.lock().unwrap().cancelled.clone());
    assert_eq!(cancelled, [first, first], "the witness, and the patched one");
}
