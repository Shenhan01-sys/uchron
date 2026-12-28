#!/usr/bin/env python3
"""A second turns while the shop makes a receipt, and two patches are tried on the time before.

    turn.py [SEED]

A receipt is made of the second and of the receipt before. The shop made one right before a second was over, and
answered right behind that, so nobody saw in which it did. The twins take the wrong one first. A patch that spoils
nothing but receipts must be refused all the same, and the right one must not have to wait for that."""
import hashlib
import re
import sys
import threading
import time

from attack import RELOAD, RENAMED, rename
from box import LAB, SHOP, clear, inside, log, machines, promises
from round import CLOSE_HOLE, HOLE, PORT, begin, close_gate, finish, five_visitors, journal, open_gate, uchron, whole
from visitors import Ledger, Visitor, warm_up

PAGE, FILE = "/old/receipt.php", "/var/www/app/old/receipt.php"
SPOIL = f"{CLOSE_HOLE} && sed -i \"s/sha1(/sha1('no' . /\" {FILE} && {RELOAD}"
OTHER = "once more, in the other"


def by_the_gate(page):
    """When the gate got the last request that wrote to this page, and when it had the answer: by the shop's clock, which may
    be some hundredths of a second from ours."""
    for _ in range(100):
        asked, answered = journal()
        no = max(n for n, q in asked.items() if q["u"] == page and q["m"] == "POST")
        if no in answered:
            return asked[no]["t0"], answered[no]["t1"]
        time.sleep(0.02)
    raise RuntimeError(f"request {no} has no answer in the journal")


def play(seed):
    shop, _ = begin()
    inside(shop, "sh", "-c", f"cat > {FILE}", stdin=(LAB / "machine/receipt.php").read_bytes())
    gate, tried = open_gate(), {}
    try:
        warm_up(Visitor(7, ("127.0.0.1", PORT), Ledger(), threading.Event()))
        ledger = Ledger()
        buyer = Visitor(8, ("127.0.0.1", PORT), ledger, threading.Event())
        told = lambda method: re.search(rb"<b>(\w*)</b>", buyer.ask("receipt", method, PAGE, {} if method == "POST" else None)[1])[1].decode()
        go_home = five_visitors(ledger, 3.0, seed)
        time.sleep(3)
        point = uchron("point").get("point", "")
        time.sleep(2)
        log("an intruder renames a task on everybody's board:", rename(RENAMED))
        # Only a receipt that was made on this side of the second, and told on the other, is what this is about. One that
        # came in earlier than nine tenths of a second is taken for what it is by the twins, right away.
        last, crossed = told("GET"), False
        for _ in range(20):
            time.sleep((0.955 - time.time()) % 1)
            new, (came, went) = told("POST"), by_the_gate(PAGE)
            second = int(came)
            crossed = came % 1 > 0.9 and int(went) > second and new == hashlib.sha1(f"{last}{second}".encode()).hexdigest()
            log(f"a receipt, asked for at {came:.3f} and told at {went:.3f}, crossed: {crossed}")
            last = new
            if crossed:
                break
        for _ in range(2):
            time.sleep((0.3 - time.time()) % 1)
            told("POST")
        told("GET")
        time.sleep(4)
        for name, patch, swap in (("spoils the receipts", SPOIL, []), ("right", CLOSE_HOLE, ["--swap"])):
            tried[name] = uchron("patch", "--json", "--from", point, "--attack", f"path:{HOLE}", *swap, "--", patch)
        time.sleep(4)
        go_home()
        right, spoils = tried["right"], tried["spoils the receipts"]
        new = next((m["id"] for m in machines() if m["name"] == (right.get("candidate") or {}).get("machine")), None)
        after = promises(ledger.promised, new or shop)
        asked, answered = journal()
    finally:
        close_gate(gate)
        clear()
    receipts = {n for n, q in asked.items() if q["u"] == PAGE}
    blamed = {n for g in (spoils.get("candidate") or {}).get("groups") or [] for n in g["requests"]}
    said = {name: [what for _, what in r.get("steps") or [] if OTHER in what] for name, r in tried.items()}
    log("said:", said, "receipts:", sorted(receipts), "blamed:", sorted(blamed), "against:", spoils.get("against"))
    return {
        "a receipt was made in one second and told in the next": crossed,
        "no visitor's request failed": not ledger.failed and asked.keys() == answered.keys(),
        "the patch that spoils receipts is refused": spoils["exit"] == 3 and bool(spoils.get("against")),
        "it was found out in which second the shop made it": bool(said["spoils the receipts"]) and bool(spoils.get("other_second")),
        "and then it is blamed for receipts, and for nothing else": bool(blamed) and blamed <= receipts,
        "the right one goes in": right["exit"] == 0 and right.get("swapped") is True,
        "and did not have to be replayed twice": not said["right"],
        "every promise is kept, once": whole(after),
    }, {"kind": "turn", "seed": seed, "requests": ledger.requests, "failed": ledger.failed[:3], "promises": after,
        "why": {name: r.get("why") or r.get("error") for name, r in tried.items()}, "seconds": [r.get("seconds") for r in tried.values()],
        "visitors_waited_ms": right.get("visitors_waited_ms"), "steps": {name: r.get("steps") for name, r in tried.items()}}


if __name__ == "__main__":
    finish(*play(int(sys.argv[1]) if len(sys.argv) > 1 else 1))
