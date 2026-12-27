//! What the machine wrote while a second turned.

use super::*;
use crate::names::hash;

/// The machine is asked for a receipt right before this second begins, and answers right behind that.
const TURN: f64 = 1_798_226_087.0;

fn text(text: &str) -> Response {
    Response::own(200, "OK", text)
}

/// A receipt is made of the second and of the one before, as a commit's hash is.
fn receipt(shop: &Shop, salt: &str) -> String {
    let of = format!("{salt} {} {:?}", shop.now, shop.orders.last());
    format!("{:016x}{:016x}", hash(of.as_bytes()), hash(format!("then {of}").as_bytes()))
}

fn sells(shop: &mut Shop, req: &Request, closed: bool, salt: &str) -> Response {
    match (req.target.as_str(), req.method.as_str()) {
        ("/steal", _) if closed => return Response::own(403, "Forbidden", "no"),
        ("/steal", _) => shop.account = EVE.into(),
        ("/order", "POST") => {
            let new = receipt(shop, salt);
            shop.orders.push(new);
        }
        _ => {}
    }
    text(&format!("<p>receipt: <b>{}</b></p>", shop.orders.last().map_or("", |r| r)))
}

/// What came of a patch, as a flow finds it out: what speaks against it, and in which answers, and how many replays that took.
async fn examined(name: &str, patched: Rules, tries: usize) -> (Vec<String>, Vec<u64>, usize) {
    examined_of(name, [sold, sold, patched], tries).await
}

/// The same with the rules of the machine, of its copies, and of the patched one.
async fn examined_of(name: &str, [machine, copy, patched]: [Rules; 3], tries: usize) -> (Vec<String>, Vec<u64>, usize) {
    let day = Day::new(name);
    let mut there = Shop { now: TURN as i64 - 1, ..Shop::default() };
    let mut seen = |no: u64, at: f64, until: f64, target: &str, body: &str, second: f64| {
        there.now = second as i64;
        day.asks_at(no, at, target, body, target == "/steal");
        let method = if body.is_empty() { "GET" } else { "POST" };
        let answer = machine(&mut there, &request(method, target));
        day.journal.answer(no, Some(until), 0.0, &answer, None);
    };
    seen(0, TURN - 0.6, TURN - 0.59, "/", "", TURN - 1.0);
    // Done before the second turned, though the answer came after that.
    seen(1, TURN - 0.02, TURN + 0.03, "/order", "x", TURN - 1.0);
    seen(2, TURN + 0.2, TURN + 0.21, "/", "", TURN);
    seen(3, TURN + 0.3, TURN + 0.31, "/order", "x", TURN);
    seen(4, TURN + 0.5, TURN + 0.51, "/steal", "x", TURN);
    let (until, ask, mut seconds) = (day.whole().await, ask("none"), Seconds::default());
    for replays in 1.. {
        let (shown, held) = (Shown::from(0), Arc::new(seconds.held.clone()));
        let shops = [open(copy).await, open(copy).await, open(patched).await];
        let twin = |role, shop: &Open| {
            Twin::new(role, role.into(), String::new(), shop.addr, shop.clock, 0).going_by(&shown).writing_at(&held)
        };
        let without = twin("without", &shops[1]).sparing(ask.spared());
        let window = day.tail.lock().await.window.clone();
        let mut unpatched = Unpatched::new(twin("control", &shops[0]), Some(without), window);
        let mut candidate = twin("candidate", &shops[2]);
        tokio::try_join!(unpatched.catch_up(&day.tail, until), candidate.catch_up(&day.tail, until)).unwrap();
        unpatched.teach(&mut candidate);
        unpatched.know_itself().await;
        assert!(unpatched.control.changed.is_empty(), "the witness is not believed: {:?}", told(&unpatched.control));
        unpatched.know(&ask, &mut candidate).await;
        let judged = verdict(&ask, &unpatched, &candidate);
        let odd = odd(&ask, &candidate).first().copied();
        let turned = day.tail.lock().await.turned(0, odd.unwrap_or(0));
        if replays == tries || odd.and_then(|odd| seconds.next(odd, &turned)).is_none() {
            return (judged.against, judged.unexpected.into_keys().collect(), replays);
        }
    }
    unreachable!()
}

fn sold(shop: &mut Shop, req: &Request) -> Response {
    sells(shop, req, false, "")
}

#[tokio::test]
async fn a_patch_that_spoils_receipts_is_no_good_because_the_second_turned_over_the_first() {
    let spoils: Rules = |shop, req| sells(shop, req, true, "spoilt");
    let (against, ..) = examined("spoilt-once", spoils, 1).await;
    assert!(against.len() == 1 && against[0].contains("another code"), "one replay, and no word of it: {against:?}");
    let (against, blamed, replays) = examined("spoilt", spoils, 9).await;
    assert_eq!((blamed, replays), (vec![1, 2, 3], 2), "{against:?}");
}

#[tokio::test]
async fn a_good_patch_does_not_have_to_wait_because_a_second_turned() {
    let closes: Rules = |shop, req| sells(shop, req, true, "");
    let (against, _, replays) = examined("not-spoilt", closes, 9).await;
    assert_eq!((against.len(), replays), (0, 1), "{against:?}");
}

/// Every page has a form, and its code is drawn from the memory of the program. Two copies of a running program go on
/// drawing the same, and a patched one, which was started again, does not.
#[tokio::test]
async fn codes_that_two_copies_of_a_program_draw_alike_are_not_held_against_a_good_patch() {
    fn draws(shop: &mut Shop, req: &Request, closed: bool, from: u64) -> Response {
        let mut answer = sells(shop, req, closed, "");
        shop.asked += 1;
        let code = hash(format!("drawn {}", from + shop.asked).as_bytes());
        answer.body.extend_from_slice(format!("<input name=code value={code:016x}a7>").as_bytes());
        answer
    }
    let machine: Rules = |shop, req| draws(shop, req, false, 100);
    let copy: Rules = |shop, req| draws(shop, req, false, 0);
    let closes: Rules = |shop, req| draws(shop, req, true, 500);
    let (against, _, replays) = examined_of("drawn", [machine, copy, closes], 9).await;
    assert_eq!((against.len(), replays), (0, 1), "{against:?}");
}
