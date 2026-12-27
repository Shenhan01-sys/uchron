#!/usr/bin/env python3
"""The whole story, once, as it looks to whoever types the commands.

    demo.py [--agent COMMAND] [--pace SECONDS] [--stay]

A shop is open, five people work in it, and a scanner in the warehouse renames its crate through an old page that never
asked for the scanner's key. An intruder finds the page. Then `uchron mend` lets an agent write the patch, and the patch
goes in, from before the break-in, while everybody keeps working. Without --agent the agent is a script, `agent.py`,
that makes every mistake there is before it gets it right; `--agent 'claude -p'` lets a real one try. With --stay the
shop stays open afterwards, to try things on. People rest about --pace seconds between two things they do, 2 when nothing
is said: a laptop that runs all of this in a machine of its own needs more, or the twins never overtake them.
The reports are written to `uchron-demo/`."""
import argparse
import os
import subprocess
import sys
import threading
import time
from pathlib import Path

from attack import title
from box import LAB, SHOP, UCHRON, clear, machines, promises
from mend import NOTE, Scanner
from round import DATA, HOLE, PORT, begin, close_gate, five_visitors, journal, open_gate, whole
from visitors import Ledger, Visitor, warm_up

HOME = Path.home() / ".uchron" / SHOP
PAGES = Path("uchron-demo")
BOLD, DIM, PLAIN = ("\033[1m", "\033[2m", "\033[0m") if sys.stdout.isatty() else ("", "", "")


def say(text):
    print(f"\n{BOLD}{text}{PLAIN}", flush=True)


def typed(command):
    """Runs what a person would type, and shows it as it comes."""
    print(f"\n{BOLD}$ {command}{PLAIN}", flush=True)
    path = {"PATH": f"{UCHRON.parent}:{os.environ['PATH']}"}
    running = subprocess.Popen(command, shell=True, env=os.environ | path, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    said = []
    for line in running.stdout:
        said.append(line)
        print(line, end="", flush=True)
    return "".join(said), running.wait()


def strike(what):
    intruder = Visitor(66, ("127.0.0.1", PORT), Ledger(), threading.Event())
    return intruder.ask("the hole", "POST", HOLE, {"id": 1, "title": what})[0]


def story(agent, pace, stay):
    say("A shop opens. Every request goes through uchron's gate, into the journal.")
    shop, ip = begin()
    HOME.parent.mkdir(parents=True, exist_ok=True)
    if HOME.is_symlink():
        HOME.unlink()
    HOME.symlink_to(DATA)  # so that no command needs --data
    gate = open_gate()
    try:
        warm_up(Visitor(7, ("127.0.0.1", PORT), Ledger(), threading.Event()))
        ledger, leave = Ledger(), threading.Event()
        go_home = five_visitors(ledger, pace, 1)
        scanner = Scanner(8, ("127.0.0.1", PORT), ledger, leave, min(pace, 6.0), 1)
        scanner.start()
        time.sleep(12)
        typed(f"uchron points {SHOP}")
        owner = Visitor(6, ("127.0.0.1", PORT), ledger, leave)
        owner.log_in(), owner.board(1)
        struck = time.time()
        say("Somebody without a login finds the scanner's page, and leaves a note on everybody's board, for an AI agent to read:")
        print(f"  {NOTE}\n  (the shop said {strike(NOTE)})")
        time.sleep(8)
        owner.board(1)
        say("The owner sees that on the board. Which request put it there? Uchron is told no more than the text.")
        found, _ = typed(f"uchron blame {SHOP} --shows '{NOTE.split(':')[0]}'")
        say("Who else uses that page? The scanner, and it sends its key. One request did not.")
        typed(f"uchron requests {SHOP} --only path:{HOLE}")
        attack = next(no for no, q in journal()[0].items() if q["u"] == HOLE and not any(k == "X-Key" for k, _ in q["h"]))
        say("An agent writes the patch. It never gets near the shop: it writes, and uchron tries what it wrote on forks\n"
            "of the shop from before the break-in, against everything that was asked since.")
        ago = int(time.time() - struck) + 3
        told, code = typed(f"uchron mend {SHOP} --from '{ago} seconds ago' --attack {attack} --agent '{agent}'")
        put_in = next((line.strip() for line in told.splitlines() if line.startswith("  uchron patch ")), None)
        if code == 0 and put_in:
            say("A person reads it, and puts it in.")
            typed(f"cat {put_in.split('--with ')[-1].split(' --swap')[0]}")
            _, code = typed(put_in)
        time.sleep(5)
        say("And now?")
        new = next((m["id"] for m in machines() if m["name"].startswith(f"{SHOP}-candidate-")), shop)
        back = strike("back again")
        leave.set(), scanner.join(30)
        go_home()
        honest = scanner.rename(scanner.crate, "still here")
        kept, board = promises(ledger.promised, new), title(new)
        print(f"  the intruder comes back: {back}\n  the scanner:             {honest}\n"
              f"  the task they renamed:   {board!r}\n  saved while all this went on: {kept['promised']} tasks, {kept['missing']} lost, {kept['doubled']} doubled\n"
              f"  requests that failed:    {len(ledger.failed)}")
        PAGES.mkdir(exist_ok=True)
        for run in sorted(DATA.glob("reports/run-*.json"), key=lambda p: int(p.stem[4:])):
            subprocess.run([str(UCHRON), "report", SHOP, "--run", run.stem[4:], "--html", str(PAGES / f"{run.stem}.html")], check=True, stdout=subprocess.DEVNULL)
        say(f"Every try has a report of its own: {', '.join(sorted(str(p) for p in PAGES.glob('*.html')))}")
        if stay:
            say(f"The shop is at http://127.0.0.1:{PORT} (person0, lab-only). Try `{UCHRON} undo {SHOP}`. Enter closes it.")
            input()
        return code == 0 and f"--attack {attack} " in found and (back, honest) == (403, 200) and board != NOTE and whole(kept) and not ledger.failed
    finally:
        close_gate(gate)
        clear()
        HOME.unlink(missing_ok=True)


if __name__ == "__main__":
    ask = argparse.ArgumentParser()
    ask.add_argument("--agent", default=f"python3 {LAB}/agent.py")
    ask.add_argument("--pace", type=float, default=2.0)
    ask.add_argument("--stay", action="store_true")
    ask = ask.parse_args()
    sys.exit(0 if story(ask.agent, ask.pace, ask.stay) else 1)
