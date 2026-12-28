#!/usr/bin/env python3
"""A real online store on a busy day: OpenCart, unchanged, with a database server of its own, and hundreds of shoppers who
look around, fill a cart and pay, all at once.

    store.py build                    the store every round starts from, kept as a virtax point
    store.py load SHOPPERS SECONDS    how much of that the store takes, straight and through the gate
    store.py rush SEED [SHOPPERS [PAUSE [WARM]]]
                                      somebody sets the prices of the best things to 1.00 in the middle of the rush, people go
                                      on buying, and then the patch goes in from before that, while they still do
    store.py blame SEED [SHOPPERS [REQUESTS]]
                                      the same prices, set by one request somewhere behind that many others, and uchron is
                                      told no more than that things cost $1.00"""
import json
import os
import re
import sys
import threading
import time
import uuid
from urllib.parse import urlsplit

from box import LAB, SHOP, clear, inside, keep_as, log, machines, new_machine, open_shop, there
from round import PORT, begin, close_gate, finish, open_gate, uchron
from visitors import Ledger, Visitor

STORE, HOLE, FILE, KEY = "uchron-lab-store", "/old/price.php", "/var/www/store/old/price.php", "lab-only-key"
CLOSE_HOLE = (f"""sed -i "1a if ((\\$_SERVER['HTTP_X_KEY'] ?? '') !== '{KEY}') {{ http_response_code(403); exit; }}" {FILE} && """
              "pkill -o -USR2 php-fpm")
# The same, and nobody can pay any more.
BREAK_TILL = "chmod 0 /var/www/store/catalog/controller/checkout/confirm.php && " + CLOSE_HOLE
CATEGORIES = range(1000, 1024)
# Most people only look. One thing in twenty that somebody looks at goes into a cart, and every second cart is paid for:
# about one visit in eight ends with an order, which is a very good day for a real store.
PUTS_IN_CART, PAYS = 0.05, 0.5
# The store takes an order while a page is only asked for. Requests that write have to be alone, so the gate is told.
WRITES = ",".join(f"path:/index.php?route={r}" for r in ("checkout/confirm.confirm", "extension/opencart/payment/cod.confirm"))
WRITERS = {"add to cart", "address", "ways to send it", "send it so", "ways to pay", "pay so", "the order", "buy"}
NAMES = ["Ada", "Bo", "Cleo", "Dario", "Edda", "Finn", "Greta", "Hugo", "Ines", "Jonas", "Kira", "Lev", "Mina", "Nils"]
TOWNS = ["Aberdeen", "Bath", "Cardiff", "Derby", "Exeter", "Leeds", "Oxford", "York"]


def route(where, **what):
    return "/index.php?" + "&".join([f"route={where}", "language=en-gb", *[f"{k}={v}" for k, v in what.items()]])


class Shopper(Visitor):
    """A seat in the store: one person after another sits down, looks around, and some of them buy. `pause` is about how
    long they look at a page."""

    def ask(self, what, method, target, body=None, headers=None, expect=200):
        status, answer = super().ask(what, method, target, body, {"Host": "store.lab"} | (headers or {}), expect)
        if b"<b>Warning</b>" in answer:  # PHP complains in the middle of a page that is a 200
            with self.ledger.lock:
                self.ledger.failed.append((what, re.sub(r"\s+", " ", answer.split(b"<b>Warning</b>")[1][:200].decode("utf-8", "replace"))))
        return status, answer

    def think(self, share=1.0):
        self.stop.wait(self.pause * share * self.random.uniform(0.5, 1.5))

    def open(self, what, target):
        """A page, and everything on it that this browser has not got yet."""
        status, page = self.ask(what, "GET", target)
        for link in re.findall(rb'(?:src|href)="([^"]+\.(?:css|js|jpe?g|png|webp|woff2?|ico)(?:\?[^"]*)?)"', page):
            path = "/" + urlsplit(link.decode()).path.lstrip("/")
            if path not in self.seen:
                self.seen.add(path)
                self.ask("static file", "GET", path)
        return page

    def say(self, what, target, **form):
        """What a page's script sends. The store answers a refusal with a 200."""
        status, text = self.ask(what, "POST" if form else "GET", target, form or None)
        try:
            answer = json.loads(text)
        except ValueError:
            answer = {"error": f"{status} {text[:80]!r}"}
        if status and "error" in answer:
            with self.ledger.lock:
                self.ledger.failed.append((what, str(answer["error"])[:200]))
        return answer

    def run(self):
        self.stop.wait(self.pause * 4 * self.random.random())  # they do not all come in at once
        self.visit(self.random.randint(1, 9))  # and some have been here for a while
        while not self.stop.is_set():
            self.visit(self.random.randint(3, 9))

    def visit(self, shelves):
        self.cookies, self.cache, self.seen, cart = {}, {}, set(), {}
        self.open("front page", "/")
        for _ in range(shelves):
            self.think()
            category = self.random.choice(CATEGORIES)
            shelf = self.open("category", route("product/category", path=category, page=self.random.randint(1, 4)))
            things = re.findall(rb"product_id=(1\d{4})", shelf)
            if self.stop.is_set() or not things:
                return
            self.think()
            thing = int(self.random.choice(things))
            page = self.open("product", route("product/product", product_id=thing))
            if self.random.random() < PUTS_IN_CART:
                self.think(0.5)
                if "success" in self.say("add to cart", route("checkout/cart.add"), product_id=thing, quantity=1):
                    told = re.search(rb'<span class="price-new">\D*([\d,.]+)', page)
                    cart[f"LAB-{thing - 10000:04d}"] = told[1].decode() if told else None
                    self.ask("cart", "GET", route("common/cart.info"))
            if self.stop.is_set():
                return
        if cart and self.random.random() < PAYS:
            self.pay(cart)

    def pay(self, cart):
        me = f"{uuid.uuid4().hex[:12]}@shopper.lab"
        self.open("checkout", route("checkout/checkout"))
        self.think()
        first, last = self.random.choice(NAMES), f"Shopper{self.no}"
        home = {"address_1": f"{self.random.randint(1, 99)} Lab Street", "city": self.random.choice(TOWNS), "postcode": "LA8 1AB",
                "country_id": 222, "zone_id": 3563}
        self.say("address", route("checkout/register.save"), account=0, customer_group_id=1, firstname=first, lastname=last, email=me,
                 shipping_firstname=first, shipping_lastname=last, **{f"shipping_{k}": v for k, v in home.items()})
        self.say("ways to send it", route("checkout/shipping_method.quote"))
        self.say("send it so", route("checkout/shipping_method.save"), shipping_method="flat.flat")
        self.ask("cart", "GET", route("common/cart.info"))
        self.think(0.5)
        self.say("ways to pay", route("checkout/payment_method.getMethods"))
        self.say("pay so", route("checkout/payment_method.save"), payment_method="cod.cod")
        self.ask("the order", "GET", route("checkout/confirm.confirm"))
        self.think(0.5)
        if "checkout/success" in str(self.say("buy", route("extension/opencart/payment/cod.confirm")).get("redirect")):
            with self.ledger.lock:
                self.ledger.promised[me] = cart
            self.open("thank you", route("checkout/success"))


class PriceGun(Visitor):
    """The warehouse sets prices with it, all day long, and it always sends its key."""

    def run(self):
        while not self.stop.is_set():
            self.stop.wait(self.pause * self.random.uniform(0.5, 1.5))
            self.set_price(f"LAB-{self.random.randrange(1100, 1200)}", self.random.randint(10, 90), KEY)

    def set_price(self, thing, price, key=None):
        return self.ask("set a price", "POST", HOLE, {"model": thing, "price": price}, {"X-Key": key} if key else None)[0]


def store_says(machine):
    return json.loads(inside(machine, "python3", "/root/lab/store_dump.py"))


def kept(promised, machine):
    """What became of the orders the store said it had taken: missing, there twice, or of other things than were bought."""
    orders = {}
    for no, email, status, total, things in store_says(machine)["orders"]:
        if status != "0":
            orders.setdefault(email, []).append(things)
    other = [me for me, cart in promised.items() if me in orders and {t.split("x")[0] for t in orders[me][0].split(",")} != set(cart)]
    return {"promised": len(promised), "missing": sum(me not in orders for me in promised),
            "doubled": sum(len(all_of) > 1 for all_of in orders.values()), "other": len(other)}


def crowd(address, shoppers, pause, seed, ledger):
    leave = threading.Event()
    people = [Shopper(n, address, ledger, leave, pause, seed) for n in range(shoppers)]
    [p.start() for p in people]

    def go_home():
        leave.set()
        [p.join(150) for p in people]

    return go_home


def pace(took, every=10):
    """The day in steps of ten seconds: requests answered, orders thanked for, and the longest anybody waited, in ms."""
    first, steps = min(t[1] for t in took), {}
    for seconds, at, what, *_ in took:
        step = steps.setdefault(int((at - first) // every), [0, 0, 0])
        step[0], step[1], step[2] = step[0] + 1, step[1] + (what == "thank you"), max(step[2], round(seconds * 1000))
    return first, [steps.get(n, [0, 0, 0]) for n in range(max(steps) + 1)]


def rush(seed, shoppers=300, pause=20, warm=0):
    """`warm`: so many seconds more before anything happens. The first orders come three minutes after the first visitors."""
    shop, ip = begin(lambda: open_shop(STORE))
    fair, bargains = dict(store_says(shop)["prices"]), [f"LAB-{n:04d}" for n in range(300)]
    ledger, gun_ledger = Ledger(), Ledger()
    gate, reports = open_gate("--every", "never", "--writes", WRITES, "--beside"), {}
    ordered = lambda: len(ledger.promised)
    try:
        go_home = crowd(("127.0.0.1", PORT), shoppers, pause, seed, ledger)
        leave = threading.Event()
        gun, intruder = (PriceGun(n, ("127.0.0.1", PORT), book, leave, 4.0, seed) for n, book in ((900, gun_ledger), (901, Ledger())))
        gun.start()
        time.sleep(pause * 4 + 20 + warm)
        point, before, moments = uchron("point"), ordered(), {"the point": time.time()}
        time.sleep(20)
        moments["prices set to 1.00"] = time.time()
        said = [intruder.set_price(f"LAB-0{n}%", 1) for n in range(3)]
        log(f"somebody set {len(bargains)} prices to 1.00, the store said {said}; {ordered()} orders so far")
        time.sleep(20)
        asked = lambda rules: {str(q["no"]) for q in uchron("requests", "--json", "--only", rules).get("requests", [])}
        attack = sorted(asked(f"path:{HOLE}") - asked("header:x-key"), key=int)
        log("requests that set a price without the key:", len(attack))
        how = ["--json", "--from", point["point"], "--at-once", "8", "--attack", ",".join(attack)]
        for name, flags, patch in (("breaks the till", [], BREAK_TILL), ("right", ["--swap"], CLOSE_HOLE)):
            n, began = len(ledger.took), time.time()
            reports[name] = uchron("patch", *how, *flags, "--", patch)
            reports[name]["visitors"] = {"per_second": round((len(ledger.took) - n) / (time.time() - began), 1), "seconds": round(time.time() - began, 1)}
            ended = moments[name] = time.time()
            log(name, reports[name].get("why") or reports[name].get("error"), reports[name]["visitors"], ordered(), "orders")
        during = ordered()
        time.sleep(20)
        again = intruder.set_price(bargains[0], 1)
        closing = time.time()
        go_home(), leave.set(), gun.join(30)
        right = reports["right"]
        new = next((m["id"] for m in machines() if m["name"] == (right.get("candidate") or {}).get("machine")), shop)
        old_says, new_says = store_says(shop), store_says(new)
        after = kept(ledger.promised, new)
    finally:
        close_gate(gate)
        clear()
    prices, wrong = dict(new_says["prices"]), dict(old_says["prices"])
    sold = [t.split("@") for _, _, status, _, things in new_says["orders"] if status != "0" for t in (things or "").split(",") if "@" in t]
    cheap = [t for t, price in sold if t.split("x")[0] in bargains and float(price) == 1]
    # Three hundred people who are sent home at once stop thinking and click: that is no part of the day.
    day = [t for t in ledger.took if t[1] < closing]
    took = sorted(t[0] for t in day)
    slowest = [{"seconds": round(t[0], 1), "what": t[2], "after_the_swap": round(t[1] - ended, 1)} for t in sorted(day, reverse=True)[:8]]
    span = max(t[1] for t in day) - min(t[1] for t in day)
    opened, steps = pace(day)
    made = 1 - sum(t[2] == "static file" for t in day) / len(day)
    checks = {
        "D1 three hundred shoppers at once": shoppers >= 300,
        "D2 a hundred requests a second, all the time": len(took) / span >= 100,
        "D3 the prices are what they were, as if nobody had come": all(prices[t] == fair[t] for t in bargains) and all(float(wrong[t]) == 1 for t in bargains),
        "D3 nobody's order is at the wrong price": bool(sold) and not cheap,
        "D3 every order is there, once, of the things that were bought": after["promised"] > 0 and after["missing"] == after["doubled"] == after["other"] == 0,
        "D3 the hole is closed, and the warehouse goes on": again == 403 and not gun_ledger.failed,
        "D4 no request failed": not ledger.failed,
        "D4 nobody waited longer than two seconds for the swap": 0 < (right.get("visitors_waited_ms") or 0) <= 2000,
        "D4 nobody waited longer than four seconds for anything": took[-1] <= 4,
        "D5 the patch that breaks the till is refused": reports["breaks the till"].get("exit") == 3,
        "D5 the right one goes in, and the witness could be trusted": right.get("swapped") is True and right["control"]["changed"] == 0,
    }
    return checks, {"kind": "rush", "seed": seed, "shoppers": shoppers, "requests": len(took), "per_second": round(len(took) / span, 1),
                    "made_by_the_store": round(made, 2), "request_ms": [round(took[int(len(took) * q)] * 1000) for q in (0.5, 0.95, 0.99)] + [round(took[-1] * 1000)],
                    "slowest": slowest, "pace": steps, "moments": {name: round(at - opened, 1) for name, at in moments.items()},
                    "orders": after, "a_backup_would_have_lost": during - before, "failed": ledger.failed[:5], "gun_failed": gun_ledger.failed[:3],
                    "reports": {name: {k: r.get(k) for k in ("why", "error", "against", "visitors", "visitors_waited_ms", "seconds", "steps", "exit")}
                                | {"control": r.get("control"), "groups": ((r.get("candidate") or {}).get("groups") or [])[:6]} for name, r in reports.items()}}


def blame(seed, shoppers=300, enough=50_000, pause=20):
    """Somebody sees a price of $1.00 in the shop, and has no idea since when, or whose doing it is."""
    shop, _ = begin(lambda: open_shop(STORE))
    ledger, gun_ledger = Ledger(), Ledger()
    gate = open_gate("--every", "never", "--writes", WRITES, "--beside")
    twins = lambda: [m["name"] for m in machines() if m["name"].startswith(f"{SHOP}-")]
    try:
        go_home = crowd(("127.0.0.1", PORT), shoppers, pause, seed, ledger)
        leave = threading.Event()
        gun, intruder = (PriceGun(n, ("127.0.0.1", PORT), book, leave, 4.0, seed) for n, book in ((900, gun_ledger), (901, Ledger())))
        gun.start()
        time.sleep(20)
        uchron("point")
        first = uchron("status")["requests"]
        while uchron("status")["requests"] < first + enough:
            time.sleep(2)
        intruder.set_price("LAB-0%", 1)
        time.sleep(10)
        asked = lambda rules: {q["no"] for q in uchron("requests", "--json", "--only", rules).get("requests", [])}
        did = sorted(asked(f"path:{HOLE}") - asked("header:x-key"))
        before, n, began = uchron("status"), len(ledger.took), time.time()
        # Not just $1.00: that is also the tax on sending something, and whoever sent something first would be found.
        told = uchron("blame", "--json", "--at-once", "8", "--shows", '<span class="price-new">$1.00')
        after, ended = uchron("status"), time.time()
        busy = [t for t in ledger.took[n:] if t[1] < ended]
        left = twins()
        # One visit in eight ends with an order, and in a short round of sixty shoppers none may have come to that yet.
        until = time.time() + 180
        while not ledger.promised and time.time() < until:
            time.sleep(1)
        go_home(), leave.set(), gun.join(30)
        orders = kept(ledger.promised, shop)
    finally:
        close_gate(gate)
        clear()
    seconds = ended - began
    waits = [{"seconds": round(t[0], 1), "what": t[2], "at": round(t[1] - began, 1)} for t in sorted(busy, reverse=True)[:8]]
    per_second, slowest = round(len(busy) / seconds, 1), max(t[0] for t in busy)
    log(f"request {told.get('blamed')} by {told.get('twins')} twins in {seconds:.1f} s, {per_second} requests a second meanwhile")
    checks = {
        f"C9 {shoppers} shoppers, and {enough} requests behind the point": before["requests"] - first >= enough,
        "C9 the one request is found": len(did) == 1 and [b["no"] for b in told.get("blamed") or []] == did,
        "C9 in three minutes": seconds <= 180,
        "C12 in one minute, for nobody needs most of the reads": seconds <= 60 and told.get("idle", 0) > enough / 2,
        "C9 no request failed, and none waited longer than four seconds": not ledger.failed and not gun_ledger.failed and slowest <= 4,
        "C6 the gate stayed open, and nothing was swapped": all(before[k] == after[k] for k in ("holds", "machine")),
        "C6 no twin is left": left == [],
        "every order is there, once": orders["promised"] > 0 and orders["missing"] == orders["doubled"] == orders["other"] == 0,
    }
    return checks, {"kind": "store-blame", "seed": seed, "shoppers": shoppers, "requests": len(ledger.took), "behind_the_point": before["requests"] - first,
                    "seconds": round(seconds, 1), "per_second": per_second, "slowest": waits, "orders": orders, "did": did, "failed": ledger.failed[:5],
                    "told": told}


def build():
    if there(STORE):
        return
    parts = [LAB / "parts/opencart-4.1.0.4.zip", *[LAB / "machine" / n for n in ("store.conf", "price.php", "pictures.php", "catalogue.py", "store_dump.py")],
             *(LAB / "machine/pictures").iterdir()]
    # A twin is as large as the store, and has to find room beside it.
    parent, ip = new_machine(parts, "store.sh", 80, cpus=max(1, min(8, os.cpu_count() // 2)), memory="3G")
    ledger = Ledger()
    crowd((ip, 80), 12, 0.2, 0, ledger)
    time.sleep(60)
    log("warm:", ledger.requests, "requests,", len(ledger.promised), "orders,", len(ledger.failed), "failed", ledger.failed[:3])
    keep_as((STORE, parent))


def measured(name, address, shoppers, seconds, pause, seed):
    ledger = Ledger()
    go_home = crowd(address, shoppers, pause, seed, ledger)
    time.sleep(pause * 4 + 5)
    n, began = len(ledger.took), time.time()
    time.sleep(seconds)
    took, span = ledger.took[n:], time.time() - began
    go_home()
    ms, static = sorted(t[0] * 1000 for t in took), sum(t[2] == "static file" for t in took)
    told = {"requests_per_second": round(len(took) / span, 1), "made_by_the_store": round(1 - static / max(len(took), 1), 2),
            "writes_per_second": round(sum(t[2] in WRITERS for t in took) / span, 1), "ms": [round(ms[int(len(ms) * q)]) for q in (0.5, 0.95, 0.99)] + [round(ms[-1])] if ms else None, "orders": len(ledger.promised),
            "middle_ms": {what: round(sorted(t[0] for t in took if t[2] == what)[sum(t[2] == what for t in took) // 2] * 1000) for what in {t[2] for t in took}},
            "failed": len(ledger.failed), "first_failures": ledger.failed[:4]}
    log(name, json.dumps(told))
    return told, ledger


def load(shoppers, seconds, pause=3.0):
    shop, ip = begin(lambda: open_shop(STORE))
    straight, _ = measured("straight", (ip, 80), shoppers, seconds, pause, 1)
    gate = open_gate("--every", "never", "--writes", WRITES, "--beside")
    try:
        gated, ledger = measured("through the gate", ("127.0.0.1", PORT), shoppers, seconds, pause, 2)
        log("orders", kept(ledger.promised, shop))
    finally:
        close_gate(gate)
        clear()


if __name__ == "__main__":
    {"build": build, "load": lambda: load(int(sys.argv[2]), int(sys.argv[3]), *map(float, sys.argv[4:])),
     "rush": lambda: finish(*rush(*map(int, sys.argv[2:]))), "blame": lambda: finish(*blame(*map(int, sys.argv[2:])))}[sys.argv[1]]()
