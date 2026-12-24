#!/usr/bin/env python3
"""What the gate costs on an ordinary day. The same requests go straight to the shop and through uchron's gate, in turn,
so that whatever else the server does weighs on both alike. Then busy visitors do both for a while, because a request
that writes has the gate to itself, which only shows when others come at the same time."""
import random
import statistics
import sys
import threading
import time

from box import clear, log
from round import PORT, begin, close_gate, finish, open_gate
from visitors import Ledger, Visitor, warm_up

EACH, BUSY = 150, 12
KINDS = {"static file": lambda v: v.style("print"), "board": lambda v: v.board(1),
         "saved task": lambda v: v.api("createTask", title="gate", project_id=1)}


def alone(ways, seed):
    """Milliseconds per request, one visitor at a time, straight and through the gate in a random order."""
    order, out = random.Random(seed), {}
    for kind, ask in KINDS.items():
        took = {way: [] for way in ways}
        for _ in range(EACH):
            for way in order.sample(list(ways), len(ways)):
                began = time.perf_counter()
                ask(ways[way])
                took[way].append((time.perf_counter() - began) * 1e3)
        out[kind] = {way: {"median": round(statistics.median(t), 2), "p95": round(statistics.quantiles(t, n=20)[18], 2)}
                     for way, t in took.items()}
        log(kind, out[kind])
    return out


def crowd(address, seed):
    """Requests a second that five visitors who hardly wait get through, and what failed."""
    ledger, leave = Ledger(), threading.Event()
    people = [Visitor(n, address, ledger, leave, 0.02, seed) for n in range(5)]
    [p.start() for p in people]
    time.sleep(BUSY)
    leave.set()
    [p.join(60) for p in people]
    return {"per_second": round(ledger.requests / BUSY, 1), "failed": len(ledger.failed),
            "median_ms": round(statistics.median(t[0] for t in ledger.took) * 1e3, 1)}


def play(seed):
    _, ip = begin()
    gate = open_gate()
    try:
        places = {"straight": (ip, 80), "gate": ("127.0.0.1", PORT)}
        ways = {way: Visitor(n, place, Ledger(), threading.Event()) for n, (way, place) in enumerate(places.items())}
        for visitor in ways.values():
            warm_up(visitor)
        one = alone(ways, seed)
        busy = {way: [] for way in places}
        for n in range(4):  # there and back again, so that a server that slows down weighs on both
            way = ["straight", "gate", "gate", "straight"][n]
            busy[way].append(crowd(places[way], seed * 10 + n))
            log("five busy visitors,", way, busy[way][-1])
    finally:
        close_gate(gate)
        clear()
    failed = [f for v in ways.values() for f in v.ledger.failed] + [b for all_ in busy.values() for b in all_ if b["failed"]]
    return {"no request failed": not failed}, {
            "kind": "gate", "seed": seed, "alone_ms": one, "busy": busy, "failed": failed[:3],
            "gate_adds_ms": {kind: round(t["gate"]["median"] - t["straight"]["median"], 2) for kind, t in one.items()}}


if __name__ == "__main__":
    finish(*play(int(sys.argv[1]) if len(sys.argv) > 1 else 1))
