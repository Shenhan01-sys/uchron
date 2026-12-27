//! Stories in which a page shows something, and who is to blame for it.

use super::{
    super::blame::{Cradle, Found, Gap, Look, Search, Sign, gap},
    *,
};

/// Every twin is a shop of its own, as it was at the point.
struct Shops {
    rules: Rules,
    /// What was in it at each point.
    then: fn(&mut Shop, &str),
    open: Vec<Open>,
    /// Twins that became points, as they were.
    halfway: Vec<Shop>,
}

impl Cradle for Shops {
    async fn twin(&mut self, point: &Point) -> Res<Twin> {
        let shop = open(self.rules).await;
        match point.id.strip_prefix("halfway-").map(|no| self.halfway[no.parse::<usize>().unwrap()].clone()) {
            Some(was) => *shop.shop.lock().unwrap() = was,
            None => (self.then)(&mut shop.shop.lock().unwrap(), &point.id),
        }
        let twin = Twin::new("search", "s".into(), String::new(), shop.addr, shop.clock, point.next).at_once(4);
        self.open.push(shop);
        Ok(twin)
    }

    async fn clear(&mut self, _: &Twin) {}

    async fn halfway(&mut self, twin: &Twin, _: &Point, at: f64) -> Option<Point> {
        self.halfway.push(self.open.last()?.shop.lock().unwrap().clone());
        Some(Point { id: format!("halfway-{}", self.halfway.len() - 1), next: twin.next, at, ..Point::default() })
    }

    async fn forget(&mut self, _: Point) {}
}

/// Writes a day as it was: the shop answers each request, one after the other, and all of it goes into the journal.
async fn day_of(name: &str, rules: Rules, asked: &[(&str, &str)]) -> Day {
    let day = Day::new(name);
    let shop = open(rules).await;
    let clock = crate::clock::Clock::new(SocketAddr::new(shop.addr.ip(), shop.clock), 1);
    for (no, (target, body)) in asked.iter().enumerate() {
        let at = AT.floor() + 0.5 + no as f64;
        clock.set(at, true).await.unwrap();
        day.asks_at(no as u64, at, target, body, false);
        let (method, body) = (if body.is_empty() { "GET" } else { "POST" }.to_string(), body.as_bytes().to_vec());
        let ask = Request { method, target: target.to_string(), version: 1, headers: vec![], framed: true, body };
        let answer = crate::gate::reach(shop.addr, &ask, 1 << 20).await.unwrap().unwrap();
        day.journal.answer(no as u64, Some(at + 0.01), 0.0, &answer, None);
    }
    day
}

fn at(no: u64) -> Look {
    Look { no, from: no, to: no }
}

/// Who is to blame, or why nobody is, and how many twins it took.
async fn blamed(
    day: &Day,
    rules: Rules,
    then: fn(&mut Shop, &str),
    sign: &Sign,
    points: &[(&str, u64)],
) -> (Res<Found>, usize) {
    let until = day.whole().await;
    let found = gap(day.tail.lock().await.reads(0.0, until), sign, false, |_| true).unwrap().unwrap();
    let points: Vec<Point> =
        points.iter().map(|(id, next)| Point { id: id.to_string(), next: *next, at: AT, ..Point::default() }).collect();
    let to = Say::new(mpsc::unbounded_channel().0);
    let mut told = Vec::new();
    // Once with every twin on the whole way, and once with the first one as a point.
    for long in [Duration::from_secs(600), Duration::ZERO] {
        let cradle = Shops { rules, then, open: Vec::new(), halfway: Vec::new() };
        let (tail, seen) = (&day.tail, found.seen);
        let mut search = Search { tail, sign, seen, to: &to, cradle, twins: 0, halfway: None, long };
        let blamed = search.search(&found, &points).await;
        assert_eq!(search.cradle.halfway.is_empty(), !long.is_zero());
        told.push((blamed, search.twins));
    }
    let same = |(found, twins): &(Res<Found>, usize)| {
        (found.as_ref().map(|f| f.blamed.clone()).map_err(|e| e.to_string()), *twins)
    };
    assert_eq!(same(&told[0]), same(&told[1]), "whether the first twin became a point or not");
    told.remove(0)
}

fn numbers(found: &Res<Found>) -> Vec<u64> {
    match found {
        Ok(found) => found.blamed.iter().copied().collect(),
        Err(e) => panic!("{e}"),
    }
}

fn why(found: Res<Found>) -> String {
    match found {
        Ok(found) => panic!("{:?} are blamed", found.blamed),
        Err(e) => e.to_string(),
    }
}

fn nothing(_: &mut Shop, _: &str) {}

#[test]
fn a_text_is_found_however_a_page_spells_it_and_an_error_is_no_page_without_it() {
    let says = |status: u16, text: &str| Response::own(status, "", text);
    let sign = Sign::new(true, "it's <b>&\"/");
    for page in ["it's <b>&\"/", "it&#039;s &lt;b&gt;&amp;&quot;/", "it&#39;s &lt;b&gt;&amp;&#34;/", r#"it's <b>&\"\/"#]
    {
        assert_eq!(sign.on(&says(200, page)), Some(true), "{page}");
    }
    let (shows, lacks) = (Sign::new(true, "gone"), Sign::new(false, "gone"));
    let on = |status: u16, text: &str| (shows.on(&says(status, text)), lacks.on(&says(status, text)));
    assert_eq!(on(200, "all gone"), (Some(true), Some(false)));
    assert_eq!(on(200, "all here"), (Some(false), Some(true)));
    assert_eq!(on(500, "all gone"), (Some(true), Some(false)), "a text that is there is there");
    assert_eq!(on(500, "sorry"), (None, None), "and what is not there may be so because of the error");
    let mut picture = says(200, "all gone");
    picture.headers = vec![("Content-Type".into(), b"image/png".to_vec())];
    assert_eq!(shows.on(&picture), None);
}

#[tokio::test]
async fn the_journal_tells_between_which_answers_a_page_came_to_show_something() {
    let day = Day::new("gap");
    let tell = |no: u64, text: &str, beside| day.told(no, &Response::own(200, "OK", text), beside);
    let look = |no: u64, target: &str, text: &str| {
        day.asks(no, target, "", false);
        tell(no, text, None);
    };
    look(0, "/news", "bad"); // it always had that
    look(1, "/", "good");
    day.asks(2, "/note", "x", false);
    day.asks(3, "/", "", false); // beside the write, and nobody knows whether it saw it
    tell(3, "good", Some((2, 4)));
    day.saved(2, Some((3, 4)));
    day.asks(4, "/note", "x", false);
    day.asks(5, "/", "", false);
    tell(5, "bad", Some((4, 7)));
    day.asks(6, "/note", "x", false);
    day.saved(4, Some((5, 7)));
    day.saved(6, None);
    look(7, "/", "good");
    look(8, "/", "bad");
    let until = day.whole().await;
    let tail = day.tail.lock().await;
    let (three, five) = (Look { no: 3, from: 2, to: 4 }, Look { no: 5, from: 4, to: 7 });
    let found = |text: &str, last, only: &str| {
        gap(tail.reads(0.0, until), &Sign::new(true, text), last, |r| r.request.target.starts_with(only)).unwrap()
    };
    assert_eq!(found("bad", false, "/"), Some(Gap { seen: five, clean: Some(three), own: Some(three) }));
    assert_eq!(found("bad", true, "/"), Some(Gap { seen: at(8), clean: Some(at(7)), own: Some(at(7)) }));
    assert_eq!(found("bad", false, "/news"), Some(Gap { seen: at(0), clean: None, own: None }));
    assert_eq!(found("worse", false, "/"), None);
    assert_eq!(tail.writes(three.from, five.to), [2, 4, 6], "all that may have come in between");
}

#[tokio::test]
async fn the_request_that_did_it_is_found_among_others_by_two_twins() {
    let story = [
        ("/", ""),
        ("/note", "x"),
        ("/account", ANA),
        ("/", ""),
        ("/note", "x"),
        ("/steal", EVE),
        ("/note", "x"),
        ("/", ""),
    ];
    let day = day_of("one", plain, &story).await;
    let (found, twins) =
        blamed(&day, plain, nothing, &Sign::new(true, EVE), &[("early", 0), ("late", 3), ("after", 7)]).await;
    assert_eq!((numbers(&found), twins), (vec![5], 2));
    let found = found.unwrap();
    assert_eq!((found.point.id.as_str(), found.alone, found.more), ("late", false, false));
    // And what is not there any more, the same way.
    let (found, _) = blamed(&day, plain, nothing, &Sign::new(false, ANA), &[("early", 0)]).await;
    assert_eq!(numbers(&found), [5]);
}

#[tokio::test]
async fn two_that_each_do_it_by_themselves_are_both_found_and_what_lies_between_is_not() {
    let story = [("/", ""), ("/account", EVE), ("/note", "x"), ("/steal", EVE), ("/note", "x"), ("/", "")];
    let day = day_of("both", plain, &story).await;
    let (found, _) = blamed(&day, plain, nothing, &Sign::new(true, EVE), &[("early", 0)]).await;
    assert_eq!(numbers(&found), [1, 3]);
    let many: Vec<(&str, &str)> = [("/", "")].into_iter().chain([("/steal", EVE); 7]).chain([("/", "")]).collect();
    let day = day_of("many", plain, &many).await;
    let (found, _) = blamed(&day, plain, nothing, &Sign::new(true, EVE), &[("early", 0)]).await;
    assert_eq!(numbers(&found), [1, 2, 3, 4, 5]);
    assert!(found.unwrap().more, "there are more, and that is said");
}

/// A shop that puts its page away for three seconds, whatever is written.
fn lazy(shop: &mut Shop, req: &Request) -> Response {
    if req.target != "/" {
        return plain(shop, req);
    }
    if shop.kept.is_none() || shop.now >= shop.kept_at + 3 {
        (shop.kept, shop.kept_at) = (Some(shop.account.clone()), shop.now);
    }
    page("1.0", shop.kept.as_deref().unwrap_or_default(), 0)
}

#[tokio::test]
async fn a_page_that_was_put_away_does_not_make_an_innocent_request_look_guilty() {
    let story = [("/", ""), ("/steal", EVE), ("/note", "x"), ("/note", "x"), ("/note", "x"), ("/note", "x"), ("/", "")];
    let day = day_of("lazy", lazy, &story).await;
    let (found, _) = blamed(&day, lazy, nothing, &Sign::new(true, EVE), &[("early", 0)]).await;
    assert_eq!(numbers(&found), [1]);
    // The same when nobody wrote anything after it.
    let story = [("/note", "x"), ("/", ""), ("/note", "x"), ("/steal", EVE), ("/x", ""), ("/x", ""), ("/", "")];
    let day = day_of("lazier", lazy, &story).await;
    let (found, _) = blamed(&day, lazy, nothing, &Sign::new(true, EVE), &[("early", 0)]).await;
    assert_eq!(numbers(&found), [3]);
}

/// A shop that does what it is asked only when the next one comes.
fn later(shop: &mut Shop, req: &Request) -> Response {
    if let Some(account) = shop.kept.take() {
        shop.account = account;
    }
    match req.target.as_str() {
        "/steal" => shop.kept = Some(String::from_utf8_lossy(&req.body).into_owned()),
        "/note" => {}
        _ => return page("1.0", &shop.account, 0),
    }
    Response::own(200, "OK", "saved")
}

#[tokio::test]
async fn work_that_is_done_after_the_answer_is_laid_at_the_right_door() {
    let work: Rules = |shop, req| {
        if req.method == "GET" && shop.kept.is_some() && shop.asked == 0 {
            shop.asked = 1; // the first one who looks is still too early
            page("1.0", &shop.account, 0)
        } else {
            shop.asked = 0;
            later(shop, req)
        }
    };
    let story = [("/", ""), ("/note", "x"), ("/steal", EVE), ("/note", "x"), ("/note", "x"), ("/", ""), ("/", "")];
    let day = day_of("later", work, &story).await;
    let (found, _) = blamed(&day, work, nothing, &Sign::new(true, EVE), &[("early", 0)]).await;
    assert_eq!(numbers(&found), [2]);
}

#[tokio::test]
async fn nobody_is_blamed_for_what_time_did_or_somebody_at_a_shell() {
    let sale: Rules = |shop, req| match req.target.as_str() {
        "/" => page("1.0", if shop.now >= AT as i64 + 2 { "sale" } else { "" }, 0),
        _ => plain(shop, req),
    };
    let story = [("/", ""), ("/note", "x"), ("/note", "x"), ("/note", "x"), ("/", "")];
    let day = day_of("sale", sale, &story).await;
    let (found, _) = blamed(&day, sale, nothing, &Sign::new(true, "sale"), &[("early", 0)]).await;
    let said = why(found);
    assert!(said.contains("time went on"), "{said}");
    let (found, _) = blamed(&day, plain, nothing, &Sign::new(true, "sale"), &[("early", 0)]).await;
    let said = why(found);
    assert!(said.contains("did not come through the gate"), "{said}");
}

#[tokio::test]
async fn what_was_there_already_is_looked_for_from_an_older_point_and_before_the_oldest_nobody_is_blamed() {
    let story = [("/steal", EVE), ("/note", "x"), ("/", "")];
    let day = day_of("older", plain, &story).await;
    let since: fn(&mut Shop, &str) = |shop, point| shop.account = if point == "early" { "" } else { EVE }.to_string();
    let sign = Sign::new(true, EVE);
    let (found, twins) = blamed(&day, plain, since, &sign, &[("early", 0), ("late", 1)]).await;
    assert_eq!((numbers(&found), twins), (vec![0], 3));
    assert!(found.unwrap().alone, "nobody saw the page without it");
    let (found, _) = blamed(&day, plain, since, &sign, &[("late", 1)]).await;
    let said = why(found);
    assert!(said.contains("the oldest point"), "{said}");
}

#[tokio::test]
async fn a_visitor_is_not_blamed_for_logging_in_to_see_what_was_there() {
    let members: Rules = |shop, req| match req.target.as_str() {
        "/" if shop.blocked.is_empty() => Response::own(403, "No", "log in first"),
        _ => plain(shop, req),
    };
    let story = [("/note", "x"), ("/block", "ana"), ("/note", "x"), ("/", "")];
    let day = day_of("login", members, &story).await;
    // The point is from after the theft, which nobody saw.
    let stolen: fn(&mut Shop, &str) = |shop, _| shop.account = EVE.to_string();
    day.asks(4, "/", "", false);
    day.told(4, &page("1.0", EVE, 3), None);
    let (found, _) = blamed(&day, members, stolen, &Sign::new(true, EVE), &[("early", 0)]).await;
    let said = why(found);
    assert!(said.contains("lets that visitor see it"), "{said}");
}

/// Somebody asks with a header, and is answered.
fn asks_with(day: &Day, no: u64, header: (&str, &str), res: &Response) {
    let headers = vec![(header.0.to_string(), header.1.as_bytes().to_vec())];
    let req = Request { method: "GET".into(), target: "/".into(), version: 1, headers, body: vec![], framed: false };
    day.journal.request(no, Some(AT + no as f64), 0.0, false, &req, "shop").unwrap();
    day.told(no, res, None);
}

fn sent<'a>(req: &'a Request, header: &str) -> Option<&'a [u8]> {
    req.headers.iter().find(|(k, _)| k == header).map(|(_, v)| v.as_slice())
}

#[tokio::test]
async fn a_browser_that_has_the_page_already_does_not_keep_the_twins_silent() {
    let saves: Rules = |shop, req| match sent(req, "If-None-Match") {
        Some(has) if has == shop.account.as_bytes() => Response::own(304, "Not Modified", ""),
        _ => plain(shop, req),
    };
    let day = day_of("has-it", saves, &[("/account", ANA), ("/", ""), ("/steal", EVE)]).await;
    asks_with(&day, 3, ("If-None-Match", ANA), &page("1.0", EVE, 1));
    let (found, _) = blamed(&day, saves, nothing, &Sign::new(true, EVE), &[("early", 0)]).await;
    assert_eq!(numbers(&found), [2]);
}

#[tokio::test]
async fn what_only_one_visitor_sees_is_asked_for_as_that_visitor() {
    let private: Rules = |shop, req| match (req.target.as_str(), sent(req, "Cookie")) {
        ("/", Some(b"sid=bob")) => page("1.0", &shop.account, 0),
        ("/", _) => page("1.0", "", 0),
        _ => plain(shop, req),
    };
    let day = day_of("private", private, &[("/", ""), ("/note", "x"), ("/steal", EVE), ("/note", "x")]).await;
    asks_with(&day, 4, ("Cookie", "sid=bob"), &page("1.0", EVE, 0));
    let (found, twins) = blamed(&day, private, nothing, &Sign::new(true, EVE), &[("early", 0)]).await;
    assert_eq!((numbers(&found), twins), (vec![2], 3));
    assert!(found.unwrap().alone, "the others never saw it, and that is said");
}

/// Days drawn by lot, and who is to blame by the shop's book alone: whoever puts Eve's account in, though all who did
/// so before them are left out. Every second shop puts its page away for a while, so that some of them come out late.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn on_days_drawn_by_lot_the_ones_to_blame_are_those_the_book_names() {
    const KINDS: [(&str, &str); 6] =
        [("/note", "x"), ("/note", "x"), ("/account", ANA), ("/account", BOB), ("/steal", EVE), ("/account", EVE)];
    let mut lot = 0x9e37_79b9_u64;
    let mut draw = |n: usize| {
        lot ^= lot << 13;
        lot ^= lot >> 7;
        lot ^= lot << 17;
        (lot % n as u64) as usize
    };
    let (mut days, mut none, mut several) = (Vec::new(), 0, 0);
    while days.len() < 60 {
        let story: Vec<_> = (0..=draw(9)).map(|_| KINDS[draw(KINDS.len())]).collect();
        // Somebody has to see it in the end, and nobody looks for more than five.
        let last = story.iter().rev().find(|(target, _)| *target != "/note");
        let guilty: Vec<u64> = (1..).zip(&story).filter(|(_, (_, body))| *body == EVE).map(|(no, _)| no).collect();
        if last.is_none_or(|(_, body)| *body != EVE) || guilty.len() >= 5 {
            none += 1;
            continue;
        }
        several += usize::from(guilty.len() > 1);
        days.push((story, guilty));
    }
    assert!(several > 20 && none > 20, "the lots are too much alike");
    let judged = days.into_iter().enumerate().map(|(no, (story, guilty))| async move {
        let (rules, looks): (Rules, _) = if no % 2 == 1 { (lazy, 3) } else { (plain, 0) };
        let story: Vec<_> =
            [("/", "")].into_iter().chain(story).chain(vec![("/x", ""); looks]).chain([("/", "")]).collect();
        let day = day_of(&format!("lot-{no}"), rules, &story).await;
        let (found, _) = blamed(&day, rules, nothing, &Sign::new(true, EVE), &[("early", 0)]).await;
        let found = numbers(&found);
        // Where a page is put away, one whose work was undone before anybody could see it may be missing, and no other.
        let hidden =
            |no: &u64| story[*no as usize..].iter().any(|(target, body)| *target == "/account" && *body != EVE);
        let right = found.iter().all(|no| guilty.contains(no))
            && guilty.iter().all(|no| found.contains(no) || looks > 0 && hidden(no));
        assert!(right, "day {no}, {story:?}: {found:?} are blamed, and the book names {guilty:?}");
    });
    for day in join_all(judged.map(tokio::spawn)).await {
        day.unwrap();
    }
}
