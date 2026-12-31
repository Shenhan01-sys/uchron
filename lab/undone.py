#!/usr/bin/env python3
"""A break-in is undone, that is taken back, and undone once more. Meanwhile the gate is killed at the two worst moments.

    undone.py [SEED]

While the patched machine answers, visitors see the right page, and the intruder is turned away. After `uchron undo` the old
machine has the intruder's work again, and lets them in. So what visitors were told in between is not what this machine
tells, and still the same patch has to go in from the same point. Then the gate is killed right behind a swap, before its
report is written, and in the middle of an undo, and one time the old machine does not run when the next gate comes. Whoever
asks `uchron identity` must be told how things stand, and must never be offered an undo that cannot be."""
import json
import sys
import threading
import time

from attack import RENAMED, rename, title
from box import FIRST, SHOP, clear, log, machines, promises, tasks, vx
from round import CLOSE_HOLE, DATA, HOLE, PORT, begin, close_gate, finish, five_visitors, open_gate, uchron, whole, with_requests_since
from visitors import Ledger, Visitor, warm_up

WRITES = 60
NUMBERS = [f"{n:032x}" for n in range(1, 5)]


def killed_when(gate, so, later=0.0):
    """Kills the gate, as a crash would, as soon as what it wrote down of the machine that answers is so, or a little later."""
    file, seen = DATA / "serving.json", {}

    def look():
        until = time.time() + 600
        while time.time() < until and gate.poll() is None:
            try:
                now = json.loads(file.read_text())
            except (OSError, ValueError):
                now = {}
            if now and so(now):
                time.sleep(later)
                gate.kill()
                seen.update(json.loads(file.read_text()))
                return
            time.sleep(0.0005)

    looking = threading.Thread(target=look, daemon=True)
    looking.start()
    return looking, seen


def play(seed):
    shop, _ = begin()
    ours = lambda: {m["name"]: m["id"] for m in machines() if m["name"].startswith(SHOP)}
    ledger = Ledger()
    loyal = Visitor(5, ("127.0.0.1", PORT), ledger, threading.Event())
    write = lambda text: loyal.fill_in_form(1, text) and ledger.promised.update({text: "form"})
    gate = open_gate()
    try:
        warm_up(Visitor(7, ("127.0.0.1", PORT), Ledger(), threading.Event()))
        loyal.log_in()
        go_home = five_visitors(ledger, 2.0, seed)
        time.sleep(4)
        point = uchron("point").get("point", "")
        time.sleep(3)
        log("an intruder renames a task on everybody's board:", rename(RENAMED))
        time.sleep(5)
        repair = lambda no: uchron("patch", "--json", "--swap", "--from", point, "--attack", f"path:{HOLE}", "--identified", NUMBERS[no], "--", CLOSE_HOLE)
        first = repair(0)
        stands = uchron("identity")
        turned_away = rename("the intruder came back")
        loyal.board(1)
        write("while the patched one answered")
        time.sleep(5)
        undone = uchron("undo")
        after_undo = title(shop), uchron("identity")
        write("after the undo")
        time.sleep(4)
        go_home()
        failed = list(ledger.failed)
        # Everything from here on loses requests, for the gate is killed. The same patch, from the same point.
        looking, right_behind = killed_when(gate, lambda s: s.get("event") == NUMBERS[1])
        second = repair(1)
        looking.join(5)
        reported = [json.loads(f.read_text()).get("event") for f in sorted((DATA / "reports").glob("run-*.json"))]
        gate.wait(20)
        gate = open_gate()
        found_out = uchron("identity")
        new = found_out.get("current")
        titles = {"old": title(shop), "new": title(new) if new else None}
        [write(f"behind the kill {n}") for n in range(WRITES)]
        before = promises(ledger.promised, new or shop)
        looking, halfway = killed_when(gate, lambda s: s.get("replaced") and s.get("from") is None, 0.15)
        broken = uchron("undo")
        looking.join(5)
        gate.wait(20)
        # How far the old machine had come: some of what was written since the swap has to be there, and not all of it.
        passed_on = sum(t["title"].startswith("behind the kill ") for t in tasks(shop))
        gate = open_gate()
        no_way_back = uchron("identity")
        refused = uchron("undo")
        kept = uchron("keep")
        left_after_keep = ours()
        settled = uchron("identity")
        still = title(new), promises(ledger.promised, new)
        # One more swap, and the machine it replaced does not run any more when the next gate comes.
        # Nothing is swapped in while nobody comes, so somebody has to.
        go_home = five_visitors(ledger, 1.0, seed + 1)
        time.sleep(4)
        last = uchron("patch", "--json", "--swap", "--from", with_requests_since(), "--identified", NUMBERS[2], "--", "true")
        time.sleep(2)
        go_home()
        if not last.get("swapped"):
            raise RuntimeError(f"the last swap did not go in, so nothing waits: {last.get('why') or last.get('error')}")
        close_gate(gate)
        vx("machine", "stop", new, "--force", "--wait", as_json=False)
        gate = open_gate()
        stopped, no_undo = uchron("identity"), uchron("undo")
        kept_last = uchron("keep")
        end, left = uchron("identity"), ours()
        said = (DATA / "watch.log").read_text()
        at_last = promises(ledger.promised, end.get("current") or shop)
    finally:
        close_gate(gate)
        clear()
    control = second.get("control") or {}
    # Where the machine that came back told somebody something else, undo keeps the other one and says so.
    kept_by_undo = {stands.get("current")} if undone.get("undone") and undone.get("otherwise") else set()
    return {
        "the patch goes in, and its number stands with it": first.get("swapped") is True and stands.get("event") == NUMBERS[0]
            and stands.get("previous") == shop and stands.get("undoable") is True and turned_away == 403,
        "undo brings the old machine back, with what the intruder did": undone.get("undone") is True and after_undo[0] == "the intruder came back"
            and after_undo[1].get("current") == shop and after_undo[1].get("previous") is None and after_undo[1].get("event") is None,
        "it told some of it otherwise than visitors were told": undone.get("old", {}).get("changed", 0) > 0,
        "no visitor's request failed until the gate was killed": not failed,
        "the gate was killed behind the swap, before its report": right_behind.get("event") == NUMBERS[1] and "error" in second
            and NUMBERS[0] in reported and NUMBERS[1] not in reported,
        "after the undo the same patch goes in from the same point": right_behind.get("event") == NUMBERS[1] and titles == {"old": "the intruder came back", "new": FIRST},
        "the next gate knows which swap it was, and undo is possible": found_out.get("event") == NUMBERS[1] and found_out.get("previous") == shop and found_out.get("undoable") is True,
        "every promise is kept, once": whole(before),
        "the gate was killed in the middle of the undo": bool(halfway) and "error" in broken and halfway["answers"]["id"] == new
            and 0 < passed_on < WRITES,
        "then no undo is offered, and none is made": no_way_back.get("current") == new and no_way_back.get("previous") == shop
            and no_way_back.get("undoable") is False and no_way_back.get("event") == NUMBERS[1] and "uchron keep" in refused.get("error", ""),
        "keep clears the old machine away": kept["exit"] == 0 and SHOP not in left_after_keep and settled.get("previous") is None and settled.get("event") is None,
        "the patched one lost nothing": still[0] == FIRST and whole(still[1]),
        "an old machine that does not run is told of, and only keep is possible": last.get("swapped") is True and stopped.get("previous") == new
            and stopped.get("undoable") is False and "does not run, so only keep is possible" in said and "error" in no_undo,
        "keep clears that one away, too": kept_last["exit"] == 0 and end.get("previous") is None and set(left.values()) == {end.get("current")} | kept_by_undo and whole(at_last),
    }, {"kind": "undone", "seed": seed, "requests": ledger.requests, "failed": failed[:3], "promises": at_last,
        "why": [r.get("why") or r.get("error") for r in (first, second, broken, refused, last, no_undo)], "control": control.get("changes"),
        "undo": undone.get("error") or undone.get("old"), "identities": [stands, after_undo[1], found_out, no_way_back, settled, stopped, end], "titles": titles,
        "numbers_in_reports": reported, "passed_on": passed_on, "left": left, "kept": [kept, kept_last]}


if __name__ == "__main__":
    finish(*play(int(sys.argv[1]) if len(sys.argv) > 1 else 1))
