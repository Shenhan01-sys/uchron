#!/usr/bin/env python3
"""A gate that starts again after a swap. The machine it was given the name of still runs, unpatched, and without what
was written since: a gate that went back to it would lose that, and open the hole again."""
import json
import subprocess
import sys
import threading

from box import LAB, SHOP, UCHRON, clear, log, machines, open_shop, promises, vx
from round import DATA, PORT, close_gate, open_gate, uchron
from visitors import Ledger, Visitor, warm_up


def play():
    clear()
    subprocess.run(["rm", "-rf", str(DATA)], check=True)
    DATA.mkdir(parents=True)
    _, ip = open_shop()
    named = lambda: {m["name"]: m["id"] for m in machines()}
    said = lambda: (DATA / "watch.log").read_text()
    ledger = Ledger()
    visitor = Visitor(3, ("127.0.0.1", PORT), ledger, threading.Event())
    write = lambda title: visitor.fill_in_form(1, title) and ledger.promised.update({title: "form"})
    gate = open_gate()
    try:
        warm_up(Visitor(7, ("127.0.0.1", PORT), Ledger(), threading.Event()), 1)
        visitor.log_in()
        empty = uchron("patch", "--json", "--swap", "--", "true")
        point = uchron("point").get("point", "")
        write("before the swap")
        swap = uchron("patch", "--json", "--swap", "--from", point, "--", "true")
        new = (swap.get("candidate") or {}).get("machine")
        write("after the swap")
        first = (DATA / "reports/run-2.json").read_bytes()
        close_gate(gate)
        log("the gate is closed, and starts again")
        gate = open_gate()
        answers = uchron("status").get("machine")
        point = uchron("point").get("point", "")
        write("after the gate started again")
        visitor.board(1)
        undo = uchron("undo")
        rehearsal = subprocess.run([str(UCHRON), "patch", SHOP, "--data", str(DATA), "--from", point, "--", "true"],
                                   capture_output=True, text=True)
        print(rehearsal.stdout)
        kept = promises(ledger.promised, named()[new])
        keep = uchron("keep")
        left = named()
        close_gate(gate)
        vx("machine", "stop", left[new], "--force", "--wait", as_json=False)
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
        "the swap went in": swap.get("swapped") is True and swap["exit"] == 0,
        "the gate started again in front of the patched machine": answers == new and new != SHOP,
        "it says which machine answers": f"{new} answers in the place of {SHOP}" in said(),
        "the visitor stayed logged in, and no request failed": not ledger.failed,
        "every promise is kept, once": kept["promised"] == 3 and kept["missing"] == kept["doubled"] == 0,
        "undo says why it cannot": undo["exit"] == 1 and "started again" in undo.get("error", ""),
        "a rehearsal is told in words, exit code 0": rehearsal.returncode == 0 and "can be trusted" in rehearsal.stdout,
        "no report was written over": reports == ["run-1.json", "run-2.json", "run-3.json"] and untouched,
        "keep cleared the old machine away": keep["exit"] == 0 and SHOP not in left and new in left,
        "a gate refuses to start when the patched machine is gone": shut.returncode == 1 and "does not run" in shut.stderr,
    }, {"kind": "restart", "failed": ledger.failed[:3], "promises": kept, "undo": undo.get("error"), "shut": shut.stderr[-400:]}


if __name__ == "__main__":
    checks, result = play()
    for what, held in checks.items():
        print("  ok " if held else "FAIL ", what)
    result |= {"checks": checks, "passed": all(checks.values())}
    with (LAB / "results.jsonl").open("a") as f:
        f.write(json.dumps(result) + "\n")
    sys.exit(0 if result["passed"] else 1)
