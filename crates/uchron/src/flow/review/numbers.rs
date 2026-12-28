//! Numbers that move up. Where an attack added a row, everybody who came after it was told a number that is one too high
//! for the history without it. What they do by that number later reaches somebody else's row, in the patched twin and in
//! the one that was spared the attack alike.

use super::*;

/// A shop whose orders have the numbers 1, 2, 3, as a table gives them. An order is where its parcel goes.
fn numbered(shop: &mut Shop, req: &Request) -> Response {
    let to = String::from_utf8_lossy(&req.body).trim_start_matches("to=").to_string();
    if req.target == "/order" {
        shop.orders.push(to);
        return taken(shop.orders.len());
    }
    let n = req.target.trim_start_matches("/order/").parse().unwrap_or(usize::MAX);
    match shop.orders.get_mut(n.wrapping_sub(1)) {
        Some(order) => {
            *order = to;
            Response::own(200, "OK", "changed")
        }
        None => Response::own(404, "Not Found", "no such order"),
    }
}

fn taken(n: usize) -> Response {
    let mut res = Response::own(302, "Found", &format!("your order: <b>{n}</b>"));
    res.headers.push(("Location".into(), format!("/order/{n}").into_bytes()));
    res
}

/// What uchron says of a good patch, and what is in the patched machine at the end. One order was there before.
async fn after(name: &str, visits: &[(&str, &str, bool)]) -> (Judged, Vec<String>) {
    let day = Day::new(name);
    let mut then = Shop { orders: vec!["the first".into()], ..Shop::default() };
    for (no, (target, body, guest)) in visits.iter().enumerate() {
        day.asks(no as u64, target, body, *guest);
        let mut req = request("POST", target);
        req.body = body.as_bytes().to_vec();
        day.told(no as u64, &numbered(&mut then, &req), None);
    }
    let closes: Rules = |shop, req| match req.headers.iter().any(|(k, _)| k == "x-guest") {
        true => Response::own(403, "Forbidden", "no"),
        false => numbered(shop, req),
    };
    let shops = [open(numbered).await, open(numbered).await, open(closes).await];
    shops.iter().for_each(|s| s.shop.lock().unwrap().orders.push("the first".into()));
    let (until, ask) = (day.whole().await, ask("none"));
    let window = day.tail.lock().await.window.clone();
    let without = day.twin("without", &shops[1]).sparing(ask.spared());
    let mut unpatched = Unpatched::new(day.twin("control", &shops[0]), Some(without), window);
    let mut candidate = day.twin("candidate", &shops[2]);
    tokio::try_join!(unpatched.catch_up(&day.tail, until), candidate.catch_up(&day.tail, until)).unwrap();
    unpatched.teach(&mut candidate);
    unpatched.know_itself(false).await;
    assert!(unpatched.control.changed.is_empty(), "{:?}", told(&unpatched.control));
    unpatched.know(&ask, &mut candidate).await;
    let holds = shops[2].shop.lock().unwrap().orders.clone();
    (verdict(&ask, &unpatched, &candidate), holds)
}

/// The intruder orders, Ana orders and is told 3, and she sends it elsewhere. In the patched machine hers is 2, and there
/// is no 3: that is heard.
#[tokio::test]
async fn an_order_that_is_not_there_without_the_attack_is_missed_aloud() {
    let visits = [("/order", "to=Eve", true), ("/order", "to=Ana", false), ("/order/3", "to=Ana's work", false)];
    let (judged, holds) = after("numbers-missing", &visits).await;
    assert_eq!(holds, ["the first", "Ana"], "what she wrote is lost");
    assert!(!judged.against.is_empty(), "and nobody hears of it");
}

/// The same with somebody behind her: now there is a 3, and it is Budi's.
#[tokio::test]
async fn an_order_that_is_somebody_elses_without_the_attack_is_not_changed_in_silence() {
    let visits = [
        ("/order", "to=Eve", true),
        ("/order", "to=Ana", false),
        ("/order", "to=Budi", false),
        ("/order/3", "to=Ana's work", false),
    ];
    let (judged, holds) = after("numbers-moved", &visits).await;
    let right = holds == ["the first", "Ana's work", "Budi"];
    let said = (&judged.against, &judged.undone, &judged.shows, judged.unexpected.len());
    assert!(right || !judged.against.is_empty(), "the patched machine holds {holds:?}, and uchron says {said:?}");
}

/// Nobody did anything by their number yet. Ana has it in her mail, and will after the swap.
#[tokio::test]
async fn a_number_that_a_visitor_was_given_for_their_own_and_is_another_now_is_told() {
    let visits = [("/order", "to=Eve", true), ("/order", "to=Ana", false)];
    let (judged, holds) = after("numbers-given", &visits).await;
    assert_eq!(holds, ["the first", "Ana"]);
    assert!(!judged.against.is_empty(), "she was told 3, it is 2 now, and uchron says {:?}", judged.undone);
}

/// Numbers in the answer to a write that only count: how much is in the cart, and what it costs. The intruder had put
/// something into it. A rule about numbers that move must not stop a patch for these.
#[tokio::test]
async fn a_number_that_only_counts_is_no_reason_against_a_patch() {
    let cart: Rules = |shop, req| match req.target.as_str() {
        "/cart/add" => {
            shop.changes += 1;
            in_the_cart(shop.changes)
        }
        _ => Response::own(404, "Not Found", "no"),
    };
    let day = Day::new("numbers-cart");
    for (no, guest) in [false, true, false, false].into_iter().enumerate() {
        day.asks(no as u64, "/cart/add", "thing=3", guest);
        day.told(no as u64, &in_the_cart(no as u64 + 1), None);
    }
    let closes: Rules = |shop, req| match req.target.as_str() {
        "/cart/add" if !req.headers.iter().any(|(k, _)| k == "x-guest") => {
            shop.changes += 1;
            in_the_cart(shop.changes)
        }
        _ => Response::own(403, "Forbidden", "no"),
    };
    let shops = [open(cart).await, open(cart).await, open(closes).await];
    let (until, ask) = (day.whole().await, ask("none"));
    let window = day.tail.lock().await.window.clone();
    let without = day.twin("without", &shops[1]).sparing(ask.spared());
    let mut unpatched = Unpatched::new(day.twin("control", &shops[0]), Some(without), window);
    let mut candidate = day.twin("candidate", &shops[2]);
    tokio::try_join!(unpatched.catch_up(&day.tail, until), candidate.catch_up(&day.tail, until)).unwrap();
    unpatched.teach(&mut candidate);
    unpatched.know(&ask, &mut candidate).await;
    let judged = verdict(&ask, &unpatched, &candidate);
    assert_eq!((judged.against, judged.undone), (vec![], vec![2, 3]));
}

fn in_the_cart(n: u64) -> Response {
    Response::own(200, "OK", &format!("{{\"items\": {n}, \"total\": {}}}", n * 25))
}
