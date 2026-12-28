//! Stories in which a page shows something, and who is to blame for it.

use super::{
    super::{
        blame::{Cradle, Found, Gap, Look, MANY, Search, Sign, gaps},
        needed,
    },
    *,
};
use std::hash::{DefaultHasher, Hash, Hasher};

/// Every twin is a shop of its own, as it was at the point.
struct Shops {
    rules: Rules,
    /// What was in it at each point.
    then: fn(&mut Shop, &str),
    open: Vec<Open>,
    /// Twins that became points, as they were.
    halfway: Vec<Shop>,
    /// How many twins were cleared away, and which one is never born.
    cleared: usize,
    fails: usize,
}

impl Cradle for Shops {
    async fn twin(&mut self, point: &Point) -> Res<Twin> {
        if self.open.len() + 1 == self.fails {
            return Err("no room for another twin".into());
        }
        let shop = open(self.rules).await;
        match point.id.strip_prefix("halfway-").map(|no| self.halfway[no.parse::<usize>().unwrap()].clone()) {
            Some(was) => *shop.shop.lock().unwrap() = was,
            None => (self.then)(&mut shop.shop.lock().unwrap(), &point.id),
        }
        let twin = Twin::new("search", "s".into(), String::new(), shop.addr, shop.clock, point.next).at_once(4);
        self.open.push(shop);
        Ok(twin)
    }

    async fn clear(&mut self, _: &Twin) {
        self.cleared += 1;
    }

    async fn halfway(&mut self, twin: &Twin, _: &Point, at: f64) -> Option<Point> {
        self.halfway.push(self.open.last()?.shop.lock().unwrap().clone());
        Some(Point { id: format!("halfway-{}", self.halfway.len() - 1), next: twin.next, at, ..Point::default() })
    }

    async fn forget(&mut self, _: Point) {}
}

/// Writes a day as it was: the shop answers each request, one after the other, and all of it goes into the journal. Who
/// writes CODE brings back the last one that a form told.
async fn day_of(name: &str, rules: Rules, asked: &[(&str, &str)]) -> Day {
    let day = Day::new(name);
    let shop = open(rules).await;
    let clock = crate::clock::Clock::new(SocketAddr::new(shop.addr.ip(), shop.clock), 1);
    let mut code = String::new();
    for (no, (target, body)) in asked.iter().enumerate() {
        let body = body.replace("CODE", &code);
        let at = AT.floor() + 0.5 + no as f64;
        clock.set(at, true).await.unwrap();
        day.asks_at(no as u64, at, target, &body, false);
        let (method, body) = (if body.is_empty() { "GET" } else { "POST" }.to_string(), body.as_bytes().to_vec());
        let ask = Request { method, target: target.to_string(), version: 1, headers: vec![], framed: true, body };
        let answer = crate::gate::reach(shop.addr, &ask, 1 << 20).await.unwrap().unwrap();
        day.journal.answer(no as u64, Some(at + 0.01), 0.0, &answer, None);
        if let Some(told) = String::from_utf8_lossy(&answer.body).split_once("code: ") {
            code = told.1.split('<').next().unwrap_or_default().to_string();
        }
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
    blamed_but_for(day, rules, then, sign, points, 0).await
}

/// The same when one of the twins is not born.
async fn blamed_but_for(
    day: &Day,
    rules: Rules,
    then: fn(&mut Shop, &str),
    sign: &Sign,
    points: &[(&str, u64)],
    fails: usize,
) -> (Res<Found>, usize) {
    let until = day.whole().await;
    let found = gaps(day.tail.lock().await.reads(0.0, until), sign, false, |_| true).unwrap();
    let points: Vec<Point> =
        points.iter().map(|(id, next)| Point { id: id.to_string(), next: *next, at: AT, ..Point::default() }).collect();
    let to = Say::new(mpsc::unbounded_channel().0);
    let (mut told, mut put_away) = (Vec::new(), false);
    // Once with every twin on the whole way, and once with the first one as a point.
    for long in [Duration::from_secs(600), Duration::ZERO] {
        let cradle = Shops { rules, then, open: Vec::new(), halfway: Vec::new(), cleared: 0, fails };
        let (tail, seen) = (&day.tail, found[0].seen);
        let mut search = Search {
            tail,
            sign,
            seen,
            to: &to,
            cradle,
            twins: 0,
            halfway: None,
            long,
            whole: false,
            idle: 0,
            later: false,
        };
        let blamed = search.any_of(&found, &points).await.map(|(_, found)| found);
        assert!(fails == 1 || search.cradle.halfway.is_empty() != long.is_zero());
        assert_eq!(search.cradle.cleared, search.cradle.open.len(), "a twin is left");
        told.push((blamed, search.twins));
        put_away |= search.later;
    }
    // Where a page was put away the point may spare the others a way, and then one that is never born is not missed.
    let same = |(found, twins): &(Res<Found>, usize)| {
        (found.as_ref().map(|f| f.blamed.clone()).map_err(|e| e.to_string()), if put_away { 0 } else { *twins })
    };
    if fails == 0 || told.iter().all(|(found, _)| found.is_err()) {
        assert_eq!(same(&told[0]), same(&told[1]), "whether the first twin became a point or not");
    }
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
        gaps(tail.reads(0.0, until), &Sign::new(true, text), last, |r| r.request.target.starts_with(only)).unwrap()
    };
    assert_eq!(found("bad", false, "/"), [Gap { seen: five, clean: Some(three), own: Some(three) }]);
    assert_eq!(found("bad", true, "/"), [Gap { seen: at(8), clean: Some(at(7)), own: Some(at(7)) }]);
    assert_eq!(found("bad", false, "/news"), [Gap { seen: at(0), clean: None, own: None }]);
    assert_eq!(found("worse", false, "/"), []);
    assert_eq!(tail.writes(three.from, five.to), [2, 4, 6], "all that may have come in between");
}

#[tokio::test]
async fn a_page_that_many_open_says_better_since_when_than_one_that_hardly_anybody_does() {
    let story = [
        ("/rare", ""),
        ("/", ""),
        ("/news", ""),
        ("/note", "x"),
        ("/", ""),
        ("/late", ""), // opened last before it, and not again for long
        ("/steal", EVE),
        ("/rare", ""),
        ("/note", "x"),
        ("/", ""),
        ("/news", ""),
        ("/late", ""),
        ("/account", ANA),
        ("/", ""),
        ("/steal", EVE),
        ("/", ""),
    ];
    let day = day_of("rare", plain, &story).await;
    let until = day.whole().await;
    let tail = day.tail.lock().await;
    let found = gaps(tail.reads(0.0, until), &Sign::new(true, EVE), false, |_| true).unwrap();
    let gap = |seen: u64, clean: u64| Gap { seen: at(seen), clean: Some(at(clean)), own: Some(at(clean)) };
    assert_eq!(found, [gap(9, 4), gap(7, 0)], "and not what came when the sign was long there");
}

#[tokio::test]
async fn who_did_the_same_to_a_page_that_more_people_open_is_not_taken_for_the_one_who_was_first() {
    let two: Rules = |shop, req| match req.target.as_str() {
        "/other" => page("1.0", &shop.blocked, 0),
        _ => plain(shop, req),
    };
    let story = [
        ("/", ""),
        ("/note", "x"),
        ("/note", "x"),
        ("/note", "x"),
        ("/other", ""),
        ("/steal", EVE),
        ("/", ""),
        ("/block", EVE),
        ("/other", ""),
    ];
    let day = day_of("two-pages", two, &story).await;
    let (found, twins) = blamed(&day, two, nothing, &Sign::new(true, EVE), &[("early", 0)]).await;
    assert_eq!((numbers(&found), twins), (vec![5], 4), "both pages are looked into");
}

#[tokio::test]
async fn a_twin_is_never_asked_what_nobody_needs_of_it() {
    // All in one second, so that a twin would ask the reads side by side.
    let day = Day::new("idle");
    for (no, body) in ["", "", "", "x", "", "", "", "x"].iter().enumerate() {
        day.asks(no as u64, if body.is_empty() { "/" } else { "/note" }, body, false);
        day.saved(no as u64, None);
    }
    let (shop, until) = (open(plain).await, day.whole().await);
    let idle = Arc::new(BTreeSet::from([0, 2, 5]));
    let twin = Twin::new("search", "s".into(), String::new(), shop.addr, shop.clock, 0).at_once(4);
    let mut twin = twin.passing_on(true).without(&idle);
    twin.catch_up(&day.tail, until).await.unwrap();
    assert_eq!((twin.next, twin.replayed), (8, 5), "a read that stands between two of those is asked all the same");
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

#[tokio::test]
async fn who_came_by_a_link_is_found_though_a_read_should_change_nothing() {
    let story = [("/", ""), ("/note", "x"), (LINK, ""), ("/x", ""), ("/note", "x"), ("/", "")];
    let day = day_of("link", plain, &story).await;
    let (found, _) = blamed(&day, plain, nothing, &Sign::new(true, EVE), &[("early", 0)]).await;
    assert_eq!(numbers(&found), [2]);
    // When nobody wrote anything, and when somebody did the same by a form.
    let story = [("/", ""), ("/news", ""), (LINK, ""), ("/", "")];
    let day = day_of("link-only", plain, &story).await;
    let (found, _) = blamed(&day, plain, nothing, &Sign::new(true, EVE), &[("early", 0)]).await;
    assert_eq!(numbers(&found), [2]);
    let story = [("/", ""), ("/steal", EVE), (LINK, ""), ("/account", ANA), (LINK, ""), ("/note", "x"), ("/", "")];
    let day = day_of("link-too", plain, &story).await;
    let (found, _) = blamed(&day, plain, nothing, &Sign::new(true, EVE), &[("early", 0)]).await;
    assert_eq!(numbers(&found), [1, 2, 4]);
}

/// Writes down a request as it was, with these headers, and its answer.
fn wrote(day: &Day, no: u64, asked: (&str, &str, &str), told: (&str, &str)) {
    let header = |k: &str, v: &str| (k.to_string(), v.as_bytes().to_vec());
    let ((target, cookie, body), (sets, text)) = (asked, told);
    let method = if body.is_empty() { "GET" } else { "POST" }.to_string();
    let (headers, sends) = (vec![header("Cookie", cookie)], body.as_bytes().to_vec());
    let req = Request { method, target: target.into(), version: 1, headers, body: sends, framed: true };
    day.journal.request(no, Some(AT + no as f64), 0.0, !body.is_empty(), &req, "shop").unwrap();
    let mut res = Response::own(200, "OK", text);
    res.headers.push(header("Set-Cookie", sets));
    day.told(no, &res, None);
}

#[tokio::test]
async fn only_the_reads_that_told_what_somebody_brought_back_are_needed() {
    let day = Day::new("needed");
    let (guest, ana, bob) = ("sid=guest5551212aa", "sid=ana99887766bbcc", "sid=bob11223344dd");
    wrote(&day, 0, ("/login", "", ""), (guest, "<input value=\"form1111aaaa\">"));
    wrote(&day, 1, ("/", bob, ""), (bob, "nothing2222news")); // told again what he had from before
    wrote(&day, 2, ("/login", guest, "code=form1111aaaa"), (ana, ""));
    wrote(&day, 3, ("/form", ana, ""), ("", "<input value=\"+Y6u7I8o9/p0==\">"));
    wrote(&day, 4, ("/form", ana, ""), ("", "<input value=\"+Y6u7I8o9/p0==\">")); // the same again
    wrote(&day, 5, ("/news", ana, ""), ("", "<a href=\"/item77778888x\">"));
    wrote(&day, 6, ("/item77778888x", ana, ""), ("", "sold out")); // only a read came by that link
    wrote(&day, 7, ("/key", ana, ""), ("", "key1234abcd"));
    wrote(&day, 8, ("/door?key1234abcd", ana, ""), ("", "pass9876zyxw")); // and this one tells what a write brings
    wrote(&day, 9, ("/last", ana, ""), ("", "late5678code"));
    wrote(&day, 10, ("/save", ana, "a=pass9876zyxw&b=%2BY6u7I8o9%2Fp0%3D%3D"), ("", ""));
    wrote(&day, 11, ("/late5678code", bob, ""), ("", "")); // behind the way every read counts
    day.whole().await;
    let tail = day.tail.lock().await;
    let question = |target: &str| Request { target: target.into(), ..tail.request(1).unwrap().unwrap() };
    let idle =
        |target: &str| needed::idle(&tail, 0..10, 12, &question(target)).unwrap().into_iter().collect::<Vec<_>>();
    assert_eq!(idle("/"), [1, 4, 5, 6]);
    assert_eq!(idle("/item77778888x"), [1, 4, 6], "whoever is asked for the page brings something, too");
}

/// A shop that takes a theft only with a code from its form, and each code is another. Once somebody opened `/arm` it
/// takes it without.
fn coded(shop: &mut Shop, req: &Request) -> Response {
    static DRAWN: AtomicU64 = AtomicU64::new(1);
    match (req.target.as_str(), String::from_utf8_lossy(&req.body).split_once(' ')) {
        ("/form", _) => {
            let mut lot = DefaultHasher::new();
            DRAWN.fetch_add(1, SeqCst).hash(&mut lot);
            shop.orders.push(format!("c0de{:016x}", lot.finish()));
            Response::own(200, "OK", &format!("<p>code: {}</p>", shop.orders[shop.orders.len() - 1]))
        }
        ("/arm", _) => {
            shop.blocked = "armed".into();
            Response::own(200, "OK", "<p>armed</p>")
        }
        ("/steal", Some((code, account))) => {
            if !shop.orders.iter().any(|known| known == code) && shop.blocked != "armed" {
                return Response::own(403, "No", "no such code");
            }
            shop.account = account.to_string();
            Response::own(200, "OK", "saved")
        }
        _ => plain(shop, req),
    }
}

#[tokio::test]
async fn a_twin_gets_the_reads_on_the_way_that_somebody_needed_and_is_spared_the_others() {
    let theft = format!("CODE {EVE}");
    let looks = [("/news", ""), ("/x", ""), ("/news", ""), ("/x", "")];
    let rest = [("/note", "x"), ("/", ""), ("/steal", theft.as_str()), ("/note", "x"), ("/", "")];
    let story: Vec<_> = [("/form", "")].into_iter().chain(looks).chain(rest).collect();
    let day = day_of("coded", coded, &story).await;
    let (found, twins) = blamed(&day, coded, nothing, &Sign::new(true, EVE), &[("early", 0)]).await;
    assert_eq!((numbers(&found), twins), (vec![7], 2));
    let found = found.unwrap();
    assert_eq!((found.way, found.idle), (vec![0, 5], 4), "the form, and what was written");
}

#[tokio::test]
async fn where_a_read_did_more_than_it_told_the_whole_way_is_gone() {
    let theft = format!("nocode {EVE}");
    let story =
        [("/arm", ""), ("/news", ""), ("/note", "x"), ("/", ""), ("/steal", theft.as_str()), ("/note", "x"), ("/", "")];
    let day = day_of("armed", coded, &story).await;
    let (found, twins) = blamed(&day, coded, nothing, &Sign::new(true, EVE), &[("early", 0)]).await;
    assert_eq!((numbers(&found), twins, found.unwrap().idle), (vec![4], 3, 0));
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

/// A shop that puts its page away for an hour, or until somebody orders.
fn shelved(shop: &mut Shop, req: &Request) -> Response {
    match req.target.as_str() {
        "/order" => {
            shop.kept = None;
            Response::own(200, "OK", "saved")
        }
        "/" => {
            if shop.kept.is_none() || shop.now >= shop.kept_at + 3600 {
                (shop.kept, shop.kept_at) = (Some(shop.account.clone()), shop.now);
            }
            page("1.0", shop.kept.as_deref().unwrap_or_default(), 0)
        }
        _ => plain(shop, req),
    }
}

#[tokio::test]
async fn whoever_only_brought_it_to_light_is_not_blamed_for_it() {
    let sign = Sign::new(true, EVE);
    // Behind the theft somebody still sees the page from before it.
    let theft = [("/", ""), ("/note", "x"), ("/steal", EVE), ("/", ""), ("/note", "x"), ("/order", "x"), ("/", "")];
    let day = day_of("shelved", shelved, &theft).await;
    let (found, _) = blamed(&day, shelved, nothing, &sign, &[("early", 0)]).await;
    assert_eq!(numbers(&found), [2]);
    // The same by a link, which no twin gets at first, for nobody needed what it told.
    let link = [("/", ""), ("/note", "x"), (LINK, ""), ("/", ""), ("/note", "x"), ("/order", "x"), ("/", "")];
    let day = day_of("shelved-link", shelved, &link).await;
    let (found, _) = blamed(&day, shelved, nothing, &sign, &[("early", 0)]).await;
    assert_eq!(numbers(&found), [2]);
    // Where nobody orders in the twins, for an order needs what somebody read, they never come to show it.
    let needs: Rules = |shop, req| match req.target.as_str() {
        "/x" => {
            shop.blocked = "basket".into();
            Response::own(200, "OK", "<p>in the basket</p>")
        }
        "/order" if shop.blocked.is_empty() => Response::own(200, "OK", "nothing to order"),
        _ => shelved(shop, req),
    };
    let order: Vec<_> = [("/x", "")].into_iter().chain(theft).collect();
    let day = day_of("shelved-basket", needs, &order).await;
    let (found, _) = blamed(&day, needs, nothing, &sign, &[("early", 0)]).await;
    assert_eq!(numbers(&found), [3]);
    // And whoever did it is blamed, though the next day it would have come by itself.
    let sale: Rules = |shop, req| match req.target.as_str() {
        "/" if shop.now >= AT as i64 + 40_000 => page("1.0", EVE, 0),
        _ => plain(shop, req),
    };
    let day = day_of("tomorrow", sale, &theft[..3].iter().copied().chain([("/", "")]).collect::<Vec<_>>()).await;
    let (found, _) = blamed(&day, sale, nothing, &sign, &[("early", 0)]).await;
    assert_eq!(numbers(&found), [2]);
}

/// Several twins look side by side where a page was put away, and none may point at the one beside.
#[tokio::test]
async fn whoever_did_it_is_found_among_ten_wherever_they_came() {
    let found = join_all((0..10).map(async |thief| {
        let mut story: Vec<(&str, &str)> = vec![("/", "")];
        story.extend((0..10).map(|i| if i == thief { ("/steal", EVE) } else { ("/note", "x") }));
        story.extend([("/", ""), ("/order", "x"), ("/", "")]);
        let day = day_of(&format!("among-{thief}"), shelved, &story).await;
        let (found, twins) = blamed(&day, shelved, nothing, &Sign::new(true, EVE), &[("early", 0)]).await;
        (numbers(&found), twins)
    }))
    .await;
    for (thief, (found, twins)) in found.into_iter().enumerate() {
        assert_eq!(found, [thief as u64 + 1], "of {twins} twins");
        assert!(twins <= 8, "{twins} twins for {thief}");
    }
}

/// In a busy shop people read fifty pages between two writes, and every twin that gets them all costs time. So only those
/// do that the finding is held against.
#[tokio::test]
async fn few_twins_read_everything_again_to_find_who_came_before_a_page_that_was_put_away() {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    static READ: AtomicUsize = AtomicUsize::new(0);
    let counted: Rules = |shop, req| {
        READ.fetch_add(usize::from(req.target == "/note" && req.method == "GET"), SeqCst);
        shelved(shop, req)
    };
    let mut story = vec![("/note", "x"), ("/", "")];
    story.extend([[("/note", ""); 20].as_slice(), &[("/", ""), ("/steal", EVE)]].concat());
    story.extend([[("/note", ""); 20].as_slice(), &[("/note", "x"), ("/order", "x"), ("/", "")]].concat());
    let day = day_of("busy", counted, &story).await;
    READ.store(0, SeqCst);
    let (found, twins) = blamed(&day, counted, nothing, &Sign::new(true, EVE), &[("early", 0)]).await;
    assert_eq!(numbers(&found), [23]);
    // Twice, once with a point on the way: the two that find out that the page was put away, the one that gives the hint,
    // and the three that it is held against.
    assert_eq!((READ.load(SeqCst), twins), (2 * 6 * 20, 6));
}

/// A shop that puts its page away, and in which links do more than show: one takes back what was written, and one hides it.
fn with_links(shop: &mut Shop, req: &Request) -> Response {
    match req.target.as_str() {
        "/undo" => shop.account.clear(),
        "/hide" => shop.blocked = "hidden".into(),
        "/unhide" => shop.blocked.clear(),
        "/" if shop.kept.is_none() || shop.now >= shop.kept_at + 3600 => {
            shop.kept = Some(if shop.blocked.is_empty() { shop.account.clone() } else { String::new() });
            shop.kept_at = shop.now;
            return shelved(shop, req);
        }
        _ => return shelved(shop, req),
    }
    Response::own(200, "OK", "<p>done</p>")
}

/// Whoever wrote something that a link took away again is not to blame for what somebody wrote after that. Such a link
/// tells nothing that anybody needed, so the twins that search do without it.
#[tokio::test]
async fn nobody_is_blamed_for_what_a_link_had_taken_away_already() {
    let end = [("/order", "x"), ("/", "")];
    let hidden = [("/account", EVE), ("/hide", "")];
    let taken = [("/account", EVE), ("/undo", "")];
    let stories = [
        ([&[("/", ""), ("/", "")][..], &hidden, &[("/unhide", "x")], &end].concat(), 4),
        ([&[("/", "")][..], &hidden, &[("/", ""), ("/unhide", "x")], &end].concat(), 4),
        ([&[("/", ""), ("/", "")][..], &taken, &[("/steal", EVE)], &end].concat(), 4),
        ([&[("/", "")][..], &taken, &[("/", ""), ("/steal", EVE)], &end].concat(), 4),
    ];
    for (n, (story, thief)) in stories.into_iter().enumerate() {
        let day = day_of(&format!("links-{n}"), with_links, &story).await;
        let (found, twins) = blamed(&day, with_links, nothing, &Sign::new(true, EVE), &[("early", 0)]).await;
        assert_eq!(numbers(&found), [thief], "{story:?}, {twins} twins");
    }
}

/// The same where every page tells a code that the next write brings back, so that no twin can do without a page. And a
/// page that only somebody sees who logged in: a twin without the login gives none, and that is no page without the sign.
#[tokio::test]
async fn nobody_is_blamed_because_a_page_had_to_be_read_or_somebody_had_to_log_in() {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    let coded: Rules = |shop, req| {
        static DRAWN: AtomicUsize = AtomicUsize::new(1);
        let body = String::from_utf8_lossy(&req.body).into_owned();
        let (code, rest) = body.split_once(' ').unwrap_or_default();
        if req.method == "POST" && !shop.orders.iter().any(|told| told == code) {
            return Response::own(403, "Forbidden", "no such code");
        }
        let answer = with_links(shop, &Request { body: rest.as_bytes().to_vec(), ..req.clone() });
        if req.target != "/" {
            return answer;
        }
        let mut lot = DefaultHasher::new();
        DRAWN.fetch_add(1, SeqCst).hash(&mut lot);
        shop.orders.push(format!("c0de{:016x}", lot.finish()));
        let code = &shop.orders[shop.orders.len() - 1];
        Response::own(200, "OK", &format!("{}<p>code: {code}</p>", String::from_utf8_lossy(&answer.body)))
    };
    let writes = format!("CODE {EVE}");
    let end = [("/order", "CODE x"), ("/", "")];
    let day = [&[("/", ""), ("/account", &writes), ("/hide", ""), ("/", ""), ("/unhide", "CODE x")][..], &end].concat();
    let day = day_of("coded-links", coded, &day).await;
    let (found, _) = blamed(&day, coded, nothing, &Sign::new(true, EVE), &[("early", 0)]).await;
    assert_eq!(numbers(&found), [4]);

    let inside: Rules = |shop, req| match req.target.as_str() {
        "/login" | "/logout" => {
            shop.cancelled = if req.target == "/login" { "in".into() } else { String::new() };
            Response::own(200, "OK", "saved")
        }
        "/" if shop.cancelled.is_empty() => Response::own(403, "Forbidden", "log in first"),
        _ => shelved(shop, req),
    };
    let story = [("/login", "x"), ("/", ""), ("/logout", "x"), ("/steal", EVE), ("/login", "x"), ("/", "")];
    for (n, between) in [vec![("/", "")], vec![]].into_iter().enumerate() {
        let story = [&story[..5], &between, &[("/order", "x"), ("/", "")]].concat();
        let day = day_of(&format!("inside-{n}"), inside, &story).await;
        let (found, _) = blamed(&day, inside, nothing, &Sign::new(true, EVE), &[("early", 0)]).await;
        let named = found.map(|f| f.blamed.into_iter().collect::<Vec<_>>());
        assert!(named.as_ref().is_ok_and(|n| *n == [3]) || named.is_err(), "{named:?}");
    }
}

/// The page was put away before the first twin's way began, so it is an old one until somebody orders.
fn put_away_already(shop: &mut Shop, _: &str) {
    (shop.kept, shop.kept_at) = (Some(String::new()), AT as i64);
}

/// Somebody broke in before the last clean page, which was an old one, and the owner closed and opened the shop after that.
/// Whether the first twin became a point there or not must not matter: what it had by then is not the owner's doing. The same
/// for a link, which writes nothing that anybody could tell.
#[tokio::test]
async fn nobody_is_blamed_for_opening_what_was_broken_into_before_the_last_clean_page() {
    let (look, note, order) = (("/", ""), ("/note", "x"), ("/order", "x"));
    let (steal, close, open) = (("/steal", EVE), ("/hide", "x"), ("/unhide", "x"));
    let stories = [
        ("closed", vec![look, look, steal, look, close, open, order, look], 2),
        ("closed-busy", vec![look, note, look, steal, note, look, note, close, note, open, order, look], 3),
        ("not-closed", vec![look, look, steal, look, note, note, order, look], 2),
        ("clean-before", vec![look, look, steal, close, note, open, order, look], 2),
        ("link", vec![look, look, (LINK, ""), close, note, open, order, look], 2),
        ("link-among-reads", vec![look, note, ("/x", ""), (LINK, ""), ("/x", ""), close, note, open, order, look], 3),
    ];
    for (name, story, thief) in stories {
        let day = day_of(&format!("opened-{name}"), with_links, &story).await;
        for then in [nothing, put_away_already] {
            let (found, twins) = blamed(&day, with_links, then, &Sign::new(true, EVE), &[("early", 0)]).await;
            assert_eq!(numbers(&found), [thief], "{name}, {twins} twins");
        }
    }
}

/// What was written comes to the page only when somebody opens the address of a job that is done now and then. Whoever opens
/// that has written nothing, and is not to blame, whatever the owner closes and opens after that.
#[tokio::test]
async fn nobody_is_blamed_for_opening_an_address_that_brings_out_what_was_written_before() {
    let cron: Rules = |shop, req| match req.target.as_str() {
        "/steal" => {
            shop.cancelled = String::from_utf8_lossy(&req.body).into_owned();
            Response::own(200, "OK", "saved")
        }
        "/cron" => {
            if !shop.cancelled.is_empty() {
                shop.account = std::mem::take(&mut shop.cancelled);
            }
            Response::own(200, "OK", "<p>done</p>")
        }
        "/x" => Response::own(200, "OK", "<p>something else</p>"),
        _ => with_links(shop, req),
    };
    let (look, note, x, order) = (("/", ""), ("/note", "x"), ("/x", ""), ("/order", "x"));
    let (steal, job, close, open) = (("/steal", EVE), ("/cron", ""), ("/hide", "x"), ("/unhide", "x"));
    let stories = [
        ("cron", vec![look, look, steal, x, job, x, note, order, look], 2),
        ("cron-busy", vec![look, look, note, steal, note, x, job, x, note, order, look], 3),
        ("cron-closed", vec![look, look, steal, x, job, x, close, note, open, order, look], 2),
        ("cron-and-link", vec![look, look, note, (LINK, ""), x, job, note, order, look], 3),
    ];
    for (name, story, thief) in stories {
        let day = day_of(name, cron, &story).await;
        for then in [nothing, put_away_already] {
            let (found, twins) = blamed(&day, cron, then, &Sign::new(true, EVE), &[("early", 0)]).await;
            assert_eq!(numbers(&found), [thief], "{name}, {twins} twins");
        }
    }
}

/// One twin is asked around sixty writes and no more. Among more of them those behind the last clean page come first, and
/// whoever came before that is found all the same, with every read, however many writes came after.
#[tokio::test]
async fn whoever_did_it_is_found_among_more_writes_than_one_twin_can_be_asked_about() {
    let (look, note, end) = (("/", ""), ("/note", "x"), [("/order", "x"), ("/", "")]);
    let behind = [&[look][..], &[note; 90], &[look, note, ("/steal", EVE), note], &end].concat();
    let day = day_of("hundred", shelved, &behind).await;
    let (found, twins) = blamed(&day, shelved, nothing, &Sign::new(true, EVE), &[("early", 0)]).await;
    assert_eq!((numbers(&found), twins), (vec![93], 6), "and it takes no more twins");
    let notes = 63;
    for (name, taken, back) in [("taken", "/undo", ("/steal", EVE)), ("hidden", "/hide", ("/unhide", "x"))] {
        let mut story = vec![look, ("/account", EVE), (taken, ""), look, back, look];
        story.extend([note, ("/x", "")].repeat(notes));
        story.extend(end);
        let day = day_of(&format!("many-{name}"), with_links, &story).await;
        let (found, twins) = blamed(&day, with_links, put_away_already, &Sign::new(true, EVE), &[("early", 0)]).await;
        assert_eq!(numbers(&found), [4], "{name}, {twins} twins");
    }
}

/// What ends within a day is over by itself in the twin that is asked a day later, so none can tell who ended it before. Then
/// the one who had the page made anew is named, and it is said that it would have come to that anyway.
#[tokio::test]
async fn where_the_day_alone_would_have_brought_it_that_is_said() {
    let sale: Rules = |shop, req| match req.target.as_str() {
        "/" if shop.now >= AT as i64 + 40_000 => page("1.0", "nothing", 0),
        "/hide" => with_links(shop, req),
        "/" if shop.kept.is_none() => {
            shop.kept = Some(if shop.blocked.is_empty() { "SALE" } else { "nothing" }.into());
            page("1.0", shop.kept.as_deref().unwrap_or_default(), 0)
        }
        "/" => page("1.0", shop.kept.as_deref().unwrap_or_default(), 0),
        _ => shelved(shop, req),
    };
    let story = [("/", ""), ("/", ""), ("/note", "x"), ("/hide", "x"), ("/note", "x"), ("/order", "x"), ("/", "")];
    let day = day_of("tonight", sale, &story).await;
    let (found, _) = blamed(&day, sale, nothing, &Sign::new(false, "SALE"), &[("early", 0)]).await;
    assert_eq!((numbers(&found), found.unwrap().anyway), (vec![5], true));
}

/// What is over on a certain day is not over yet in a twin that is asked what the page is like a day later, and somebody who
/// closes the shop and opens it again did not do what the thief did before that. Whether the page is put away or not must
/// not matter.
#[tokio::test]
async fn nobody_is_blamed_for_what_ends_by_itself_or_for_what_was_only_covered_for_a_while() {
    fn kept(shop: &mut Shop, fresh: &str) -> Response {
        if shop.kept.is_none() || shop.now >= shop.kept_at + 3600 {
            (shop.kept, shop.kept_at) = (Some(fresh.to_string()), shop.now);
        }
        page("1.0", shop.kept.as_deref().unwrap_or_default(), 0)
    }
    let sale: Rules = |shop, req| match req.target.as_str() {
        "/hide" => with_links(shop, req),
        "/" => {
            let on = shop.now < AT as i64 + 3 * 86_400 && shop.blocked.is_empty();
            kept(shop, if on { "SALE" } else { "nothing" })
        }
        _ => shelved(shop, req),
    };
    // Somebody is logged in for half an hour, and only they can hide something.
    let session: Rules = |shop, req| match req.target.as_str() {
        "/login" => {
            shop.cancelled = shop.now.to_string();
            Response::own(200, "OK", "saved")
        }
        "/hide" | "/undo" if shop.cancelled.is_empty() => Response::own(403, "Forbidden", "log in first"),
        "/" => {
            if shop.cancelled.parse::<i64>().is_ok_and(|at| shop.now > at + 1800) {
                shop.cancelled.clear();
            }
            with_links(shop, req)
        }
        _ => with_links(shop, req),
    };
    let closed_a_day: Rules = |shop, req| match req.target.as_str() {
        "/" if (shop.now - AT as i64).div_euclid(86_400) == 4 => kept(shop, "closed today"),
        _ => shelved(shop, req),
    };
    let uncached: Rules = |shop, req| {
        shop.kept = None;
        with_links(shop, req)
    };
    let (look, note, end) = (("/", ""), ("/note", "x"), [("/order", "x"), ("/", "")]);
    let (eve, gone) = (|| Sign::new(true, EVE), Sign::new(false, "SALE"));
    let story = |middle: &[(&'static str, &'static str)]| [&[look, look][..], middle, &end].concat();
    let covered = story(&[("/steal", EVE), ("/hide", "x"), note, ("/unhide", "x")]);
    let logged_in = |middle: &[(&'static str, &'static str)]| [&[("/login", "x")][..], &story(middle)].concat();
    let stories = [
        ("ends", sale, &gone, story(&[note, note, note, note, ("/hide", "x"), note]), 6),
        ("ends-later", sale, &gone, story(&[note, note, note, note, note, note, note, ("/hide", "x"), note]), 9),
        ("session", session, &eve(), logged_in(&[("/account", EVE), ("/hide", ""), ("/unhide", "x")]), 5),
        ("session-undo", session, &eve(), logged_in(&[("/account", EVE), ("/undo", ""), ("/steal", EVE)]), 5),
        ("day-off", closed_a_day, &eve(), story(&[("/steal", EVE), note, note, note, note]), 2),
        ("covered", with_links as Rules, &eve(), covered.clone(), 2),
        ("covered-uncached", uncached, &eve(), covered, 2),
        ("link", with_links, &eve(), story(&[note, (LINK, ""), ("/x", ""), note]), 3),
    ];
    for (name, rules, sign, story, thief) in stories {
        let day = day_of(name, rules, &story).await;
        let (found, twins) = blamed(&day, rules, nothing, sign, &[("early", 0)]).await;
        assert_eq!(numbers(&found), [thief], "{name}, {twins} twins");
    }
}

/// The same on days drawn by lot. By the shop's book the first who did it is the one with whom it begins when nobody
/// writes after them, and every other one the same without those before.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn on_days_drawn_by_lot_with_links_that_take_things_away_the_book_is_right_as_well() {
    const KINDS: [(&str, &str); 8] = [
        ("/note", "x"),
        ("/x", ""),
        ("/account", EVE),
        ("/steal", EVE),
        ("/undo", ""),
        ("/hide", ""),
        ("/unhide", "x"),
        ("/account", ANA),
    ];
    let mut lot = 0x51f1_5ee9_u64;
    let mut draw = |n: usize| {
        lot ^= lot << 13;
        lot ^= lot >> 7;
        lot ^= lot << 17;
        (lot % n as u64) as usize
    };
    let shows = |story: &[(&str, &str)], without: &dyn Fn(u64) -> bool| {
        let (mut eve, mut hidden) = (false, false);
        for (_, (target, body)) in (0..).zip(story).filter(|(no, _)| !without(*no)) {
            match *target {
                "/account" | "/steal" => eve = *body == EVE,
                "/undo" => eve = false,
                "/hide" => hidden = true,
                "/unhide" => hidden = false,
                _ => {}
            }
        }
        eve && !hidden
    };
    let mut days = Vec::new();
    while days.len() < 24 {
        let mut story = vec![("/", ""), ("/", "")];
        story.extend((0..3 + draw(6)).map(|_| KINDS[draw(KINDS.len())]));
        story.extend([("/order", "x"), ("/", "")]);
        let writes: Vec<u64> = (0..).zip(&story).filter(|(_, (_, body))| !body.is_empty()).map(|(no, _)| no).collect();
        let mut book = BTreeSet::new();
        while shows(&story, &|no| book.contains(&no)) {
            let first = writes
                .iter()
                .filter(|no| !book.contains(*no))
                .find(|first| shows(&story, &|no| book.contains(&no) || no > **first && writes.contains(&no)));
            let Some(first) = first else { break };
            book.insert(*first);
        }
        if !book.is_empty() && book.len() < MANY {
            days.push((story, book));
        }
    }
    let links = days.iter().filter(|(story, _)| story.iter().any(|(target, _)| ["/undo", "/hide"].contains(target)));
    assert!(links.count() >= 10, "the lots are too much alike");
    let room = Arc::new(tokio::sync::Semaphore::new(4));
    let judged = days.into_iter().enumerate().map(|(n, (story, book))| {
        let room = room.clone();
        tokio::spawn(async move {
            let _seat = room.acquire_owned().await.unwrap();
            let day = day_of(&format!("lot-links-{n}"), with_links, &story).await;
            let (found, _) = blamed(&day, with_links, nothing, &Sign::new(true, EVE), &[("early", 0)]).await;
            let found = numbers(&found);
            assert!(
                found.iter().all(|no| book.contains(no)),
                "{story:?}: {found:?} are blamed, and the book names {book:?}"
            );
            found.len() == book.len()
        })
    });
    let all: Vec<bool> = join_all(judged).await.into_iter().map(Result::unwrap).collect();
    println!("{} of {} days as the book has them", all.iter().filter(|same| **same).count(), all.len());
}

/// Whichever of the twins is not born, none of the others is left behind.
#[tokio::test]
async fn no_twin_is_left_when_another_cannot_be_born() {
    let story = [("/", ""), ("/note", "x"), ("/steal", EVE), ("/", ""), ("/note", "x"), ("/order", "x"), ("/", "")];
    let day = day_of("unborn", shelved, &story).await;
    let sign = Sign::new(true, EVE);
    let (_, all) = blamed(&day, shelved, nothing, &sign, &[("early", 0)]).await;
    for fails in 1..=all {
        let (found, _) = blamed_but_for(&day, shelved, nothing, &sign, &[("early", 0)], fails).await;
        assert!(why(found).contains("no room"), "twin {fails} of {all}");
    }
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
/// so before them are left out. One shop in three puts its page away for a while, so that some of them come out late, and
/// one until somebody orders.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn on_days_drawn_by_lot_the_ones_to_blame_are_those_the_book_names() {
    const KINDS: [(&str, &str); 7] = [
        ("/note", "x"),
        ("/note", "x"),
        ("/account", ANA),
        ("/account", BOB),
        ("/steal", EVE),
        ("/account", EVE),
        (LINK, ""),
    ];
    let does_it = |(target, body): &(&str, &str)| *body == EVE || *target == LINK;
    let mut lot = 0x9e37_79b9_u64;
    let mut draw = |n: usize| {
        lot ^= lot << 13;
        lot ^= lot >> 7;
        lot ^= lot << 17;
        (lot % n as u64) as usize
    };
    let (mut days, mut none, mut several) = (Vec::new(), 0, 0);
    while days.len() < 90 {
        let story: Vec<_> = (0..=draw(9)).map(|_| KINDS[draw(KINDS.len())]).collect();
        // Somebody has to see it in the end, and nobody looks for more than five.
        let last = story.iter().rev().find(|(target, _)| *target != "/note");
        let guilty: Vec<u64> = (1..).zip(&story).filter(|(_, asked)| does_it(asked)).map(|(no, _)| no).collect();
        if last.is_none_or(|asked| !does_it(asked)) || guilty.len() >= 5 {
            none += 1;
            continue;
        }
        several += usize::from(guilty.len() > 1);
        days.push((story, guilty));
    }
    assert!(several > 20 && none > 20, "the lots are too much alike");
    let judged = days.into_iter().enumerate().map(|(no, (story, guilty))| async move {
        let (rules, looks): (Rules, _) = [(plain as Rules, 0), (lazy, 3), (shelved, 1)][no % 3];
        let mut story: Vec<_> =
            [("/", "")].into_iter().chain(story).chain(vec![("/x", ""); looks]).chain([("/", "")]).collect();
        if no % 3 == 2 {
            // Somebody looks right behind the last who did it, and somebody orders before the end.
            let last = guilty[guilty.len() - 1] as usize;
            story.insert(last + 1, ("/", ""));
            story.insert(story.len() - 1, ("/order", "x"));
        }
        let day = day_of(&format!("lot-{no}"), rules, &story).await;
        let (found, _) = blamed(&day, rules, nothing, &Sign::new(true, EVE), &[("early", 0)]).await;
        let found = numbers(&found);
        // One whose work was undone before anybody could see it may be missing where a page is put away, or when it came by
        // a link, for the page is asked for behind each write. And no other.
        let hidden =
            |no: &u64| story[*no as usize..].iter().any(|(target, body)| *target == "/account" && *body != EVE);
        let right = found.iter().all(|no| guilty.contains(no))
            && guilty.iter().all(|no| found.contains(no) || (looks > 0 || story[*no as usize].0 == LINK) && hidden(no));
        assert!(right, "day {no}, {story:?}: {found:?} are blamed, and the book names {guilty:?}");
    });
    for day in join_all(judged.map(tokio::spawn)).await {
        day.unwrap();
    }
}
