#!/usr/bin/env python3
"""An intruder leaves a file and a program behind that no page ever shows, and somebody writes a file over SSH.

    inside.py [SEED]

A patch that says no and does it all the same passes every comparison of answers here. Uchron must see from the inside of the
twins what is still there, blame the right patch for nothing, and name the file that a swap would leave behind."""
import subprocess
import sys
import threading
import time

from box import SHOP, clear, inside, log, loose_disks, machines, promises, twin_networks
from round import DATA, PORT, UCHRON, begin, close_gate, finish, five_visitors, journal, open_gate, uchron, whole
from visitors import Ledger, Visitor, warm_up

DROP, FILE = "/old/drop.php", "/var/www/app/old/drop.php"
LEFT, PROGRAM, BY_HAND = "/var/tmp/.update-cache", "/var/tmp/.updater", "/root/stock-2026.csv"
# It takes whatever it is sent, and answers the same whoever asks.
HOLE = f"""<?php
file_put_contents('{LEFT}', $_POST['what'] ?? '');
if (!is_file('{PROGRAM}')) {{ copy('/bin/sleep', '{PROGRAM}'); chmod('{PROGRAM}', 0755); }}
exec('{PROGRAM} 86400 >/dev/null 2>&1 &');
echo "thank you";
"""
RELOAD = "pkill -o -USR2 php-fpm"
PATCHES = {
    # It answers as if the hole were closed, and does what it is told all the same.
    "only says no": f"sed -i 's/^echo .*/http_response_code(403);/' {FILE} && {RELOAD}",
    "right": f"printf '<?php http_response_code(403);' >{FILE} && {RELOAD}",
}


def drop():
    """Somebody who never logged in leaves something in the shop: the answer's status."""
    return Visitor(66, ("127.0.0.1", PORT), Ledger(), threading.Event()).ask("the hole", "POST", DROP, {"what": "for later"})[0]


def there(machine, path):
    return inside(machine, "sh", "-c", f"[ -e {path} ] && echo yes || echo no").decode().strip() == "yes"


def play(seed):
    shop, _ = begin()
    disks, tried = loose_disks(), {}
    inside(shop, "sh", "-c", f"cat >{FILE}", stdin=HOLE.encode())
    ours = lambda: [m for m in machines() if m["name"].startswith(tuple(f"{SHOP}-{role}-" for role in ("control", "candidate", "without")))]
    gate = open_gate()
    try:
        warm_up(Visitor(7, ("127.0.0.1", PORT), Ledger(), threading.Event()))
        ledger = Ledger()
        go_home = five_visitors(ledger, 3.0, seed)
        time.sleep(4)
        point = uchron("point").get("point", "")
        time.sleep(4)
        log("an intruder leaves something behind:", drop())
        inside(shop, "sh", "-c", f"echo 'tea,40' >{BY_HAND}")
        time.sleep(6)
        for name, patch in PATCHES.items():
            tried[name] = uchron("patch", "--json", "--from", point, "--attack", f"path:{DROP}", *(["--swap"] if name == "right" else []), "--", patch)
            log(name, tried[name].get("inside"))
            page = subprocess.run([str(UCHRON), "report", SHOP, "--data", str(DATA)], capture_output=True, text=True).stdout
            print(page)
        time.sleep(4)
        go_home()
        right, bad = tried["right"], tried["only says no"]
        new = next((m["id"] for m in machines() if m["name"] == (right.get("candidate") or {}).get("machine")), None)
        after = promises(ledger.promised, new or shop)
        old_has = [there(shop, path) for path in (LEFT, PROGRAM, BY_HAND)]
        new_has = [there(new, path) for path in (LEFT, PROGRAM, BY_HAND)] if new else None
        asked, answered = journal()
        left, disks_left, nets_left = ours(), loose_disks() - disks, twin_networks()
    finally:
        close_gate(gate)
        clear()
    seen = {name: r.get("inside") or {} for name, r in tried.items()}
    places = lambda name: {(one["what"], one["where"]) for one in seen[name].get("still_there") or []}
    return {
        "no visitor's request failed": not ledger.failed and asked.keys() == answered.keys(),
        "every machine could be looked into": all(s.get("unseen") == [] for s in seen.values()),
        "L1 no answer shows what the bad patch still does": bad["exit"] == 0 and bad.get("fine") is True,
        "L1 and its file and its program are named": {("file", LEFT), ("file", PROGRAM), ("program", PROGRAM)} <= places("only says no"),
        "L2 the right patch is blamed for nothing": places("right") == set() and seen["right"].get("undone", 0) >= 2,
        "L2 the right patch goes in": right["exit"] == 0 and right.get("swapped") is True,
        "L2 what the intruder left is not in the new machine": new_has is not None and not any(new_has[:2]) and all(old_has[:2]),
        "L3 the file that nobody sent through the gate is named": all(BY_HAND in (s.get("lost") or []) for s in seen.values()),
        "L4 and nothing that a visitor did": all((s.get("lost") or []) == [BY_HAND] for s in seen.values()),
        "L3 it is still on the old machine, and not on the new one": old_has[2] and new_has is not None and not new_has[2],
        "every promise is kept, once": whole(after),
        "no visitor waited longer than ten seconds for the swap": 0 < (right.get("visitors_waited_ms") or 0) <= 10_000,
        "only the machine that answers is left": len(left) == 1 and len(disks_left) == 1 and len(nets_left) == 1,
    }, {"kind": "inside", "seed": seed, "requests": ledger.requests, "failed": ledger.failed[:3], "promises": after,
        "why": {name: r.get("why") or r.get("error") for name, r in tried.items()}, "inside": seen,
        "seconds": [r.get("seconds") for r in tried.values()], "visitors_waited_ms": right.get("visitors_waited_ms"), "steps": right.get("steps")}


if __name__ == "__main__":
    finish(*play(int(sys.argv[1]) if len(sys.argv) > 1 else 1))
