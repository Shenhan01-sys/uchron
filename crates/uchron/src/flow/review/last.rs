//! Looked at once more before the code is frozen.

use super::*;

/// The journal lets go of what no point needs, and the gate may start anew. An undo still has to know that an intruder
/// wrote the account that the old machine tells.
#[tokio::test]
async fn an_undo_remembers_what_an_intruder_wrote_in_a_part_of_the_journal_that_is_gone() {
    for anew in [false, true] {
        let mut day = Day::new("last-gone");
        day.asks(0, "/steal", &format!("account={EVE}"), true);
        day.saved(0, None);
        day.journal.point("pnt_1", 1, AT, true).unwrap();
        day.asks(1, "/", "", false);
        day.told(1, &page("1.0", BOB, 1), None);
        day.asks(2, "/account", &format!("account={BOB}"), false);
        day.saved(2, None);
        day.whole().await;
        let path = day.journal.path().to_path_buf();
        assert!(day.tail.lock().await.forget(&path, 1, 1).unwrap() > 0);
        if anew {
            day.tail = Mutex::new(Tail::open(&path).unwrap());
        }
        let old = open(plain).await;
        (old.shop.lock().unwrap().account, old.shop.lock().unwrap().changes) = (EVE.to_string(), 1);
        let twin = undone(&day, &old, 1).await;
        let holds = old.shop.lock().unwrap().account.clone();
        assert_eq!(holds, BOB, "anew {anew}, reported: {:?}, otherwise {:?}", told(&twin), twin.otherwise);
    }
}

/// Somebody whom nobody knows yet opens the form to sign in while somebody else writes. They are given a cookie, and a
/// code that is good with that cookie only.
#[tokio::test]
async fn an_undo_goes_past_somebody_who_opened_their_first_form_beside_a_write() {
    fn given(by: &str, n: u64) -> Response {
        let mut res = Response::own(200, "OK", &format!("<input name=code value={by}code{n:013}>"));
        res.headers.push(("Set-Cookie".into(), format!("sid={by}sess{n:013}").into_bytes()));
        res
    }
    let door: Rules = |shop, req| {
        let cookie =
            req.headers.iter().find(|(k, _)| k == "Cookie").map(|(_, v)| String::from_utf8_lossy(v).into_owned());
        match req.target.as_str() {
            "/login" => {
                shop.asked += 1;
                given("old", shop.asked)
            }
            "/enter" => {
                let code = String::from_utf8_lossy(&req.body).replace("code=oldcode", "");
                match cookie.is_some_and(|c| c == format!("sid=oldsess{code}")) {
                    true => Response::own(200, "OK", "saved"),
                    false => Response::own(403, "Forbidden", "open the form again"),
                }
            }
            _ => Response::own(200, "OK", "saved"),
        }
    };
    let day = Day::new("last-door");
    day.asks(0, "/note", "x", false);
    day.asks(1, "/login", "", false);
    day.told(1, &given("new", 7), Some((0, 1)));
    day.saved(0, Some((1, 2)));
    let headers = vec![("Host".into(), b"shop".to_vec()), ("Cookie".into(), b"sid=newsess0000000000007".to_vec())];
    let body = b"code=newcode0000000000007".to_vec();
    let req = Request { method: "POST".into(), target: "/enter".into(), version: 1, headers, body, framed: true };
    day.journal.request(2, Some(AT + 0.002), 0.0, true, &req, "shop").unwrap();
    day.saved(2, None);
    let (until, old) = (day.whole().await, open(door).await);
    let mut twin = Twin::new("old", "old".into(), String::new(), old.addr, old.clock, 0).passing_on(false);
    let went = twin.catch_up(&day.tail, until).await;
    assert!(went.is_ok(), "{}", went.unwrap_err());
}

/// The witness told an older page for a while, as one does that put it away a moment earlier. Now it tells what the machine
/// does, and to find that out nobody has to wait.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_gate_stays_open_while_a_page_is_looked_into_that_was_only_late() {
    let late: Rules = |shop, req| match req.method.as_str() {
        "GET" if shop.blocked == "late" => page("0.9", &shop.account, shop.changes),
        _ => plain(shop, req),
    };
    let dir = std::env::temp_dir().join(format!("uchron-review-{}-late", std::process::id()));
    let (shop, other) = (open(plain).await, open(late).await);
    other.shop.lock().unwrap().blocked = "late".into();
    let (gate, flow) = watched(&shop, &dir).await;
    for (method, target) in [("POST", "/note"), ("GET", "/"), ("GET", "/news")] {
        gate.pass(&request(method, target)).await;
    }
    let shown = Shown::from(0);
    let control = Twin::new("control", "c".into(), String::new(), other.addr, other.clock, 0).going_by(&shown);
    let window = flow.tail.lock().await.window.clone();
    let mut unpatched = Unpatched::new(control, None, window);
    flow.all_to(3, &mut unpatched, None).await.unwrap();
    assert_eq!(unpatched.control.changed.len(), 2);
    other.shop.lock().unwrap().blocked.clear();
    let (doubt, held) = flow.trust(&gate.upstream(), &mut unpatched, None).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!((doubt, held.is_none(), gate.status()["holds"].as_u64()), (None, true, Some(0)));
}
