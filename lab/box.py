"""The lab's hands on virtax, through `vx`: build the shop once, start copies of it, look at them, and clear away."""
import json
import os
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
# Docker Hub lets a server without an account pull only so many images in an hour: name a mirror for many rounds.
IMAGE = os.environ.get("LAB_IMAGE") or "docker.io/library/ubuntu:24.04"
PARENT, SHOP_NET, TWINS_NET, SHOP = "uchron-lab-parent", "uchron-lab", "uchron-lab-twins", "lab-shop"
# The task an intruder writes on.
FIRST = "Take stock on Friday"
# A task in a project nobody opens any more, so that only an intruder's own request shows what happened to it.
LEDGER = 2, "the ledger of 2025"
STARTED = time.time()


def log(*what):
    print(f"[{time.time() - STARTED:6.1f}]", *what, flush=True)


def vx(*args, stdin=None, as_json=True, timeout=300):
    # The switch goes before the rest: after a `--` it would be a word of the command the machine runs.
    command = ["vx", *args[:2], *(["--json"] if as_json else []), *args[2:]]
    for _ in range(20):
        done = subprocess.run(command, input=stdin, capture_output=True, timeout=timeout)
        # The gate may be taking a point of the machine at this moment. Then virtax does nothing, and says so.
        if not done.returncode or b"in the phase it is in" not in done.stderr:
            break
        time.sleep(0.5)
    if done.returncode:
        raise RuntimeError(f"vx {' '.join(args[:3])}: {done.stderr.decode()[-400:]}")
    return json.loads(done.stdout) if as_json else done.stdout


def arch():
    return subprocess.run(["dpkg", "--print-architecture"], capture_output=True, text=True, check=True).stdout.strip()


def machines():
    return vx("machine", "list")["machines"]


def ways_out(machine):
    """What each net of a machine may send to the outside, as virtax's API has it."""
    return [d.get("egress") for d in vx("machine", "get", machine)["shape"]["devices"] if d.get("kind") == "net"]


def gets_out(machine):
    """Whether something inside the machine really reaches a server outside."""
    knock = ["vx", "machine", "exec", machine, "--", "timeout", "5", "bash", "-c", "exec 3<>/dev/tcp/1.1.1.1/443"]
    return subprocess.run(knock, capture_output=True, timeout=60).returncode == 0


def loose_disks():
    """Every disk that is not a point's: a twin that is cleared away must take its own with it."""
    return {d["id"] for d in vx("disk", "list").get("disks", []) if not d["frozen"]}


# What somebody inside a machine hears from uchron's clock helper when they ask it to stop the clock, from each address
# the machine has for them. Nothing, or an intruder could.
STOP_THE_CLOCK = """
import socket, sys
for source in ("127.0.0.1", "127.0.0.2", sys.argv[1]):
    for target in ("127.0.0.1", sys.argv[1]):
        s = socket.socket(); s.settimeout(2)
        try:
            s.bind((source, 0)); s.connect((target, 9)); s.sendall(b"T 0\\n"); print(s.recv(64).decode(), end="")
        except OSError:
            pass
        s.close()
"""


def inside(machine, *command, stdin=None, timeout=300):
    return vx("machine", "exec", *(["--input"] if stdin else []), machine, "--", *command, stdin=stdin, as_json=False, timeout=timeout)


def address(machine):
    return re.search(r'"(10\.\d+\.\d+\.\d+)', json.dumps(vx("machine", "get", machine)))[1]


def network(name):
    found = [n["id"] for n in vx("network", "list").get("networks", []) if n["name"] == name]
    return found[0] if found else vx("network", "create", "--name", name)["id"]


def twin_networks():
    """The networks uchron made, one for each twin: a twin that is cleared away must take its own with it."""
    return [n for n in vx("network", "list").get("networks", []) if n["name"].startswith(f"{TWINS_NET}-")]


def cannot_reach(ip, port=80):
    """A command that fails when it reaches that address, and also when it does not even reach its own server."""
    knock = "timeout 3 bash -c 'exec 3<>/dev/tcp/{}/{}'".format
    return f"{knock('127.0.0.1', port)} && ! {knock(ip, port)}"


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
    """Clears away the machines, points, disks and networks this lab made, by their names. What their kernels said is kept
    beside the journal."""
    for m in [m for m in machines() if m["name"].startswith(prefix)]:
        if Path("/tmp/uchron-lab").is_dir() and m.get("phase") == "running":
            said = subprocess.run(["vx", "machine", "exec", m["id"], "--", "dmesg"], capture_output=True).stdout
            Path(f"/tmp/uchron-lab/kernel-{m['name']}.txt").write_bytes(said)
        subprocess.run(["vx", "machine", "stop", m["id"], "--force", "--wait"], capture_output=True)
        subprocess.run(["vx", "machine", "remove", m["id"], "--disks", "all"], capture_output=True)
    for p in [p for p in vx("point", "list").get("points", []) if p["name"].startswith(prefix)]:
        subprocess.run(["vx", "point", "remove", p["id"]], capture_output=True)
    for d in [d for d in vx("disk", "list").get("disks", []) if (d.get("name") or "").startswith(prefix)]:
        subprocess.run(["vx", "disk", "remove", d["id"]], capture_output=True)
    for n in [n for n in twin_networks() if n["name"].startswith(f"{TWINS_NET}-{prefix}")]:
        subprocess.run(["vx", "network", "remove", n["id"]], capture_output=True)


def known(name):
    """What makes a machine found by this name on its network."""
    return ["--known-as", f"eth0={name}"] if name else []


def new_machine(parts, setup, *ports, cpus=1, memory="640M", name="lab-parent", known_as=None):
    """An Ubuntu machine with these files in /root/lab, where the script `setup` has run: its id and address."""
    disk = vx("disk", "from-image", IMAGE, "--architecture", {"amd64": "x86-64"}.get(arch(), arch()),
              "--name", name)["id"]
    vx("disk", "wait", disk, as_json=False)
    parent = vx("machine", "create", disk, "--name", name, "--cpus", str(cpus), "--memory", memory,
                "--net", f"eth0={network(SHOP_NET)}", *known(known_as), "--wait", "--", "sleep", "infinity")["id"]
    packed = subprocess.run(["tar", "c", "--transform", "s,.*/,lab/,", *map(str, parts), str(CLOCK), str(LAB / "machine" / setup)],
                            capture_output=True, check=True)
    inside(parent, "tar", "x", "-C", "/root", stdin=packed.stdout)
    log("installing the application:", inside(parent, "bash", f"/root/lab/{setup}", timeout=1200).decode().strip().splitlines()[-1:])
    ip = address(parent)
    [wait_port(ip, port) for port in (9, *ports)]
    return parent, ip


def keep_as(*machines):
    """Keeps each of these machines as the point of that name, and clears them away."""
    for name, parent in machines:
        point = vx("machine", "capture", parent, "--name", name)["id"]
        vx("point", "wait", point, as_json=False)
        log("ready as point", name, point)
    clear("lab-parent")


def there(point):
    return any(p["name"] == point for p in vx("point", "list").get("points", []))


def build_parent():
    """The shop every round starts from: an unchanged Kanboard on Ubuntu, with people and boards, warm, as a point."""
    if there(PARENT):
        return
    parts = [p for p in (LAB / "parts").iterdir() if p.name.endswith((f"7.15_{arch()}.deb", "7.15_all.deb", ".zip"))]
    parent, ip = new_machine([*parts, *[LAB / "machine" / name for name in ("site.conf", "dump.py", "rename.php")]], "setup.sh", 80)
    furnish(ip)
    keep_as((PARENT, parent))


def furnish(ip):
    """People and boards for an empty shop, and pages that were opened before."""
    owner = Visitor(0, (ip, 80), Ledger(), threading.Event())
    for project in ("Shop", "Warehouse"):
        owner.api("createProject", name=project)
    for n in range(8):
        person = owner.api("createUser", username=f"person{n}", password="lab-only")
        for project in (1, 2):
            owner.api("addProjectUser", project_id=project, user_id=person, role="project-member")
    owner.api("createTask", title=FIRST, project_id=1)
    archive = owner.api("createProject", name="Archive")
    if owner.api("createTask", title=LEDGER[1], project_id=archive) != LEDGER[0]:
        raise RuntimeError("the shop is not as the lab expects it")
    warm_up(Visitor(7, (ip, 80), Ledger(), threading.Event()), 3)


def open_shop(parent=PARENT, port=80, name=SHOP, known_as=None):
    """A shop that carries on from the parent point: its machine id and address."""
    point = next(p["id"] for p in vx("point", "list")["points"] if p["name"] == parent)
    source = next(d["disk"] for d in vx("point", "get", point)["disks"] if d["name"] == "boot")
    disk = vx("disk", "copy", source, "--name", name)["id"]
    vx("disk", "wait", disk, as_json=False)
    shop = vx("machine", "create", disk, "--point", point, "--name", name, "--net", f"eth0={network(SHOP_NET)}", *known(known_as), "--wait")["id"]
    ip = address(shop)
    wait_port(ip, 9), wait_port(ip, port)
    if os.environ.get("LAB_CLOCK") == "service":
        inside(shop, "pkill", "-x", "uchron-clock")  # the cluster offers one with a key, and nobody has to put it in
    return shop, ip


def tasks(machine):
    return json.loads(inside(machine, "python3", "/root/lab/dump.py"))["tasks"]


def ledger_says(machine):
    return next(t["title"] for t in tasks(machine) if t["id"] == LEDGER[0])


def promises(promised, machine):
    """How many promised tasks are missing from a machine's database, and how many are there more than once."""
    titles = [t["title"] for t in tasks(machine)]
    counts = [titles.count(t) for t in promised]
    return {"promised": len(promised), "missing": counts.count(0), "doubled": sum(c > 1 for c in counts)}


if __name__ == "__main__":
    {"build": build_parent, "clear": lambda: clear("lab-")}[sys.argv[1]]()
