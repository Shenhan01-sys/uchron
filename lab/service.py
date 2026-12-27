#!/usr/bin/env python3
"""The clock helper as a guest service of virtax: nobody puts it into the machine, and nobody but the gate can use it.

    service.py [SEED]

The cluster has to offer it: OFFER_CLOCK=1 lab/install-virtax.sh, or lab/offer-clock.sh on one that runs. Then a break-in is
undone as in `round.py past`, while something in the machine looks at the clock all the time. In a twin it must never see
today before it has lived through the past."""
import os
import socket
import subprocess
import sys
import threading
import time

os.environ["LAB_CLOCK"] = "service"
from box import FIRST, SHOP, SHOP_NET, address, clear, inside, log, loose_disks, machines, network, promises, tasks, twin_networks, vx  # noqa: E402
from round import CLOSE_HOLE, DATA, HOLE, PORT, begin, close_gate, finish, five_visitors, journal, open_gate, uchron, whole  # noqa: E402
from visitors import Ledger, Visitor, warm_up  # noqa: E402

COPY = "lab-copy"
# Looks at the clock twenty times a second, as a job in the machine might at any moment, and writes down what it saw.
WATCH = "import time\nwith open('/root/times', 'a', 1) as f:\n    while True:\n        print(f'{time.time():.3f}', file=f)\n        time.sleep(0.05)"


def says(ip, lines, wait=3):
    """What the helper answers to somebody on the machine's network who says this."""
    with socket.create_connection((ip, 9), wait) as s:
        s.settimeout(wait)
        s.sendall(lines.encode())
        said = b""
        try:
            while chunk := s.recv(200):
                said += chunk
                if said.count(b"\n") >= lines.count("\n") - lines.startswith("K "):
                    break
        except TimeoutError:
            said += b" (and goes on listening)"
        except ConnectionResetError:
            pass
    return said.decode()


def clock_of(machine):
    """How far the machine's clock is from ours, in seconds."""
    before = time.time()
    told = float(inside(machine, "date", "+%s.%N"))
    return told - (before + time.time()) / 2


def play(seed):
    offered = [s["name"] for s in vx("guest-service", "list")["guestServices"]]
    log("the cluster offers", offered)
    shop, ip = begin()
    disks = loose_disks()
    subprocess.run(["vx", "machine", "exec", shop, "--", "setsid", "-f", "python3", "-c", WATCH], check=True, capture_output=True)
    gate = open_gate()
    try:
        began = (DATA / "watch.log").read_text()
        key = (DATA / "clock-key").read_text()
        strangers = {said: says(ip, said) for said in ("B 0\n", "T 1000000000\n", "K wrong\nT 1000000000\n", "K \nT 1000000000\n", f"K {key[:-1]}\nT 1000000000\n")}
        after_strangers, knows = clock_of(shop), says(ip, f"K {key}\nB 0\n")
        # Whoever is root in the machine wants to be rid of it. virtax's init runs it where nothing in the machine sees it.
        found = subprocess.run(["vx", "machine", "exec", shop, "--", "sh", "-c", "pgrep -f uchron-guest | grep -v $$; pkill -9 -f '[u]chron-guest'"], capture_output=True, text=True).stdout.strip()
        still_there = says(ip, f"K {key}\nB 0\n").strip()
        log("somebody in the machine looks for the helper, and finds:", repr(found))
        warm_up(Visitor(7, ("127.0.0.1", PORT), Ledger(), threading.Event()))
        ledger = Ledger()
        go_home = five_visitors(ledger, 3.0, seed)
        time.sleep(4)
        point = uchron("point").get("point", "")
        time.sleep(4)
        intruder = Visitor(66, ("127.0.0.1", PORT), Ledger(), threading.Event())
        rename = lambda new: intruder.ask("the hole", "POST", HOLE, {"id": 1, "title": new})[0]
        rename("an intruder was here")
        time.sleep(20)  # long enough that nobody can take the past for today
        # A copy of somebody else's, from the very same point. Its clock is none of ours.
        source = next(d["disk"] for d in vx("point", "get", point)["disks"] if d["name"] == "boot")
        disk = vx("disk", "copy", source, "--name", COPY)["id"]
        vx("disk", "wait", disk, as_json=False)
        copy = vx("machine", "create", disk, "--point", point, "--name", COPY, "--net", f"eth0={network(SHOP_NET)}", "--wait")["id"]
        time.sleep(2)
        theirs = clock_of(copy)
        clear(COPY)
        attack = ",".join(str(r["no"]) for r in uchron("requests", "--json", "--only", f"path:{HOLE}").get("requests") or [])
        asked_at = time.time()
        right = uchron("patch", "--json", "--from", point, "--attack", attack, "--swap", "--", CLOSE_HOLE)
        time.sleep(4)
        go_home()
        new = next((m["id"] for m in machines() if m["name"] == (right.get("candidate") or {}).get("machine")), shop)
        first, kept = next(t["title"] for t in tasks(new) if t["id"] == 1), promises(ledger.promised, new)
        stranger = says(address(new), "T 1000000000\n")
        off = clock_of(new)
        seen = [float(line) for line in inside(new, "cat", "/root/times").decode().split()]
        asked, answered = journal()
        left = [m["name"] for m in machines() if m["name"].startswith(f"{SHOP}-")]
        disks_left, nets_left = loose_disks() - disks, twin_networks()
    finally:
        close_gate(gate)
        clear()
    # What the twin saw between its birth and the gate's first word: later than anything it had to live through.
    until = max(q["t0"] for q in asked.values() if q["t0"] < asked_at)
    back_to = [i for i in range(1, len(seen)) if seen[i] < seen[i - 1] - 1]
    too_new = [t for t in seen[:back_to[-1] if back_to else 0] if t >= asked_at]
    log(f"the twin saw today {len(too_new)} times before it lived through the past; its clock went back at {len(back_to)} places")
    return {
        "G3 virtax puts the helper in, and nobody else has to": "uchron-clock" in offered and "virtax starts the clock helper" in began and gate is not None,
        "G1 without the key nobody is answered": set(strangers.values()) == {""} and stranger == "",
        "G1 and nobody changes the clock": abs(after_strangers) < 1,
        "with it the gate is": abs(float(knows) - time.time()) < 3600 if knows.strip() else False,
        "G4 nobody in the machine sees it, or ends it": found == "" and still_there != "",
        "no visitor's request failed": not ledger.failed and asked.keys() == answered.keys(),
        "the right patch goes in, and the replay could be trusted": right["exit"] == 0 and right.get("swapped") is True and right["control"]["changed"] == 0,
        "what the intruder did never happened": first == FIRST,
        "every promise is kept, once": whole(kept),
        "G5 a twin never sees today before it has lived through the past": bool(seen) and not too_new,
        "G6 the clock of somebody else's copy runs as ever": abs(theirs) < 1,
        "after the swap the clock runs, and tells today": abs(off) < 1,
        "only the machine that answers is left": left == [(right.get("candidate") or {}).get("machine")] and len(disks_left) == 1 and len(nets_left) == 1,
    }, {"kind": "service", "seed": seed, "requests": ledger.requests, "failed": ledger.failed[:3], "promises": kept, "strangers": strangers,
        "copy_off_s": round(theirs, 3), "swapped_off_s": round(off, 3), "saw_today": len(too_new),
        "went_back": [[seen[i - 1], seen[i]] for i in back_to][:8], "until": until, "why": right.get("why") or right.get("error"),
        "visitors_waited_ms": right.get("visitors_waited_ms"), "steps": right.get("steps")}


if __name__ == "__main__":
    finish(*play(int(sys.argv[1]) if len(sys.argv) > 1 else 1))
