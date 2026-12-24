"""Prints the shop's database as JSON, so that a test can look for what visitors were promised."""
import json
import sqlite3

db = sqlite3.connect("/var/www/app/data/db.sqlite")
db.row_factory = sqlite3.Row
print(json.dumps({t: [dict(r) for r in db.execute(f"select * from {t} order by rowid")] for t in ("tasks", "comments", "users")}, default=str))
