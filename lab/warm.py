#!/usr/bin/env python3
"""A shop with a lot in memory that nobody ever took a point of, and then one point after another.

    warm.py [SEED [GIB]]

With the first point virtax writes out all of a machine's memory, and every thirty-odd points it merges what they left. Nobody
may have to wait for the one, and nobody longer than it takes a point to give way for the other. No point may get lost
over that, and none may be left that nobody knows."""
import re
import subprocess
import sys
import time

from box import LAB, SHOP, arch, clear, furnish, inside, log, new_machine, vx
from round import DATA, close_gate, finish, five_visitors, open_gate, uchron
from visitors import Ledger

POINTS = 45


def play(seed, gib):
    clear()
    subprocess.run(["rm", "-rf", str(DATA)], check=True)
    DATA.mkdir(parents=True)
    parts = [p for p in (LAB / "parts").iterdir() if p.name.endswith((f"7.15_{arch()}.deb", "7.15_all.deb", ".zip"))]
    parts += [LAB / "machine" / name for name in ("site.conf", "dump.py", "rename.php")]
    shop, ip = new_machine(parts, "setup.sh", 80, cpus=2, memory=f"{int(gib * 1024 + 700)}M", name=SHOP)
    furnish(ip)
    inside(shop, "sh", "-c", f"mount -t tmpfs -o size={int(gib * 1100)}m t /mnt; head -c {int(gib * 1024)}M /dev/urandom > /mnt/much")
    gate, ledger = open_gate("--every", "2s", "--keep-all", "1h"), Ledger()
    try:
        go_home = five_visitors(ledger, 0.5, seed)
        until = time.time() + 420
        while (said := (DATA / "watch.log").read_text()).count("visitors waited") < POINTS and time.time() < until:
            time.sleep(1)
        go_home()
        # Nobody is there any more. These two hold the same requests, and both have to stay.
        twice = [uchron("point").get("point") for _ in range(2)]
        points = uchron("points", "--json").get("points") or []
        there = {p["id"] for p in vx("point", "list").get("points", []) if p["name"].startswith(SHOP)}
    finally:
        close_gate(gate)
    left = [p["name"] for p in vx("point", "list").get("points", [])]
    clear()
    log(said)
    warmed = re.search(r"written out for its first point, in ([\d.]+) s", said)
    held = [int(ms) for ms in re.findall(r"visitors waited (\d+) ms", said)]
    gave = [float(s) for s in re.findall(r"gave way to visitors after ([\d.]+) s", said)]
    known, slowest = {p["point"] for p in points}, max(ledger.took)
    return {
        "no visitor's request failed": not ledger.failed,
        "the memory was written out before anybody came": bool(warmed) and min((p["next"] for p in points), default=9) <= 1,
        "every point that was due was taken": len(held) >= POINTS and "no point is taken" not in said,
        "a point that takes long gives way within five seconds": max(gave, default=0) <= 5,
        "nobody waited longer than six seconds": slowest[0] <= 6,
        "every point there is is known, and every known one is there": known == there and len(there) >= len(held),
        "two of the same requests both stay": len(set(twice)) == 2 and set(twice) <= there,
        "the point that nobody needed is gone": not [name for name in left if "warming" in name],
    }, {"kind": "warm", "seed": seed, "gib": gib, "requests": ledger.requests, "failed": ledger.failed[:3],
        "warmed_s": warmed and float(warmed[1]), "held_ms": held, "gave_way_s": gave, "slowest": slowest}


if __name__ == "__main__":
    finish(*play(int(sys.argv[1]) if len(sys.argv) > 1 else 1, float(sys.argv[2]) if len(sys.argv) > 2 else 1))
