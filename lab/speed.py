#!/usr/bin/env python3
"""How fast twins catch up. Five busy visitors are recorded, about ten requests a second, and the same recording is then
replayed into two twins that nobody patched: one request at a time at the machine's own size, and as uchron does it by
default. Nothing was patched, so every changed answer is a mistake of uchron's. Then a real update goes in while busy
visitors keep coming, and the twins must still catch up and swap."""
import json
import subprocess
import sys
import threading
import time

from box import LAB, SHOP, TWINS_NET, UCHRON, clear, log, machines, open_shop, promises, wait_port
from round import DATA, PORT, journal, package, uchron, update
from visitors import Ledger, Visitor, warm_up

RECORD, PAUSE = 45, 0.45
WAYS = {"one at a time, own size": ["--at-once", "1", "--own-size"], "side by side, own size": ["--own-size"], "uchron's default": []}


def busy(seed, ledger, leave):
    people = [Visitor(n, ("127.0.0.1", PORT), ledger, leave, PAUSE, seed) for n in range(5)]
    [p.start() for p in people]
    return people


def catching_up(report):
    """Seconds from the patch being in to both twins having caught up."""
    at = {word: next((t for t, said in report.get("steps") or [] if word in said), None) for word in ("is patched", "caught up")}
    return None if None in at.values() else round(at["caught up"] - at["is patched"], 2)


def told(twin):
    keys = ("replayed", "changed", "asked_again", "side_by_side", "clock_seconds", "answer_seconds", "compare_seconds",
            "original_seconds", "slowest_ms")
    return {k: twin.get(k) for k in keys}


def play(seed):
    clear()
    subprocess.run(["rm", "-rf", str(DATA)], check=True)
    DATA.mkdir(parents=True)
    _, ip = open_shop()
    gate = subprocess.Popen([str(UCHRON), "watch", SHOP, "--listen", f"127.0.0.1:{PORT}", "--data", str(DATA),
                             "--twins-net", TWINS_NET], stderr=(DATA / "watch.log").open("w"))
    try:
        wait_port("127.0.0.1", PORT)
        warm_up(Visitor(7, ("127.0.0.1", PORT), Ledger(), threading.Event()))
        ledger, leave = Ledger(), threading.Event()
        people = busy(seed, ledger, leave)
        time.sleep(5)
        point = uchron("point")
        time.sleep(RECORD)
        leave.set()
        [p.join(150) for p in people]
        asked, answered = journal()
        mine = [n for n in asked if n >= point["next"]]
        span = max(answered[n]["t1"] for n in mine) - min(asked[n]["t0"] for n in mine)
        recording = {"requests": len(mine), "seconds": round(span, 1), "per_second": round(len(mine) / span, 2),
                     "writes": sum(asked[n]["w"] for n in mine)}
        log("recorded", recording)
        replays = {}
        for way in (list(WAYS) if seed % 2 else list(WAYS)[::-1]):
            report = uchron("patch", "--from", point["point"], *WAYS[way], "--", "true")
            replays[way] = {"seconds": catching_up(report), "control": told(report.get("control") or {}),
                            "candidate": told(report.get("candidate") or {}), "cpus": report.get("cpus"), "error": report.get("error")}
            log(way, replays[way]["seconds"], "s")
        ledger, leave = Ledger(), threading.Event()
        people = busy(seed + 50, ledger, leave)
        time.sleep(5)
        before, began = ledger.requests, time.time()
        report = uchron("patch", "--swap", "--with", str(package("good")), "--", update("good"))
        rate = (ledger.requests - before) / (time.time() - began)
        time.sleep(5)
        leave.set()
        [p.join(150) for p in people]
        new = next((m["id"] for m in machines() if m["name"] == (report.get("candidate") or {}).get("machine")), None)
        live = {"swapped": report.get("swapped"), "why": report.get("why") or report.get("error"), "per_second": round(rate, 2),
                "catching_up": catching_up(report), "visitors_waited_ms": report.get("visitors_waited_ms"),
                "failed": ledger.failed[:3], "promises": promises(ledger.promised, new) if new else None,
                "slowest_request_s": round(max(t[0] for t in ledger.took), 2), "steps": report.get("steps")}
    finally:
        gate.terminate()
        gate.wait(20)
        clear()
    slow, fast = replays["one at a time, own size"]["seconds"], replays["uchron's default"]["seconds"]
    checks = {
        "S1 replaying changes nothing, whichever way": all(r["seconds"] and r["control"]["changed"] == r["candidate"]["changed"] == 0 for r in replays.values()),
        "S2 ten requests a second, replayed faster than they came": recording["per_second"] >= 10 and bool(fast) and fast < span,
        "S3 swapped while busy visitors kept coming, nothing lost": live["swapped"] is True and not live["failed"]
        and bool(live["promises"]) and live["promises"]["missing"] == live["promises"]["doubled"] == 0,
        "S4 at least 1.3 times faster than one at a time": bool(slow and fast) and slow / fast >= 1.3,
    }
    return checks, {"kind": "speed", "seed": seed, "recording": recording, "replays": replays, "live": live}


if __name__ == "__main__":
    checks, result = play(int(sys.argv[1]) if len(sys.argv) > 1 else 1)
    for what, held in checks.items():
        print("  ok " if held else "FAIL ", what)
    result |= {"checks": checks, "passed": all(v for k, v in checks.items() if not k.startswith("S4"))}
    with (LAB / "results.jsonl").open("a") as f:
        f.write(json.dumps(result) + "\n")
    print(json.dumps(result, indent=1)[:9000])
    sys.exit(0 if result["passed"] else 1)
