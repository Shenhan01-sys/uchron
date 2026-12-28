#!/usr/bin/env python3
"""Whether an agent can live in a machine without a network device, before anything is built on it: such a machine starts,
nobody can be reached from inside, it is kept as a point, three go on from there at once, and one can be talked to for a
quarter of an hour, also when nobody says anything for most of that time."""
import hashlib
import json
import os
import subprocess
import sys
import threading
import time
from pathlib import Path

from box import IMAGE, SHOP_NET, arch, clear, inside, log, machines, network, open_shop, vx

ROOM = "lab-room"
MINUTES = int(os.environ.get("LAB_MINUTES") or 15)
# What an agent would try first: the internet, a name server, what clouds tell their machines, and the machines around it.
# The kernel always has a few names of devices that are none, such as dummy0. One that leads anywhere has a device behind it.
REAL = "cd /sys/class/net; for n in *; do [ -e $n/device ] && echo $n; done; true"
KNOCK = "timeout 4 bash -c 'exec 3<>/dev/tcp/{}/{}' 2>/dev/null && echo open || echo shut"
# The host is number 2 on a machine's own line to it, which is no network device. Ports are asked for one by one.
VSOCK = r"""
my @open; for my $port (1..2048, 5000..5300, 8000..8100, 9000..9100, 10000..10100, 50051, 52000..52010) {
  socket(my $s, 40, 1, 0) or do { print "none: $!"; exit };
  push @open, $port if connect($s, pack('SSLLL', 40, 0, $port, 2, 0)); close $s;
}
print "open: @open";
"""


def disk(name):
    made = vx("disk", "from-image", IMAGE, "--architecture", {"amd64": "x86-64"}.get(arch(), arch()), "--name", name)["id"]
    vx("disk", "wait", made, as_json=False)
    return made


def start(name, *net):
    return vx("machine", "create", disk(name), "--name", name, "--cpus", "1", "--memory", "256M", *net, "--wait", "--",
              "sleep", "infinity")["id"]


def says(machine, script):
    return inside(machine, "bash", "-c", script, timeout=120).decode().strip()


def branch(point, name):
    """A machine that goes on from the point, without a network device as well: its id, and how long that took."""
    began = time.time()
    source = next(d["disk"] for d in vx("point", "get", point)["disks"] if d["name"] == "boot")
    copy = vx("disk", "copy", source, "--name", name)["id"]
    vx("disk", "wait", copy, as_json=False)
    born = vx("machine", "create", copy, "--point", point, "--name", name, "--wait")["id"]
    return born, round(time.time() - began, 2)


class Talk:
    """One long exec: every line said to it comes back."""

    def __init__(self, machine):
        self.line = subprocess.Popen(["vx", "machine", "exec", "--input", machine, "--", "bash", "-c",
                                      'while read -r l; do echo "heard $l"; done'],
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)

    def ask(self, word):
        self.line.stdin.write(word + "\n")
        self.line.stdin.flush()
        return self.line.stdout.readline().strip() == f"heard {word}"


def talk(machine, pauses, told, name):
    try:
        line = Talk(machine)
        answered = [line.ask("first")]
        for n, pause in enumerate(pauses):
            time.sleep(pause)
            answered.append(line.ask(f"word {n}"))
        line.line.stdin.close()
        told[name] = {"asked": len(answered), "answered": sum(answered), "exit": line.line.wait(30)}
    except Exception as e:  # what breaks is what this is to find out
        told[name] = {"broke": repr(e)[:300]}
    log(name, told[name])


def play(seed):
    told = {}
    shop, ip = open_shop()
    # The same knocks from a machine that has a net: without this, a door that is always shut would pass as well.
    cabled = start("lab-cabled", "--net", f"eth0={network(SHOP_NET)}")
    room = start(ROOM)
    doors = [("1.1.1.1", 443), ("1.1.1.1", 53), ("169.254.169.254", 80), (ip, 80), (ip, 9)]
    for name, machine in (("cabled", cabled), ("room", room)):
        told[name] = {f"{to}:{port}" if to != ip else f"shop:{port}": says(machine, KNOCK.format(to, port)) for to, port in doors}
        told[name]["devices"] = says(machine, REAL).split()
        told[name]["routes"] = len(says(machine, "tail -n +2 /proc/net/route").splitlines())
        told[name]["line to the host"] = inside(machine, "perl", "-e", VSOCK, timeout=300).decode()
        log(name, told[name])
    told["what the room sees"] = {"command line": says(room, "cat /proc/cmdline"), "environment": sorted(says(room, "env | cut -d= -f1").split()),
                                  "mounts": says(room, "cut -d' ' -f1-3 /proc/mounts").splitlines()}
    # Something that is only in memory, to see that a branch goes on from there, and that one hears nothing of another.
    says(room, "mkdir -p /dev/shm && (setsid bash -c 'n=0; while :; do echo $((n++)) >/dev/shm/count; sleep 0.1; done' >/dev/null 2>&1 &) ; sleep 2")
    began = time.time()
    point = vx("machine", "capture", room, "--name", "lab-room-ready")["id"]
    vx("point", "wait", point, as_json=False)
    told["capture_seconds"] = round(time.time() - began, 2)
    count = int(says(room, "cat /dev/shm/count"))
    born, together = [None] * 3, time.time()

    def bear(i):
        born[i] = branch(point, f"lab-room-{i}")

    each = [threading.Thread(target=bear, args=(i,)) for i in range(3)]
    [t.start() for t in each], [t.join() for t in each]
    told["three_branches_seconds"] = round(time.time() - together, 2)
    told["branch_seconds"] = [b and b[1] for b in born]
    if None not in born:
        first, second, third = [b[0] for b in born]
        says(first, "echo mine >/root/mark; echo mine >/dev/shm/mark")
        told["branches"] = {
            "go on counting": [int(says(m, "cat /dev/shm/count")) > 10 for m in (first, second, third)],
            "devices": [says(m, REAL).split() for m in (first, second, third)],
            "another one's mark": [says(m, "cat /root/mark /dev/shm/mark 2>/dev/null; true") for m in (second, third)],
        }
        big = os.urandom(20 << 20)
        began = time.time()
        heard = inside(second, "sha256sum", stdin=big).decode().split()[0]
        told["20 MiB in"] = {"right": heard == hashlib.sha256(big).hexdigest(), "seconds": round(time.time() - began, 2)}
        began = time.time()
        out = inside(second, "head", "-c", str(20 << 20), "/dev/zero")
        told["20 MiB out"] = {"right": len(out) == 20 << 20, "seconds": round(time.time() - began, 2)}
        log({k: told[k] for k in ("capture_seconds", "three_branches_seconds", "branches", "20 MiB in", "20 MiB out")}, count)
        long = [threading.Thread(target=talk, args=(first, [20] * (3 * MINUTES), told, "talked")),
                threading.Thread(target=talk, args=(second, [60 * (MINUTES - 1), 10], told, "silent"))]
        [t.start() for t in long], [t.join() for t in long]
    clear()
    told["left"] = [m["name"] for m in machines() if m["name"].startswith("lab-")]
    shut = {k: v for k, v in told["room"].items() if ":" in k}
    checks = {
        "a machine without a net device starts": True,
        "the knocks mean something: with a net they are answered": told["cabled"]["1.1.1.1:443"] == told["cabled"]["shop:80"] == "open",
        "nobody can be reached from the room": set(shut.values()) == {"shut"} and told["room"]["devices"] == [] and told["room"]["routes"] == 0 and told["cabled"]["devices"] == ["eth0"],
        "three branches go on from one point, and hear nothing of each other": None not in born and all(told["branches"]["go on counting"])
            and told["branches"]["devices"] == [[]] * 3 and told["branches"]["another one's mark"] == ["", ""],
        f"it can be talked to for {MINUTES} minutes": all(told.get(k, {}).get("answered") == told.get(k, {}).get("asked", 0) != 0 for k in ("talked", "silent")),
        "nothing is left": told["left"] == [],
    }
    result = {"round": "room", "seed": seed, "told": told, "checks": checks, "passed": all(checks.values())}
    log(json.dumps(result, indent=1))
    with (Path(__file__).resolve().parent / "results.jsonl").open("a") as f:
        f.write(json.dumps(result) + "\n")
    return result["passed"]


if __name__ == "__main__":
    clear()
    sys.exit(0 if play(int(sys.argv[1]) if len(sys.argv) > 1 else 1) else 1)
