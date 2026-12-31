#!/usr/bin/env python3
"""Points nobody asked for, and a time to go back to instead of a point's number.

    points.py unasked   an intruder comes in, and the patch goes in from a time before that, on a point the gate took
                        by itself; undo, once more, and times that mean nothing are refused
    points.py second    a second patch, after the first was swapped in: from a point of the new machine it goes in, from
                        one before the first patch it is refused, for the first hole would be open again
    points.py many      eighty points of one machine in a row, of which only a few stay; an idle shop gets none

The points are counted in virtax itself, not in what uchron says of them."""
import datetime
import json
import re
import subprocess
import sys
import threading
import time

from box import LEDGER, SHOP, UCHRON, clear, ledger_says, log, machines, promises, vx
from round import CLOSE_HOLE, DATA, HOLE, PORT, begin, close_gate, finish, five_visitors, intrude, journal, open_gate, uchron, whole, written
from visitors import Ledger, Visitor, warm_up


def taken():
    return {p["id"] for p in vx("point", "list").get("points", []) if p["name"].startswith(f"{SHOP}-")}


def known():
    return uchron("points", "--json").get("points") or []


def clock(at):
    """A time as somebody reads it off the wall."""
    return datetime.datetime.fromtimestamp(at).strftime("%Y-%m-%d %H:%M:%S")


def until(true, seconds=30):
    end = time.time() + seconds
    while not true() and time.time() < end:
        time.sleep(0.2)
    return true()


def named(name):
    return next(m["id"] for m in machines() if m["name"] == name)


def warm_shop():
    """A shop that has run for a while: the first requests to one that has just been born take seconds."""
    shop, ip = begin()
    warm_up(Visitor(7, (ip, 80), Ledger(), threading.Event()))
    return shop


def tools(ledger):
    """A visitor who logs in once and never again, and writes something down now and then."""
    loyal = Visitor(5, ("127.0.0.1", PORT), ledger, threading.Event())
    loyal.log_in()
    return lambda title: loyal.fill_in_form(1, title) and ledger.promised.update({title: "form"})


def unasked(seed):
    warm_shop()
    ledger, gate = Ledger(), open_gate("--every", "2s", "--keep-all", "20s")
    try:
        write = tools(ledger)
        go_home = five_visitors(ledger, 1.0, seed)
        until(lambda: len(taken()) >= 3)
        time.sleep(2)
        in_time, before = len(taken()), len(machines())
        intrude("an intruder was here")
        time.sleep(4)
        came = min(n for n, q in journal()[0].items() if q["u"] == HOLE)
        noticed = int(journal()[0][came]["t0"])  # what the log of the shop says, to the second
        right = [p for p in known() if p["at"] <= noticed][-1]["point"]
        patch = ["patch", "--json", "--swap", "--from", clock(noticed), "--accept", f"path:{HOLE}", "--", CLOSE_HOLE]
        silly = {when: uchron("patch", "--json", "--swap", "--from", when, "--", "true")
                 for when in ("2 days ago", "tomorrow", "sometime", "pnt_00000000000000000000")}
        born = len(machines()) - before
        # Commands of every kind while points are being taken: a flow must wait for them, not give up.
        busy = [uchron("keep").get("error", "") for _ in range(25)]
        first = uchron(*patch)
        write("on the patched machine")
        control, candidate = first.get("control") or {}, first.get("candidate") or {}
        new = candidate.get("machine")
        on_new = promises(dict(ledger.promised), named(new))
        fresh = until(lambda: any(p["here"] for p in known()))
        behind = re.search(r"memory of \S*-candidate-\d+ was written out", (DATA / "watch.log").read_text()) is not None
        undo = uchron("undo")
        write("on the shop again")
        again = uchron(*patch)
        time.sleep(2)
        go_home()
        last = named((again.get("candidate") or {}).get("machine"))
        told, once_more = ledger_says(last), intrude("an intruder came back")
        after = promises(ledger.promised, last)
        waited = waits()
    finally:
        close_gate(gate)
        clear()
    groups = candidate.get("groups") or []
    return {
        "points came without being asked for": in_time >= 3,
        "no visitor's request failed": not ledger.failed,
        "the time picks the newest point from before it": first.get("point") == right,
        "the control twin answered exactly like the shop": control.get("changed") == 0 and control.get("replayed", 0) > 0,
        "only the intruder's own answer changed": [g["requests"] for g in groups] == [[came]],
        "swapped in, exit code 0": first.get("swapped") is True and first["exit"] == 0,
        "the patched machine kept every promise, once": whole(on_new),
        "the patched machine gets a point of its own at once": fresh,
        "and what it wrote until then is put away while visitors go on": behind,
        "undo swapped back, and the same time works once more": undo.get("undone") is True and again.get("swapped") is True,
        "what the intruder did never happened, and the hole is closed": told == LEDGER[1] and once_more == 403,
        "every promise is kept in the end, once": whole(after),
        "times that mean nothing are refused with a reason": all(s["exit"] == 1 and s.get("error") for s in silly.values()),
        "and nothing is born for them": born == 0,
        "no command has to give up because a point is being taken": not any("another flow" in e for e in busy),
        "no visitor waited longer than a second for a point": max(waited) <= 1000,
    }, {"kind": "points unasked", "seed": seed, "requests": ledger.requests, "failed": ledger.failed[:3], "promises": [on_new, after],
        "asked": clock(noticed), "point": first.get("point"), "why": [r.get("why") or r.get("error") for r in (first, again)],
        "refused": {k: v.get("error") for k, v in silly.items()}, "held_ms": spread(waited), "undo": undo.get("error")}




def waits():
    """How long the gate was closed for each point, and for the requests inside before that, in milliseconds."""
    all_lines = written()
    return [(l["waited"] + l["g1"] - l["g0"]) * 1e3 for before, l in zip(all_lines, all_lines[1:]) if l["k"] == "hold" and before["k"] == "point"]


def spread(waited):
    ranked = sorted(waited)
    return {"of": len(ranked), "fastest": round(ranked[0]), "middle": round(ranked[len(ranked) // 2]), "slowest": round(ranked[-1])} if ranked else None


def pool_used():
    return int(vx("cluster", "totals")["poolUsed"]) >> 20


def second(seed):
    warm_shop()
    ledger, gate = Ledger(), open_gate("--every", "3s", "--keep-all", "30s")
    try:
        write = tools(ledger)
        go_home = five_visitors(ledger, 1.0, seed)
        until(lambda: len(taken()) >= 2)
        early = known()[0]["point"]
        time.sleep(3)
        one = uchron("patch", "--json", "--swap", "--from", early, "--", "touch /root/first-patch")
        write("after the first patch")
        uchron("keep")
        until(lambda: any(p["here"] for p in known()))
        point = next(p for p in known() if p["here"])
        write("between the two")
        time.sleep(5)
        trap = uchron("patch", "--json", "--swap", "--from", early, "--", "touch /root/second-patch")
        rehearsal = uchron("patch", "--json", "--from", early, "--", "true")
        two = uchron("patch", "--json", "--swap", "--from", clock(point["at"] + 1), "--", "touch /root/second-patch")
        write("after the second patch")
        control, new = two.get("control") or {}, named((two.get("candidate") or {}).get("machine"))
        there = vx("machine", "exec", new, "--", "sh", "-c", "ls /root/*-patch", as_json=False).decode().split()
        on_two = promises(dict(ledger.promised), new)
        undo = uchron("undo")
        write("after undo")
        anew = uchron("patch", "--json", "--swap", "--anew", "--from", early, "--", "touch /root/first-patch /root/second-patch")
        write("after both at once")
        go_home()
        last = named((anew.get("candidate") or {}).get("machine"))
        after = promises(ledger.promised, last)
    finally:
        close_gate(gate)
        clear()
    return {
        "no visitor's request failed, and nobody had to log in again": not ledger.failed,
        "the first patch went in": one.get("swapped") is True,
        "from before the first patch, a swap is refused with a reason": trap["exit"] == 1 and "--anew" in trap.get("error", ""),
        "a rehearsal from there is still allowed": rehearsal.get("swapped") is False and rehearsal["exit"] == 0,
        "from a point of the new machine, the control twin answered exactly like it": control.get("changed") == 0 and control.get("replayed", 0) > 0,
        "the second patch went in on top of the first": two.get("swapped") is True and len(there) == 2,
        "the machine with both kept every promise, once": whole(on_two),
        "undo of the second leaves the first": undo.get("undone") is True and undo["old"]["changed"] == 0,
        "both at once from before the first go in with --anew": anew.get("swapped") is True and (anew.get("control") or {}).get("changed") == 0,
        "every promise is kept in the end, once": whole(after),
    }, {"kind": "points second", "seed": seed, "requests": ledger.requests, "failed": ledger.failed[:3], "promises": [on_two, after],
        "why": [r.get("why") or r.get("error") for r in (one, trap, rehearsal, two, anew)], "undo": undo.get("error"),
        "changed": [(r.get("control") or {}).get("changed") for r in (one, rehearsal, two, anew)], "patches": there}


def many(seed):
    warm_shop()
    ledger, most = Ledger(), 0
    gate = open_gate("--every", "1s", "--keep-all", "10s", "--keep-daily", "14d")
    try:
        asked = uchron("point").get("point")
        go_home = five_visitors(ledger, 0.6, seed)
        count = lambda: sum(l["k"] == "point" for l in written())
        end, early = time.time() + 260, None
        while count() < 81 and time.time() < end:
            most = max(most, len(taken()))
            if early is None and count() > 20:  # by then as many go as come
                early = count(), pool_used()
            time.sleep(1)
        go_home()
        time.sleep(3)
        still = count()
        each = (pool_used() - early[1]) / (still - early[0])
        time.sleep(6)
        idle = count() - still
        kept, listed = taken(), known()
        text = subprocess.run([str(UCHRON), "points", SHOP, "--data", str(DATA)], capture_output=True, text=True).stdout
        close_gate(gate)
        gate = open_gate()  # once an hour again, as it is without a word
        go_home = five_visitors(ledger, 0.6, seed + 1)
        time.sleep(4)
        go_home()
        restarted = count() - still - idle
        trouble = uchron("status").get("points_trouble")
        patch = uchron("patch", "--json", "--swap", "--from", listed[-1]["point"], "--", "true")
        after = promises(ledger.promised, named(patch["candidate"]["machine"])) if patch.get("swapped") else None
        waited = waits()
    finally:
        close_gate(gate)
        clear()
    print(text)
    control = patch.get("control") or {}
    return {
        "eighty points in a row, none failed": still >= 81 and trouble is None and "no point is taken" not in (DATA / "watch.log").read_text(),
        "only a few stay in virtax": most <= 14 and {p["point"] for p in listed} == kept,
        "the one somebody asked for stays": asked in kept,
        "an idle shop gets no points": idle == 0,
        "a gate that starts again does not take one before it is due": restarted == 0,
        "the last point is good": patch.get("swapped") is True and control.get("changed") == 0 and control.get("replayed", 0) > 0,
        "no visitor's request failed": not ledger.failed,
        "every promise is kept, once": whole(after),
    }, {"kind": "points many", "seed": seed, "requests": ledger.requests, "failed": ledger.failed[:3], "promises": after, "points": still,
        "most_at_once": most, "kept": len(kept), "pool_mib_a_point_keeps": round(each), "held_ms": spread(waited), "why": patch.get("why") or patch.get("error")}


if __name__ == "__main__":
    finish(*{"unasked": unasked, "second": second, "many": many}[sys.argv[1]](int(sys.argv[2]) if len(sys.argv) > 2 else 1))
