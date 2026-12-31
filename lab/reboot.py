#!/usr/bin/env python3
"""Patches that close the hole now, and what is left of them once the server was started again.

    reboot.py [SEED]

The shop of the other rounds is started by hand, in a machine that does nothing by itself. Here its machine starts it, as a
real server does. One patch is only in memory, one leaves the server unable to start, and one is right. A client goes away
and a gate is killed while the machines are there that `--restart` starts. In the end the same is asked of a shop that is
started by hand: nobody can tell then, and nobody is refused for it."""
import json
import os
import socket
import subprocess
import sys
import threading
import time
import uuid

from attack import RENAMED, rename, title
from box import (FIRST, SHOP, SHOP_NET, UCHRON, address, clear, inside, log, loose_disks, machines, network, open_shop,
                 promises, twin_networks, vx, wait_port)
from round import (CLOSE_HOLE, DATA, HOLE, PORT, begin, close_gate, finish, five_visitors, journal, open_gate, uchron,
                   watch_nets, whole)
from visitors import Ledger, Visitor, warm_up

ROLES = ("control", "candidate", "without", "second", "restarted")
SECRET = f"lab-only-{uuid.uuid4().hex}"
HELPER = "" if os.environ.get("LAB_CLOCK") == "service" else "setsid /root/lab/uchron-clock >/dev/null 2>&1 </dev/null & "
# Without its secret it does not start, so whoever starts it again has to pass that on.
STARTS = f'[ -n "$SHOP_SECRET" ] || exit 1; mkdir -p /run/php; {HELPER}php-fpm8.3 -D && nginx; exec sleep infinity'
# /tmp is in the machine's memory. The web server runs with the settings there, and those on the disk stay as they are.
SETTINGS = "/tmp/nginx"
IN_MEMORY = (f"cp -r /etc/nginx {SETTINGS} && rm {SETTINGS}/sites-enabled/default && "
             f"sed 's,^    location / ,    location = {HOLE} {{ deny all; }}\\n&,' /etc/nginx/sites-available/default >{SETTINGS}/sites-enabled/default && "
             f"grep -q 'deny all; }}$' {SETTINGS}/sites-enabled/default && grep -q '{HOLE}' {SETTINGS}/sites-enabled/default && "
             f"sed -i 's,/etc/nginx,{SETTINGS},g' {SETTINGS}/nginx.conf && nginx -s stop; "
             "for i in $(seq 100); do pgrep -x nginx >/dev/null || break; sleep 0.1; done; "
             f"nginx -c {SETTINGS}/nginx.conf")
PATCHES = {
    "in memory": IN_MEMORY,
    # The web server that runs has read its settings already.
    "does not start": f"{CLOSE_HOLE} && echo 'no such setting;' >/etc/nginx/conf.d/broken.conf",
    "right": CLOSE_HOLE,
}


def starts_itself():
    """The shop on a disk of its own, in a machine whose command starts it: its machine id and address."""
    by_hand, _ = open_shop(name="lab-by-hand")
    inside(by_hand, "sync")
    boot = next(d["disk"] for d in vx("machine", "get", by_hand)["shape"]["devices"] if d.get("name") == "boot")
    disk = vx("disk", "copy", boot, "--name", SHOP)["id"]
    vx("disk", "wait", disk, as_json=False)
    shop = vx("machine", "create", disk, "--name", SHOP, "--cpus", "1", "--memory", "640M", "--env", f"SHOP_SECRET={SECRET}",
              "--net", f"eth0={network(SHOP_NET)}", "--wait", "--", "bash", "-c", STARTS)["id"]
    clear("lab-by-hand")
    ip = address(shop)
    wait_port(ip, 80)
    if HELPER:
        wait_port(ip, 9)
    return shop, ip


def ours(roles=ROLES):
    return [m["name"] for m in machines() if m["name"].startswith(tuple(f"{SHOP}-{role}-" for role in roles))]


def soon(what, seconds):
    """Waits until it is so, that long at most."""
    until = time.time() + seconds
    while not (so := what()) and time.time() < until:
        time.sleep(0.1)
    return so


def left(disks):
    """What is there that was not before: twins, disks of nobody, and networks."""
    return ours(), sorted(loose_disks() - disks), [n["name"] for n in twin_networks()]


def outcome(report):
    return (report.get("restart") or {}).get("outcome")


def client_goes_away(ask):
    """Asks the gate for a rehearsal, and hangs up as soon as the first machine is there that starts from nothing."""
    with socket.socket(socket.AF_UNIX) as line:
        line.connect(str(DATA / "control.sock"))
        line.sendall(f"rehearse {json.dumps(ask)}\n".encode())
        return soon(lambda: ours(("restarted",)), 180)


def of_its_own(seed):
    """The patches on a shop that its machine starts."""
    shop, _ = begin(starts_itself)
    disks, seen, stop, tried, there = loose_disks(), {}, threading.Event(), {}, {}
    gate = open_gate()
    try:
        warm_up(Visitor(7, ("127.0.0.1", PORT), Ledger(), threading.Event()))
        ledger = Ledger()
        go_home = five_visitors(ledger, 3.0, seed)
        time.sleep(4)
        point = uchron("point").get("point", "")
        time.sleep(4)
        log("an intruder renames a task on everybody's board:", rename(RENAMED))
        time.sleep(6)
        found = uchron("requests", "--json", "--only", f"path:{HOLE}").get("requests") or [{}]
        attack = str(found[-1].get("no"))
        threading.Thread(target=watch_nets, args=(seen, stop, ROLES), daemon=True).start()

        def patch(name, *how):
            tried[name] = uchron("patch", "--json", "--from", point, "--attack", attack, *how)
            there[name] = left(disks)
            log(f"{name}: exit {tried[name]['exit']}, {tried[name].get('why') or tried[name].get('error')}")

        patch("nobody asks", "--", PATCHES["in memory"])
        patch("in memory", "--restart", "--swap", "--", PATCHES["in memory"])
        page = subprocess.run([str(UCHRON), "report", SHOP, "--data", str(DATA)], capture_output=True, text=True).stdout
        subprocess.run([str(UCHRON), "report", SHOP, "--data", str(DATA), "--html", str(DATA / "page.html")], capture_output=True)
        patch("does not start", "--restart", "--", PATCHES["does not start"])
        gone = client_goes_away({"from": point, "attack": attack, "command": CLOSE_HOLE, "restart": True})
        log("the client went away while there was", gone)
        there["a client goes away"] = soon(lambda: left(disks) == ([], [], []), 60) and ([], [], []) or left(disks)
        patch("right", "--restart", "--swap", "--", PATCHES["right"])
        time.sleep(4)
        go_home()
        stop.set()
        new = next((m["id"] for m in machines() if m["name"] == (tried["right"].get("candidate") or {}).get("machine")), None)
        titles = [title(m) for m in (shop, new) if m]
        after = promises(ledger.promised, new or shop)
        again = rename("an intruder came back")
        asked, answered = journal()
        # Nobody named an attack, and nothing is patched. The gate is killed while two machines start for that.
        point = uchron("point").get("point", "")
        warm_up(Visitor(6, ("127.0.0.1", PORT), Ledger(), threading.Event()), 1)
        nothing = uchron("patch", "--json", "--from", point, "--restart", "--", "true")
        doomed = threading.Thread(target=uchron, args=("patch", "--from", point, "--restart", "--", "true"))
        doomed.start()
        killed = soon(lambda: ours(("restarted",)), 180)
        gate.kill()
        gate.wait(20), doomed.join(60)
        log("the gate is killed while there is", killed)
        gate = open_gate()
        only_new = lambda: len(ours()) == len(loose_disks() - disks) == len(twin_networks()) == 1
        cleared = soon(only_new, 90)
        there["a gate is killed"] = left(disks)
    finally:
        stop.set()
        close_gate(gate)
        told = [str(f) for f in DATA.rglob("*") if f.is_file() and SECRET.encode() in f.read_bytes()]
        reports = {f.name: f.read_bytes() for f in (DATA / "reports").glob("run-*.json")}
        html = (DATA / "page.html").read_text() if (DATA / "page.html").exists() else ""
        clear()
    print(page)
    against = {name: r.get("against") or [] for name, r in tried.items()}
    memory, right = tried["in memory"], tried["right"]
    cold = [(name, out) for name, out in seen.values() if "-restarted-" in name]
    checks = {
        "no visitor's request failed": not ledger.failed and asked.keys() == answered.keys(),
        "L5 without --restart nothing speaks against the patch in memory": tried["nobody asks"]["exit"] == 0
            and "restart" not in tried["nobody asks"],
        "L5 with it the patch is refused for that alone, exit code 3": memory["exit"] == 3 and memory.get("swapped") is False
            and outcome(memory) == "gone" and len(against["in memory"]) == 1 and "after a restart" in against["in memory"][0],
        "L5 the report says so, as text and as a page": "restart  the patch is gone" in page and "After a restart" in html,
        "a patch with which the server does not start is refused": tried["does not start"]["exit"] == 3
            and outcome(tried["does not start"]) == "does not come up",
        "L6 the right patch survives, and goes in": right["exit"] == 0 and right.get("swapped") is True and outcome(right) == "survives",
        "L6 what the intruder did never happened, and the hole is closed": titles == [RENAMED, FIRST] and again == 403,
        "L6 every promise is kept, once": whole(after),
        "no visitor waited longer than ten seconds for the swap": 0 < (right.get("visitors_waited_ms") or 0) <= 10_000,
        "nothing tells them apart without an attack, and nobody is refused for it": nothing["exit"] == 0
            and outcome(nothing) == "cannot tell",
        "the control twin answered exactly like the shop each time": all((r.get("control") or {}).get("changed") == 0 for r in tried.values()),
        "no machine that was started had a way out": len(cold) >= 2 and all(out and not any(out) for _, out in seen.values()),
        "nothing is left behind by a patch that is refused": [there[name] for name in ("nobody asks", "in memory", "does not start")] == [([], [], [])] * 3,
        "nothing is left behind by a client that goes away": bool(gone) and there["a client goes away"] == ([], [], []),
        "only the machine that answers is left after the swap": [len(some) for some in there["right"]] == [1, 1, 1],
        "nothing is left behind by a gate that is killed": bool(killed) and bool(cleared),
        "the secret in the machine's environment is told nowhere": told == [],
    }
    return checks, reports, {
        "requests": ledger.requests, "failed": ledger.failed[:3], "promises": after, "there": there, "told": told,
        "why": {name: r.get("why") or r.get("error") for name, r in (tried | {"nothing": nothing}).items()},
        "restart": {name: r.get("restart") for name, r in (tried | {"nothing": nothing}).items()},
        "seconds": {name: r.get("seconds") for name, r in tried.items()}, "visitors_waited_ms": right.get("visitors_waited_ms"),
        "steps": right.get("steps"),
    }


def by_hand(seed):
    """The right patch on a shop that somebody started by hand: it does not come up from nothing, patched or not."""
    begin()
    disks = loose_disks()
    gate = open_gate()
    try:
        warm_up(Visitor(7, ("127.0.0.1", PORT), Ledger(), threading.Event()))
        ledger = Ledger()
        go_home = five_visitors(ledger, 3.0, seed)
        point = uchron("point").get("point", "")
        time.sleep(3)
        rename(RENAMED)
        time.sleep(5)
        report = uchron("patch", "--json", "--from", point, "--attack", f"path:{HOLE}", "--restart", "--swap", "--", CLOSE_HOLE)
        time.sleep(3)
        go_home()
        new = next((m["id"] for m in machines() if m["name"] == (report.get("candidate") or {}).get("machine")), None)
        after, again, what_is_left = promises(ledger.promised, new) if new else {}, rename("an intruder came back"), left(disks)
    finally:
        close_gate(gate)
        clear()
    return {
        "L7 nobody can tell where the shop is started by hand": outcome(report) == "cannot tell",
        "L7 and the patch goes in all the same": report["exit"] == 0 and report.get("swapped") is True and again == 403,
        "L7 every promise is kept, once": not ledger.failed and whole(after),
        "L7 only the machine that answers is left": [len(some) for some in what_is_left] == [1, 1, 1],
    }, {"by_hand": {"why": report.get("why") or report.get("error"), "restart": report.get("restart"), "left": what_is_left}}


def play(seed):
    checks, reports, told = of_its_own(seed)
    more, told_more = by_hand(seed)
    for name, report in reports.items():  # beside those of the other shop
        (DATA / "reports" / f"own-{name}").write_bytes(report)
    return checks | more, {"kind": "reboot", "seed": seed} | told | told_more


if __name__ == "__main__":
    finish(*play(int(sys.argv[1]) if len(sys.argv) > 1 else 1))
