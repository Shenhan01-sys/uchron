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
    examined_day(&day, [copy, patched], tries).await
}

/// The same of a day that is written already, in which an intruder steals.
async fn examined_day(day: &Day, [copy, patched]: [Rules; 2], tries: usize) -> (Vec<String>, Vec<u64>, usize) {
    let (until, ask, mut seconds) = (day.whole().await, ask("none"), Seconds::default());
    for replays in 1.. {
        let (shown, held) = (Shown::after(0, &seconds.before), Arc::new(seconds.held.clone()));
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
        unpatched.know_itself(false).await;
        assert!(unpatched.control.changed.is_empty(), "the witness is not believed: {:?}", told(&unpatched.control));
        unpatched.know(&ask, &mut candidate).await;
        let judged = verdict(&ask, &unpatched, &candidate);
        let odd = candidate.odd(&ask.accept).first().copied();
        let turned = day.tail.lock().await.turned(0, odd.unwrap_or(0));
        if replays == tries || odd.and_then(|odd| seconds.next(odd, &turned)).is_none() {
            return (judged.against, judged.unexpected.into_keys().collect(), replays);
        }
        seconds.before.push(shown.heard());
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

/// The same on a page that nobody had asked for before the second turned. Moved into the other second, the receipts are
/// others and that code is not, so it was made of none.
#[tokio::test]
async fn a_code_that_is_the_same_in_either_second_was_drawn_and_not_made_of_one() {
    fn forms(shop: &mut Shop, req: &Request, closed: bool, salt: &str, from: u64) -> Response {
        let mut answer = sells(shop, req, closed, salt);
        if (req.method.as_str(), req.target.as_str()) == ("GET", "/") && !shop.orders.is_empty() {
            let code = hash(format!("drawn {from}").as_bytes());
            answer.body.extend_from_slice(format!("<input name=code value={code:016x}a7>").as_bytes());
        }
        answer
    }
    let machine: Rules = |shop, req| forms(shop, req, false, "", 100);
    let copy: Rules = |shop, req| forms(shop, req, false, "", 0);
    let closes: Rules = |shop, req| forms(shop, req, true, "", 500);
    let (against, _, replays) = examined_of("drawn-late", [machine, copy, closes], 1).await;
    assert!(against.len() == 1 && against[0].contains("another code"), "{replays} replay cannot know: {against:?}");
    let (against, _, replays) = examined_of("drawn-late-twice", [machine, copy, closes], 9).await;
    assert_eq!((against.len(), replays), (0, 2), "{against:?}");
    // It is no excuse for one that spoils the receipts.
    let spoils: Rules = |shop, req| forms(shop, req, true, "spoilt", 500);
    let (against, blamed, _) = examined_of("drawn-late-spoilt", [machine, copy, spoils], 9).await;
    assert!(blamed.contains(&1) && blamed.contains(&3), "{blamed:?}: {against:?}");
}

/// Three forms behind an attack that only one of the unpatched copies went through. They draw from what they have in
/// memory, so as luck has it both draw the same for the second in this replay, for the first in the next, and for the third
/// in either. An order before them has a receipt of the second, which the front page tells.
#[tokio::test]
async fn codes_that_two_copies_drew_alike_only_once_are_not_held_against_a_good_patch() {
    fn forms(shop: &mut Shop, req: &Request, closed: bool, salt: &str, from: u64) -> Response {
        let Some(form) = req.target.strip_prefix("/form/") else {
            if req.target == "/order" {
                shop.asked = shop.now as u64;
            }
            return quiet(shop, req, closed, salt, 1);
        };
        let other = shop.account == EVE && form != "3" && (form == "1") == (shop.asked == TURN as u64);
        let code = hash(format!("drawn {from} {form} {other} {}", shop.asked).as_bytes());
        text(&format!("<input name=code value={code:016x}a7>"))
    }
    let machine: Rules = |shop, req| forms(shop, req, false, "", 100);
    let copy: Rules = |shop, req| forms(shop, req, false, "", 0);
    let closes: Rules = |shop, req| forms(shop, req, true, "", 500);
    let spoils: Rules = |shop, req| forms(shop, req, true, "spoilt", 500);
    // The third is known to be drawn by either of the others alone: one was told apart first, and the other later.
    for (name, forms, patched, tries, good) in [
        ("luck-once", "123", closes, 1, false),
        ("luck-good", "123", closes, 9, true),
        ("luck-first", "13", closes, 9, true),
        ("luck-second", "23", closes, 9, true),
        ("luck-never", "3", closes, 9, false),
        ("luck-spoilt", "123", spoils, 9, false),
    ] {
        let (day, mut there) = (Day::new(name), Shop { now: TURN as i64 - 1, ..Shop::default() });
        let mut seen = |no: u64, at: f64, until: f64, target: &str, body: &str| {
            day.asks_at(no, at, target, body, target == "/steal");
            let method = if body.is_empty() { "GET" } else { "POST" };
            day.journal.answer(no, Some(until), 0.0, &machine(&mut there, &request(method, target)), None);
        };
        seen(0, TURN - 0.6, TURN - 0.59, "/", "");
        seen(1, TURN - 0.02, TURN + 0.03, "/order", "x");
        seen(2, TURN + 0.2, TURN + 0.21, "/steal", "x");
        for (no, form) in (3..).zip(forms.chars()) {
            let at = TURN + no as f64 / 10.0;
            seen(no, at, at + 0.01, &format!("/form/{form}"), "");
        }
        let last = 3 + forms.len() as u64;
        seen(last, TURN + 0.8, TURN + 0.81, "/", "");
        let (against, blamed, replays) = examined_day(&day, [copy, patched], tries).await;
        assert_eq!((against.is_empty(), replays), (good, tries.min(2)), "{name}: {against:?}");
        assert!(name != "luck-spoilt" || blamed == [last], "{name}: {blamed:?}");
    }
}

/// One that looks at the clock twice, on both sides of the turn, makes a receipt that no copy with a held clock makes in
/// either second. Every second was tried then, and still it was not drawn.
#[tokio::test]
async fn a_receipt_of_two_seconds_is_not_taken_for_drawn() {
    let machine: Rules = |shop, req| quiet(shop, req, false, "both", 1);
    let copy: Rules = |shop, req| quiet(shop, req, false, "", 1);
    let spoils: Rules = |shop, req| quiet(shop, req, true, "spoilt", 1);
    let (day, mut there) = (Day::new("two-seconds"), Shop { now: TURN as i64 - 1, ..Shop::default() });
    let mut seen = |no: u64, at: f64, until: f64, target: &str, body: &str| {
        day.asks_at(no, at, target, body, target == "/steal");
        let method = if body.is_empty() { "GET" } else { "POST" };
        day.journal.answer(no, Some(until), 0.0, &machine(&mut there, &request(method, target)), None);
    };
    seen(0, TURN - 0.6, TURN - 0.59, "/", "");
    seen(1, TURN - 0.02, TURN + 0.03, "/order", "x");
    seen(2, TURN + 0.2, TURN + 0.21, "/", "");
    seen(3, TURN + 0.3, TURN + 0.31, "/steal", "x");
    let (against, _, replays) = examined_day(&day, [copy, spoils], 9).await;
    assert!(against.len() == 1 && against[0].contains("another code") && replays == 2, "{replays}: {against:?}");
}

/// Receipts of the time that only the front page tells: of the second, or of the minute with a `per` of 60.
fn quiet(shop: &mut Shop, req: &Request, closed: bool, salt: &str, per: i64) -> Response {
    match (req.target.as_str(), req.method.as_str()) {
        ("/steal", _) if closed => return Response::own(403, "Forbidden", "no"),
        ("/steal", _) => shop.account = EVE.into(),
        ("/order", "POST") => {
            let of = format!("{salt} {}", shop.now / per);
            shop.orders.push(format!("{:016x}{:016x}", hash(of.as_bytes()), hash(format!("then {of}").as_bytes())));
        }
        ("/", _) => return text(&format!("<p>receipt: <b>{}</b></p>", shop.orders.last().map_or("", |r| r))),
        _ => {}
    }
    text("saved")
}

/// A page was asked for right before an order and answered behind it, so the receipt shows first at a lower number than
/// that of the order. A write that has nothing to do with it was moved into another second, and that says nothing of it.
#[tokio::test]
async fn a_receipt_on_a_page_read_beside_the_order_is_not_taken_for_drawn() {
    let copy: Rules = |shop, req| quiet(shop, req, false, "", 1);
    let closes: Rules = |shop, req| quiet(shop, req, true, "", 1);
    let spoils: Rules = |shop, req| quiet(shop, req, true, "spoilt", 1);
    let later = TURN + 11.0;
    for (name, patched, good) in [("beside-good", closes, true), ("beside-spoilt", spoils, false)] {
        let (day, mut there) = (Day::new(name), Shop { now: TURN as i64 - 1, ..Shop::default() });
        let first = copy(&mut there, &request("GET", "/"));
        day.asks_at(0, TURN - 0.6, "/", "", false);
        day.journal.answer(0, Some(TURN - 0.59), 0.0, &first, None);
        day.asks_at(1, TURN - 0.02, "/note", "x", false);
        day.journal.answer(1, Some(TURN + 0.03), 0.0, &text("saved"), None);
        there.now = later as i64 - 1;
        day.asks_at(2, later - 0.03, "/", "", false);
        day.asks_at(3, later - 0.02, "/order", "x", false);
        let saved = copy(&mut there, &request("POST", "/order"));
        day.journal.answer(3, Some(later + 0.03), 0.0, &saved, None);
        day.journal.answer(2, Some(later + 0.04), 0.0, &copy(&mut there, &request("GET", "/")), Some((2, 4)));
        day.asks_at(4, later + 0.5, "/steal", "x", true);
        day.journal.answer(4, Some(later + 0.51), 0.0, &text("saved"), None);
        let (against, ..) = examined_day(&day, [copy, patched], 9).await;
        assert_eq!(against.is_empty(), good, "{name}: {against:?}");
    }
}

/// An order took two seconds and a half, and the minute turned right before it was written. In most of these seconds a
/// receipt made of the minute is the same.
#[tokio::test]
async fn a_receipt_of_the_minute_is_looked_for_in_every_second_of_the_order() {
    let copy: Rules = |shop, req| quiet(shop, req, false, "", 60);
    let closes: Rules = |shop, req| quiet(shop, req, true, "", 60);
    let spoils: Rules = |shop, req| quiet(shop, req, true, "spoilt", 60);
    let minute = (TURN / 60.0).ceil() * 60.0;
    for (name, patched, good) in [("minute-good", closes, true), ("minute-spoilt", spoils, false)] {
        let (day, mut there) = (Day::new(name), Shop { now: minute as i64, ..Shop::default() });
        day.asks_at(0, minute - 9.0, "/", "", false);
        day.journal.answer(0, Some(minute - 8.99), 0.0, &copy(&mut there, &request("GET", "/")), None);
        day.asks_at(1, minute - 2.5, "/order", "x", false);
        let saved = copy(&mut there, &request("POST", "/order"));
        day.journal.answer(1, Some(minute + 0.2), 0.0, &saved, None);
        day.asks_at(2, minute + 0.5, "/", "", false);
        day.journal.answer(2, Some(minute + 0.51), 0.0, &copy(&mut there, &request("GET", "/")), None);
        day.asks_at(3, minute + 0.7, "/steal", "x", true);
        day.journal.answer(3, Some(minute + 0.71), 0.0, &text("saved"), None);
        let (against, blamed, _) = examined_day(&day, [copy, patched], 9).await;
        assert_eq!(against.is_empty(), good, "{name}: {against:?}");
        assert!(good || blamed == [2], "{blamed:?}");
    }
}

/// A second turned over a later receipt, so the witness made another one there. That does not excuse the patch for one that
/// everybody else made alike, on a page where the attack left something as well.
#[tokio::test]
async fn a_spoiled_receipt_is_blamed_though_a_second_turned_over_a_later_one() {
    fn whose(shop: &mut Shop, req: &Request, closed: bool, salt: &str) -> Response {
        let mut answer = sells(shop, req, closed, salt);
        answer.body.extend_from_slice(format!("<p>account: <b>{}</b></p>", shop.account).as_bytes());
        answer
    }
    let sold: Rules = |shop, req| whose(shop, req, false, "");
    let spoils: Rules = |shop, req| whose(shop, req, true, "spoilt");
    let day = Day::new("spoilt-before");
    let mut machine = Shop { now: TURN as i64 - 1, ..Shop::default() };
    let mut seen = |no: u64, at: f64, until: f64, target: &str, body: &str| {
        day.asks_at(no, at, target, body, target == "/steal");
        let method = if body.is_empty() { "GET" } else { "POST" };
        day.journal.answer(no, Some(until), 0.0, &sold(&mut machine, &request(method, target)), None);
    };
    seen(0, TURN - 0.6, TURN - 0.59, "/order", "x");
    seen(1, TURN - 0.5, TURN - 0.49, "/steal", "x");
    seen(2, TURN - 0.4, TURN - 0.39, "/", "");
    seen(3, TURN - 0.02, TURN + 0.03, "/order", "x");
    let (until, ask, shown) = (day.whole().await, ask("none"), Shown::from(0));
    let shops = [open(sold).await, open(sold).await, open(spoils).await];
    let twin =
        |role, shop: &Open| Twin::new(role, role.into(), String::new(), shop.addr, shop.clock, 0).going_by(&shown);
    let without = twin("without", &shops[1]).sparing(ask.spared());
    let window = day.tail.lock().await.window.clone();
    let mut unpatched = Unpatched::new(twin("control", &shops[0]), Some(without), window);
    let mut candidate = twin("candidate", &shops[2]);
    unpatched.catch_up(&day.tail, until).await.unwrap();
    candidate.catch_up(&day.tail, until).await.unwrap();
    unpatched.teach(&mut candidate);
    let judged = verdict(&ask, &unpatched, &candidate);
    assert!(shown.how_far().0 >= until && unpatched.control.changed.is_empty(), "{:?}", told(&unpatched.control));
    let blamed: Vec<u64> = judged.unexpected.into_keys().collect();
    assert!(blamed.contains(&2), "the page with the attack and the spoiled receipt goes unnoticed: {blamed:?}");
}

/// Whoever says that receipts may change means all that is told of them, by whatever rule it is said.
#[tokio::test]
async fn a_code_on_a_page_that_somebody_accepts_does_not_stop_a_patch() {
    let day = Day::new("accepted-code");
    let shown = Shown::from(0);
    let mut machine = Shop { now: TURN as i64 - 1, ..Shop::default() };
    day.asks_at(0, TURN - 0.02, "/order", "x", false);
    let answer = sold(&mut machine, &request("POST", "/order"));
    day.journal.answer(0, Some(TURN + 0.03), 0.0, &answer, None);
    let spoils: Rules = |shop, req| sells(shop, req, false, "spoilt");
    let (until, shops) = (day.whole().await, [open(sold).await, open(sold).await, open(spoils).await]);
    let twin =
        |role, shop: &Open| Twin::new(role, role.into(), String::new(), shop.addr, shop.clock, 0).going_by(&shown);
    let spared = twin("without", &shops[1]).sparing(ask("none").spared());
    let mut twins = [twin("control", &shops[0]).strict(), spared, twin("candidate", &shops[2])];
    for twin in &mut twins {
        twin.catch_up(&day.tail, until).await.unwrap();
    }
    let odd = |accept: &str| twins[2].odd(&Rule::parse(accept).unwrap()).into_iter().collect::<Vec<u64>>();
    assert_eq!((odd("none"), odd("0"), odd("path:/order"), odd("path:/other")), (vec![0], vec![], vec![], vec![0]));
    assert_eq!(twins[0].made_otherwise(), Some(0), "an exam sees it before there is any patch");
}

/// Every form of a shop is one kind of page, and all that they hold is called `code`: one that is drawn, or the receipt of an
/// order. Two copies draw one of them alike in the first replay only. That is no excuse for a patch that spoils receipts:
/// neither for an old one, on a page that shows what the attack did as well, nor for that of an order whose second was not
/// looked for yet.
#[tokio::test]
async fn a_receipt_is_not_excused_with_a_drawn_code_that_has_the_same_label() {
    fn forms(shop: &mut Shop, req: &Request, closed: bool, salt: &str, from: u64) -> Response {
        let code = |code: &str, more: String| text(&format!("<input name=code value={code}a7>{more}"));
        match req.target.as_str() {
            "/steal" if closed => return Response::own(403, "Forbidden", "no"),
            "/steal" => shop.account = EVE.into(),
            "/order" => {
                shop.asked = shop.now as u64;
                shop.orders.push(format!("{:016x}", hash(format!("{salt} {}", shop.now).as_bytes())));
            }
            "/form/8" => return code(&shop.orders[0], format!("<p>pay to: <b>{}</b></p>", shop.account)),
            "/form/9" => return code(shop.orders.last().unwrap(), String::new()),
            "/form/2" => {
                let other = shop.account == EVE && shop.asked != TURN as u64;
                let drawn = hash(format!("drawn {from} {other} {}", shop.asked).as_bytes());
                return code(&format!("{drawn:016x}"), String::new());
            }
            _ => {}
        }
        text("saved")
    }
    let machine: Rules = |shop, req| forms(shop, req, false, "", 100);
    let copy: Rules = |shop, req| forms(shop, req, false, "", 0);
    let closes: Rules = |shop, req| forms(shop, req, true, "", 500);
    let spoils: Rules = |shop, req| forms(shop, req, true, "spoilt", 500);
    // When each came and was answered, and the second in which the machine did it.
    let attack = [(-0.02, 0.03, -1.0, "/order"), (0.2, 0.21, 0.0, "/steal"), (0.3, 0.31, 0.0, "/form/2")];
    let old = [&[(-5.0, -4.99, -5.0, "/order")][..], &attack, &[(0.4, 0.41, 0.0, "/form/8")]].concat();
    let next = [&attack[..], &[(9.98, 10.03, 9.0, "/order"), (10.2, 10.21, 10.0, "/form/9")]].concat();
    for (story, steps) in [("old", old), ("next", next)] {
        for (patch, patched, good) in [("closes", closes, true), ("spoils", spoils, false)] {
            let (day, mut there) = (Day::new(&format!("one-label-{story}-{patch}")), Shop::default());
            for (no, (at, until, second, target)) in (0..).zip(&steps) {
                there.now = (TURN + second) as i64;
                let (method, body) = if target.starts_with("/form") { ("GET", "") } else { ("POST", "x") };
                day.asks_at(no, TURN + at, target, body, *target == "/steal");
                day.journal.answer(no, Some(TURN + until), 0.0, &machine(&mut there, &request(method, target)), None);
            }
            let (against, blamed, _) = examined_day(&day, [copy, patched], 9).await;
            assert_eq!(against.is_empty(), good, "{story}, {patch}: {against:?}");
            assert!(good || blamed == [steps.len() as u64 - 1], "{story}, {patch}: {blamed:?}");
        }
    }
}

/// Somebody reads a page beside a write, and is answered right before the second turns. The page shows a time of a week ago,
/// which nothing but the second it was made in explains. A held clock runs on for a while before it is set back, and in a
/// busy twin that is long enough to see the next second: it must not be held so late that one twin does and another does not.
#[tokio::test]
async fn a_page_from_right_before_a_second_turned_is_of_that_second_in_every_twin() {
    fn since(shop: &mut Shop, req: &Request, later: i64) -> Response {
        if req.target != "/" {
            return plain(shop, req);
        }
        let week = (shop.held + shop.runs_on) as i64 - 7 * 86_400 + later;
        let week = jiff::Timestamp::from_second(week).unwrap();
        text(&format!("<p>changes: <b>{}</b></p><p>since <b>{week}</b></p>", shop.changes))
    }
    let sold: Rules = |shop, req| since(shop, req, 0);
    let a_second_off: Rules = |shop, req| since(shop, req, 1);
    let day = Day::new("right-before");
    let answers = |no: u64, at: f64, res: &Response, beside| day.journal.answer(no, Some(at), 0.0, res, beside);
    let saved = Response::own(200, "OK", "saved");
    day.asks_at(0, TURN - 0.6, "/note", "x", false);
    answers(0, TURN - 0.59, &saved, None);
    day.asks_at(1, TURN - 0.02, "/note", "x", false);
    day.asks_at(2, TURN - 0.015, "/", "", false);
    let mut machine = Shop { changes: 2, held: TURN - 0.01, ..Shop::default() };
    answers(2, TURN - 0.005, &sold(&mut machine, &request("GET", "/")), Some((1, 2)));
    answers(1, TURN - 0.004, &saved, Some((2, 3)));
    let until = day.whole().await;
    assert_eq!(until, 3);
    let mut blamed = Vec::new();
    for (role, rules, runs_on) in
        [("control", sold, 0.03), ("without", sold, 0.0), ("candidate", sold, 0.03), ("candidate", a_second_off, 0.0)]
    {
        let shop = open(rules).await;
        shop.shop.lock().unwrap().runs_on = runs_on;
        let twin = day.twin(role, &shop);
        let mut twin = if role == "control" { twin.strict() } else { twin };
        twin.catch_up(&day.tail, until).await.unwrap();
        blamed.push(twin.changed.keys().copied().collect::<Vec<u64>>());
    }
    let nobody = Vec::new;
    assert_eq!(
        blamed,
        [nobody(), nobody(), nobody(), vec![2]],
        "a patch that moves a time by one second is still found"
    );
}
