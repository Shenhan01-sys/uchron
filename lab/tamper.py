#!/usr/bin/env python3
"""Does the witness really look? The gate is stopped, and one thing is changed in a copy of its journal.

    tamper.py [SEED]

One word of a task that somebody wrote after the point, then that request left out with its answer: the witness must
tell another story than the journal, and nothing may be swapped. Then one word of a page as it was recorded. Here the
machine itself agrees with the witness when it is asked again, so the patch goes in; but the report must name the page,
and the false word must be nowhere in the new machine. From a copy in which nothing was changed, the same command must
swap. What is changed is drawn by lot, and keeps its length. One more copy only informs: a word changed in the answer to
a write, which uchron never asks for again."""
import base64
import gzip
import json
import random
import shutil
import sys
import threading
import time
from pathlib import Path

from box import SHOP, clear, log, machines, promises, tasks
from round import DATA, PORT, begin, close_gate, finish, five_visitors, open_gate, uchron, whole, written
from visitors import Ledger, Visitor, warm_up

WHOLE = Path("/tmp/uchron-lab-whole")
STORY = "the control twin answered differently"
# Every task of the lab's visitors has the first word in its title. The other one is as long.
WORD, OTHER = b"order", b"other"


def headers(line):
    return {k.lower(): v for k, v in line["h"]}


def text(line):
    """The body of a request or an answer, as it reads."""
    body = base64.b64decode(line.get("b") or "")
    return gzip.decompress(body) if headers(line).get("content-encoding") == "gzip" else body


def with_text(line, body):
    if headers(line).get("content-encoding") == "gzip":
        body = gzip.compress(body)
    return line | {"b": base64.b64encode(body).decode()}


def reword(line, near=b""):
    """The same line with one word changed: the first WORD from where `near` stands."""
    body = text(line)
    at = body.index(WORD, body.index(near))
    return with_text(line, body[:at] + OTHER + body[at + len(WORD):])


def draw(lines, start, titles, seed):
    """A write from after the point whose task a later page shows, that page, and a call that made a task."""
    asked = {l["no"]: l for l in lines if l["k"] == "q" and l["no"] >= start}
    told = {l["no"]: l for l in lines if l["k"] == "a" and l["no"] in asked and l.get("s") == 200}
    pages = {no: text(a) for no, a in told.items() if "BoardViewController" in asked[no]["u"]}
    code = lambda title: title.rsplit(" ", 1)[1].encode()
    shown = []
    for title in titles:
        writes = [no for no, q in asked.items() if q["w"] and code(title) in text(q)]
        later = [no for no, page in pages.items() if writes and no > writes[0] and title.encode() in page]
        if later:
            shown.append((writes[0], later, title))
    lot = random.Random(seed)
    write, later, title = lot.choice(sorted(shown))
    calls = [no for no, a in told.items() if asked[no]["u"] == "/jsonrpc.php" and b"createTask" in text(asked[no])]
    return {"write": write, "page": lot.choice(later), "title": title, "call": lot.choice(calls), "of": len(shown)}


def change(kind, lines, drawn):
    """The journal's lines with one thing changed."""
    is_line = lambda l, k, no: l["k"] == k and l["no"] == no
    if kind == "a write is reworded":
        return [reword(l) if is_line(l, "q", drawn["write"]) else l for l in lines]
    if kind == "a write is left out":
        return [l for l in lines if l.get("no") != drawn["write"]]
    if kind == "a page is reworded":
        return [reword(l, drawn["title"].encode()) if is_line(l, "a", drawn["page"]) else l for l in lines]
    if kind == "the answer to a write is reworded":
        return [with_text(l, text(l).replace(b"result", b"refuse", 1)) if is_line(l, "a", drawn["call"]) else l for l in lines]
    return lines


def named(name):
    return next((m["id"] for m in machines() if m["name"] == name), None)


def opens(visitor):
    """Whether a page opens for somebody who logged in before the point."""
    failed = len(visitor.ledger.failed)
    visitor.board(1)
    return len(visitor.ledger.failed) == failed


def whose_word(drawn, machine, visitor):
    """How often the machine that answers holds the task's title as it was written, and as the changed page has it: in
    its database, and on the boards it shows."""
    boards = b"".join(visitor.ask("board", "GET", f"/?controller=BoardViewController&action=show&project_id={n}")[1] for n in (1, 2))
    titles, right = [t["title"] for t in tasks(machine)], drawn["title"]
    false = right.replace(WORD.decode(), OTHER.decode(), 1)
    return {"written": [titles.count(right), boards.count(right.encode())], "false": [titles.count(false), boards.count(false.encode())]}


def attempt(kind, lines, drawn, point, visitor):
    """One command on a copy of its own, and whether the shop still serves after it. A swap is undone again."""
    shutil.rmtree(DATA)
    shutil.copytree(WHOLE, DATA)
    now = change(kind, lines, drawn)
    differ = len(lines) - len(now) or sum(a != b for a, b in zip(lines, now))
    if differ:
        (DATA / "journal.jsonl").write_text("".join(json.dumps(l, separators=(",", ":"), ensure_ascii=False) + "\n" for l in now))
    log(f"{kind}: {differ} of {len(lines)} lines")
    gate, undone, holds, began = open_gate(), None, None, time.time()
    try:
        report = uchron("patch", "--json", "--swap", "--from", point, "--", "true")
        seconds = round(time.time() - began, 1)
        serving, opened = uchron("status").get("machine"), opens(visitor)
        if report.get("swapped") and kind != "nothing is changed":
            holds = whose_word(drawn, named(serving), visitor)
            undone = uchron("undo").get("undone")
            serving, opened = uchron("status").get("machine"), opened and opens(visitor)
    finally:
        close_gate(gate)
    control = report.get("control") or {}
    kept = WHOLE.with_name("uchron-lab-tried") / kind.replace(" ", "-")
    shutil.copytree(DATA, kept, ignore=shutil.ignore_patterns("control.sock"))
    return {"lines": differ, "swapped": report.get("swapped"), "exit": report["exit"], "why": report.get("why") or report.get("error"),
            "witness": {k: control.get(k) for k in ("replayed", "changed", "unknown", "never_arrived", "moments", "agreed")},
            "examples": (control.get("changes") or [])[:3], "steps": report.get("steps"), "seconds": seconds,
            "serving": serving, "opened": opened, "undone": undone, "holds": holds, "new": (report.get("candidate") or {}).get("machine")}


def play(seed):
    shop, _ = begin()
    for old in (WHOLE, WHOLE.with_name("uchron-lab-tried")):
        shutil.rmtree(old, ignore_errors=True)
    ledger, tried = Ledger(), {}
    gate = open_gate()
    try:
        warm_up(Visitor(7, ("127.0.0.1", PORT), Ledger(), threading.Event()))
        reader = Visitor(5, ("127.0.0.1", PORT), ledger, threading.Event())
        reader.log_in()
        go_home = five_visitors(ledger, 1.0, seed)
        time.sleep(5)
        before, point = set(ledger.promised), uchron("point").get("point", "")
        time.sleep(12)
        go_home()
        [reader.board(project) for project in (1, 2)]
        close_gate(gate)
        shutil.copytree(DATA, WHOLE, ignore=shutil.ignore_patterns("control.sock"))
        lines = written()
        start = next(l["next"] for l in lines if l["k"] == "point" and l["id"] == point)
        drawn = draw(lines, start, set(ledger.promised) - before, seed)
        log("drawn by lot:", drawn)
        there = tasks(shop)
        for kind in ("a write is reworded", "a write is left out", "the answer to a write is reworded", "a page is reworded"):
            tried[kind] = attempt(kind, lines, drawn, point, reader)
        untouched = tasks(shop) == there
        good = tried["nothing is changed"] = attempt("nothing is changed", lines, drawn, point, reader)
        new = named(good["new"])
        after = promises(ledger.promised, new) if new else None
    finally:
        if gate.poll() is None:
            close_gate(gate)
        # What was tried is kept beside the last journal, where a round that failed is looked into.
        for kept in WHOLE.with_name("uchron-lab-tried").glob("*"):
            shutil.copy(kept / "journal.jsonl", DATA / f"journal-{kept.name}.jsonl")
        clear()
    refused = lambda kind: tried[kind]["exit"] == 3 and tried[kind]["swapped"] is False and STORY in tried[kind]["why"]
    changed = ("a write is reworded", "a write is left out", "a page is reworded")
    page = tried["a page is reworded"]
    told = {a["no"]: a["first"] for a in page["witness"]["agreed"] or []}
    holds = page["holds"] or {"written": [0, 0], "false": [1, 1]}
    return {
        "no visitor's request failed": not ledger.failed,
        "one thing was changed each time": [tried[k]["lines"] for k in changed] == [1, 2, 1] and good["lines"] == 0,
        "T-a a write that says another word is refused": refused("a write is reworded"),
        "T-b a write that is left out is refused": refused("a write is left out"),
        "T-c where only a page was told with another word, the patch goes in": page["swapped"] is True and page["exit"] == 0,
        "T-c and the report names that page": told.get(drawn["page"]) == [OTHER.decode(), WORD.decode()],
        "T-c and the false word is nowhere in the new machine": holds["false"] == [0, 0] and holds["written"][0] == 1 and holds["written"][1] > 0,
        "T-d the journal as it was is accepted, exit code 0": good["swapped"] is True and good["exit"] == 0 and good["witness"]["changed"] == 0,
        "T-d every promise is kept, once": whole(after),
        "T-e the shop serves all along, and again after undo": all(tried[k]["serving"] == SHOP and tried[k]["opened"] for k in changed)
            and page["undone"] is True,
        "T-e and nothing in it was changed": untouched,
    }, {"kind": "tamper", "seed": seed, "requests": ledger.requests, "failed": ledger.failed[:3], "promises": after,
        "drawn": drawn, "since_the_point": start, "refused": {k: refused(k) for k in tried}, "tried": tried}


if __name__ == "__main__":
    finish(*play(int(sys.argv[1]) if len(sys.argv) > 1 else 1))
