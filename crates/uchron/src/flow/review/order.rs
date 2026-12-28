//! An order that only the answers to writes told otherwise. A write is never asked for again, so a page has to show it.

use super::*;

fn icons(flipped: bool) -> Response {
    let mut icons = ["<i class=star>* 3</i>", "<i class=box># 12</i>"];
    icons.rotate_left(usize::from(flipped));
    Response::own(200, "OK", &format!("<p>{}</p>", icons.concat()))
}

/// A shop with two icons in the answer to every write, which stand the other way round there when `WRITES`. When `PAGES`,
/// they do so on its page once in eight times. Whoever opens `/bye` changes something.
fn shows<const WRITES: bool, const PAGES: bool>(shop: &mut Shop, req: &Request) -> Response {
    match (req.method.as_str(), req.target.as_str()) {
        ("POST", _) => icons(WRITES),
        (_, "/bye") => {
            shop.changes += 1;
            Response::own(200, "OK", "bye")
        }
        _ => {
            shop.asked += 1;
            icons(PAGES && shop.asked.is_multiple_of(8))
        }
    }
}

/// Somebody opens the page, sends something, and leaves. Every page is told as the machine told it.
async fn heard(name: &str, [right, patched]: [Rules; 2]) -> (usize, Vec<String>, [Open; 2]) {
    let day = Day::new(name);
    day.asks(0, "/", "", false);
    day.told(0, &icons(false), None);
    day.asks(1, "/note", "x", false);
    day.told(1, &icons(false), None);
    day.asks(2, "/bye", "", false);
    day.told(2, &Response::own(200, "OK", "bye"), None);
    let (until, ask, shops) = (day.whole().await, ask("none"), [open(right).await, open(patched).await]);
    let window = day.tail.lock().await.window.clone();
    let mut unpatched = Unpatched::new(day.twin("control", &shops[0]), None, window);
    let mut candidate = day.twin("candidate", &shops[1]).expecting(&ask.accept);
    tokio::try_join!(unpatched.catch_up(&day.tail, until), candidate.catch_up(&day.tail, until)).unwrap();
    unpatched.teach(&mut candidate);
    unpatched.know_itself(false).await;
    unpatched.know(&ask, &mut candidate).await;
    // And nobody waits for the same a second time.
    let asked = || shops[0].shop.lock().unwrap().asked;
    let before = asked();
    unpatched.know_itself(true).await;
    assert_eq!(asked(), before, "{name}: the witness is asked once more while visitors wait");
    (unpatched.control.changed.len(), verdict(&ask, &unpatched, &candidate).against, shops)
}

#[tokio::test]
async fn an_order_that_only_the_answer_to_a_write_told_is_looked_for_on_a_page() {
    let (differs, _, shops) = heard("order-witness", [shows::<true, true>, shows::<false, true>]).await;
    assert_eq!(differs, 0, "the witness tells it now one way and then the other");
    assert_eq!(shops[0].shop.lock().unwrap().changes, 1, "a page that does not tell it was opened once more");
}

/// The patched twin may have given one thing the number of another. Nobody goes looking for pages that excuse it.
#[tokio::test]
async fn an_order_that_only_the_patched_twin_told_is_looked_for_nowhere() {
    let (_, against, _) = heard("order-patched", [shows::<false, true>, shows::<true, true>]).await;
    assert!(!against.is_empty(), "a patch that turns it round may go in");
}

#[tokio::test]
async fn an_order_that_no_page_tells_otherwise_still_counts() {
    let (differs, _, shops) = heard("order-other", [shows::<true, false>, shows::<false, false>]).await;
    assert_eq!(differs, 1, "the witness never tells it like the machine");
    let asked = shops[0].shop.lock().unwrap().asked;
    assert!((100..200).contains(&asked), "and was asked for it often, but not for ever: {asked}");
    let (_, against, _) = heard("order-lost", [shows::<false, false>, shows::<true, false>]).await;
    assert!(!against.is_empty(), "a patch that turns it round may go in");
}

/// Then no page can explain the answer, whatever order that tells.
#[tokio::test]
async fn where_a_write_told_something_else_as_well_nobody_looks_for_its_order() {
    fn fails(shop: &mut Shop, req: &Request) -> Response {
        let mut answer = shows::<true, true>(shop, req);
        if req.method == "POST" {
            answer.body.extend_from_slice(b"<p>out of order</p>");
        }
        answer
    }
    let (differs, _, shops) = heard("order-and-more", [fails, shows::<false, true>]).await;
    assert_eq!((differs, shops[0].shop.lock().unwrap().asked), (1, 4), "the page is only asked for in the replay");
}

/// A witness that heard all of this, the pages first and then the writes.
async fn witness(name: &str, rules: Rules, pages: &[&str], told: &Response, writes: &[Response]) -> (Unpatched, Open) {
    let day = Day::new(name);
    for (no, page) in (0..).zip(pages) {
        day.asks(no, page, "", false);
        day.told(no, told, None);
    }
    for (no, answer) in (pages.len() as u64..).zip(writes) {
        day.asks(no, "/note", &format!("{no}"), false);
        day.told(no, answer, None);
    }
    let (until, shop) = (day.whole().await, open(rules).await);
    let window = day.tail.lock().await.window.clone();
    let mut unpatched = Unpatched::new(day.twin("control", &shop), None, window);
    unpatched.catch_up(&day.tail, until).await.unwrap();
    shop.shop.lock().unwrap().asked = 0;
    (unpatched, shop)
}

fn asked_since(shop: &Open) -> u64 {
    std::mem::take(&mut shop.shop.lock().unwrap().asked)
}

/// What came up in the last moment is looked for on one page, and what was looked for before is not looked for again.
#[tokio::test]
async fn while_visitors_wait_an_order_is_looked_for_on_one_page_alone() {
    let (page, writes) = (icons(false), [icons(false), icons(false), icons(false)]);
    let (mut unpatched, shop) =
        witness("order-held", shows::<true, false>, &["/", "/new", "/old"], &page, &writes).await;
    for (held, once) in [(true, 100..200), (true, 0..1), (false, 300..500), (false, 0..1), (true, 0..1)] {
        unpatched.know_itself(held).await;
        let more = asked_since(&shop);
        assert!(once.contains(&more), "asked {more} times, not {once:?}, held: {held}");
        assert_eq!(unpatched.control.changed.len(), 3);
    }
}

/// Three writes told three pairs in another order. Visitors wait for one search, not for three.
#[tokio::test]
async fn while_visitors_wait_one_of_several_orders_is_looked_for() {
    const PAIRS: [[&str; 2]; 3] = [["ana", "bob"], ["cid", "dan"], ["eva", "fay"]];
    let pair = |i: usize, flipped: bool| {
        let [a, b] = PAIRS[i];
        let (a, b) = if flipped { (b, a) } else { (a, b) };
        Response::own(200, "OK", &format!("<p><i>{a}</i> <i>{b}</i></p>"))
    };
    fn all(shop: &mut Shop, req: &Request) -> Response {
        let told =
            |i: usize| Response::own(200, "OK", &format!("<p><i>{}</i> <i>{}</i></p>", PAIRS[i][1], PAIRS[i][0]));
        match req.method.as_str() {
            "POST" => told(String::from_utf8_lossy(&req.body).parse::<usize>().unwrap() - 1),
            _ => {
                shop.asked += 1;
                Response::own(200, "OK", &format!("<p>{}</p>", PAIRS.concat().join(" ")))
            }
        }
    }
    let page = Response::own(200, "OK", &format!("<p>{}</p>", PAIRS.concat().join(" ")));
    let writes = [pair(0, false), pair(1, false), pair(2, false)];
    let (mut unpatched, shop) = witness("order-several", all, &["/"], &page, &writes).await;
    for (held, once) in [(true, 100..200), (false, 300..500)] {
        unpatched.know_itself(held).await;
        let more = asked_since(&shop);
        assert!(once.contains(&more), "asked {more} times, not {once:?}, held: {held}");
        assert_eq!(unpatched.control.changed.len(), 3);
    }
}

/// The write emptied the page, so that it tells nothing of this any more.
#[tokio::test]
async fn a_page_that_does_not_tell_it_any_more_is_not_asked_again_and_again() {
    fn emptied(shop: &mut Shop, req: &Request) -> Response {
        shop.changes += u64::from(req.method == "POST");
        match shows::<true, true>(shop, req) {
            _ if req.method == "GET" && shop.changes > 0 => Response::own(200, "OK", "<p>nothing left</p>"),
            answer => answer,
        }
    }
    let (mut unpatched, shop) = witness("order-emptied", emptied, &["/"], &icons(false), &[icons(false)]).await;
    unpatched.know_itself(false).await;
    assert_eq!((unpatched.control.changed.len(), asked_since(&shop)), (1, 1), "one look is enough");
}

/// The icons stand the other way round on a page, however often it is asked for: 12 where 3 stood. Then the news come a
/// moment late, and there are 3 at first and not 12. That is another 3, and the application is given its time.
#[tokio::test]
async fn numbers_that_stay_other_in_one_place_say_nothing_of_the_same_two_in_another() {
    fn late(shop: &mut Shop, req: &Request) -> Response {
        match (req.method.as_str(), req.target.as_str()) {
            ("GET", "/") => icons(false),
            ("GET", _) => {
                shop.asked += 1;
                news(if shop.asked <= 6 { 3 } else { 12 })
            }
            _ => {
                shop.asked = 0;
                Response::own(200, "OK", "saved")
            }
        }
    }
    fn news(n: u64) -> Response {
        Response::own(200, "OK", &format!("<p>there are <b>{n}</b> new</p>"))
    }
    let day = Day::new("order-numbers");
    day.asks(0, "/", "", false);
    day.told(0, &icons(true), None);
    day.asks(1, "/note", "x", false);
    day.saved(1, None);
    day.asks(2, "/news", "", false);
    day.told(2, &news(12), None);
    let (until, shop) = (day.whole().await, open(late).await);
    let mut witness = day.twin("control", &shop).strict();
    witness.catch_up(&day.tail, until).await.unwrap();
    assert_eq!(witness.changed.keys().collect::<Vec<_>>(), [&0], "the news are the same as soon as they are there");
}

/// The same on one page: its icons stay the other way round, and once its news are late as well. That the page was told
/// otherwise before is no answer to this.
#[tokio::test]
async fn a_page_that_stays_other_in_one_place_is_still_given_time_for_another() {
    fn page(flipped: bool, news: u64) -> Response {
        let mut icons = ["<i class=star>* 3</i>", "<i class=box># 12</i>"];
        icons.rotate_left(usize::from(flipped));
        Response::own(200, "OK", &format!("<p>{}</p><p>there are <b>{news}</b> new</p>", icons.concat()))
    }
    fn late(shop: &mut Shop, req: &Request) -> Response {
        if req.method == "POST" {
            (shop.asked, shop.changes) = (0, 1);
            return Response::own(200, "OK", "saved");
        }
        if req.target == "/about" {
            return Response::own(200, "OK", "a shop");
        }
        shop.asked += 1;
        page(false, if shop.changes == 0 || shop.asked <= 6 { 3 } else { 12 })
    }
    let day = Day::new("order-one-page");
    day.asks(0, "/", "", false);
    day.told(0, &page(true, 3), None);
    day.asks(1, "/note", "x", false);
    day.saved(1, None);
    day.asks(2, "/", "", false);
    day.asks(3, "/about", "", false); // read side by side, and each of them is asked for only once at first
    day.told(2, &page(true, 12), None);
    day.told(3, &Response::own(200, "OK", "a shop"), None);
    let (until, shop) = (day.whole().await, open(late).await);
    let mut witness = day.twin("control", &shop).strict();
    witness.catch_up(&day.tail, until).await.unwrap();
    let left: Vec<_> = witness.changed.iter().map(|(no, c)| (*no, c.diffs.len())).collect();
    assert_eq!(left, [(0, 6), (2, 6)], "what is left is what the icons make");
}
