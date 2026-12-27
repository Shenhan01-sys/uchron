#!/usr/bin/env python3
"""A second real application, with nothing in uchron made for it: Gitea, one Go program with SQLite and git repositories
of its own, where the shop is PHP behind nginx. Five people open issues, comment, commit files and read, all at once.

    forge.py build      the forge every round starts from, kept as a virtax point
    forge.py same       nothing is patched: a twin must answer as the forge did, and swap in without anybody noticing
    forge.py update     Gitea's own security release 28.5.0 over 28.4.0, from a time before; then undo"""
import base64
import json
import sys
import threading
import time
import uuid

from box import LAB, arch, clear, inside, keep_as, log, machines, new_machine, open_shop, there
from round import DATA, PORT, begin, close_gate, finish, five_visitors, journal, open_gate, uchron
from visitors import Ledger, Visitor

FORGE, HTTP, REPO = "uchron-lab-forge", 3000, "/owner/shop"
OLD, NEW = "28.4.0", "28.5.0"
OWNER = "Basic " + base64.b64encode(b"owner:lab-only-1").decode()
# The forge tells how large a repository is on the disk, as somebody sees who points at it. That hangs on how its files
# are packed, which is other on every machine: 176 KiB here may be 172 KiB there.
# And it hands out notifications a moment after it answered. Whoever opens the page before that has one unread for ever,
# whoever comes later has none: who was faster decides, on the forge itself and on every twin.
CHANCE = "number:KiB,line:notification_count"
# What the release changes in what people see, as uchron's report on it words it: the version at the foot of every page,
# blanks between tags, and the markup of the list of commits.
ACCEPT = f"{CHANCE},change:{OLD}=>{NEW},blanks,path:/owner/shop/commits/branch/main"


class Coder(Visitor):
    """Somebody who works in the forge through their browser, and now and then through its API."""

    def ask(self, what, method, target, body=None, headers=None, expect=200):
        return super().ask(what, method, target, body, {"Host": "forge.lab"} | (headers or {}), expect)

    def log_in(self):
        self.cookies = {}
        self.ask("login page", "GET", "/user/login")
        self.ask("log in", "POST", "/user/login", {"user_name": f"person{self.no}", "password": "lab-only-1"}, expect=303)

    def api(self, method, path, expect=201, **what):
        headers = {"Authorization": OWNER, "Content-Type": "application/json"}
        status, text = self.ask("api", method, f"/api/v1{path}", json.dumps(what).encode() if what else None, headers, expect)
        return json.loads(text) if status == expect else None

    def open_issue(self, title):
        self.ask("form", "GET", f"{REPO}/issues/new")
        if self.ask("open issue", "POST", f"{REPO}/issues/new", {"title": title, "content": f"by person{self.no}"})[0] == 200:
            self.ledger.promised[title] = "issue"

    def commit(self, title):
        if self.api("POST", f"/repos{REPO}/contents/{title}.txt", message=title, content=base64.b64encode(title.encode()).decode()):
            self.ledger.promised[title] = "commit"

    def read(self, page=None):
        page = page or self.random.choice(["", "/issues", "/issues/1", "/commits/branch/main", "/src/branch/main/README.md", "/activity"])
        self.ask("page " + page, "GET", REPO + page)

    def run(self):
        self.log_in()
        while not self.stop.is_set():
            time.sleep(self.pause * self.random.uniform(0.5, 1.5))
            what, title = self.random.random(), f"t-{uuid.uuid4()}"
            if what < 0.50:
                self.read()
            elif what < 0.70:
                self.open_issue(title)
            elif what < 0.80:
                self.ask("comment", "POST", f"{REPO}/issues/1/comments", {"content": title})
            elif what < 0.90:
                self.commit(title)
            else:
                self.api("GET", f"/repos{REPO}/issues", expect=200)


def build():
    if there(FORGE):
        return
    parts = [LAB / "parts" / f"gitea-{OLD}-linux-{arch()}", LAB / "machine/forge_dump.py"]
    parent, ip = new_machine(parts, "forge.sh", HTTP)
    owner = Coder(0, (ip, HTTP), Ledger(), threading.Event())
    owner.api("POST", "/user/repos", name="shop", auto_init=True, default_branch="main")
    owner.api("POST", f"/repos{REPO}/issues", title="the first issue")
    warm(ip)
    keep_as((FORGE, parent))


def warm(ip):
    """Every kind of page once, so that the forge is like one that has run for a while."""
    someone = Coder(7, (ip, HTTP), Ledger(), threading.Event())
    someone.log_in()
    someone.open_issue("warm"), someone.commit(f"warm-{uuid.uuid4()}")
    for page in ("", "/issues", "/issues/1", "/commits/branch/main", "/src/branch/main/README.md", "/activity"):
        someone.read(page)
    if someone.ledger.failed:
        raise RuntimeError(f"warming up failed: {someone.ledger.failed[:3]}")
    time.sleep(3)  # it does part of its work after it answered


def kept(promised, machine):
    """How many promised issues and commits a machine lacks, and how many it has more than once."""
    has = json.loads(inside(machine, "python3", "/root/lab/forge_dump.py"))
    counts = [has["issues" if kind == "issue" else "commits"].count(title) for title, kind in promised.items()]
    return {"promised": len(promised), "missing": counts.count(0), "doubled": sum(c > 1 for c in counts)}


def update():
    """The release as its makers published it, put in as its documentation says: stop, replace the program, start."""
    program = f"gitea-{NEW}-linux-{arch()}"
    return ("--with", str(LAB / "parts" / program), "--",
            "sha256sum /usr/local/bin/gitea; pkill -x gitea; while pgrep -x gitea >/dev/null; do sleep 0.1; done; "
            f"install -m 755 {program} /usr/local/bin/gitea && forge && sha256sum /usr/local/bin/gitea && "
            f"for i in $(seq 300); do python3 -c 'import socket; socket.create_connection((\"127.0.0.1\", {HTTP}), 1)' 2>/dev/null && break; sleep 0.1; done")


def play(kind, seed):
    forge, ip = begin(lambda: open_shop(FORGE, HTTP))
    warm(ip)
    ledger, gate = Ledger(), open_gate("--port", str(HTTP))
    named = lambda name: next((m["id"] for m in machines() if m["name"] == name), None)
    try:
        loyal = Coder(5, ("127.0.0.1", PORT), ledger, threading.Event())
        loyal.log_in()
        go_home = five_visitors(ledger, 2.0, seed, Coder)
        log(f"the forge is open at {ip}, five people came in")
        time.sleep(22)
        how = ("--accept", ACCEPT, "--from", "18 seconds ago", *update()) if kind == "update" else ("--accept", CHANCE, "--from", "18 seconds ago", "--", "true")
        report = uchron("patch", "--json", "--swap", *how)
        control, candidate = report.get("control") or {}, report.get("candidate") or {}
        swapped, on_new, undone, version = report.get("swapped") is True, None, {}, None
        time.sleep(4)
        loyal.open_issue("somebody who logged in long before")
        if swapped:
            on_new = kept(dict(ledger.promised), named(candidate["machine"]))
            version = (loyal.api("GET", "/version", expect=200) or {}).get("version")
            undone = uchron("undo")
            time.sleep(3)
        go_home()
        asked, answered = journal()
        after = kept(ledger.promised, forge)
    finally:
        close_gate(gate)
        clear()
    return {
        "no visitor's request failed": not ledger.failed and asked.keys() == answered.keys(),
        "the control twin answered exactly like the forge": control.get("changed") == 0 and control.get("replayed", 0) > 0,
        "swapped in, exit code 0": swapped and report["exit"] == 0,
        "the machine that answers runs the version it should": version == (NEW if kind == "update" else OLD),
        "nothing changed" if kind == "same" else "every page tells the new version": candidate.get("changed", -1) == 0 if kind == "same" else candidate.get("changed", 0) > 0,
        "the new machine kept every promise, once": bool(on_new) and on_new["missing"] == on_new["doubled"] == 0,
        "no visitor waited longer than ten seconds for the swap": 0 < (report.get("visitors_waited_ms") or 0) <= 10_000,
        "undo swapped back": undone.get("undone") is True,
        "every promise is kept in the end, once": after["promised"] > 0 and after["missing"] == after["doubled"] == 0,
    }, {"kind": f"forge {kind}", "seed": seed, "requests": ledger.requests, "failed": ledger.failed[:3], "promises": [on_new, after],
        "why": report.get("why") or report.get("error"), "replayed": control.get("replayed"), "changed": [control.get("changed"), candidate.get("changed")],
        "seconds": report.get("seconds"), "visitors_waited_ms": report.get("visitors_waited_ms"), "undo_waited_ms": undone.get("visitors_waited_ms"),
        "first_changes": (control.get("changes") or [])[:12], "undo": undone.get("error") or undone.get("old"),
        "log": (DATA / "watch.log").read_text()[-600:]}


if __name__ == "__main__":
    build() if sys.argv[1] == "build" else finish(*play(sys.argv[1], int(sys.argv[2]) if len(sys.argv) > 2 else 1))
