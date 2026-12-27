#!/usr/bin/env python3
"""Somebody sees on the board what should not be there, and nobody knows who did it.

    blame.py [SEED]

Uchron is told no more than the text. It must name the very request that did it among those of five visitors, find two
that each did it by itself, one that came by nothing but a link, name an honest author when it was one, and say so when it
does not know. All of that while the
shop goes on, with one twin at a time. The numbers it gives then have to be good enough to put the right patch in."""
import base64
import gzip
import sys
import threading
import time
from urllib.parse import urlencode

from box import FIRST, SHOP, clear, log, loose_disks, machines, promises, tasks, twin_networks
from round import CLOSE_HOLE, HOLE, PORT, begin, close_gate, finish, five_visitors, journal, open_gate, uchron, watch_nets, whole
from visitors import Ledger, Visitor, warm_up

RENAMED, AGAIN, NEVER = "it's <me>, an intruder", "the intruder came twice", "nobody was ever shown this"
LINKED = "the intruder sent a link"
# On every board since before the first request that the journal holds.
ALWAYS = "Water the plants on floor 1"
BOARD = "/?controller=BoardViewController&action=show&project_id=1"
# The same board, at an address that nobody else asks for.
QUIET = BOARD + "&quiet=1"


def visitor(no):
    return Visitor(no, ("127.0.0.1", PORT), Ledger(), threading.Event())


def rename(new):
    """Somebody who never logged in renames the first task on everybody's board: the answer's status."""
    return visitor(66).ask("the hole", "POST", HOLE, {"id": 1, "title": new})[0]


def follow(new):
    """The same by a link that anybody may have opened, and to the gate that is a read."""
    return visitor(66).ask("the hole by a link", "GET", f"{HOLE}?{urlencode({'id': 1, 'title': new})}")[0]


def play(seed):
    shop, _ = begin()
    disks, seen, stop, most, told = loose_disks(), {}, threading.Event(), [0], {}
    gate = open_gate()

    def count_twins():
        while not stop.is_set():
            most[0] = max(most[0], sum(m["name"].startswith(f"{SHOP}-search-") for m in machines()))
            stop.wait(0.3)

    def blame(*how):
        r = uchron("blame", "--json", *how)
        log(f"blame {' '.join(how)[:70]}: {numbers(r) or r.get('error')} by {r.get('twins')} twins in {r.get('seconds') or 0:.1f} s")
        return r

    def numbers(r):
        return [b["no"] for b in r.get("blamed") or []]

    try:
        warm_up(visitor(7))
        ledger, clerk = Ledger(), visitor(6)
        go_home = five_visitors(ledger, 3.0, seed)
        clerk.log_in()
        time.sleep(4)
        point = uchron("point").get("point", "")
        time.sleep(2)
        clerk.board(1)
        time.sleep(2)
        rename(RENAMED)
        time.sleep(3)
        clerk.board(1)
        time.sleep(1)
        clerk.ask("a quiet look", "GET", QUIET)
        rename(AGAIN), rename(AGAIN)
        clerk.ask("a quiet look", "GET", QUIET)
        time.sleep(2)
        clerk.board(1)
        follow(LINKED)
        time.sleep(3)
        clerk.board(1)
        ours = [r["no"] for r in uchron("requests", "--json", "--only", f"path:{HOLE}").get("requests") or []]
        asked, answered = journal()
        body = lambda half: base64.b64decode(half.get("b") or "")
        # What one of the five wrote after the point, and somebody saw on the board.
        author, title = next(
            (no, title) for title in reversed(list(ledger.promised)) for no, q in asked.items()
            if q["m"] == "POST" and title.split()[-1].encode() in body(q)
            and any(n > no and asked[n]["u"] == BOARD and title.encode() in clear_text(answered[n]) for n in answered if asked[n]["m"] == "GET"))
        for watcher, args in ((watch_nets, (seen, stop, ("search",))), (count_twins, ())):
            threading.Thread(target=watcher, args=args, daemon=True).start()
        before = uchron("status")
        oldest = min(p["next"] for p in uchron("points", "--json")["points"])
        told["shows"] = blame("--shows", RENAMED)
        told["lacks"] = blame("--lacks", FIRST, "--page", BOARD)
        told["twice"] = blame("--shows", AGAIN, "--page", QUIET)
        told["linked"] = blame("--shows", LINKED)
        told["honest"] = blame("--shows", title)
        told["never"] = blame("--shows", NEVER)
        told["always"] = blame("--shows", ALWAYS)
        after = uchron("status")
        stop.set()
        time.sleep(1)
        left = [m["name"] for m in machines() if m["name"].startswith(f"{SHOP}-")]
        disks_left, nets_left = loose_disks() - disks, twin_networks()
        named = ",".join(map(str, sorted({n for k in ("shows", "twice", "linked") for n in numbers(told[k])})))
        right = uchron("patch", "--json", "--from", told["shows"].get("point") or point, "--attack", named, "--swap", "--", CLOSE_HOLE)
        time.sleep(4)
        go_home()
        new = next((m["id"] for m in machines() if m["name"] == (right.get("candidate") or {}).get("machine")), shop)
        first = next(t["title"] for t in tasks(new) if t["id"] == 1)
        kept = promises(ledger.promised, new)
        asked, answered = journal()
    finally:
        stop.set()
        close_gate(gate)
        clear()
    return {
        "no visitor's request failed": not ledger.failed and not clerk.ledger.failed and asked.keys() == answered.keys(),
        "C1 C3 the text alone leads to the request that did it": len(ours) == 4 and numbers(told["shows"]) == ours[:1],
        "C2 so does a text that is gone": numbers(told["lacks"]) == ours[:1],
        "C4 two that each did it are both found": numbers(told["twice"]) == ours[1:3],
        "C11 one that only opened a link is found among all the reads": numbers(told["linked"]) == ours[3:],
        "C3 an honest author is named, too": numbers(told["honest"]) == [author],
        "C5 a twin without them was asked, too": all(told[k].get("twins", 0) >= 2 and not told[k]["more"] for k in ("shows", "lacks", "twice", "linked", "honest")),
        "C6 visitors never waited for it, and nothing was swapped": before == before | {k: after.get(k) for k in ("holds", "machine", "upstream")},
        "C6 no twin had a way out, and none is left": len(seen) >= 8 and all(out and not any(out) for _, out in seen.values())
            and left == [] and not disks_left and not nets_left,
        "C7 the numbers are good for the patch": right["exit"] == 0 and right.get("swapped") is True and first == FIRST,
        "C7 every promise is kept, once": whole(kept),
        "no request is older than the first point": oldest <= 1,
        "C8 what nobody was shown is not found": told["never"]["exit"] == 1 and "nobody was ever shown" in told["never"].get("error", ""),
        "C8 for what was there before the oldest point nobody is blamed": told["always"]["exit"] == 1 and numbers(told["always"]) == []
            and "before" in told["always"].get("error", ""),
        "C10 one twin at a time": most[0] == 1,
    }, {"kind": "blame", "seed": seed, "requests": ledger.requests, "failed": ledger.failed[:3], "promises": kept,
        "intruder": ours, "author": author, "told": {k: {w: r.get(w) for w in ("blamed", "error", "seen", "clean", "suspects", "twins", "seconds", "alone", "idle", "from")} for k, r in told.items()},
        "why": right.get("why") or right.get("error"), "visitors_waited_ms": right.get("visitors_waited_ms"), "twins_seen": len(seen)}


def clear_text(half):
    """The body of an answer as somebody reads it."""
    text = base64.b64decode(half.get("b") or "")
    return gzip.decompress(text) if text[:2] == b"\x1f\x8b" else text


if __name__ == "__main__":
    finish(*play(int(sys.argv[1]) if len(sys.argv) > 1 else 1))
