"""Visitors of the lab's shop: they log in, open boards, and create and edit tasks through the gate, all at once. What
the server promised them, a task it said it had saved, is written down, so that a test can look for it afterwards."""
import base64
import gzip
import http.client
import json
import random
import re
import threading
import time
import uuid
from urllib.parse import urlencode

JOBS = ["Pack order", "Send back order", "Call about order", "Print the label for order", "Refund order"]
API_KEY = "Basic " + base64.b64encode(b"jsonrpc:lab-only-key").decode()


class Ledger:
    """What the visitors were promised, what failed, and how long each request took."""

    def __init__(self):
        self.lock, self.promised, self.failed, self.took, self.requests = threading.Lock(), {}, [], [], 0

    def note(self, what, status, good, began):
        with self.lock:
            self.requests += 1
            self.took.append((time.time() - began, began, what))
            if not good:
                self.failed.append((what, status))


class Visitor(threading.Thread):
    def __init__(self, no, address, ledger, stop, pause=3.0, seed=0):
        super().__init__(daemon=True)
        self.no, self.address, self.ledger, self.stop, self.pause, self.cookies, self.cache = no, address, ledger, stop, pause, {}, {}
        self.random = random.Random(no * 7919 + seed * 104729)

    def ask(self, what, method, target, body=None, headers=None, expect=200):
        # As a browser does: any compression, and what it has already is only asked for when it changed.
        known = self.cache.get(target, {}) if method == "GET" else {}
        headers, began, data = {"Accept-Encoding": "gzip, deflate, br, zstd"} | known | dict(headers or {}), time.time(), body
        if self.cookies:
            headers["Cookie"] = "; ".join(f"{k}={v}" for k, v in self.cookies.items())
        if isinstance(body, dict):
            data, headers["Content-Type"] = urlencode(body).encode(), "application/x-www-form-urlencoded"
        try:
            server = http.client.HTTPConnection(*self.address, timeout=120)
            server.request(method, target, data, headers)
            answer = server.getresponse()
            text = answer.read()
            if answer.getheader("Content-Encoding") == "gzip":
                text = gzip.decompress(text)
            server.close()
        except (OSError, http.client.HTTPException) as e:
            self.ledger.note(what, repr(e), False, began)
            return 0, b""
        for k, v in answer.getheaders():
            if k.lower() == "set-cookie":
                name, _, value = v.split(";")[0].partition("=")
                self.cookies[name] = value
        if method == "GET" and answer.status == 200:
            told = {"If-None-Match": answer.getheader("ETag"), "If-Modified-Since": answer.getheader("Last-Modified")}
            self.cache[target] = {k: v for k, v in told.items() if v}
        self.ledger.note(what, answer.status, answer.status == expect or (known and answer.status == 304), began)
        return answer.status, text

    def log_in(self):
        self.cookies = {}
        _, page = self.ask("login page", "GET", "/?controller=AuthController&action=login")
        form = {"csrf_token": token(page), "username": f"person{self.no}", "password": "lab-only"}
        self.ask("log in", "POST", "/?controller=AuthController&action=check", form, expect=302)

    def api(self, method, **params):
        call = json.dumps({"jsonrpc": "2.0", "method": method, "id": 1, "params": params}).encode()
        headers = {"Authorization": API_KEY, "Content-Type": "application/json"}
        _, text = self.ask("api " + method, "POST", "/jsonrpc.php", call, headers)
        try:
            answer = json.loads(text)
        except ValueError:
            return None
        if "error" in answer:  # it says so with a 200
            with self.ledger.lock:
                self.ledger.failed.append((f"api {method} at {time.time():.3f}", str(answer["error"])[:200]))
        return answer.get("result")

    def board(self, project):
        self.ask("board", "GET", f"/?controller=BoardViewController&action=show&project_id={project}")

    def style(self, sheet=None):
        sheet = sheet or self.random.choice(["vendor", "light", "print"])
        self.ask("static file", "GET", f"/css/v-a1b2c3/{sheet}.min.css")

    def fill_in_form(self, project, title):
        """Opens the form for a new task and sends it, the way a person does."""
        _, page = self.ask("form", "GET", f"/?controller=TaskCreationController&action=show&project_id={project}")
        form = {"csrf_token": token(page), "title": title, "color_id": "blue",
                "column_id": 1 + 4 * (project - 1), "swimlane_id": project}
        target = f"/?controller=TaskCreationController&action=save&project_id={project}"
        return self.ask("save form", "POST", target, form, expect=302)[0] == 302

    def run(self):
        self.log_in()
        mine, project = [], 1 + self.no % 2
        while not self.stop.is_set():
            time.sleep(self.pause * self.random.uniform(0.5, 1.5))
            what, title = self.random.random(), f"{self.random.choice(JOBS)} {uuid.uuid4().hex[:10]}"
            if what < 0.30:
                self.board(project)
                self.style()
            elif what < 0.45:
                self.style()
            elif what < 0.65:
                if self.fill_in_form(project, title):
                    self.ledger.promised[title] = "form"
            elif what < 0.85:
                task = self.api("createTask", title=title, project_id=project)
                if task:
                    self.ledger.promised[title] = task
                    mine.append(task)
            elif what < 0.95:
                # Everybody edits this one task, so the order of the edits matters.
                self.api("updateTask", id=1, description=f"by person{self.no} {title}")
            elif mine:
                self.api("createComment", task_id=self.random.choice(mine), user_id=1, content=title)


def token(page):
    found = re.search(rb'name="csrf_token" value="([^"]+)"', page)
    return found[1].decode() if found else ""


def warm_up(visitor, times=2):
    """Opens every kind of page, so that the application is loaded like that of a server that has run for a while."""
    for n in range(times):
        visitor.log_in()
        task = visitor.api("createTask", title=f"Water the plants on floor {n + 1}", project_id=1)
        visitor.api("updateTask", id=task, description="as every week")
        visitor.api("createComment", task_id=task, user_id=1, content="done")
        for project in (1, 2):
            visitor.board(project)
            visitor.fill_in_form(project, f"Check the lights in hall {n + 1}")
        for sheet in ("vendor", "light", "print"):
            visitor.style(sheet)
    if visitor.ledger.failed:
        raise RuntimeError(f"warming up failed: {visitor.ledger.failed[:3]}")
