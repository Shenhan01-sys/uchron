#!/usr/bin/env python3
"""One round of the lab: five visitors use the shop through uchron's gate while one `uchron patch` command does the rest.

    round.py broken     the update Ubuntu pulled back (nginx 7.16): uchron must refuse it, and visitors never meet it
    round.py good       the update that works (nginx 7.18): uchron must swap it in, and `uchron undo` must swap back

Every check is printed, and the round's result is added to results.jsonl. The twins are never touched, only read."""
import json
import os
import re
import subprocess
import sys
import threading
import time
from pathlib import Path

from box import LAB, SHOP, TWINS_NET, UCHRON, arch, clear, log, machines, open_shop, promises, vx, wait_port
from visitors import Ledger, Visitor, warm_up

PORT, DATA = 8090, Path("/tmp/uchron-lab")
UPDATE = {"broken": "7.16", "good": "7.18"}


def uchron(command, *args):
    done = subprocess.run([str(UCHRON), command, SHOP, "--data", str(DATA), *args], capture_output=True, text=True, timeout=1100)
    for line in filter(str.strip, done.stderr.splitlines()):
        log(line[:240])
    try:
        return json.loads(done.stdout.strip().splitlines()[-1])
    except (ValueError, IndexError):
        return {"error": f"no answer (exit {done.returncode}): {done.stderr[-300:]}"}


def package(kind):
    """The update as Ubuntu published it. The shop has never seen it: uchron carries it into the twin."""
    return next((LAB / "parts").glob(f"nginx_1.24.0-2ubuntu{UPDATE[kind]}_{arch()}.deb"))


def update(kind):
    """Unpacks Ubuntu's own package over the running one, and prints the server's fingerprint before and after."""
    nginx = "/usr/sbin/nginx"
    return (f"sha256sum {nginx} && nginx -s stop; "
            "for i in $(seq 100); do pgrep -x nginx >/dev/null || break; sleep 0.1; done; "
            f"dpkg-deb -x {package(kind).name} / && nginx && sha256sum {nginx}")


def watch_nets(seen, stop):
    """Reads every twin's way out from the API while it lives: uchron's own word for it is not enough."""
    while not stop.is_set():
        for m in machines():
            if m["name"].startswith((f"{SHOP}-control-", f"{SHOP}-candidate-")) and m["id"] not in seen:
                nets = [d for d in vx("machine", "get", m["id"])["shape"]["devices"] if d.get("kind") == "net"]
                seen[m["id"]] = [m["name"], [n.get("egress") for n in nets]]
        stop.wait(1)


def journal():
    lines = [json.loads(line) for line in (DATA / "journal.jsonl").open()]
    return {l["no"]: l for l in lines if l["k"] == "q"}, {l["no"]: l for l in lines if l["k"] == "a"}


def play(kind, seed, pause):
    clear()
    subprocess.run(["rm", "-rf", str(DATA)], check=True)
    DATA.mkdir(parents=True)
    shop, ip = open_shop()
    gate = subprocess.Popen([str(UCHRON), "watch", SHOP, "--listen", f"127.0.0.1:{PORT}", "--data", str(DATA),
                             "--twins-net", TWINS_NET], stderr=(DATA / "watch.log").open("w"))
    try:
        wait_port("127.0.0.1", PORT)
        if gate.poll() is not None:
            raise RuntimeError("the gate did not start: " + (DATA / "watch.log").read_text()[-300:])
        at = ("127.0.0.1", PORT)
        warm_up(Visitor(7, at, Ledger(), threading.Event()))
        ledger, leave = Ledger(), threading.Event()
        people = [Visitor(n, at, ledger, leave, pause, seed) for n in range(5)]
        [p.start() for p in people]
        log(f"the shop is open at {ip}, five visitors came in")
        time.sleep(10)
        seen, stop = {}, threading.Event()
        watcher = threading.Thread(target=watch_nets, args=(seen, stop), daemon=True)
        watcher.start()
        report = uchron("patch", "--from", "now", "--swap", "--with", str(package(kind)), "--", update(kind))
        stop.set()
        watcher.join(10)
        control, candidate = report.get("control") or {}, report.get("candidate") or {}
        swapped, undone, on_candidate = report.get("swapped") is True, {}, None
        time.sleep(8 if swapped else 3)
        if swapped:
            new = next(m["id"] for m in machines() if m["name"] == candidate["machine"])
            on_candidate = promises(dict(ledger.promised), new)
            undone = uchron("undo")
            time.sleep(4)
        leave.set()
        [p.join(150) for p in people]
        page = subprocess.run([str(UCHRON), "report", SHOP, "--data", str(DATA)], capture_output=True, text=True).stdout
        serving = uchron("status").get("machine")
        asked, answered = journal()
        after = promises(ledger.promised, shop)
        twins_left = [m["name"] for m in machines() if m["name"].startswith((f"{SHOP}-control-", f"{SHOP}-candidate-"))]
    finally:
        gate.terminate()
        gate.wait(20)
        clear()
    prints = re.findall(r"\b[0-9a-f]{64}\b", (report.get("patch") or {}).get("said", ""))
    whole = lambda p: bool(p) and p["promised"] > 0 and p["missing"] == p["doubled"] == 0
    print(page)
    checks = {
        "no visitor's request failed": not ledger.failed and asked.keys() == answered.keys(),
        "the update really changed nginx": len(prints) >= 2 and prints[0] != prints[-1],
        "the control twin answered exactly like the shop": control.get("changed") == 0 and control.get("replayed", 0) > 0,
        "neither twin had a way out": len(seen) == 2 and all(out and not any(out) for _, out in seen.values()),
        "every promise is kept, once": whole(after),
        "no twin is left behind": not twins_left,
        "the shop itself answers in the end": serving == SHOP,
    }
    if kind == "broken":
        checks["uchron refused the update"] = report.get("swapped") is False and candidate.get("changed", 0) > 0
        checks["the report fits on a screen"] = 0 < len(page.splitlines()) <= 40 and len(candidate.get("groups") or []) <= 5
        checks["no visitor ever met the broken twin"] = {q["by"] for q in asked.values()} == {SHOP}
    else:
        checks["uchron swapped the update in, nothing changed"] = swapped and candidate.get("changed") == 0
        checks["the patched twin kept every promise, once"] = whole(on_candidate)
        checks["undo swapped back"] = undone.get("undone") is True
    return checks, {
        "kind": kind, "seed": seed, "requests": ledger.requests, "failed": ledger.failed[:3], "promises": after,
        "replayed": candidate.get("replayed"), "changed": [control.get("changed"), candidate.get("changed")],
        "examples": (candidate.get("changes") or [])[:3], "why": report.get("why") or report.get("error"),
        "visitors_waited_ms": report.get("visitors_waited_ms"), "undo_waited_ms": undone.get("visitors_waited_ms"),
        "slowest_request_s": max((t[0] for t in ledger.took), default=None), "cpus": report.get("cpus"),
        "replay_seconds": [control.get("replay_seconds"), candidate.get("replay_seconds")],
        "original_seconds": candidate.get("original_seconds"), "steps": report.get("steps"),
    }


if __name__ == "__main__":
    kind, seed = sys.argv[1], int(sys.argv[2]) if len(sys.argv) > 2 else 1
    checks, result = play(kind, seed, float(os.environ.get("PAUSE", 3.0)))
    for what, held in checks.items():
        print("  ok " if held else "FAIL ", what)
    result |= {"checks": checks, "passed": all(checks.values())}
    with (LAB / "results.jsonl").open("a") as f:
        f.write(json.dumps(result) + "\n")
    print(json.dumps(result, indent=1)[:5000])
    sys.exit(0 if result["passed"] else 1)
