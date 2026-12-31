#!/usr/bin/env python3
"""Which security updates does the shop lack? `uchron updates` asks a twin, and must come to what the shop's own apt says.

    updates.py [SEED]

The shop's nginx is an old one of Ubuntu's, so there is something to find. The answer key comes from a copy of the shop
that may reach the archives, by its own apt and without uchron. Then a proxy changes one letter in what comes from the
archives, in the signed list, in a list it names and in a package, and each must be refused. In the end somebody
in the shop writes another archive into its sources, and nothing may be fetched from there. The shop itself is asked nothing: what runs in it and what is on its disk must be the same before and after."""
import http.server
import os
import re
import signal
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
from pathlib import Path

from box import SHOP, UCHRON, clear, inside, log, loose_disks, machines, open_shop, promises, twin_networks
from round import DATA, PORT, begin, close_gate, finish, five_visitors, journal, open_gate, uchron, watch_nets, whole
from visitors import Ledger, Visitor, warm_up

COPY = "lab-copy"
# Package by package: the newest version that a security suite of the machine's own sources has, where dpkg calls that newer.
ANSWER_KEY = r"""
set -e; export LC_ALL=C
for _ in 1 2 3 4 5; do apt-get -qq update -o APT::Update::Error-Mode=any >/dev/null && break; sleep 5; done
dpkg-query -W -f '${db:Status-Abbrev} ${Package} ${Version}\n' | sed -n 's/^.i  *//p' >/tmp/has
apt-cache madison $(cut -d' ' -f1 /tmp/has) | awk -F ' *[|] *' '$3 ~ /-security\// { gsub(/ /, "", $1); print $1, $2 }' | sort -u >/tmp/offers
while read -r package has; do
  newest=$has
  for offer in $(awk -v p="$package" '$1 == p { print $2 }' /tmp/offers); do
    if dpkg --compare-versions "$offer" gt "$newest"; then newest=$offer; fi
  done
  [ "$newest" = "$has" ] || echo "missing $package $newest"
done </tmp/has
echo end
"""
# Everything on the disk that no visitor changes, and everything that runs but for the kernel's own and this.
FINGERPRINT = r"""
find /etc /usr /opt /root /var/lib/dpkg /var/lib/apt /var/cache -xdev -printf '%p %s %m %T@\n' | sort | sha256sum
ps --ppid 2 -p 2 --deselect -o pid=,args= | grep -v -e 'ps --ppid' -e 'sh -c' -e 'grep -v'
"""


# Another archive, as whoever got into the shop could write it down. It is nowhere.
SOMEBODY_ELSES = "printf 'Types: deb\\nURIs: http://archive.invalid/ubuntu\\nSuites: noble-security\\nComponents: main\\n' >/etc/apt/sources.list.d/more.sources"


class Meddler(http.server.BaseHTTPRequestHandler):
    """A proxy that passes on what the archives say, but for one letter in what matches."""
    changes, changed = "never", []

    def do_GET(self):
        try:
            # Under the name of who asks, as a proxy does. Under Python's own the archives answer 403 for a package since 31 December.
            asked = urllib.request.Request(self.path, headers={"User-Agent": self.headers.get("User-Agent", "")})
            with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(asked, timeout=60) as r:
                body, code = bytearray(r.read()), r.status
        except urllib.error.HTTPError as e:
            body, code = bytearray(), e.code
        if body and re.search(self.changes, self.path):
            # In the signed list a letter of what is signed: the name of the suite.
            body[body.find(b"Suite: ") + 7 if self.path.endswith("InRelease") else len(body) // 2] ^= 1
            self.changed.append(self.path)
        self.send_response(code)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


def by_way_of(proxy, folder):
    """`uchron updates` where only its own curl goes by this proxy, and not what the lab asks virtax meanwhile."""
    done = subprocess.run([str(UCHRON), "updates", SHOP, "--data", str(DATA), "--json", "--into", str(folder)], capture_output=True, text=True,
                          env=os.environ | {"http_proxy": proxy, "https_proxy": proxy}, timeout=600)
    log(done.stderr.strip()[-600:])
    return {"exit": done.returncode, "error": done.stderr, "told": done.stdout, "left": sorted(p.name for p in folder.parent.iterdir())}


def meddled(folder, changes):
    Meddler.changes, Meddler.changed[:] = changes, []
    proxy = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Meddler)
    threading.Thread(target=proxy.serve_forever, daemon=True).start()
    try:
        return by_way_of(f"http://127.0.0.1:{proxy.server_port}", folder) | {"meddled": len(Meddler.changed)}
    finally:
        proxy.shutdown()


def refused(r, why):
    """An error that says why, nothing that could be taken for an answer, and no folder."""
    return r["exit"] == 1 and why in r["error"] and not r["told"] and r["left"] == []


def twins():
    return [m["name"] for m in machines() if m["name"].startswith(f"{SHOP}-")]


def killed(folder):
    """An `updates` whose client is killed while its twin is there: how long the twin outlives it, in seconds."""
    client = subprocess.Popen([str(UCHRON), "updates", SHOP, "--data", str(DATA), "--into", str(folder)], start_new_session=True)
    until = time.time() + 60
    while not twins() and time.time() < until:
        time.sleep(0.1)
    born = len(twins())
    os.killpg(client.pid, signal.SIGKILL)
    at = time.time()
    while twins() and time.time() < at + 90:
        time.sleep(0.5)
    return born, time.time() - at


def pushed_aside(folder):
    """Somebody wants to go back while the twin is there: what they are told and how soon, and what `updates` ends with."""
    client = subprocess.Popen([str(UCHRON), "updates", SHOP, "--data", str(DATA), "--into", str(folder)], stderr=subprocess.PIPE, text=True)
    until = time.time() + 60
    while not twins() and time.time() < until:
        time.sleep(0.1)
    at = time.time()
    undo = uchron("undo")
    took = time.time() - at
    said = client.communicate(timeout=120)[1]
    return {"undo": undo.get("why") or undo.get("error"), "seconds": round(took, 1), "exit": client.returncode, "said": said[-300:], "left": sorted(p.name for p in folder.parent.iterdir())}


def left_behind(disks):
    """What is still there of the twins, and how long it took to go. The gate looks again 3 and 13 seconds after it gave way, for a twin that
    was only being born then, so that long this waits, and a little."""
    at = time.time()
    while True:
        behind = {"twins": twins(), "disks": sorted(loose_disks() - disks), "networks": [n["name"] for n in twin_networks()]}
        if not any(behind.values()) or time.time() > at + 20:
            return behind, round(time.time() - at, 1)
        time.sleep(0.5)


def play(seed):
    shop, _ = begin()
    disks, seen, stop = loose_disks(), {}, threading.Event()
    gate = open_gate()
    work = Path(tempfile.mkdtemp(prefix="uchron-updates-"))
    fresh = lambda name: (work / name).mkdir() or work / name / "folder"
    try:
        warm_up(Visitor(7, ("127.0.0.1", PORT), Ledger(), threading.Event()))
        ledger = Ledger()
        go_home = five_visitors(ledger, 2.0, seed)
        threading.Thread(target=watch_nets, args=(seen, stop, ("bench",)), daemon=True).start()
        time.sleep(4)
        before = inside(shop, "sh", "-c", FINGERPRINT).decode()
        began, folder = time.time(), fresh("good")
        found = uchron("updates", "--json", "--into", str(folder))
        took = time.time() - began
        files = {p.name: p for p in folder.iterdir()} if folder.exists() else {}
        sums = {n: subprocess.run(["sha256sum", str(p)], capture_output=True, text=True).stdout.split()[0] for n, p in files.items() if n.endswith(".deb")}
        contents = [subprocess.run(["dpkg-deb", "-f", str(files[n]), "Package", "Version"], capture_output=True, text=True).stdout.split() for n in sums]
        meddle = {
            "signed list": meddled(fresh("signed"), r"-security/InRelease$"),
            "list": meddled(fresh("list"), r"-security/main/binary-.*(by-hash/SHA256/|Packages)"),
            "package": meddled(fresh("package"), r"/nginx_[^/]*\.deb$"),
        }
        offline = by_way_of("http://127.0.0.1:9", fresh("offline"))
        born, outlived = killed(fresh("killed"))
        time.sleep(15)  # after a client that broke off the gate looks for a twin that was only being born, for a while
        aside = pushed_aside(fresh("aside"))
        after = inside(shop, "sh", "-c", FINGERPRINT).decode()
        inside(shop, "sh", "-c", SOMEBODY_ELSES)
        taken = uchron("point")
        written = by_way_of("", fresh("elsewhere"))  # by no proxy
        stop.set()
        go_home()
        kept = promises(ledger.promised, shop)
        behind, cleared = left_behind(disks)
        serving = uchron("status").get("machine")
        asked, answered = journal()
        copy, _ = open_shop(name=COPY)
        said = inside(copy, "sh", "-c", ANSWER_KEY, timeout=600).decode().split("\n")
        key = sorted(line.split()[1:] for line in said if line.startswith("missing "))
        there = set(inside(copy, "cut", "-d", " ", "-f1", "/tmp/has").decode().split())
        log(f"the shop's own apt misses {key}")
    finally:
        close_gate(gate)
        clear()
        subprocess.run(["rm", "-rf", str(work)])
    named = {f["name"]: f["sha256"] for u in found.get("updates") or [] for f in u["files"]}
    # The answer key only knows of packages that are there. What an update newly needs, it does not name.
    upgraded = sorted([c[1], c[3]] for c in contents if len(c) == 4 and c[1] in there)
    skipped = found.get("skipped") or []
    slowest = max((t[0] for t in ledger.took), default=0)
    return {
        "N1 the answer key was worked out, and there is something in it": "end" in said and any(p == "nginx" for p, _ in key),
        "N1 what is missing is just what the shop's own apt says": found["exit"] == 0 and bool(key) and upgraded == key,
        "N1 nothing was left out": skipped == [],
        "every file is what updates.json says, and nothing else is in the folder": bool(sums) and sums == named and set(files) == {*named, "updates.json"},
        "it says of when the list is": bool(re.fullmatch(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ", found.get("listed") or "")),
        "N2 nothing runs in the shop, and nothing is on its disk, that was not before": before == after and "nginx" in before,
        "N3 a signed list with another letter is refused by the twin's apt": meddle["signed list"]["meddled"] > 0 and refused(meddle["signed list"], "BADSIG"),
        "N3 a list with another letter is refused": meddle["list"]["meddled"] > 0 and refused(meddle["list"], "is not what the signed list says"),
        "N3 a package with another letter is refused": meddle["package"]["meddled"] > 0 and refused(meddle["package"], "is not what the signed list says"),
        "N19 the archives it asked are named": any(a.endswith(" noble-security") and ".ubuntu.com/" in a for a in found.get("from") or []),
        "N19 an archive that is in the sources only since the first point is not asked": bool(taken.get("point"))
            and refused(written, "is not what it was on") and "archive.invalid" in written["error"],
        "N9 without a way to the archives it says that nobody can tell, exit code 1": refused(offline, "nobody can tell what is missing"),
        "N10 no visitor's request failed, and none took 4 seconds": not ledger.failed and asked.keys() == answered.keys() and 0 < slowest < 4,
        "every promise is kept, once": whole(kept),
        "no twin had a way out": bool(seen) and all(out and not any(out) for _, out in seen.values()),
        "a twin does not outlive a client that was killed": born == 1 and outlived < 60,
        "N16 who wants to go back goes first": "nothing to undo" in (aside["undo"] or "") and aside["seconds"] < 10
            and aside["exit"] == 1 and "gave way" in aside["said"] and aside["left"] == [],
        "nothing is left behind, and the shop answers": not any(behind.values()) and serving == SHOP,
    }, {"kind": "updates", "seed": seed, "requests": ledger.requests, "failed": ledger.failed[:3], "promises": kept,
        "seconds": round(took, 1), "slowest_request_s": slowest, "outlived": round(outlived, 1), "aside": aside, "behind": behind, "cleared_s": cleared, "serving": serving, "born": [name for name, _ in seen.values()],
        "found": {k: found.get(k) for k in ("listed", "asked", "from", "from_since", "updates", "skipped", "others", "error", "exit")}, "answer_key": key,
        "refusals": {what: r["error"][-600:] for what, r in {**meddle, "offline": offline, "another archive": written}.items()},
        "fingerprints": [before[-1500:], after[-1500:]] if before != after else None}


if __name__ == "__main__":
    finish(*play(int(sys.argv[1]) if len(sys.argv) > 1 else 1))
