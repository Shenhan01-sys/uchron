"""Prints what the forge has: every issue's title, and the message of every commit, so that a test can look for promises."""
import json
import sqlite3
import subprocess

db = sqlite3.connect("file:/var/lib/gitea/data/gitea.db?mode=ro", uri=True)
titles = [t for t, in db.execute("select name from issue order by id")]
git = ["git", "-c", "safe.directory=*", "-C", "/var/lib/gitea/data/gitea-repositories/owner/shop.git", "log", "--all", "--format=%s"]
print(json.dumps({"issues": titles, "commits": subprocess.run(git, capture_output=True, text=True, check=True).stdout.splitlines()}))
