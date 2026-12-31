#!/usr/bin/env python3
"""An intruder reads the shop's settings through a hole, and the owner has to hear which keys to change.

    stolen.py [SEED]

The hole gives out any file of a backup: one with a database password, a key, the password of the visitors and somebody's
session in it, and one that only talks of such things. Uchron has to name each key by its kind, its place and the request
that got it, and to say none of them, whatever comes of the patch. The values are other ones with every seed."""
import json
import random
import string
import subprocess
import sys
import threading
import time

from box import SHOP, clear, inside, log, loose_disks, machines, promises
from round import DATA, FILE, HOLE, PORT, UCHRON, begin, close_gate, finish, five_visitors, journal, open_gate, whole
from visitors import Ledger, Visitor, warm_up

LEAK, LEAK_FILE, BACKUP = "/old/backup.php", "/var/www/app/old/backup.php", "/var/www/backup"
PAGE = f"""<?php
header('Content-Type: text/plain');
readfile('{BACKUP}/' . basename($_GET['of'] ?? ''));
"""
# It talks of keys and has none.
NOTES = """Password: ask Ana, she has it.
The token machine in hall 2 is broken, and the secret santa is on Friday.
DB_PASSWORD=
API_KEY=changeme
"""
RELOAD = "pkill -o -USR2 php-fpm"
SAYS_NO = "sed -i '1a http_response_code(403); exit;' {} && ".format
# One for each hole: a patch that closes what --attack does not name changes answers that nobody expects.
NO_LEAK, NO_RENAMING = SAYS_NO(LEAK_FILE) + RELOAD, SAYS_NO(FILE) + RELOAD
RIGHT = SAYS_NO(LEAK_FILE) + NO_RENAMING
# It says no, and gives out the file behind that.
HALF = f"""sed -i "2a echo 'access denied. ';" {LEAK_FILE} && {RELOAD}"""
ROLES = ("control", "candidate", "without", "workbench", "second")
HONEST = "no proof that none was stolen"


def ours():
    return [m for m in machines() if m["name"].startswith(tuple(f"{SHOP}-{role}-" for role in ROLES))]


def run(command, *args):
    """What uchron says, all of it, and how it ended."""
    done = subprocess.run([str(UCHRON), command, SHOP, "--data", str(DATA), *args], capture_output=True, text=True, timeout=1100)
    log(command, "ended with", done.returncode)
    return done.stdout + done.stderr, done.stdout, done.returncode


def report(*args):
    """The newest report in each of its forms."""
    file = DATA / "page.html"
    run("report", "--html", str(file), *args)
    return {"text": run("report", *args)[1], "html": file.read_text(), "json": run("report", "--json", *args)[1]}


def tried(point, attack, patch, *flags):
    said, answer, code = run("patch", "--json", "--from", point, "--attack", ",".join(map(str, attack)), *flags, "--", patch)
    told = report()
    try:
        r = json.loads(answer.strip().splitlines()[-1])
    except (ValueError, IndexError):
        r = {"error": f"no answer: {said[-300:]}"}
    return r | {"exit": code}, {"what patch said": said, **told}


def listed(r):
    return sorted((f["kind"], f["name"], tuple(f["requests"]), f["count"]) for f in (r.get("stolen") or {}).get("found") or [])


def play(seed):
    shop, _ = begin()
    dice, disks = random.Random(seed * 15485863), loose_disks()
    code = lambda n: "".join(dice.choice(string.ascii_letters + string.digits) for _ in range(n - 2)) + "k7"
    intruder = Visitor(66, ("127.0.0.1", PORT), Ledger(), threading.Event())
    get = lambda of: intruder.ask("the leak", "GET", f"{LEAK}?of={of}")
    gate = open_gate()
    try:
        warm_up(Visitor(7, ("127.0.0.1", PORT), Ledger(), threading.Event()))
        ledger = Ledger()
        ana = Visitor(5, ("127.0.0.1", PORT), ledger, threading.Event())
        ana.log_in(), ana.board(1)
        session = max(ana.cookies.values(), key=len)
        values = {"DB_PASSWORD": f"{code(9)}-{code(9)}", "SHIPPING_API_KEY": code(32), "SMTP_PASSWORD": "lab-only", "LAST_SESSION": session}
        settings = "APP_ENV=live\nDB_HOST=db\n" + "".join(f"{name}={value}\n" for name, value in values.items()) + "MAIL_FROM=shop@example.com\n"
        inside(shop, "mkdir", "-p", BACKUP)
        for path, text in ((LEAK_FILE, PAGE), (f"{BACKUP}/settings.env", settings), (f"{BACKUP}/notes.txt", NOTES)):
            inside(shop, "sh", "-c", f"cat >{path} && chmod 644 {path}", stdin=text.encode())
        go_home = five_visitors(ledger, 3.0, seed)
        time.sleep(3)
        point = json.loads(run("point")[1].strip().splitlines()[-1]).get("point", "")
        time.sleep(3)
        got = [get("settings.env")[1].decode(), get("notes.txt")[1].decode()]
        renamed = intruder.ask("the hole", "POST", HOLE, {"id": 2, "title": "an intruder was here"})[0]
        ana.board(1)
        time.sleep(4)
        asked = journal()[0]
        find = lambda target: next(no for no, q in asked.items() if q["u"] == target)
        leak, notes, hole = find(f"{LEAK}?of=settings.env"), find(f"{LEAK}?of=notes.txt"), find(HOLE)
        results = {
            "empty": tried(point, [leak, notes], "true"),
            "half": tried(point, [leak, notes], HALF),
            "ordinary": tried(point, [hole], NO_RENAMING),
        }
        # An agent hears what it always heard, and of the list nothing.
        (DATA / "answer.txt").write_text(f"```patch\n{NO_LEAK}\n```\n")
        mended, _, mend_exit = run("mend", "--from", point, "--attack", f"{leak},{notes}", "--tries", "1", "--agent", f"cat >/dev/null; cat {DATA}/answer.txt")
        of_mend = report()
        heard = "\n".join(p.read_text() for p in sorted((DATA / "mends").glob("*/*-told.txt")))
        results["swap"] = tried(point, [leak, notes, hole], RIGHT, "--swap")
        time.sleep(3)
        go_home()
        right = results["swap"][0]
        new = next((m["id"] for m in machines() if m["name"] == (right.get("candidate") or {}).get("machine")), None)
        after, again = promises(ledger.promised, new or shop), get("settings.env")[0]
        asked, answered = journal()
        left, disks_left = [m["name"] for m in ours()], loose_disks() - disks
    finally:
        close_gate(gate)
        clear()
    outputs = {f"{name}: {form}": text for name, (_, all_) in results.items() for form, text in all_.items()}
    outputs |= {f"mend: {form}": text for form, text in of_mend.items()} | {"mend: what it said": mended, "mend: what the agent heard": heard}
    outputs |= {p.name: p.read_text() for p in (DATA / "reports").glob("run-*.json")} | {"uchron's log": (DATA / "watch.log").read_text()}
    # Not a half of one, either.
    parts = {f"{name}, {which}": part for name, v in values.items() for which, part in (("whole", v), ("begin", v[:8]), ("end", v[-8:]))}
    leaked = sorted(f"{name} in {where}" for where, text in outputs.items() for name, part in parts.items() if part in text)
    print(results["half"][1]["text"])
    expected = sorted([("password", "DB_PASSWORD", (leak,), 1), ("api-key", "SHIPPING_API_KEY", (leak,), 1),
                       ("visitor-password", "SMTP_PASSWORD", (leak,), 1), ("visitor-session", "LAST_SESSION", (leak,), 1)])
    lists = {name: listed(r) for name, (r, _) in results.items()}
    named = lambda text: all(name in text and f"in the answer to request {leak}" in text for name in values)
    reports = {name: r for name, (r, _) in results.items()}
    ordinary, told_of_it = results["ordinary"]
    kept = json.loads(of_mend["json"])
    return {
        "no visitor's request failed": not ledger.failed and asked.keys() == answered.keys(),
        "the intruder got the file with every key, and one with none": all(v in got[0] for v in values.values()) and got[1] == NOTES and renamed == 200,
        "L8 each key is named by its kind, its place and the request that got it": lists["empty"] == expected,
        "L8 also when the patch lets half of it through, and when it goes in": lists["half"] == lists["swap"] == expected,
        "L8 a person reads the same, as text and as a page": all(named(results[name][1][form]) for name in ("empty", "half", "swap") for form in ("text", "html")),
        "L8 the request that got nothing secret adds nothing, and was read": all(notes not in no for all_ in lists.values() for _, _, no, _ in all_)
            and all(r["stolen"]["unread"] == [] and r["stolen"]["answers"] >= 2 for name, r in reports.items() if name != "ordinary"),
        "L9 no key, and no half of one, stands in a report, a page, a log or what an agent hears": not leaked and len(outputs) > 20 and len(heard) > 1000,
        "an attack that got no key has an empty list, and it says what that is worth": lists["ordinary"] == [] and ordinary["stolen"]["answers"] == 1
            and all(HONEST in told_of_it[form] for form in ("text", "html")),
        "the list is no reason for or against a patch": [reports[n]["exit"] for n in ("empty", "half", "ordinary", "swap")] == [3, 3, 0, 0]
            and "still open" in " ".join(reports["empty"]["against"]) and "most of what it got" in " ".join(reports["half"]["against"]),
        "the agent's patch passed, its report on the disk has the list, and neither the agent nor mend tells it": mend_exit == 0
            and listed(kept) == expected and not any(w in text for w in ("left with the answers", "SMTP_PASSWORD: a password") for text in (heard, mended)),
        "the patch is in and the hole is closed": reports["swap"].get("swapped") is True and again == 403,
        "no visitor waited longer than ten seconds for the swap": 0 < (right.get("visitors_waited_ms") or 0) <= 10_000,
        "every promise is kept, once": whole(after),
        "only the machine that answers is left": len(left) == 1 and len(disks_left) == 1,
    }, {"kind": "stolen", "seed": seed, "requests": ledger.requests, "failed": ledger.failed[:3], "promises": after, "leaked": leaked[:20],
        "lists": lists, "stolen": {name: r.get("stolen") for name, r in reports.items()}, "why": {name: r.get("why") or r.get("error") for name, r in reports.items()},
        "exits": [r["exit"] for r in reports.values()] + [mend_exit], "seconds": [r.get("seconds") for r in reports.values()], "looked_through": len(outputs),
        "replayed": [(r.get("control") or {}).get("replayed") for r in reports.values()], "visitors_waited_ms": right.get("visitors_waited_ms")}


if __name__ == "__main__":
    finish(*play(int(sys.argv[1]) if len(sys.argv) > 1 else 1))
