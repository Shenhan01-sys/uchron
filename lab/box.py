"""The lab's hands on virtax, through `vx`: build the shop once, start copies of it, look at them, and clear away."""
import json
import re
import socket
import subprocess
import sys
import threading
import time
from pathlib import Path

from visitors import Ledger, Visitor, warm_up

LAB = Path(__file__).resolve().parent
UCHRON = LAB.parent / "target/release/uchron"
CLOCK = LAB.parent / "target/release/uchron-clock"
PARENT, SHOP_NET, TWINS_NET, SHOP = "uchron-lab-parent", "uchron-lab", "uchron-lab-twins", "lab-shop"
STARTED = time.time()


def log(*what):
    print(f"[{time.time() - STARTED:6.1f}]", *what, flush=True)


def vx(*args, stdin=None, as_json=True, timeout=300):
    # The switch goes before the rest: after a `--` it would be a word of the command the machine runs.
    done = subprocess.run(["vx", *args[:2], *(["--json"] if as_json else []), *args[2:]], input=stdin, capture_output=True, timeout=timeout)
    if done.returncode:
        raise RuntimeError(f"vx {' '.join(args[:3])}: {done.stderr.decode()[-400:]}")
    return json.loads(done.stdout) if as_json else done.stdout


def arch():
    return subprocess.run(["dpkg", "--print-architecture"], capture_output=True, text=True, check=True).stdout.strip()


def machines():
    return vx("machine", "list")["machines"]


def inside(machine, *command, stdin=None, timeout=300):
    return vx("machine", "exec", *(["--input"] if stdin else []), machine, "--", *command, stdin=stdin, as_json=False, timeout=timeout)


def address(machine):
    return re.search(r'"(10\.\d+\.\d+\.\d+)', json.dumps(vx("machine", "get", machine)))[1]


def network(name):
    found = [n["id"] for n in vx("network", "list").get("networks", []) if n["name"] == name]
    return found[0] if found else vx("network", "create", "--name", name)["id"]


def wait_port(ip, port, seconds=60):
    until = time.time() + seconds
    while time.time() < until:
        try:
            socket.create_connection((ip, port), 1).close()
            return
        except OSError:
            time.sleep(0.1)
    raise RuntimeError(f"nothing answers at {ip}:{port}")


def clear(prefix="lab-"):
    """Clears away the machines, points and disks this lab made, by their names."""
    for m in [m for m in machines() if m["name"].startswith(prefix)]:
        subprocess.run(["vx", "machine", "stop", m["id"], "--force", "--wait"], capture_output=True)
        subprocess.run(["vx", "machine", "remove", m["id"], "--disks", "all"], capture_output=True)
    for p in [p for p in vx("point", "list").get("points", []) if p["name"].startswith(prefix)]:
        subprocess.run(["vx", "point", "remove", p["id"]], capture_output=True)
    for d in [d for d in vx("disk", "list").get("disks", []) if (d.get("name") or "").startswith(prefix)]:
        subprocess.run(["vx", "disk", "remove", d["id"]], capture_output=True)


def build_parent():
    """The shop every round starts from: an unchanged Kanboard on Ubuntu, with people and boards, warm, as a point."""
    if any(p["name"] == PARENT for p in vx("point", "list").get("points", [])):
        return
    disk = vx("disk", "from-image", "docker.io/library/ubuntu:24.04", "--architecture", {"amd64": "x86-64"}.get(arch(), arch()),
              "--name", "lab-parent")["id"]
    vx("disk", "wait", disk, as_json=False)
    parent = vx("machine", "create", disk, "--name", "lab-parent", "--cpus", "1", "--memory", "640M",
                "--net", f"eth0={network(SHOP_NET)}", "--wait", "--", "sleep", "infinity")["id"]
    parts = [str(p) for p in (LAB / "parts").iterdir() if p.name.endswith((f"7.15_{arch()}.deb", "7.15_all.deb", ".zip"))]
    packed = subprocess.run(["tar", "c", "--transform", "s,.*/,lab/,", *parts, str(CLOCK), str(LAB / "machine/setup.sh"),
                             str(LAB / "machine/site.conf"), str(LAB / "machine/dump.py")], capture_output=True, check=True)
    inside(parent, "tar", "x", "-C", "/root", stdin=packed.stdout)
    log("installing the shop:", inside(parent, "bash", "/root/lab/setup.sh", timeout=1200).decode().strip().splitlines()[-1:])
    ip = address(parent)
    wait_port(ip, 80), wait_port(ip, 9)
    owner = Visitor(0, (ip, 80), Ledger(), threading.Event())
    for project in ("Shop", "Warehouse"):
        owner.api("createProject", name=project)
    for n in range(8):
        person = owner.api("createUser", username=f"person{n}", password="lab-only")
        for project in (1, 2):
            owner.api("addProjectUser", project_id=project, user_id=person, role="project-member")
    owner.api("createTask", title="contested", project_id=1)
    warm_up(Visitor(7, (ip, 80), Ledger(), threading.Event()), 3)
    point = vx("machine", "capture", parent, "--name", PARENT)["id"]
    vx("point", "wait", point, as_json=False)
    clear("lab-parent")
    log("the shop is ready as point", point)


def open_shop():
    """A shop that carries on from the parent point: its machine id and address."""
    point = next(p["id"] for p in vx("point", "list")["points"] if p["name"] == PARENT)
    source = next(d["disk"] for d in vx("point", "get", point)["disks"] if d["name"] == "boot")
    disk = vx("disk", "copy", source, "--name", "lab-shop")["id"]
    vx("disk", "wait", disk, as_json=False)
    shop = vx("machine", "create", disk, "--point", point, "--name", SHOP, "--net", f"eth0={network(SHOP_NET)}", "--wait")["id"]
    ip = address(shop)
    wait_port(ip, 9), wait_port(ip, 80)
    return shop, ip


def promises(promised, machine):
    """How many promised tasks are missing from a machine's database, and how many are there more than once."""
    titles = [t["title"] for t in json.loads(inside(machine, "python3", "/root/lab/dump.py"))["tasks"]]
    counts = [titles.count(t) for t in promised]
    return {"promised": len(promised), "missing": counts.count(0), "doubled": sum(c > 1 for c in counts)}


if __name__ == "__main__":
    {"build": build_parent, "clear": lambda: clear("lab-")}[sys.argv[1]]()
