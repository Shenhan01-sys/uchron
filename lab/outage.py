#!/usr/bin/env python3
"""Things break while visitors are busy: the web server inside the shop is gone for a few seconds, and then the gate
itself is killed in the middle of its work. Neither may spoil the journal: a patch from a point before it must still go
in, or be refused for a reason that is told, and no promise may be lost either way."""
import sys
import threading
import time

from box import clear, inside, log, machines, promises
from round import PORT, begin, close_gate, finish, five_visitors, open_gate, uchron, whole
from visitors import Ledger, Visitor, warm_up


def told(report):
    keys = ("replayed", "unknown", "never_arrived", "changed")
    return {"swapped": report.get("swapped"), "why": report.get("why") or report.get("error"),
            "control": {k: (report.get("control") or {}).get(k) for k in keys},
            "changes": ((report.get("control") or {}).get("changes") or [])[:3]}


def play(seed):
    shop, _ = begin()
    named = lambda: {m["name"]: m["id"] for m in machines()}
    gate = open_gate()
    try:
        warm_up(Visitor(7, ("127.0.0.1", PORT), Ledger(), threading.Event()), 1)
        ledger = Ledger()
        point = uchron("point").get("point", "")
        go_home = five_visitors(ledger, 1.0, seed)
        time.sleep(5)
        inside(shop, "sh", "-c", "nginx -s stop; sleep 3; nginx")
        turned_away = len(ledger.failed)
        log("the web server was gone for three seconds,", turned_away, "requests were turned away")
        time.sleep(5)
        first = uchron("patch", "--json", "--swap", "--from", point, "--", "true")
        time.sleep(3)
        go_home()
        server = uchron("status").get("machine")
        after_first = promises(ledger.promised, named()[server])
        uchron("keep")

        point = uchron("point").get("point", "")
        go_home = five_visitors(ledger, 0.3, seed + 1)
        time.sleep(5)
        gate.kill()  # no goodbye: whatever was inside is cut off
        gate.wait(20)
        log("the gate was killed")
        gate = open_gate()
        time.sleep(5)
        second = uchron("patch", "--json", "--swap", "--from", point, "--", "true")
        time.sleep(3)
        go_home()
        server = uchron("status").get("machine")
        after_second = promises(ledger.promised, named()[server])
    finally:
        close_gate(gate)
        clear()
    first, second = told(first), told(second)
    return {
        "requests were turned away while the web server was gone": turned_away > 0,
        "a patch from before the outage goes in": first["swapped"] is True,
        "its control twin answered exactly like the shop": first["control"]["changed"] == 0 < first["control"]["replayed"],
        "requests that never arrived were left out": (first["control"]["never_arrived"] or 0) > 0,
        "every promise is kept, once": whole(after_first),
        "after the gate was killed, the journal goes on": (second["control"]["replayed"] or 0) > 0,
        "a patch from before that goes in, or is refused for a reason": second["swapped"] is True or bool(second["why"]),
        "again every promise is kept, once": whole(after_second),
    }, {"kind": "outage", "seed": seed, "requests": ledger.requests, "turned_away": turned_away, "outage": first,
        "killed": second, "promises": [after_first, after_second], "failed": ledger.failed[:3]}


if __name__ == "__main__":
    finish(*play(int(sys.argv[1]) if len(sys.argv) > 1 else 1))
