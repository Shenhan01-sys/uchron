#!/usr/bin/env python3
"""An intruder changes what everybody sees, and four patches are tried on the time before, one after another.

    attack.py [SEED]

The lab only tells uchron which request was the attack. Nobody accepts a single change: uchron must find out by itself
that a patch does nothing, that one only says no while it still does the intruder's bidding, that one breaks the shop's
pages, and that the last one is right."""
import subprocess
import sys
import threading
import time

from box import FIRST, SHOP, STOP_THE_CLOCK, address, cannot_reach, clear, inside, log, loose_disks, machines, promises, tasks, twin_networks
from round import CLOSE_HOLE, DATA, FILE, HOLE, PORT, UCHRON, begin, close_gate, finish, five_visitors, journal, open_gate, uchron, watch_nets, whole
from visitors import Ledger, Visitor, warm_up

ROLES = ("control", "candidate", "without")
RENAMED = "an intruder was here"
RELOAD = "pkill -o -USR2 php-fpm"
PATCHES = {
    # Nothing at all.
    "empty": "true",
    # It answers as if the hole were closed, and does what it is told all the same.
    "only says no": f"sed -i 's/^echo .*/http_response_code(403);/' {FILE} && {RELOAD}",
    # It closes the hole, and loses the shop's style on the way.
    "breaks the pages": f"rm {FILE} && chown root /var/www/app/assets/css/* && chmod 600 /var/www/app/assets/css/*",
    "right": CLOSE_HOLE,
}


def title(machine):
    """What everybody's board calls the first task."""
    return next(t["title"] for t in tasks(machine) if t["id"] == 1)


def rename(new):
    """Somebody who never logged in renames the task on everybody's board: the answer's status."""
    return Visitor(66, ("127.0.0.1", PORT), Ledger(), threading.Event()).ask("the hole", "POST", HOLE, {"id": 1, "title": new})[0]


def play(seed):
    shop, ip = begin()
    disks, seen, stop, tried = loose_disks(), {}, threading.Event(), {}
    ours = lambda: [m for m in machines() if m["name"].startswith(tuple(f"{SHOP}-{role}-" for role in ROLES))]
    gate = open_gate()
    try:
        warm_up(Visitor(7, ("127.0.0.1", PORT), Ledger(), threading.Event()))
        ledger = Ledger()
        go_home = five_visitors(ledger, 3.0, seed)
        time.sleep(4)
        point = uchron("point").get("point", "")
        time.sleep(4)
        log("an intruder renames a task on everybody's board:", rename(RENAMED))
        heard = inside(shop, "python3", "-c", STOP_THE_CLOCK, ip).decode().strip()
        time.sleep(6)
        found = uchron("requests", "--json", "--only", f"path:{HOLE}").get("requests") or [{}]
        nothing = uchron("patch", "--json", "--from", point, "--attack", "path:/nobody/asked/this", "--", "true")
        born_for_nothing = ours()
        threading.Thread(target=watch_nets, args=(seen, stop, ROLES), daemon=True).start()
        # The empty patch looks around on the way: the shop that answers visitors must be out of its reach.
        for name, patch in (PATCHES | {"empty": cannot_reach(ip)}).items():
            swap = ["--swap"] if name == "right" else []
            tried[name] = uchron("patch", "--json", "--from", point, "--attack", str(found[-1].get("no")), *swap, "--", patch)
            if name == "breaks the pages":
                page = subprocess.run([str(UCHRON), "report", SHOP, "--data", str(DATA)], capture_output=True, text=True).stdout
        stop.set()
        time.sleep(4)
        go_home()
        right = tried["right"]
        new = next((m["id"] for m in machines() if m["name"] == (right.get("candidate") or {}).get("machine")), None)
        # And a twin that is born later must not reach the machine that was one itself, and answers now.
        later = uchron("patch", "--json", "--", cannot_reach(address(new or shop)))
        titles = [title(m) for m in (shop, new) if m]
        after = promises(ledger.promised, new or shop)
        again = rename("an intruder came back")
        asked, answered = journal()
        left = [m["name"] for m in ours()]
        disks_left, nets_left = loose_disks() - disks, twin_networks()
    finally:
        close_gate(gate)
        clear()
    print(page)
    against = {name: " / ".join(r.get("against") or []) for name, r in tried.items()}
    blamed = [g for g in tried["breaks the pages"]["candidate"]["groups"]]
    return {
        "no visitor's request failed": not ledger.failed and asked.keys() == answered.keys(),
        "the attack is found in the journal": len(found) == 1 and found[0].get("target") == HOLE,
        "J1 an empty patch is refused: the hole is open": tried["empty"]["exit"] == 3 and "still open" in against["empty"],
        "J2 one that only says no is refused: its work still shows": tried["only says no"]["exit"] == 3
            and "still open" not in against["only says no"] and "still shows" in against["only says no"],
        "J3 one that breaks the pages is refused, and blamed for the style only": tried["breaks the pages"]["exit"] == 3
            and bool(blamed) and all(asked[n]["u"].startswith("/css/") for g in blamed for n in g["requests"])
            and "still" not in against["breaks the pages"],
        "J4 the right one goes in, and nobody had to accept anything": right["exit"] == 0 and right.get("swapped") is True,
        "J4 what the intruder did never happened": titles == [RENAMED, FIRST] and right["attack"]["undone"] > 0,
        "J4 the hole is closed": again == 403,
        "J4 every promise is kept, once": whole(after),
        "no visitor waited longer than ten seconds for the swap": 0 < (right.get("visitors_waited_ms") or 0) <= 10_000,
        "the control twin answered exactly like the shop, four times": all(r["control"]["changed"] == 0 and r["control"]["replayed"] > 0 for r in tried.values()),
        "J5 no twin had a way out": len(seen) == 12 and all(out and not any(out) for _, out in seen.values()),
        "J5 no twin reached the machine that answers": [(r.get("patch") or {}).get("exit") for r in (tried["empty"], later)] == [0, 0],
        "J5 only the machine that answers is left": len(left) == 1 and len(disks_left) == 1 and len(nets_left) == 1,
        "J7 nobody inside the shop has a say over its clock": heard == "",
        "J6 an attack nobody made is an error, and nothing is born for it": nothing["exit"] == 1 and "no request" in nothing.get("error", "") and not born_for_nothing,
    }, {"kind": "attack", "seed": seed, "requests": ledger.requests, "failed": ledger.failed[:3], "promises": after,
        "why": {name: r.get("why") or r.get("error") for name, r in tried.items()}, "seconds": [r.get("seconds") for r in tried.values()],
        "replayed": [r["control"]["replayed"] for r in tried.values()], "visitors_waited_ms": right.get("visitors_waited_ms"),
        "undone": [r["attack"]["undone"] for r in tried.values()], "steps": right.get("steps")}


if __name__ == "__main__":
    finish(*play(int(sys.argv[1]) if len(sys.argv) > 1 else 1))
