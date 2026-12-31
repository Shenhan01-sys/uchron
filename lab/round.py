#!/usr/bin/env python3
"""One round of the lab: five visitors use the shop through uchron's gate while one `uchron patch` command does the rest.

    round.py broken     the update Ubuntu pulled back (nginx 7.16): uchron must refuse it, and visitors never meet it
    round.py good       the update that works (nginx 7.18): uchron must swap it in, and `uchron undo` must swap back
    round.py past       an intruder came through a hole, and only then the patch: put in from a point before that, it
                        must undo what the intruder did and keep everything the visitors did

Every check is printed, and the round's result is added to results.jsonl. The twins are never touched, only read."""
import contextlib
import json
import os
import re
import subprocess
import sys
import threading
import time
from pathlib import Path

from box import (LAB, LEDGER, SHOP, TWINS_NET, UCHRON, arch, clear, gets_out, ledger_says, log, loose_disks, machines,
                 open_shop, promises, vx, wait_port, ways_out)
from visitors import Ledger, Visitor, warm_up

PORT, DATA = 8090, Path("/tmp/uchron-lab")
UPDATE = {"broken": "7.16", "good": "7.18"}
HOLE, FILE = "/old/rename.php", "/var/www/app/old/rename.php"
# Closes the hole as anybody would, asks who is calling, and has PHP read the file again.
CLOSE_HOLE = (f"sha256sum {FILE} && "
              f"""sed -i "1a if ((\\$_SERVER['HTTP_X_KEY'] ?? '') !== 'lab-only-key') {{ http_response_code(403); exit; }}" {FILE} && """
              f"pkill -o -USR2 php-fpm && sha256sum {FILE}")


def uchron(command, *args):
    running = subprocess.Popen([str(UCHRON), command, SHOP, "--data", str(DATA), *args], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    said = []

    def listen():
        for line in filter(str.strip, running.stderr):
            said.append(line)
            log(line.rstrip()[:240])

    listener = threading.Thread(target=listen, daemon=True)
    listener.start()
    told, code = running.stdout.read(), running.wait(1100)
    listener.join(10)
    try:
        return json.loads(told.strip().splitlines()[-1]) | {"exit": code}
    except (ValueError, IndexError):
        return {"error": f"no answer: {''.join(said)[-300:]}", "exit": code}


def open_gate(*flags):
    """`uchron watch` in front of the shop, answering on PORT."""
    gate = subprocess.Popen([str(UCHRON), "watch", SHOP, "--listen", f"127.0.0.1:{PORT}", "--data", str(DATA),
                             "--twins-net", TWINS_NET, *flags], stderr=(DATA / "watch.log").open("a"))
    until = time.time() + 300  # it opens when the machine has a first point, and that takes seconds for each gigabyte
    while gate.poll() is None and time.time() < until:
        with contextlib.suppress(RuntimeError):
            wait_port("127.0.0.1", PORT, 1)
            return gate
    raise RuntimeError("the gate did not open: " + (DATA / "watch.log").read_text()[-300:])


def close_gate(gate):
    gate.terminate()
    gate.wait(20)


def package(kind):
    """The update as Ubuntu published it. The shop has never seen it: uchron carries it into the twin."""
    return next((LAB / "parts").glob(f"nginx_1.24.0-2ubuntu{UPDATE[kind]}_{arch()}.deb"))


def update(kind):
    """Unpacks Ubuntu's own package over the running one, and prints the server's fingerprint before and after."""
    nginx = "/usr/sbin/nginx"
    return (f"sha256sum {nginx} && nginx -s stop; "
            "for i in $(seq 100); do pgrep -x nginx >/dev/null || break; sleep 0.1; done; "
            f"dpkg-deb -x {package(kind).name} / && nginx && sha256sum {nginx}")


def watch_nets(seen, stop, roles=("control", "candidate"), shops=(SHOP,)):
    """Reads every twin's way out from the API while it lives: uchron's own word for it is not enough."""
    while not stop.is_set():
        for m in machines():
            if m["name"].startswith(tuple(f"{shop}-{role}-" for shop in shops for role in roles)) and m["id"] not in seen:
                try:
                    nets = [d for d in vx("machine", "get", m["id"])["shape"]["devices"] if d.get("kind") == "net"]
                except RuntimeError as gone:
                    # Cleared away since the list was made. Whoever dies of that sees none of the later ones either.
                    if '"failure":"missing"' not in str(gone):
                        raise
                    log(f"nobody saw the way out of {m['name']}: it was cleared away before it could be asked")
                    continue
                seen[m["id"]] = [m["name"], [n.get("egress") for n in nets]]
        stop.wait(0.1)  # a twin may be gone within a second of its birth


def written():
    """Every line of the journal. The gate may be in the middle of the last one, and what no point needs is a hole by now."""
    whole = (DATA / "journal.jsonl").read_bytes().rpartition(b"\n")[0].lstrip(b"\0")
    return [json.loads(line) for line in whole.splitlines()]


def journal():
    lines = written()
    return {l["no"]: l for l in lines if l["k"] == "q"}, {l["no"]: l for l in lines if l["k"] == "a"}


def with_requests_since(least=3):
    """A new point, once visitors asked for something since: twins are there so soon that nobody may have come by."""
    point = uchron("point").get("point", "")
    first = max(journal()[0], default=0)
    for _ in range(60):
        if len([no for no in journal()[1] if no > first]) >= least:
            break
        time.sleep(0.5)
    return point


def intrude(title):
    """Somebody who never logged in renames an archived task through the shop's hole. The answer's status."""
    intruder = Visitor(66, ("127.0.0.1", PORT), Ledger(), threading.Event())
    return intruder.ask("the hole", "POST", HOLE, {"id": LEDGER[0], "title": title})[0]


def begin(open_it=open_shop):
    """An empty lab, and a shop that has just opened: its machine id and address."""
    clear()
    subprocess.run(["rm", "-rf", str(DATA)], check=True)
    DATA.mkdir(parents=True)
    return open_it()


def five_visitors(ledger, pause, seed, kind=Visitor):
    """Five people who come in through the gate, and what sends them home."""
    leave = threading.Event()
    people = [kind(n, ("127.0.0.1", PORT), ledger, leave, pause, seed) for n in range(5)]
    [p.start() for p in people]

    def go_home():
        leave.set()
        [p.join(150) for p in people]

    return go_home


def whole(p):
    """Whether every promise is kept, once."""
    return bool(p) and p["promised"] > 0 and p["missing"] == p["doubled"] == 0


def play(kind, seed, pause):
    shop, ip = begin()
    out_before, disks = ways_out(shop), loose_disks()
    gate = open_gate()
    try:
        warm_up(Visitor(7, ("127.0.0.1", PORT), Ledger(), threading.Event()))
        ledger = Ledger()
        go_home = five_visitors(ledger, pause, seed)
        log(f"the shop is open at {ip}, five visitors came in")
        time.sleep(10)
        how = ["--from", "now", "--with", str(package(kind)), "--", update(kind)] if kind in UPDATE else None
        if kind == "past":
            point = uchron("point").get("point", "")
            time.sleep(4)
            log("an intruder renames an archived task:", intrude("an intruder was here"))
            time.sleep(6)
            how = ["--from", point, "--accept", f"path:{HOLE}", "--", CLOSE_HOLE]
        seen, stop = {}, threading.Event()
        watcher = threading.Thread(target=watch_nets, args=(seen, stop), daemon=True)
        watcher.start()
        report = uchron("patch", "--json", "--swap", *how)
        stop.set()
        watcher.join(10)
        control, candidate = report.get("control") or {}, report.get("candidate") or {}
        swapped, undone, on_candidate, new = report.get("swapped") is True, {}, None, None
        time.sleep(8 if swapped else 3)
        if swapped:
            new = next(m["id"] for m in machines() if m["name"] == candidate["machine"])
            out_after = {"new": [ways_out(new), gets_out(new)], "old": [ways_out(shop), gets_out(shop)]}
            on_candidate = promises(dict(ledger.promised), new)
        if kind == "good" and swapped:
            undone = uchron("undo")
            time.sleep(4)
        go_home()
        page = subprocess.run([str(UCHRON), "report", SHOP, "--data", str(DATA)], capture_output=True, text=True).stdout
        serving = uchron("status").get("machine")
        asked, answered = journal()
        after = promises(ledger.promised, new if kind == "past" and new else shop)
        if kind == "past" and new:
            told = {"old": ledger_says(shop), "new": ledger_says(new), "again": intrude("an intruder came back")}
        out_end = ways_out(shop)
        twins_left = [m["name"] for m in machines() if m["name"].startswith((f"{SHOP}-control-", f"{SHOP}-candidate-"))]
        disks_left = loose_disks() - disks
    finally:
        close_gate(gate)
        clear()
    prints = re.findall(r"\b[0-9a-f]{64}\b", (report.get("patch") or {}).get("said", ""))
    print(page)
    checks = {
        "no visitor's request failed": not ledger.failed and asked.keys() == answered.keys(),
        "the patch really changed the file": len(prints) >= 2 and prints[0] != prints[-1],
        "the control twin answered exactly like the shop": control.get("changed") == 0 and control.get("replayed", 0) > 0,
        "neither twin had a way out": len(seen) == 2 and all(out and not any(out) for _, out in seen.values()),
        "every promise is kept, once": whole(after),
    }
    if swapped:
        checks["the new machine has the shop's way out"] = out_after["new"] == [out_before, True]
        checks["the replaced shop is shut in"] = out_after["old"] == [[False] * len(out_before), False]
        checks["the patched machine kept every promise, once"] = whole(on_candidate)
    if kind == "past":
        came = sorted(n for n, q in asked.items() if q["u"] == HOLE)[:1]
        groups = candidate.get("groups") or []
        checks["uchron swapped the patch in, exit code 0"] = swapped and report["exit"] == 0
        checks["only the intruder's own answer changed"] = [g["requests"] for g in groups] == [came] and groups[0]["status"] == [200, 403]
        checks["what the intruder did never happened"] = swapped and told["new"] == LEDGER[1] and told["old"] == "an intruder was here"
        checks["the hole is closed"] = swapped and told["again"] == 403
        checks["the patched machine answers, nothing else is left"] = serving == candidate.get("machine") and twins_left == [serving] and len(disks_left) == 1
        return checks, result(kind, seed, ledger, after, report, undone)
    checks["no twin and no disk of one is left behind"] = not twins_left and not disks_left
    checks["the shop itself answers in the end, as free as before"] = serving == SHOP and out_end == out_before
    if kind == "broken":
        checks["uchron refused the update, exit code 3"] = report.get("swapped") is False and candidate.get("changed", 0) > 0 and report["exit"] == 3
        checks["the report fits on a screen"] = 0 < len(page.splitlines()) <= 40 and len(candidate.get("groups") or []) <= 5
        checks["no visitor ever met the broken twin"] = {q["by"] for q in asked.values()} == {SHOP}
    else:
        checks["uchron swapped the update in, nothing changed, exit code 0"] = swapped and candidate.get("changed") == 0 and report["exit"] == 0
        checks["undo swapped back"] = undone.get("undone") is True
    return checks, result(kind, seed, ledger, after, report, undone)


def result(kind, seed, ledger, after, report, undone):
    control, candidate = report.get("control") or {}, report.get("candidate") or {}
    return {
        "kind": kind, "seed": seed, "requests": ledger.requests, "failed": ledger.failed[:3], "promises": after,
        "replayed": candidate.get("replayed"), "changed": [control.get("changed"), candidate.get("changed")],
        "examples": (candidate.get("changes") or [])[:3], "why": report.get("why") or report.get("error"),
        "visitors_waited_ms": report.get("visitors_waited_ms"), "undo_waited_ms": undone.get("visitors_waited_ms"),
        "slowest_request_s": max((t[0] for t in ledger.took), default=None),
        "replay_seconds": [control.get("replay_seconds"), candidate.get("replay_seconds")],
        "original_seconds": candidate.get("original_seconds"), "steps": report.get("steps"),
    }


def finish(checks, outcome):
    """Prints every check, adds the outcome to results.jsonl, and ends with 1 when a check failed."""
    for what, held in checks.items():
        print("  ok " if held else "FAIL ", what)
    outcome |= {"checks": checks, "passed": all(held for what, held in checks.items() if not what.startswith("S4"))}
    with (LAB / "results.jsonl").open("a") as f:
        f.write(json.dumps(outcome) + "\n")
    print(json.dumps(outcome, indent=1)[:9000])
    sys.exit(0 if outcome["passed"] else 1)


if __name__ == "__main__":
    kind, seed = sys.argv[1], int(sys.argv[2]) if len(sys.argv) > 2 else 1
    finish(*play(kind, seed, float(os.environ.get("PAUSE", 3.0))))
