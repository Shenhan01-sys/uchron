#!/usr/bin/env python3
"""The shop's database runs in a machine of its own, and one hole in the shop is enough to write into it.

    pair.py build     the same unchanged Kanboard, with MariaDB in a second machine, both kept as points
    pair.py [SEED]    five visitors, an intruder, and patches for the one machine and for the other

Points must be of both machines in the same instant, twins must be born as pairs that find each other and nobody else, and
both must be swapped and undone together. What visitors were promised is looked for in the database, in its machine."""
import subprocess
import sys
import threading
import time

from attack import RENAMED, rename
from box import (FIRST, LAB, SHOP, UCHRON, address, arch, cannot_reach, clear, furnish, inside, keep_as, log, loose_disks,
                 machines, new_machine, open_shop, there, twin_networks, vx, ways_out)
from round import (CLOSE_HOLE, DATA, HOLE, PORT, begin, close_gate, finish, five_visitors, journal, open_gate, uchron,
                   watch_nets, whole, with_requests_since)
from visitors import Ledger, Visitor, warm_up

APP, DATABASE, DB = "uchron-lab-pair-shop", "uchron-lab-pair-db", "lab-db"
ROLES = ("control", "candidate", "without")
SQL = "mariadb kanboard -e '{}'".format


def build():
    if there(APP) and there(DATABASE):
        return
    parts = [p for p in (LAB / "parts").iterdir() if p.name.endswith((f"7.15_{arch()}.deb", "7.15_all.deb", ".zip"))]
    db, _ = new_machine([], "db.sh", 3306, name="lab-parent-db", known_as="db")
    app, ip = new_machine([*parts, *[LAB / "machine" / name for name in ("site.conf", "rename_db.php", "listen.php")]], "setup.sh", 80)
    furnish(ip)
    keep_as((APP, app), (DATABASE, db))


def open_pair():
    db, _ = open_shop(DATABASE, 3306, DB, "db")
    app, _ = open_shop(APP)
    inside(app, "bash", "-c", "setsid php /root/lab/listen.php >/dev/null 2>&1 </dev/null &")
    return app, db


def titles(db):
    """Every task by its number, as the database has it."""
    rows = inside(db, "mariadb", "kanboard", "-N", "-B", "-e", "SELECT id, title FROM tasks ORDER BY id").decode()
    return dict((int(no), title) for no, title in (row.split("\t", 1) for row in rows.splitlines()))


def promises(promised, db):
    there = list(titles(db).values())
    counts = [there.count(title) for title in promised]
    return {"promised": len(promised), "missing": counts.count(0), "doubled": sum(c > 1 for c in counts)}


def has_index(db):
    return b"lab_title" in inside(db, "mariadb", "kanboard", "-N", "-B", "-e", "SHOW INDEX FROM tasks")


def listens(app, db):
    """Whether the shop's worker, which only waits, waits for this database, and not for one that is gone."""
    asked = "SELECT COUNT(*) FROM information_schema.processlist WHERE info LIKE 'SELECT SLEEP%' AND host LIKE '{}:%'"
    for _ in range(10):
        if inside(db, "mariadb", "-N", "-e", asked.format(address(app))).split() == [b"1"]:
            return True
        time.sleep(0.5)
    return False


def pair_of(report):
    """Both machines of the pair that a swap put in."""
    name = (report.get("candidate") or {}).get("machine") or "none"
    ids = {m["name"]: m["id"] for m in machines()}
    return ids.get(name), ids.get(name.replace(SHOP, DB, 1))


def play(seed):
    app, db = begin(open_pair)
    out_before, disks, seen, stop, tried = (ways_out(app), ways_out(db)), loose_disks(), {}, threading.Event(), {}
    addresses, listened = (address(app), address(db)), {"at first": listens(app, db)}
    ours = lambda: sorted(m["name"] for m in machines() if m["name"].startswith(tuple(f"{s}-{r}-" for s in (SHOP, DB) for r in ROLES)))

    def patch(name, *how):
        if "--from" not in how:
            how = ("--from", with_requests_since(), *how)
        tried[name] = uchron("patch", "--json", *how)
        log(f"{name}: exit {tried[name]['exit']}, {tried[name].get('why') or tried[name].get('error')}")
        return tried[name]

    gate = open_gate("--with", DB, "--beside")
    try:
        warm_up(Visitor(7, ("127.0.0.1", PORT), Ledger(), threading.Event()))
        # The hole's own line to the database stays open in both of the shop's workers, also through the point.
        used = [rename(FIRST) for _ in range(6)]
        ledger = Ledger()
        go_home = five_visitors(ledger, 3.0, seed)
        time.sleep(4)
        point = uchron("point").get("point", "")
        time.sleep(4)
        log("an intruder renames a task on everybody's board:", rename(RENAMED))
        time.sleep(6)
        found = uchron("requests", "--json", "--only", f"path:{HOLE}").get("requests") or [{}]
        threading.Thread(target=watch_nets, args=(seen, stop, ROLES, (SHOP, DB)), daemon=True).start()
        nobody = patch("a machine nobody named", "--in", "lab-other", "--", "true")
        patch("breaks the database", "--from", point, "--in", DB, "--", SQL("RENAME TABLE swimlanes TO lost"))
        # Neither machine of a twin may reach the other one of the pair that answers now.
        patch("shop reaches nobody", "--", cannot_reach(addresses[1], 3306).split(" && ", 1)[1])
        patch("database reaches nobody", "--in", DB, "--", cannot_reach(addresses[0], 80).split(" && ", 1)[1])
        right = patch("right", "--from", point, "--attack", str(found[-1].get("no")), "--swap", "--", CLOSE_HOLE)
        new = pair_of(right)
        time.sleep(6)
        listened["after the swap"] = all(new) and listens(*new)
        patched = {"title": titles(new[1])[1], "kept": promises(dict(ledger.promised), new[1])} if all(new) else {}
        shut = [ways_out(m) for m in (app, db)]
        open_now = [ways_out(m) for m in new] if all(new) else []
        undone = uchron("undo")
        time.sleep(6)
        after_undo = {"title": titles(db)[1], "kept": promises(dict(ledger.promised), db), "left": ours()}
        # And now the other machine: an index in the database, while everybody goes on.
        indexed = patch("index", "--in", DB, "--swap", "--", SQL("CREATE INDEX lab_title ON tasks (title(20))"))
        last = pair_of(indexed)
        index = [has_index(m) for m in (db, last[1])] if all(last) else []
        time.sleep(4)
        before, early = uchron("status"), len(ledger.failed)
        close_gate(gate)
        # Without its database the shop would be only half of what the swap put in.
        alone = subprocess.run([str(UCHRON), "watch", SHOP, "--listen", f"127.0.0.1:{PORT}", "--data", str(DATA)], capture_output=True, text=True, timeout=60)
        gate = open_gate("--with", DB, "--beside")
        time.sleep(6)
        again = patch("after a restart", "--", "true")
        # Once the old pair is gone, its addresses are free, and the twins' memory still knows them as each other's.
        kept = uchron("keep")
        later = [patch("after keep", "--", "true"), patch("anew", "--from", point, "--attack", str(found[-1].get("no")), "--anew", "--", CLOSE_HOLE)]
        # One more swap. When the next gate comes, the database of the old pair is gone, and its shop can send again, as it
        # could if the last gate had gone away before it shut that in.
        half = patch("half", "--swap", "--", "true")
        final = pair_of(half)
        if not all(final):
            raise RuntimeError(f"the last swap did not go in: {half.get('why') or half.get('error')}")
        close_gate(gate)
        vx("machine", "stop", last[1], "--force", "--wait", as_json=False)
        vx("machine", "remove", last[1], "--disks", "all", as_json=False)
        net = next(d["name"] for d in vx("machine", "get", last[0])["shape"]["devices"] if d.get("kind") == "net")
        vx("machine", "egress", last[0], net, "--all", as_json=False)
        opened = ways_out(last[0])
        gate = open_gate("--with", DB, "--beside")
        waits, no_undo = uchron("identity"), uchron("undo")
        fenced, there_still = ways_out(last[0]), ours()
        let_go, settled = uchron("keep"), uchron("identity")
        time.sleep(4)
        stop.set()
        go_home()
        end = {"kept": promises(ledger.promised, final[1])}
        asked, answered = journal()
        left, disks_left, nets_left = ours(), loose_disks() - disks, twin_networks()
    finally:
        close_gate(gate)
        clear()
    witness = [r["control"]["changed"] == 0 and r["control"]["replayed"] > 0 for name, r in tried.items() if r.get("control")]
    # Whoever finds nobody at the door while the gate is started again was promised nothing.
    failed = [what for what in ledger.failed if not any(word in str(what[1]) for word in ("Refused", "Reset", "Disconnected"))]
    return {
        "no visitor's request failed that reached the gate": early == 0 and not failed and asked.keys() == answered.keys(),
        "the hole was used before, and its line to the database is open": used == [200] * 6,
        "M2 every twin was born as a pair, and none had a way out": len(seen) % 2 == 0 and len(seen) >= 12
            and sum(name.startswith(DB) for name, _ in seen.values()) * 2 == len(seen) and all(out and not any(out) for _, out in seen.values()),
        "M2 no twin reached the shop or its database": [tried[n].get("patch", {}).get("exit") for n in ("shop reaches nobody", "database reaches nobody")] == [0, 0],
        "M4 the witness answered exactly like the shop, every time": len(witness) >= 7 and all(witness),
        "M5 a patch that breaks the database is refused": tried["breaks the database"]["exit"] == 3 and tried["breaks the database"]["patch"]["exit"] == 0,
        "M5 a machine that nobody named is an error, and nothing is born for it": nobody["exit"] == 1 and "lab-other" in nobody.get("error", ""),
        "M6 the patch for the shop goes in, and in the database the break-in never happened": right["exit"] == 0 and right.get("swapped") is True and patched.get("title") == FIRST,
        "M6 every promise is kept, once": whole(patched.get("kept")) and whole(end.get("kept")),
        "M6 both new machines have the ways out of the old ones, which are shut in": open_now == list(out_before) and shut == [[False] * len(out) for out in out_before],
        "M7 undo brings both back, with everything since": undone.get("undone") is True and after_undo["title"] == RENAMED and whole(after_undo["kept"]) and after_undo["left"] == [],
        "M5 the patch for the database goes in, and only there": indexed["exit"] == 0 and indexed.get("swapped") is True and index == [False, True],
        "M4 once the old pair is gone for good, twins of the new one and of the oldest point find each other": kept["exit"] == 0 and [r["exit"] for r in later] == [0, 0],
        "who only listens is not left waiting for a database that is gone": list(listened.values()) == [True, True],
        "a gate that starts again goes on with both, and not with one": before.get("machine") == uchron_name(indexed) and again["exit"] == 0
            and alone.returncode == 1 and "--with" in alone.stderr,
        "half of an old pair is not forgotten: it is shut in again, and stays until somebody lets go of it": any(opened) and not any(fenced)
            and waits.get("previous") == "+".join(last) and waits.get("undoable") is False and "error" in no_undo and uchron_name(indexed) in there_still,
        "and then it goes": let_go["exit"] == 0 and let_go.get("left_behind") is None and settled.get("previous") is None and settled.get("current") == "+".join(final),
        "nothing is left but the pair that answers": left == sorted([uchron_name(half), uchron_name(half).replace(SHOP, DB, 1)]) and len(disks_left) == 2 and len(nets_left) == 1,
    }, {"kind": "pair", "seed": seed, "requests": ledger.requests, "failed": ledger.failed[:5], "promises": end.get("kept"),
        "why": {name: r.get("why") or r.get("error") for name, r in tried.items()}, "seconds": {name: r.get("seconds") for name, r in tried.items()},
        "visitors_waited_ms": right.get("visitors_waited_ms"), "waited": [right.get("visitors_waited_ms"), undone.get("visitors_waited_ms"), indexed.get("visitors_waited_ms")],
        "patched": patched, "after_undo": after_undo, "index": index, "listened": listened, "ways": [out_before, open_now, shut, opened, fenced], "half": [waits, no_undo.get("error"), let_go], "left": left, "alone": alone.stderr[-300:], "steps": right.get("steps")}


def uchron_name(report):
    return (report.get("candidate") or {}).get("machine") or "none"


if __name__ == "__main__":
    if sys.argv[1:] == ["build"]:
        build()
    else:
        finish(*play(int(sys.argv[1]) if len(sys.argv) > 1 else 1))
