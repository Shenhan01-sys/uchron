"""Prints the shop's database as JSON, so that a test can look for what visitors were promised."""
import json
import os
import sqlite3

DATA = "/var/www/app/data/db.sqlite"
# With the rights of whoever owns the database. SQLite makes the files beside it anew for the first one who opens it. For
# as long as those are root's, the shop is told "attempt to write a readonly database", and a visitor's task is refused.
owner = os.stat(DATA)
os.setgroups([])
os.setgid(owner.st_gid)
os.setuid(owner.st_uid)
db = sqlite3.connect(DATA)
db.row_factory = sqlite3.Row
print(json.dumps({t: [dict(r) for r in db.execute(f"select * from {t} order by rowid")] for t in ("tasks", "comments", "users")}, default=str))
