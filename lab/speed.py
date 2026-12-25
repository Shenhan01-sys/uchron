#!/usr/bin/env python3
"""How fast twins catch up. Five busy visitors are recorded, about ten requests a second, and the same recording is then
replayed into two twins that nobody patched: one request at a time, and with reads side by side, as uchron does it by
default. Nothing was patched, so every changed answer is a mistake of uchron's. Then a real update goes in while busy
visitors keep coming, and the twins must still catch up and swap."""
import sys
import threading
import time

from box import clear, log, machines, promises
from round import PORT, begin, close_gate, finish, five_visitors, journal, open_gate, package, uchron, update
from visitors import Ledger, Visitor, warm_up

RECORD, PAUSE = 45, 0.45
WAYS = {"one at a time": ["--at-once", "1"], "side by side": []}


def catching_up(report):
    """Seconds from the patch being in to both twins having caught up."""
    at = {word: next((t for t, said in report.get("steps") or [] if word in said), None) for word in ("is patched", "requests replayed")}
    return None if None in at.values() else round(at["requests replayed"] - at["is patched"], 2)


def told(twin):
    keys = ("replayed", "changed", "asked_again", "side_by_side", "clock_seconds", "answer_seconds", "compare_seconds",
            "original_seconds", "slowest_ms")
    return {k: twin.get(k) for k in keys}


def play(seed):
    begin()
    gate = open_gate()
    try:
        warm_up(Visitor(7, ("127.0.0.1", PORT), Ledger(), threading.Event()))
        go_home = five_visitors(Ledger(), PAUSE, seed)
        time.sleep(5)
        point = uchron("point")
        time.sleep(RECORD)
        go_home()
        asked, answered = journal()
        mine = [n for n in asked if n >= point["next"]]
        span = max(answered[n]["t1"] for n in mine) - min(asked[n]["t0"] for n in mine)
        recording = {"requests": len(mine), "seconds": round(span, 1), "per_second": round(len(mine) / span, 2),
                     "writes": sum(asked[n]["w"] for n in mine)}
        log("recorded", recording)
        replays = {}
        for way in (list(WAYS) if seed % 2 else list(WAYS)[::-1]):
            report = uchron("patch", "--json", "--from", point["point"], *WAYS[way], "--", "true")
            replays[way] = {"seconds": catching_up(report), "control": told(report.get("control") or {}),
                            "candidate": told(report.get("candidate") or {}), "error": report.get("error")}
            log(way, replays[way]["seconds"], "s")
        ledger = Ledger()
        go_home = five_visitors(ledger, PAUSE, seed + 50)
        time.sleep(5)
        before, began = ledger.requests, time.time()
        report = uchron("patch", "--json", "--swap", "--with", str(package("good")), "--", update("good"))
        rate = (ledger.requests - before) / (time.time() - began)
        time.sleep(5)
        go_home()
        new = next((m["id"] for m in machines() if m["name"] == (report.get("candidate") or {}).get("machine")), None)
        live = {"swapped": report.get("swapped"), "why": report.get("why") or report.get("error"), "per_second": round(rate, 2),
                "catching_up": catching_up(report), "visitors_waited_ms": report.get("visitors_waited_ms"),
                "failed": ledger.failed[:3], "promises": promises(ledger.promised, new) if new else None,
                "slowest_request_s": round(max(t[0] for t in ledger.took), 2), "steps": report.get("steps")}
    finally:
        close_gate(gate)
        clear()
    slow, fast = replays["one at a time"]["seconds"], replays["side by side"]["seconds"]
    checks = {
        "S1 replaying changes nothing, whichever way": all(r["seconds"] and r["control"]["changed"] == r["candidate"]["changed"] == 0 for r in replays.values()),
        "S2 ten requests a second, replayed faster than they came": recording["per_second"] >= 10 and bool(fast) and fast < span,
        "S3 swapped while busy visitors kept coming, nothing lost": live["swapped"] is True and not live["failed"]
        and bool(live["promises"]) and live["promises"]["missing"] == live["promises"]["doubled"] == 0,
        "S4 at least 1.3 times faster than one at a time": bool(slow and fast) and slow / fast >= 1.3,
    }
    return checks, {"kind": "speed", "seed": seed, "recording": recording, "replays": replays, "live": live}


if __name__ == "__main__":
    finish(*play(int(sys.argv[1]) if len(sys.argv) > 1 else 1))
