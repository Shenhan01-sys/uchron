#!/usr/bin/env python3
"""A gate that is stopped and started again, before a patch and after it. Points and journal must stay good, visitors
must stay logged in, undo must still work, and after a swap the gate must stay with the patched machine: the one it was
given the name of still runs, with its hole, and without what was written since."""
import subprocess
import sys
import threading
import time

from box import SHOP, UCHRON, clear, log, machines, promises, vx
from round import DATA, PORT, begin, close_gate, finish, five_visitors, open_gate, uchron, whole
from visitors import Ledger, Visitor, warm_up


def play(seed):
    shop, _ = begin()
    named = lambda: {m["name"]: m["id"] for m in machines()}
    ledger = Ledger()
    # Logged in before anything happens, and never again: a gate that forgets a visitor's token turns this one away.
    loyal = Visitor(5, ("127.0.0.1", PORT), ledger, threading.Event())
    write = lambda title: loyal.fill_in_form(1, title) and ledger.promised.update({title: "form"})

    def again(gate):
        close_gate(gate)
        log("the gate is closed, and starts again")
        return open_gate()

    gate = open_gate()
    try:
        warm_up(Visitor(7, ("127.0.0.1", PORT), Ledger(), threading.Event()), 1)
        loyal.log_in()
        empty = uchron("patch", "--json", "--swap", "--", "true")
        point = uchron("point")
        go_home = five_visitors(ledger, 1.0, seed)
        time.sleep(8)
        go_home()
        before = uchron("status")["requests"]
        gate = again(gate)
        write("after the first start")
        go_home = five_visitors(ledger, 3.0, seed + 1)
        swap = uchron("patch", "--json", "--swap", "--from", point.get("point", ""), "--", "true")
        time.sleep(3)
        go_home()
        control, new = swap.get("control") or {}, (swap.get("candidate") or {}).get("machine")
        first = (DATA / "reports/run-2.json").read_bytes()
        gate = again(gate)
        answers, said = uchron("status").get("machine"), (DATA / "watch.log").read_text()
        write("after the second start")
        loyal.board(1)
        on_new = promises(ledger.promised, named()[new])
        undo = uchron("undo")
        gate = again(gate)
        back = uchron("status").get("machine")
        write("after undo and the third start")
        on_shop = promises(ledger.promised, shop)
        point = uchron("point").get("point", "")
        write("something to replay")
        second = subprocess.run([str(UCHRON), "patch", SHOP, "--data", str(DATA), "--from", point, "--swap", "--", "true"],
                                capture_output=True, text=True)
        print(second.stdout)
        keep, left = uchron("keep"), named()
        close_gate(gate)
        newest = next(m for n, m in left.items() if n.startswith(f"{SHOP}-candidate-"))
        vx("machine", "stop", newest, "--force", "--wait", as_json=False)
        shut = subprocess.run([str(UCHRON), "watch", SHOP, "--listen", f"127.0.0.1:{PORT}", "--data", str(DATA)],
                              capture_output=True, text=True, timeout=60)
        log("a gate for a stopped machine says:", shut.stderr.strip()[-400:])
        reports = sorted(p.name for p in (DATA / "reports").iterdir())
        untouched = (DATA / "reports/run-2.json").read_bytes() == first
    finally:
        close_gate(gate)
        clear()
    return {
        "nobody asked anything since the point: refused, exit code 3": empty.get("swapped") is False and empty["exit"] == 3,
        "a point from before the restart is still good": swap.get("swapped") is True and swap["exit"] == 0,
        "the replay went across the restart": point_covers(swap, before),
        "the control twin answered exactly like the shop": control.get("changed") == 0 and control.get("unknown") == 0,
        "after a swap, the gate starts again in front of the patched machine": answers == new and new != SHOP,
        "it says which machine answers": f"{new} answers in the place of {SHOP}" in said,
        "the visitor stayed logged in all along, and no request failed": not ledger.failed,
        "the patched machine kept every promise, once": whole(on_new),
        "undo still works after a restart, and changes no answer": undo.get("undone") is True and undo["old"]["changed"] == 0,
        "the shop kept every promise, once": back == SHOP and whole(on_shop),
        "a swap is told in words, exit code 0": second.returncode == 0 and "can be trusted" in second.stdout,
        "no report was written over": reports == ["run-1.json", "run-2.json", "run-3.json"] and untouched,
        "keep cleared the old machine away": keep["exit"] == 0 and SHOP not in left,
        "a gate refuses to start when the patched machine is gone": shut.returncode == 1 and "does not run" in shut.stderr,
    }, {"kind": "restart", "seed": seed, "requests": ledger.requests, "failed": ledger.failed[:3], "before": before,
        "promises": [on_new, on_shop], "replayed": control.get("replayed"), "why": swap.get("why") or swap.get("error"),
        "undo": {k: undo.get(k) for k in ("undone", "error", "visitors_waited_ms", "old")}, "shut": shut.stderr[-400:]}


def point_covers(swap, before):
    """Whether the replay began before the restart and ended after it."""
    start, control = swap.get("replayed_from"), swap.get("control") or {}
    return start is not None and start < before < start + control.get("replayed", 0)


if __name__ == "__main__":
    finish(*play(int(sys.argv[1]) if len(sys.argv) > 1 else 1))
