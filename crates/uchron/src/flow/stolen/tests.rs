//! Every value in here is made of pieces, for whoever keeps this code looks for keys in it as well. And no test says one
//! when it fails: a case is told by its number or its name.

use super::{
    super::{
        Start,
        review::{closed, watched},
    },
    *,
};
use crate::{html, http1::Headers, report};
use std::{io::Write, time::Instant};

fn headers(all: &[(&str, &str)]) -> Headers {
    all.iter().map(|(k, v)| (k.to_string(), v.as_bytes().to_vec())).collect()
}

fn asks(target: &str, with: &[(&str, &str)], body: &str) -> Request {
    let method = if body.is_empty() { "GET" } else { "POST" }.to_string();
    Request { method, target: target.into(), version: 1, headers: headers(with), body: body.into(), framed: true }
}

fn told(no: u64, request: Request, with: &[(&str, &str)], body: impl Into<Vec<u8>>) -> Record {
    let response = Response { status: 200, reason: "OK".into(), headers: headers(with), body: body.into() };
    Record { no, t0: 0.0, t1: 0.0, request, response, fate: Fate::Answered, writes: false, beside: None }
}

/// What is found when others sent this, and the attack was answered so.
fn search(others: &[Request], attack: &[Record]) -> Stolen {
    let mut s = Search::default();
    others.iter().for_each(|r| s.hear(r));
    attack.iter().for_each(|r| s.look(r));
    s.over()
}

/// Kind, name and requests of all that was found.
fn found(s: &Stolen) -> Vec<(String, String, Vec<u64>)> {
    let told = s.told.as_ref().unwrap();
    let of = |f: &Value| {
        let requests = f["requests"].as_array().unwrap().iter().filter_map(Value::as_u64).collect();
        (f["kind"].as_str().unwrap().into(), f["name"].as_str().unwrap_or("").into(), requests)
    };
    told["found"].as_array().unwrap().iter().map(of).collect()
}

fn in_answer(body: &str) -> Vec<(String, String)> {
    let all = search(&[], &[told(7, asks("/x", &[], ""), &[], body)]);
    found(&all).into_iter().map(|(kind, name, _)| (kind, name)).collect()
}

/// Letters and digits that are the same every time.
fn code(n: usize) -> String {
    (0..n).map(|i| b"q7Rk2mZx9TbL4vWc8NfH3sJd6YpG5a"[(i * 7 + i / 30) % 30] as char).collect()
}

fn low(n: usize) -> String {
    code(n).to_ascii_lowercase()
}

fn high(n: usize) -> String {
    code(n).to_ascii_uppercase()
}

fn private_key() -> String {
    let line = |i: usize| code(60 + i)[i..].to_string();
    let kind = ["PRIVATE", "KEY"].join(" ");
    format!("-----BEGIN RSA {kind}-----\n{}\n{}\n-----END RSA {kind}-----", line(1), line(2))
}

#[test]
fn what_looks_like_a_key_is_told_by_its_kind_and_the_name_it_stands_behind() {
    let (pw, long) = (["hunt", "er2!x"].concat(), code(32));
    let jwt = format!("{}.{}.{}", ["ey", "JhbGciOiJIUzI1NiJ9"].concat(), ["ey", "JzdWIiOiI3In0"].concat(), code(43));
    let bcrypt = format!("{}{}", ["$2", "y$10$"].concat(), code(53));
    let cases: Vec<(String, &str, &str)> = vec![
        (format!("APP_ENV=live\nDB_PASSWORD={pw}\nDB_HOST=db\n"), "password", "DB_PASSWORD"),
        (format!("export DB_PASSWORD='two words {pw}'\n"), "password", "DB_PASSWORD"),
        ("DB_PASSWORD=correcthorse\n".into(), "password", "DB_PASSWORD"),
        (format!("{{\"file\":\"A=1\\nDB_PASSWORD={pw}\\nB=2\\n\"}}"), "password", "DB_PASSWORD"),
        (format!("<?php\ndefine('DB_PASSWORD', '{pw}');\n"), "password", "DB_PASSWORD"),
        (format!("$db_password = \"{pw}\";"), "password", "db_password"),
        (format!("  'password' => '{pw}',"), "password", "password"),
        (format!("Array\n(\n    [password] => {pw}\n)"), "password", "password"),
        (format!("array(1) {{\n  [\"password\"]=>\n  string(9) \"{pw}\"\n}}"), "password", "password"),
        (format!("{{\"db\": {{\"dbPassword\": \"{pw}\"}}}}"), "password", "dbPassword"),
        (format!("{{\"settings\": \"{{\\\"smtpPass\\\":\\\"{pw}\\\"}}\"}}"), "password", "smtpPass"),
        (format!("database:\n  password: {pw}\n"), "password", "password"),
        (format!("spring.datasource.password = {pw}\n"), "password", "spring.datasource.password"),
        (format!("<db><password>{pw}</password></db>"), "password", "password"),
        (format!("<html><td class=\"e\">DB_PASSWORD </td><td class=\"v\">{pw} </td>"), "password", "DB_PASSWORD"),
        (format!("<html><input type=\"text\" name=\"smtp_password\" value=\"{pw}\">"), "password", "smtp_password"),
        (format!("<html><input value=\"{pw}\" type=\"password\" name=\"smtp_pw\">"), "password", "smtp_pw"),
        (format!("<html><pre>&#039;password&#039; =&gt; &#039;{pw}&#039;</pre>"), "password", "password"),
        (format!("CLIENT_SECRET={long}"), "secret", "CLIENT_SECRET"),
        (format!("{{\"apiKey\": \"{long}\"}}"), "api-key", "apiKey"),
        (format!("define('LOGGED_IN_KEY', '{long} |x#');"), "api-key", "LOGGED_IN_KEY"),
        (format!("{{\"access_token\": \"{long}\"}}"), "token", "access_token"),
        (format!("Authorization: Bearer {long}"), "token", "Authorization"),
        (format!("{{\"session_id\":\"{long}\"}}"), "session", "session_id"),
        (format!("(3,'ana','{bcrypt}')"), "password-hash", ""),
        (format!("define('GH', '{}{}')", ["gh", "p_"].concat(), code(36)), "github-token", "GH"),
        (format!("{{\"password_hash\": \"{bcrypt}\"}}"), "password-hash", "password_hash"),
        (format!("DATABASE_URL=mysql://shop:{pw}@db:3306/shop"), "address-with-password", "DATABASE_URL"),
        (format!("connecting to redis://:{pw}@cache"), "address-with-password", ""),
        (private_key(), "private-key", ""),
        (format!("{{\"key\": \"{}\"}}", private_key().replace('\n', "\\n")), "private-key", "key"),
        (format!("got {jwt} from it"), "signed-token", ""),
        (format!("id: {}{}", ["AK", "IA"].concat(), high(16)), "aws-key", "id"),
        (format!("GH={}{}", ["gh", "p_"].concat(), code(36)), "github-token", "GH"),
        (format!("GH={}{}", ["git", "hub_pat_"].concat(), code(60)), "github-token", "GH"),
        (format!("GL={}{}", ["gl", "pat-"].concat(), code(20)), "gitlab-token", "GL"),
        (format!("STRIPE_SECRET={}{}", ["sk_", "live_"].concat(), code(24)), "stripe-key", "STRIPE_SECRET"),
        (format!("slack: {}{}", ["xo", "xb-"].concat(), low(24)), "slack-token", "slack"),
        (format!("maps = {}{}", ["AI", "za"].concat(), code(35)), "google-key", "maps"),
        (format!("ai: {}{}", ["sk-", "ant-"].concat(), code(40)), "model-key", "ai"),
    ];
    for (i, (body, kind, name)) in cases.iter().enumerate() {
        let all = in_answer(body);
        assert!(all == [(kind.to_string(), name.to_string())], "case {i}, {kind} behind {name:?}: {all:?}");
    }
    let words: BTreeSet<&str> = cases.iter().map(|(_, kind, _)| *kind).collect();
    let all: BTreeSet<&str> = Kind::ALL.iter().filter(|k| !k.known()).map(|k| k.words().0).collect();
    assert_eq!(words, all, "every kind has a case");
}

#[test]
fn what_only_reminds_of_a_key_is_not_told() {
    let long = code(32);
    let google = format!("{}{}", ["AI", "za"].concat(), code(35));
    let cases = [
        "<html><label>Password:</label><input type=\"password\" name=\"password\" value=\"\"></html>".to_string(),
        "<html><p>Password: required</p><p>Forgot password? Reset it</p>".into(),
        "<html><input type=\"submit\" name=\"change_password\" value=\"Change\">".into(),
        "<html><input type=\"password\" placeholder=\"Your password\" autocomplete=\"current-password\">".into(),
        "Password: ".into(),
        "DB_PASSWORD=\nDB_HOST=db\n".into(),
        "DB_PASSWORD=\"\"\n".into(),
        "DB_PASSWORD=changeme\nAPI_SECRET=your_secret_here\nTOKEN=xxxxxxxxxxxxxxxxxxxx".into(),
        "DB_PASSWORD=${DB_PASS}\nAPP_KEY=<insert the key here, 32 letters>\nX_TOKEN=********************".into(),
        "define('AUTH_KEY', 'put your unique phrase here');".into(),
        "'password' => env('DB_PASSWORD', ''),".into(),
        "$password = $_POST['password']; $pass = getenv(\"DB_PASSWORD\");".into(),
        "if (password == other.password) { password = form.password.value; }".into(),
        "{\"errors\": {\"password\": \"too_short\", \"token\": \"invalid\", \"secret\": \"is required, always\"}}"
            .into(),
        "{\"password\": {\"type\": \"string\"}, \"password_min_length\": 12, \"password\": \"Passwort\"}".into(),
        "{\"usage\": {\"max_tokens\": 4096, \"token_type\": \"bearer\", \"password_url\": \"/account/reset1\"}}".into(),
        format!("<html><input type=\"hidden\" name=\"csrf_token\" value=\"{long}\">"),
        format!("<html><meta name=\"csrf-token\" content=\"{long}\">"),
        format!("<html><input type=\"hidden\" name=\"_token\" value=\"{long}\">"),
        format!("<html><script>var token = \"{long}\", xsrfToken = '{long}';</script>"),
        format!("{{\"csrfToken\": \"{long}\", \"next_page_token\": \"{long}\", \"publicKey\": \"{long}\"}}"),
        format!("<html><script src=\"https://maps.googleapis.com/maps/api/js?key={google}\"></script>"),
        format!("firebase({{apiKey: \"{google}\", authDomain: \"shop.example\"}})"),
        format!("{}{}", ["AK", "IA"].concat(), "IOSFODNN7EXAMPLE"),
        format!("{}{}", ["gh", "p_"].concat(), "x".repeat(36)),
        format!("say -----BEGIN {} KEY----- and then the key", "PRIVATE"),
        "https://shop.example:8080/a@b and ftp://ana@files and http://user:password@host".into(),
        format!("commit {} of {}", low(40), long),
        "the compass keyboard, a tokenizer: fast2 and passengers=12345 monkey=banana7banana7".into(),
    ];
    for (i, body) in cases.iter().enumerate() {
        let all = in_answer(body);
        assert!(all.is_empty(), "case {i}: {all:?}");
    }
}

#[test]
fn what_others_were_seen_to_use_is_known_wherever_it_stands() {
    let (session, pw, token) = (low(26), ["lab", "only"].join("-"), code(30));
    let api = ["shop", "key9"].join("-");
    let basic = format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("rpc:{api}")));
    let others = [
        asks("/", &[("Cookie", &format!("theme=dark-blue2; PHPSESSID={session}"))], ""),
        asks("/login", &[("Content-Type", "application/x-www-form-urlencoded")], &format!("user=ana&password={pw}")),
        asks("/api", &[("Authorization", &format!("Bearer {token}"))], ""),
        asks("/rpc", &[("Authorization", &basic)], ""),
        asks("/mine", &[], &format!("{{\"new_password\": \"{pw}<&\\\"7\"}}")),
        asks("/form", &[], "csrf_token=c5rf-c0de-that-is-l0ng&password=order"),
    ];
    let page = format!(
        "<html>people: ana {pw}, sess_{session} no, {session};\n<td>{pw}&lt;&amp;&quot;7</td> dark-blue2 \
         c5rf-c0de-that-is-l0ng, an order\napi {api}"
    );
    let file = format!("SMTP_PASSWORD=order\nPASSWORD={pw}\n");
    let attack = [
        told(3, asks("/a", &[], ""), &[], page),
        told(4, asks("/b", &[], ""), &[("X-Upstream-Auth", &token)], file),
        told(5, asks("/c", &[], ""), &[], "nothing of it"),
    ];
    let all = found(&search(&others, &attack));
    let is = |kind: &str, name: &str, no: &[u64]| (kind.to_string(), name.to_string(), no.to_vec());
    let expected = [
        is("visitor-password", "", &[3]),
        is("visitor-password", "PASSWORD", &[4]),
        is("visitor-password", "SMTP_PASSWORD", &[4]),
        is("visitor-session", "", &[3]),
        is("visitor-key", "X-Upstream-Auth", &[4]),
    ];
    assert!(all == expected, "{all:?}");
}

#[test]
fn what_the_intruder_had_themself_is_not_stolen_and_what_they_used_only_later_is() {
    let (own, theirs, pw) = (code(28), low(30), ["my", "0wn-pass"].concat());
    let victim = asks("/", &[("Cookie", &format!("sid={theirs}"))], "");
    let page = format!("{{\"sid\": \"{own}\", \"password\": \"{pw}\"}}");
    let sends = |cookie: &str, body: &str| asks("/x", &[("Cookie", cookie)], body);
    let given = [("Set-Cookie", format!("sid={own}; Path=/"))];
    let given: Vec<(&str, &str)> = given.iter().map(|(k, v)| (*k, v.as_str())).collect();
    // The server gives them a session with the same answer, or they have it already. And they typed that password.
    for (i, request) in [sends("a=b", &format!("password={pw}")), sends(&format!("sid={own}"), &format!("p={pw}"))]
        .into_iter()
        .enumerate()
    {
        let given = if i == 0 { given.as_slice() } else { &[] };
        let all = found(&search(&[], &[told(3, request, given, page.clone())]));
        assert!(all.is_empty(), "case {i}: {all:?}");
    }
    // They take somebody's session, and go on with it.
    let dump = told(3, asks("/x", &[], ""), &[], format!("rows: {theirs}"));
    let used = told(9, sends(&format!("sid={theirs}"), ""), &[], format!("hello {theirs}"));
    let all = found(&search(&[victim], &[dump, used]));
    assert!(all == [("visitor-session".into(), "rows".into(), vec![3])], "{all:?}");
}

#[test]
fn a_token_given_to_somebody_who_signs_in_is_their_own_and_a_list_of_them_is_not() {
    let (a, b) = (code(30), low(30));
    let signs_in = || asks("/login", &[], "user=eve&password=x");
    let given = format!("{{\"access_token\": \"{a}\", \"refresh_token\": \"{b}\"}}");
    assert!(found(&search(&[], &[told(3, signs_in(), &[], given.clone())])).is_empty());
    assert_eq!(found(&search(&[], &[told(3, asks("/dump", &[], ""), &[], given)])).len(), 2);
    let rows: Vec<Value> = (0..5).map(|i| json!({"token": format!("{}{i}", &a[i..])})).collect();
    let all = search(&[], &[told(3, signs_in(), &[], json!({"rows": rows}).to_string())]);
    assert_eq!(found(&all).len(), 1);
    assert_eq!(all.told.unwrap()["found"][0]["count"], 5, "each of them is one to change");
}

#[test]
fn an_answer_that_nobody_can_read_is_told_as_such() {
    let file = format!("DB_PASSWORD={}\n", ["hunt", "er2!x"].concat());
    let gzip = |text: &[u8]| {
        let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        out.write_all(text).unwrap();
        out.finish().unwrap()
    };
    let whole = gzip(file.as_bytes());
    let request = || asks("/x", &[], "");
    let coded = |how: &'static str, body: Vec<u8>| told(3, request(), &[("Content-Encoding", how)], body);
    let wrapped = base64::engine::general_purpose::STANDARD.encode(format!("{file}{}", "# a note\n".repeat(20)));
    let mut silent = told(3, request(), &[], "");
    (silent.fate, silent.response.status) = (Fate::Unknown, 0);
    let cases = [
        ("gzip", coded("gzip", whole.clone()), 1, false),
        ("a packed file", told(3, request(), &[], whole.clone()), 1, false),
        ("base64", told(3, request(), &[], format!("<html>{wrapped}")), 1, false),
        ("cut off", coded("gzip", whole[..whole.len() - 9].to_vec()), 1, true),
        ("not gzip", coded("gzip", file.clone().into_bytes()), 0, true),
        ("brotli", coded("br", file.clone().into_bytes()), 0, true),
        ("an archive", told(3, request(), &[], [b"PK\x03\x04", &whole[..]].concat()), 0, true),
        ("a stream", told(3, request(), &[("Content-Type", "text/event-stream")], ""), 0, true),
        ("no answer", silent, 0, true),
        ("large", told(3, request(), &[], format!("{file}{}", "a line\n".repeat(LARGE / 6))), 1, true),
    ];
    for (name, attack, keys, unread) in cases {
        let all = search(&[], &[attack]);
        assert_eq!(found(&all).len(), keys, "{name}");
        let said = all.told.unwrap();
        assert_eq!(said["unread"], if unread { json!([3]) } else { json!([]) }, "{name}");
        assert_eq!(lines(&said).concat().contains("request 3 could not be read"), unread, "{name}");
    }
}

/// `ana:her-password:her-token` in a dump: what stands before the token is no name of it.
#[test]
fn another_value_or_somebody_is_no_name() {
    let (session, pw) = (low(26), ["hunt", "er2x"].concat());
    let others = [asks("/", &[("Cookie", &format!("sid={session}"))], "")];
    for (i, (row, name)) in [
        (format!("ana:{pw}:{session}"), ""),
        (format!("ana:{pw}: {session}"), ""),
        (format!("ana, {pw}, {session}"), ""),
        (format!("('ana', '{pw}', '{session}')"), ""),
        (format!("sid:{session}"), "sid"),
        (format!("  last: {session}"), "last"),
        (format!("{{\"last\":\"{session}\"}}"), "last"),
        (format!("{{\"a\": 1, \"last\": \"{session}\"}}"), "last"),
    ]
    .into_iter()
    .enumerate()
    {
        let all = found(&search(&others, &[told(3, asks("/x", &[], ""), &[], format!("rows\n{row}\n"))]));
        assert!(all == [("visitor-session".into(), name.to_string(), vec![3])], "row {i} is told under another name");
    }
}

/// The names stand in a report that others read, and somebody who broke in may have chosen them.
#[test]
fn a_name_holds_no_value_and_no_order() {
    let value = code(30);
    let (session, long, pw) = (low(26), "a-very-".repeat(20), ["hunt", "er2x"].join("-"));
    let others = [asks("/", &[("Cookie", &format!("sid={session}"))], ""), asks("/", &[], &format!("password={pw}"))];
    let body = format!(
        "{{\"{pw}\": \"{pw}\", \"{session}\": \"{session}\", \"{value}_token\": \"{value}\", \"{long}token\": \"{value}7\"}}\n\u{1b}[8m\
         rm -rf / password=\"{}\"",
        ["hunt", "er2!x"].concat()
    );
    let s = search(&others, &[told(3, asks("/x", &[], ""), &[], body)]);
    let all = found(&s);
    assert!(all.len() >= 3);
    for (i, (_, name, _)) in all.iter().enumerate() {
        assert!(![&session, &value, &pw].iter().any(|v| name.contains(*v)), "name {i} has a value in it");
        assert!(name.len() <= 40 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b)), "name {i}");
    }
}

fn ask(attack: &str) -> PatchAsk {
    PatchAsk {
        from: Start::Now,
        swap: false,
        accept: Vec::new(),
        attack: Rule::attack(attack).unwrap(),
        accepting: String::new(),
        attacking: attack.into(),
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

/// From the journal to every form that a report has. Beside the list a report tells what the attack was answered, and
/// that is where the values stood until now.
#[tokio::test]
async fn no_value_and_no_part_of_one_is_left_in_anything_that_is_told() {
    let dir = std::env::temp_dir().join(format!("uchron-stolen-{}", std::process::id()));
    let shop = closed().await;
    let (_gate, flow) = watched(&shop, &dir).await;
    let journal = flow.gate.journal();
    let (pw, api, session) = (["corr3ct", "horse", "b4ttery"].join("-"), code(32), low(26));
    let key = private_key();
    let file = format!("DB_PASSWORD={pw}\nAPI_KEY={api}\nlast: {session}\n{key}\n");
    let other = asks("/", &[("Cookie", &format!("KB_SID={session}"))], "");
    let answers = [
        (&other, "hello".to_string()),
        (&asks("/leak", &[], ""), file.clone()),
        (&asks("/leak", &[], ""), "bye".into()),
    ];
    for (no, (request, answer)) in answers.iter().enumerate() {
        let no = no as u64;
        journal.request(no, Some(5.0), 0.0, false, request, "shop").unwrap();
        journal.answer(no, Some(5.0), 0.0, &told(no, asks("/", &[], ""), &[], answer.as_str()).response, None);
    }
    let mut s = flow.stolen(&ask("path:/leak"), 0).await;
    let part = &pw[4..15];
    let cut = format!("{}…0a1b2c3d", &file[..20]);
    let lost = format!(
        "shop-control-3 answered too much otherwise by request 5, first at request 1, GET /leak: {file:?} became \"\""
    );
    let ran = s.hushed(Err(lost.into())).map(|_| ()).unwrap_err().to_string();
    assert!(ran.starts_with("shop-control-3 answered too much"), "uchron's own words stay");
    let change = json!({"no": 7, "method": "GET", "target": format!("/?sid={session}"), "first": [part, "x"],
        "told": [[cut, "x"], [format!("was ({}) then", &pw[8..]), "x"]]});
    let long = json!({"no": 9, "method": api, "target": format!("/{}?sid={}", "a".repeat(100), &session[..14])});
    let mut r = json!({"machine": "shop", "run": 4, "fine": false, "why": ran, "point": "pnt_1", "point_at": 5.0,
        "patch": {"command": format!("sed s/{pw}/new/"), "exit": 0, "said": format!("{}{}", &api[20..], " done".repeat(200))},
        "control": {"machine": "shop-control-3", "changed": 0, "replayed": 3, "changes": [change, long, {"no": 10, "method": pw[..6]}], "agreed": [change]},
        "candidate": {"replayed": 3, "groups": [{"what": format!("GET /?sid={session}"), "count": 1, "status": [200, 200],
            "requests": [7, 8], "first": 7, "example": [format!("x {api}"), "y"], "accept": format!("change:x {api}=>y")}]},
        "attack": {"named": "path:/leak", "requests": [1, 2], "fended": [1, 2], "unsure": [1], "undone": 0, "became": [
            {"no": 1, "status": [200, 200], "told": [[part, "no"], [cut, "no"]], "example": [part, "no"],
             "both": {"same": 1, "words": 9, "was": file, "now": format!("{file} no"), "like": [part]}},
            {"no": 2, "status": [200, 403], "told": [["status 200", "status 403"]], "example": ["status 200", "status 403"]},
            {"no": 1, "status": [200, 403], "told": [["status 200", "status 403"]], "example": ["status 200", "status 403"]}]},
        "against": [format!("it would have been sent elsewhere ({pw} is 7)")], "steps": [[0.1, format!("so: {pw:?}")]]});
    s.tell(&mut r);
    let _ = std::fs::remove_dir_all(&dir);
    let is = |kind: &str, name: &str| (kind.to_string(), name.to_string(), vec![1]);
    let expected =
        [is("visitor-session", "last"), is("private-key", ""), is("password", "DB_PASSWORD"), is("api-key", "API_KEY")];
    assert!(found(&s) == expected, "{:?}", found(&s));
    let (text, page) = (report::text(&r), html::page(&r));
    let parts = pw.split('-').chain([&api[..12], &api[20..], &session[..10], &key[40..60], pw.as_str()]);
    for (i, value) in parts.enumerate() {
        for (form, told) in [("text", &text), ("html", &page), ("json", &r.to_string()), ("error", &ran)] {
            assert!(!told.contains(value), "part {i} of a value stands in the {form}");
        }
    }
    for told in [&text, &page] {
        assert!(told.contains("DB_PASSWORD: a password, by its name, in the answer to request 1"));
        assert!(told.contains("There may be others"));
    }
    assert_eq!(r["candidate"]["groups"][0]["accept"], "7,8", "a rule that is still good for the same answers");
    assert_eq!(r["attack"]["became"][1]["told"][0][0], "status 200", "an answer without a key is told as it was");
    assert!(r["attack"]["became"][2].get("both").is_none(), "nothing is put in where nothing was");
    assert_eq!(r["control"]["machine"], "shop-control-3");
    let methods: Vec<&Value> = (0..3).map(|i| &r["control"]["changes"][i]["method"]).collect();
    assert!(methods[0] == "GET" && methods[1] != &api && methods[2] != &pw[..6], "a method may be a key: {methods:?}");
    // Nothing is taken out when nothing was stolen, and the list says what it is worth.
    let mut nothing = search(&[], &[told(1, asks("/x", &[], ""), &[], "saved")]);
    let mut same =
        json!({"why": "a (b)", "attack": {"became": [{"no": 1, "told": [["a", "b"]], "example": ["a", "b"]}]}});
    let before = same.clone();
    nothing.tell(&mut same);
    let said = lines(&same["stolen"]).concat();
    assert!(said.contains("no key was found") && said.contains("no proof that none was stolen"), "{said}");
    same.as_object_mut().unwrap().remove("stolen");
    assert_eq!(same, before);
}

#[test]
fn a_report_from_before_there_was_a_list_and_one_whose_list_failed_can_be_read() {
    let mut r = json!({"machine": "shop", "run": 4, "why": "x", "patch": {}, "control": {}, "candidate": {},
        "attack": {"requests": [1], "became": [{"no": 1, "told": [["a thing", "b"]], "both": {"was": "a thing", "now": "b", "like": []}}]}});
    for told in [report::text(&r), html::page(&r)] {
        assert!(!told.contains("stolen") && !told.contains("Which keys"));
    }
    Stolen::unknown().tell(&mut r);
    assert!(!r.to_string().contains("a thing"), "who knows what stood there");
    for told in [report::text(&r), html::page(&r)] {
        assert!(told.contains("could not look for keys"), "{told}");
    }
}

/// Whoever takes much first, or puts the key behind a lot, must not have it stand in the report that says it was not read.
#[test]
fn of_an_answer_that_was_not_read_to_its_end_nothing_is_told() {
    let key = low(30);
    let report = |no: u64| {
        json!({"why": format!("request {no} was told otherwise: \"DB_PASSWORD={key}\""), "attack": {"requests": [3, 4], "became": [{"no": no, "told": [[format!("DB_PASSWORD={key}"), "no"]],
            "example": [format!("DB_PASSWORD={key}"), "no"],
            "both": {"was": format!("the end: DB_PASSWORD={key}"), "now": format!("still {key}"), "like": []}}]}})
    };
    let at_the_end = format!("{}DB_PASSWORD={key}", "x ".repeat(LARGE / 2));
    let mut s = search(&[], &[told(3, asks("/x", &[], ""), &[], at_the_end)]);
    let mut r = report(3);
    s.tell(&mut r);
    assert!(!r.to_string().contains(&key), "behind what is read of one answer");
    assert_eq!(r["stolen"]["unread"], json!([3]));
    let much = |no| told(no, asks("/x", &[], ""), &[], "y ".repeat(LARGE / 2));
    let mut all: Vec<Record> = (10..10 + ALL as u64 / LARGE as u64).map(much).collect();
    all.push(told(4, asks("/x", &[], ""), &[], format!("DB_PASSWORD={key}")));
    let mut s = search(&[], &all);
    let mut r = report(4);
    s.tell(&mut r);
    assert!(!r.to_string().contains(&key), "behind what is read of all");
    // And where there are more keys than are kept apart, nobody knows them all.
    let many: String = (0..=MOST).map(|n| format!("secret_{n}={}{n:08}\n", low(20))).collect();
    let mut s = search(&[], &[told(3, asks("/x", &[], ""), &[], many)]);
    let mut r = report(3);
    s.tell(&mut r);
    assert!(r["stolen"]["more"] == true && !r.to_string().contains(&key), "one too many");
}

/// An intruder has a say in what they are answered, and may want nobody to hear of it for long, or for good.
#[test]
fn a_text_made_to_be_hard_takes_no_longer_than_others() {
    // One that looks at every place from every place would take minutes for this many.
    let n = 50_000;
    let texts = [
        "key=".repeat(n),
        "password=".repeat(n),
        "password=\"".repeat(n),
        "<password".repeat(n),
        "PRIVATE KEY".repeat(n),
        "-----BEGIN PRIVATE KEY-----".repeat(n / 4),
        "a://".repeat(n),
        "$2y$".repeat(n),
        "eyJa.".repeat(n),
        format!("{}:", "a".repeat(n)),
        format!("password{}", " ".repeat(n)),
        "<td>password</td><td>".repeat(n / 8),
    ];
    let session = low(26);
    let others = [asks("/", &[("Cookie", &format!("sid={session}"))], "")];
    for (i, text) in texts.into_iter().chain([format!("{session} ").repeat(n / 10)]).enumerate() {
        let began = Instant::now();
        search(&others, &[told(3, asks("/x", &[], ""), &[], text)]);
        assert!(began.elapsed() < Duration::from_secs(20), "text {i} took {:?}", began.elapsed());
    }
}

/// A failure in the middle of a text would write a part of it into uchron's log.
#[test]
fn no_text_whatever_makes_it_fail() {
    const PARTS: [&str; 35] = [
        "\u{a0}",
        "\u{202f}",
        "\u{3000}",
        "password",
        "DB_PASSWORD",
        "token",
        "=",
        ":",
        "=>",
        "\"",
        "'",
        "\\",
        "\\n",
        "\n",
        " ",
        "é",
        "\u{1d11e}",
        "<",
        ">",
        "</td>",
        "<td",
        "string(",
        ")",
        "://",
        "@",
        "$2y$",
        "-----BEGIN ",
        "PRIVATE KEY",
        "-----",
        "eyJ",
        ".",
        "&quot;",
        "define(",
        " value=\"",
        "x7x7x7x7x7x7x7",
    ];
    let mut dice = 11u64;
    let mut next = |n: usize| {
        dice = dice.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (dice >> 33) as usize % n
    };
    let others = [asks("/", &[("Cookie", "sid=x7x7x7x7x7x7x7x7é")], "password=\u{1d11e}é7é7")];
    for _ in 0..20_000 {
        let text: String = (0..next(24)).map(|_| PARTS[next(PARTS.len())]).collect();
        let mut s = search(&others, &[told(3, asks("/x", &[], ""), &[("X-Token", &text)], text.clone())]);
        let cut = format!("{}…", text.chars().take(next(20)).collect::<String>());
        let both = json!({"was": cut, "now": cut, "like": []});
        let mut r = json!({"why": text, "said": cut, "attack": {"requests": [3], "became": [{"no": 3, "both": both}]}});
        s.tell(&mut r);
        lines(&r["stolen"]);
    }
}
