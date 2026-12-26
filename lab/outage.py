#!/usr/bin/env python3
"""Things break while visitors are busy: the web server inside the shop is gone for a few seconds, and then the gate
itself is killed in the middle of its work. Neither may spoil the journal: a patch from a point before it must still go
in, or be refused for a reason that is told, and no promise may be lost either way."""
import subprocess
import sys
import threading
import time

from box import SHOP, clear, inside, log, machines, promises, twin_networks
from round import DATA, PORT, UCHRON, begin, close_gate, finish, five_visitors, open_gate, uchron, whole
from visitors import Ledger, Visitor, warm_up


def told(report):
    keys = ("replayed", "unknown", "never_arrived", "changed")
    return {"swapped": report.get("swapped"), "why": report.get("why") or report.get("error"),
            "left_out": report.get("left_out"), "control": {k: (report.get("control") or {}).get(k) for k in keys},
            "changes": ((report.get("control") or {}).get("changes") or [])[:3]}


def cut_off_a_write(shop):
    """Somebody creates a task, the web server takes the request, and all of it goes away before PHP has seen it. The gate
    has sent it and hears nothing: whether the task is there, only what comes later can tell."""
    somebody = Visitor(8, ("127.0.0.1", PORT), Ledger(), threading.Event())
    asking = threading.Thread(target=lambda: somebody.api("createTask", title="Never saved", project_id=1), daemon=True)
    inside(shop, "pkill", "-STOP", "php-fpm")
    asking.start()
    time.sleep(1)
    inside(shop, "sh", "-c", "nginx -s stop; sleep 0.5; pkill -KILL php-fpm; sleep 0.5; php-fpm8.3 -D && nginx")
    asking.join(30)
    log("a write was cut off before it was done:", somebody.ledger.failed)


def wait_until(done, seconds):
    until = time.time() + seconds
    while not done() and time.time() < until:
        time.sleep(0.5)


def play(seed):
    shop, _ = begin()
    named = lambda: {m["name"]: m["id"] for m in machines()}
    gate = open_gate()
    try:
        warm_up(Visitor(7, ("127.0.0.1", PORT), Ledger(), threading.Event()), 1)
        ledger = Ledger()
        point = uchron("point").get("point", "")
        go_home = five_visitors(ledger, 2.0, seed)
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
        cut_off_a_write(named()[server])
        go_home = five_visitors(ledger, 0.3, seed + 1)
        time.sleep(5)
        gate.kill()  # no goodbye: whatever was inside is cut off
        gate.wait(20)
        log("the gate was killed")
        gate = open_gate()
        time.sleep(5)
        go_home()
        second = uchron("patch", "--json", "--swap", "--from", point, "--", "true")
        server = uchron("status").get("machine")
        log("and is killed again, while a patch runs in a twin")
        needed = set(named())
        cut_off = subprocess.Popen([str(UCHRON), "patch", SHOP, "--data", str(DATA), "--", "sleep 60"], stderr=subprocess.DEVNULL)
        wait_until(lambda: len(set(named()) - needed) == 2, 60)
        time.sleep(1)
        gate.kill()
        gate.wait(20)
        cut_off.wait(20)
        born = set(named()) - needed
        gate = open_gate()
        wait_until(lambda: set(named()) == needed, 60)
        left, nets_left = set(named()) ^ needed, len(twin_networks()) - sum(n.startswith(f"{SHOP}-") for n in needed)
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
        "a write that was cut off before it was done spoils nothing: the witness finds out": second["swapped"] is True
            and bool(second["left_out"]) and second["control"]["changed"] == 0,
        "twins of a patch that broke off with the gate are cleared away by the next one": len(born) == 2 and not left and nets_left == 0,
        "again every promise is kept, once": whole(after_second),
    }, {"kind": "outage", "seed": seed, "requests": ledger.requests, "turned_away": turned_away, "outage": first,
        "killed": second, "left": sorted(left), "nets_left": nets_left, "promises": [after_first, after_second], "failed": ledger.failed[:3]}


if __name__ == "__main__":
    finish(*play(int(sys.argv[1]) if len(sys.argv) > 1 else 1))
