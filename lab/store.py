#!/usr/bin/env python3
"""A real online store on a busy day: OpenCart, unchanged, with a database server of its own, and hundreds of shoppers who
look around, fill a cart and pay, all at once.

    store.py build                    the store every round starts from, kept as a virtax point
    store.py load SHOPPERS SECONDS    how much of that the store takes, straight and through the gate"""
import json
import re
import sys
import threading
import time
import uuid
from urllib.parse import urlsplit

from box import LAB, arch, clear, inside, keep_as, log, new_machine, open_shop, there
from round import PORT, begin, close_gate, open_gate
from visitors import Ledger, Visitor

STORE, SCANNER = "uchron-lab-store", "/old/price.php"
CATEGORIES = range(1000, 1024)
# The store takes an order while a page is only asked for. Requests that write have to be alone, so the gate is told.
WRITES = ",".join(f"path:/index.php?route={r}" for r in ("checkout/confirm.confirm", "extension/opencart/payment/cod.confirm"))
NAMES = ["Ada", "Bo", "Cleo", "Dario", "Edda", "Finn", "Greta", "Hugo", "Ines", "Jonas", "Kira", "Lev", "Mina", "Nils"]
TOWNS = ["Aberdeen", "Bath", "Cardiff", "Derby", "Exeter", "Leeds", "Oxford", "York"]


def route(where, **what):
    return "/index.php?" + "&".join([f"route={where}", "language=en-gb", *[f"{k}={v}" for k, v in what.items()]])


class Shopper(Visitor):
    """A seat in the store: one person after another sits down, looks around, and some of them buy. `pause` is about how
    long they look at a page."""

    def ask(self, what, method, target, body=None, headers=None, expect=200):
        return super().ask(what, method, target, body, {"Host": "store.lab"} | (headers or {}), expect)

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
        while not self.stop.is_set():
            self.visit()

    def visit(self):
        self.cookies, self.cache, self.seen, cart = {}, {}, set(), {}
        self.open("front page", "/")
        for _ in range(self.random.randint(3, 9)):
            self.think()
            category = self.random.choice(CATEGORIES)
            shelf = self.open("category", route("product/category", path=category, page=self.random.randint(1, 4)))
            things = re.findall(rb"product_id=(1\d{4})", shelf)
            if self.stop.is_set() or not things:
                return
            self.think()
            thing = int(self.random.choice(things))
            page = self.open("product", route("product/product", product_id=thing))
            if self.random.random() < 0.4:
                self.think(0.5)
                if "success" in self.say("add to cart", route("checkout/cart.add"), product_id=thing, quantity=1):
                    told = re.search(rb'<span class="price-new">\D*([\d,.]+)', page)
                    cart[f"LAB-{thing - 10000:04d}"] = told[1].decode() if told else None
                    self.ask("cart", "GET", route("common/cart.info"))
            if self.stop.is_set():
                return
        if cart and self.random.random() < 0.7:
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


def build():
    if there(STORE):
        return
    parts = [LAB / "parts/opencart-4.1.0.4.zip", *[LAB / "machine" / n for n in ("store.conf", "price.php", "catalogue.py", "store_dump.py")]]
    parent, ip = new_machine(parts, "store.sh", 80, cpus=8, memory="3G")
    ledger = Ledger()
    crowd((ip, 80), 12, 0.2, 0, ledger)
    time.sleep(60)
    log("warm:", ledger.requests, "requests,", len(ledger.promised), "orders,", len(ledger.failed), "failed", ledger.failed[:3])
    keep_as(STORE, parent)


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
            "ms": [round(ms[int(len(ms) * q)]) for q in (0.5, 0.95, 0.99)] + [round(ms[-1])] if ms else None, "orders": len(ledger.promised),
            "failed": len(ledger.failed), "first_failures": ledger.failed[:4]}
    log(name, json.dumps(told))
    return told, ledger


def load(shoppers, seconds, pause=3.0):
    shop, ip = begin(lambda: open_shop(STORE))
    straight, _ = measured("straight", (ip, 80), shoppers, seconds, pause, 1)
    gate = open_gate("--every", "never", "--writes", WRITES)
    try:
        gated, ledger = measured("through the gate", ("127.0.0.1", PORT), shoppers, seconds, pause, 2)
        log("orders", kept(ledger.promised, shop))
    finally:
        close_gate(gate)
        clear()


if __name__ == "__main__":
    {"build": build, "load": lambda: load(int(sys.argv[2]), int(sys.argv[3]), *map(float, sys.argv[4:]))}[sys.argv[1]]()
