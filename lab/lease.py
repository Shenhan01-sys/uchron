#!/usr/bin/env python3
"""An agent that is hired: what it may do ends when its time is over, when it is dismissed, and when somebody undoes a swap.

    lease.py [SEED]

The hired agent sits there and thinks, for longer than any of that takes. How long its machine is still there afterwards is
looked at from outside."""
import json
import subprocess
import sys
import threading
import time

from box import SHOP, UCHRON, clear, log, loose_disks, machines, promises
from hired import ROLES, server
from room import says
from round import DATA, HOLE, PORT, begin, close_gate, finish, five_visitors, journal, open_gate, uchron, whole, with_requests_since
from visitors import Ledger, Visitor, warm_up

# As the registry showed it on 28 December 2026.
IMAGE = "docker.io/library/python:3.12-slim@sha256:df5f432ededef71dda688441d1e57f631b2427541ac6cce5cf65da41745d3f76"
THINKS = "python3 thinks.py"


def twins():
    """Every machine of an exam that is there now."""
    return [m["name"] for m in machines() if m["name"].startswith(tuple(f"{SHOP}-{role}-" for role in ROLES))]


def rooms():
    return [name for name in twins() if "-room-" in name]


def cli(command, *args):
    """A command that says something for people: what it said, and how it ended."""
    ran = subprocess.run([str(UCHRON), command, SHOP, "--data", str(DATA), *args], capture_output=True, text=True, timeout=300)
    log(command, ran.returncode, (ran.stdout + ran.stderr).strip()[:300])
    return ran.returncode, ran.stdout + ran.stderr


def until_gone(began, longest=40):
    """How long after that the agent's machine was gone, and then every twin of its exam."""
    room = None
    while time.time() - began < longest:
        left = twins()
        if room is None and not any("-room-" in name for name in left):
            room = round(time.time() - began, 1)
        if not left:
            return room, round(time.time() - began, 1)
        time.sleep(0.2)
    return room, None


class Job(threading.Thread):
    """`uchron mend --hired` in the background."""

    def __init__(self, exam):
        super().__init__(daemon=True)
        self.exam, self.told, self.ended = exam, {}, None
        self.start()

    def run(self):
        self.told = uchron("mend", "--json", "--hired", *self.exam)
        self.ended = time.time()

    def thinks(self):
        """Waits until the agent sits in its machine and was asked something."""
        until = time.time() + 180
        while self.is_alive() and time.time() < until:
            for m in machines():
                if "-room-" in m["name"]:
                    try:
                        if says(m["id"], "ls /root/agent/asked 2>/dev/null"):
                            return True
                    except (subprocess.SubprocessError, RuntimeError, OSError):
                        pass
            time.sleep(0.3)
        return False


def play(seed):
    shop, _ = begin()
    disks = loose_disks()
    model, model_at = server()
    gate = open_gate()
    try:
        (DATA / "model-key").write_text("x-api-key: sk-lab-the-owner-s-own-key\n")
        thinks = DATA / "thinks.py"
        # It asks its model once, so that this counts, and then it never comes to an end.
        text = ("import json, os, sys, time, urllib.request\nsys.stdin.read()\n"
                "ask = json.dumps({'model': 'm', 'max_tokens': 9, 'messages': [{'role': 'user', 'content': 'hi'}]}).encode()\n"
                "urllib.request.urlopen(os.environ['UCHRON_MODEL'] + '/v1/messages', ask, timeout=60).read()\n"
                "open('/root/agent/asked', 'w').close()\ntime.sleep(3600)\n")
        thinks.write_text(text)
        hire = ["--agent-image", IMAGE, "--agent", THINKS, "--agent-with", str(thinks), "--model-at", f"{model_at}/v1/messages",
                "--model-key-file", str(DATA / "model-key"), "--model", "lab-small", "--asks", "3"]
        warm_up(Visitor(7, ("127.0.0.1", PORT), Ledger(), threading.Event()))
        ledger = Ledger()
        go_home = five_visitors(ledger, 2.0, seed)
        intruder = Visitor(66, ("127.0.0.1", PORT), Ledger(), threading.Event())

        def attacked():
            """A point, and somebody who comes through the hole behind it: what an exam needs."""
            point = uchron("point").get("point", "")
            time.sleep(2)
            intruder.ask("the hole", "POST", HOLE, {"id": 1, "title": "an intruder was here"})
            time.sleep(2)
            return ["--from", point, "--attack", str(max(no for no, q in journal()[0].items() if q["u"] == HOLE and not any(k == "X-Key" for k, _ in q["h"])))]

        exam = attacked()
        nobody = uchron("mend", "--json", "--hired", *exam)
        loosely = cli("hire", *hire[2:], "--agent-image", IMAGE.split("@")[0], "--until", "2099-01-01")
        hired = cli("hire", *hire, "--until", "2099-01-01")
        paper = cli("hired")
        # Another file under the same name.
        thinks.write_text(text + "# and something else\n")
        other = uchron("mend", "--json", "--hired", *exam)
        thinks.write_text(text)
        came_to = len(model.heard), rooms()

        job = Job(exam)
        sat = [job.thinks()]
        began = time.time()
        dismissed = cli("dismiss")
        gone = {"dismissed": until_gone(began)}
        job.join(60)
        by_dismissal, again = job.told, uchron("mend", "--json", "--hired", *exam)

        # The time runs out while it thinks: the exam needs half a minute to open, and is then broken off in the middle.
        cli("hire", *hire, "--until", time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(time.time() + 75)))
        over = float(json.loads((DATA / "hired.json").read_text())["until"])
        job = Job(exam)
        sat.append(job.thinks() and time.time() < over)
        time.sleep(max(0, over - time.time()))
        gone["over"] = until_gone(over)
        job.join(60)
        by_time, late = job.told, uchron("mend", "--json", "--hired", *exam)
        still_told = cli("hired")

        # Somebody undoes a swap while the agent thinks.
        cli("hire", *hire, "--until", "2099-01-01")
        swapped = uchron("patch", "--json", "--swap", "--from", with_requests_since(), "--", "true")
        exam = attacked()
        job = Job(exam)
        sat.append(job.thinks())
        began, starts = time.time(), []
        undoing = subprocess.Popen([str(UCHRON), "undo", SHOP, "--data", str(DATA)], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        for line in undoing.stderr:
            log(line.rstrip()[:200])
            if "passing on to" in line:
                starts.append(round(time.time() - began, 1))
        undone = undoing.stdout.read(), undoing.wait(120)
        gone["undo"] = until_gone(began)
        job.join(60)
        by_undo, serving = job.told, uchron("status").get("machine")
        asked = json.loads(cli("hired", "--json")[1])["asked"]
        cli("dismiss")
        # What it did stays written down when nobody is hired any more, and one letter in an old text is noticed.
        written = json.loads(cli("hired", "--check", "--json")[1])
        old = sorted((DATA / "mends").glob("*/01-told.txt"))[0]
        was = old.read_text()
        old.write_text(was.replace("e", "3", 1))
        altered = cli("hired", "--check")
        old.write_text(was)
        kept_elsewhere, unknown = cli("hired", "--check", "--known", written["last"]), cli("hired", "--check", "--known", "a1" * 32)
        time.sleep(2)
        go_home()
        after, (came, answered) = promises(ledger.promised, shop), journal()
        kept = {serving, (swapped.get("candidate") or {}).get("machine")}
        left = [name for name in twins() if name not in kept]
        disks_left = loose_disks() - disks
    finally:
        close_gate(gate)
        clear()
    text_of = lambda r: str(r.get("error", ""))
    slowest = max((t[0] for t in ledger.took), default=None)
    return {
        "no visitor's request failed": not ledger.failed and came.keys() == answered.keys(),
        "W17 without a paper no agent is started": nobody["exit"] == 1 and "no agent is hired" in text_of(nobody),
        "W17 an image that is only a name cannot be hired": loosely[0] == 1 and "sha256" in loosely[1],
        "W17 another file than the one that was hired is not started": other["exit"] == 1 and "is not what it was" in text_of(other) and came_to == (0, []),
        "the paper tells who reads the data": hired[0] == paper[0] == 0 and "WHO READS YOUR DATA: whoever runs 127.0.0.1" in paper[1],
        "each time the agent sat there and thought": sat == [True] * 3,
        "W6 dismissed, its machine is gone within ten seconds": gone["dismissed"][0] is not None and gone["dismissed"][0] <= 10 and dismissed[0] == 0 and "broken off" in dismissed[1],
        "W6 dismissed, the job tells so, and there is no new one": "dismissed" in text_of(by_dismissal) and again["exit"] == 1 and "no agent is hired" in text_of(again),
        "W6 when its time is over its machine is gone within ten seconds": gone["over"][0] is not None and gone["over"][0] <= 10,
        "W6 when its time is over the job tells so, and there is no new one": "is over" in text_of(by_time) and late["exit"] == 1 and "its time is over" in text_of(late) and still_told[0] == 3,
        "W7 an undo begins within ten seconds": swapped.get("swapped") is True and bool(starts) and starts[0] <= 10,
        "W7 the undo comes to its end": undone[1] == 0 and serving == SHOP and "goes first" in text_of(by_undo),
        "what it asked counts for all of its time": asked == 1 and len(model.heard) == 3 and all(h["headers"].get("x-api-key", "").startswith("sk-lab") for h in model.heard),
        "W12 what it did is written down, each time": written["works"] >= 3 and written["wrong"] == [] and kept_elsewhere[0] == 0,
        "W12 one letter that is changed is noticed, and a book without the sum that was kept": altered[0] == 3 and old.parent.name in altered[1]
            and unknown[0] == 3,
        "W14 nobody waited for more than four seconds": slowest is not None and slowest < 4,
        "W14 nothing is left": left == [] and all(g[1] is not None for k, g in gone.items() if k != "undo"),
        "every promise is kept, once": whole(after),
    }, {"kind": "lease", "seed": seed, "requests": ledger.requests, "failed": ledger.failed[:3], "promises": after, "gone_after_s": gone,
        "undo_began_after_s": starts, "slowest_request_s": slowest, "sat": sat, "asked": asked, "heard": len(model.heard), "left": left,
        "disks_left": sorted(disks_left), "serving": serving, "swapped": swapped.get("swapped"), "paper": paper[1], "written": written, "altered": altered[1][-300:], "undone": undone[0][-400:],
        "told": {k: text_of(v)[-300:] for k, v in {"nobody": nobody, "other": other, "dismissal": by_dismissal, "again": again, "time": by_time, "late": late, "undo": by_undo}.items()}}


if __name__ == "__main__":
    finish(*play(int(sys.argv[1]) if len(sys.argv) > 1 else 1))
