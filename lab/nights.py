#!/usr/bin/env python3
"""What one night found has to be there the next: `uchron audit --nightly`, night after night, in days of a hundred seconds.

    nights.py [SEED]

A night in which the update changes nothing is told once. Then an intruder comes through the hole that it closes, and that
night tells of it. In the morning the update goes in by itself, as Ubuntu has it, and the audit of the next night starts
behind the intruder: it finds nothing, and has to say what is still open before anything else. The command it gives is run as
it stands, on points that the gate let go of as it always does. An undo has to bring the intruder back into the report, and
only somebody who has looked closes it for good. Another one uses the hole five times, and looks like a page that the update
breaks: that has to stay as well when the update went in and nothing is missing any more."""
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

DAY = 100
os.environ["UCHRON_LAB_DAY"] = str(DAY)

from audit import RENAMED, first_task, shop_tools  # noqa: E402
from box import FIRST, SHOP, UCHRON, clear, inside, log, loose_disks, machines, promises, twin_networks, vx  # noqa: E402
from round import DATA, HOLE, PORT, begin, close_gate, finish, five_visitors, journal, open_gate, uchron, watch_nets, whole  # noqa: E402
from visitors import Ledger, Visitor, warm_up  # noqa: E402

MAIL = Path(tempfile.mkdtemp())


def night(name, updates):
    """One audit as a timer starts it, and whether anybody heard of it."""
    # On a slow server the twins are hardly faster than the visitors who keep coming, and one rehearsal took seven minutes.
    letter, began, pool = MAIL / name, time.time(), int(vx("cluster", "totals")["poolUsed"]) >> 20
    done = subprocess.run([str(UCHRON), "audit", SHOP, "--data", str(DATA), "--nightly", "--updates", str(updates), "--restart", "shop-restart",
                           "--tell", f"cat >'{letter}'", "--json"], capture_output=True, text=True, timeout=1500)
    print(done.stderr[-2000:], flush=True)
    r = json.loads(done.stdout) if done.stdout.strip() else {"error": done.stderr[-300:]}
    print(r.get("text"), flush=True)
    r |= {"code": done.returncode, "heard": letter.read_text() if letter.exists() else None, "seconds": round(time.time() - began, 1), "at": began, "pool_mib": pool}
    log(f"{name}: {(r.get('night') or {}).get('verdict')}, open {r.get('still_open')}, {'told' if r['heard'] else 'not told'}, exit {r['code']}, {pool} MiB of the pool were used")
    return r


def nothing(folder):
    """What `uchron updates` leaves when the machine has everything."""
    folder.mkdir()
    (folder / "updates.json").write_text(json.dumps({"listed": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()), "updates": [], "skipped": []}))
    return folder


def points():
    return [p for p in uchron("points", "--json").get("points") or [] if p["here"]]


def play(seed):
    shop, _ = begin()
    updates = Path(tempfile.mkdtemp())
    old, new, none = shop_tools("1.0", updates / "before"), shop_tools("1.1", updates / "tools"), nothing(updates / "none")
    put = lambda folder, then: inside(shop, "sh", "-c", f"cat >/root/tools.deb && dpkg -i /root/tools.deb && {then}", stdin=next(folder.glob("*.deb")).read_bytes())
    put(old, "shop-restart && sleep 1")
    disks, seen, stop, all_of = loose_disks(), {}, threading.Event(), {}
    # Each point holds the shop's memory, and all of them share a pool of 16 GiB with the twins.
    gate = open_gate("--every", "20s")
    try:
        visitor = lambda no: Visitor(no, ("127.0.0.1", PORT), Ledger(), threading.Event())
        warm_up(visitor(7))
        ledger = Ledger()
        go_home = five_visitors(ledger, 2.0, seed)
        threading.Thread(target=watch_nets, args=(seen, stop, ("control", "candidate", "without")), daemon=True).start()
        time.sleep(DAY / 2)
        all_of["nothing yet"] = night("nothing yet", none)
        all_of["quiet"] = night("quiet", new)
        all_of["the same"] = night("the same", new)
        intruder = visitor(66)
        log("an intruder renames a task on everybody's board:", intruder.ask("the hole", "POST", HOLE, {"id": 1, "title": RENAMED})[0])
        time.sleep(10)
        all_of["found"] = night("found", new)
        came = [r["no"] for r in uchron("requests", "--json", "--only", f"path:{HOLE}").get("requests") or []]
        # The update goes in by itself, and what the intruder did stays. PHP reads the page anew each time, so nothing has to
        # be started again under the visitors.
        put(new, "true")
        went_in = time.time()

        def a_day_after(then):
            """Waits until the next night starts behind this, by the points that are left by then."""
            until = time.time() + 3.5 * DAY
            while not any(p["at"] > then and p["at"] <= time.time() - DAY - 6 for p in points()) and time.time() < until:
                time.sleep(2)

        a_day_after(went_in)
        while time.time() - all_of["quiet"]["at"] <= 2 * DAY:
            time.sleep(2)
        there = len(points())
        all_of["behind it"] = night("behind it", new)
        all_of["behind it again"] = night("behind it again", new)
        # Exactly the line that stands there, as somebody copies it.
        text = all_of["behind it"].get("text") or ""
        lines = [line.strip() for line in text.splitlines() if line.strip().startswith("uchron patch")]
        path = os.environ | {"PATH": f"{UCHRON.parent}:{os.environ['PATH']}"}
        put_in = subprocess.run(lines[0] if lines else "false", shell=True, capture_output=True, text=True, env=path, timeout=600)
        print(put_in.stdout[-3000:], put_in.stderr[-2000:], flush=True)
        serving = uchron("status").get("machine")
        machine = lambda name: next((m["id"] for m in machines() if m["name"] == name), shop)
        first = {"old": first_task(shop), "new": first_task(machine(serving))}
        kept = promises(dict(ledger.promised), machine(serving))
        time.sleep(5)
        all_of["healed"] = night("healed", new)
        undone = uchron("undo")
        time.sleep(5)
        all_of["undone"] = night("undone", new)
        listed = subprocess.run([str(UCHRON), "seen", SHOP, "--data", str(DATA)], capture_output=True, text=True)
        wrong = subprocess.run([str(UCHRON), "seen", SHOP, str(came[0] + 1), "--data", str(DATA)], capture_output=True, text=True)
        looked = subprocess.run([str(UCHRON), "seen", SHOP, str(came[0]), "--data", str(DATA)], capture_output=True, text=True)
        all_of["looked at"] = night("looked at", new)
        # The hole is there again, and somebody uses it often. Then the update goes in, and nothing is missing.
        put(old, "true")
        a_day_after(time.time())
        often = visitor(67)
        log("somebody uses the hole five times:", [often.ask("the hole", "POST", HOLE, {"id": 1, "title": f"{RENAMED} {n}"})[0] for n in range(5)])
        time.sleep(10)
        all_of["often"] = night("often", new)
        put(new, "true")
        all_of["often, and it went in"] = night("often, and it went in", none)
        looked_often = subprocess.run([str(UCHRON), "seen", SHOP, "shop-tools", "--data", str(DATA)], capture_output=True, text=True)
        all_of["often, looked at"] = night("often, looked at", none)
        # Copies that write without end. All machines share a pool, and the shop has to write on.
        before, began = len(ledger.took), time.time()
        filler = uchron("patch", "--json", "--from", "now", "--", "n=0; while :; do n=$((n+1)); dd if=/dev/urandom of=/var/tmp/fill$n bs=1M count=500 conv=fsync; done")
        time.sleep(5)
        filled = {"seconds": round(time.time() - began, 1), "slowest": max((t[0] for t in ledger.took[before:]), default=None),
                  "answered": len(ledger.took) - before, "left": [m["name"] for m in machines() if "candidate" in m["name"] or "control" in m["name"]]}
        log("the filler is done:", filler.get("error"), filled)
        last = uchron("status").get("machine")
        go_home()
        stop.set()
        time.sleep(8)
        left = [m["name"] for m in machines() if m["name"].startswith(f"{SHOP}-")]
        disks_left, nets_left = loose_disks() - disks, twin_networks()
        kept_after = promises(ledger.promised, machine(last))
        requests, answered = journal()
    finally:
        stop.set()
        close_gate(gate)
        clear()
    of = lambda name: all_of.get(name) or {}
    verdict = {k: (r.get("night") or {}).get("verdict") for k, r in all_of.items()}
    heard = {k: r["heard"] is not None for k, r in all_of.items()}
    codes = {k: r["code"] for k, r in all_of.items()}
    is_open = {k: r.get("still_open") for k, r in all_of.items()}
    broke = {k: r.get("open_updates") for k, r in all_of.items()}
    after = of("often, and it went in")
    began = (of("behind it").get("night") or {}).get("first")
    slowest = max((t[0] for t in ledger.took), default=None)
    # Where the machine that came back told somebody something else, undo keeps the other one and says so.
    kept_by_undo = {serving} if undone.get("undone") and undone.get("otherwise") else set()
    return {
        "N27 an update that may go in is told, and the same again is not": verdict["quiet"] == verdict["the same"] == "put in"
            and heard["quiet"] and not heard["the same"] and codes["quiet"] == codes["the same"] == 0 and "PUT THEM IN" in (of("quiet")["heard"] or ""),
        "N27 a night in which nothing is missing says so": verdict["nothing yet"] == "nothing" and codes["nothing yet"] == 0 and heard["nothing yet"],
        "N27 what is found is told": heard["found"] and verdict["found"] == "look" and codes["found"] == 3 and len(came) == 1 and is_open["found"] == came,
        "N38 the third night starts behind the intruder, by the points that the gate left": began is not None and began > came[0]
            and all_of["behind it"]["at"] - all_of["quiet"]["at"] > 2 * DAY and there < 60,
        "N24 an update that went in by itself does not close it": verdict["behind it"] == "nothing" and is_open["behind it"] == came,
        "N23 it stands first, and exits with 3": text.startswith("STILL OPEN.") and codes["behind it"] == codes["behind it again"] == 3,
        "N23 there is one command, from before the intruder": len(lines) == 1 and f" --attack {came[0]} " in lines[0] and "PUT THEM IN" not in text,
        "N23 and it works": put_in.returncode == 0 and serving != SHOP and first == {"old": RENAMED, "new": FIRST},
        "N24 the machine that never got it closes it": is_open["healed"] == [] and codes["healed"] == 0 and heard["healed"],
        "N24 an undo opens it again, and that is told": undone.get("undone") is True and is_open["undone"] == came and codes["undone"] == 3 and heard["undone"],
        "N24 only somebody who has looked closes that one": listed.returncode == 3 and str(came[0]) in listed.stdout and wrong.returncode == 1
            and looked.returncode == 0 and is_open["looked at"] == [] and codes["looked at"] == 0,
        "N42 whoever used the hole five times is told, and no request is named": verdict["often"] == "breaks" and codes["often"] == 3 and heard["often"]
            and "--swap" not in json.dumps(of("often")) and is_open["often"] == [] and len(broke["often"]) == 1 and broke["often"][0].startswith("shop-tools "),
        "N42 the update that went in does not close that": verdict["often, and it went in"] == "nothing" and codes["often, and it went in"] == 3
            and broke["often, and it went in"] == broke["often"] and (after.get("text") or "").startswith("STILL OPEN.") and f"uchron seen {SHOP} shop-tools" in after["text"],
        "N42 only somebody who has looked closes it": looked_often.returncode == 0 and broke["often, looked at"] == [] and codes["often, looked at"] == 0,
        "N27 the same night again is not told": not heard["behind it again"],
        "N41 copies that fill the pool are ended before the shop can write no more": filler["exit"] == 1 and "filling virtax's pool" in (filler.get("error") or "")
            and filled["answered"] >= 20 and 0 < filled["slowest"] < 4 and filled["left"] == [],
        "N33 no visitor's request failed": not ledger.failed and requests.keys() == answered.keys(),
        "N33 nobody waited for more than four seconds": slowest is not None and slowest < 4,
        "N33 no twin had a way out, and nothing is left": len(seen) >= 8 and all(out and not any(out) for _, out in seen.values())
            and set(left) == ({last} - {SHOP}) | kept_by_undo and len(disks_left) == len(nets_left) == len(left),
        "N33 every promise is kept, once": whole(kept) and whole(kept_after),
    }, {"kind": "nights", "seed": seed, "requests": ledger.requests, "failed": ledger.failed[:3], "promises": kept_after, "intruder": came,
        "nights": {k: {"verdict": verdict[k], "why": (r.get("night") or {}).get("why") or r.get("error"), "told": heard[k], "exit": codes[k], "open": is_open[k], "open_updates": broke[k],
                       "first": (r.get("night") or {}).get("first"), "until": (r.get("night") or {}).get("until"), "seconds": r["seconds"], "pool_mib": r["pool_mib"]} for k, r in all_of.items()},
        "points_left": there, "slowest_request_s": slowest, "longest_audit_s": max(r["seconds"] for r in all_of.values()), "line": lines, "put_in": put_in.returncode, "first": first, "undo": undone.get("error"),
        "filled": filled, "filler": filler.get("error"), "left": left, "kept_by_undo": sorted(kept_by_undo), "twins_seen": len(seen)}


if __name__ == "__main__":
    finish(*play(int(sys.argv[1]) if len(sys.argv) > 1 else 1))
