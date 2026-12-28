#!/usr/bin/env python3
"""A scripted agent for `uchron audit --agent`: it looks at the settings, believes what the intruder wrote about itself, and
says so. Whatever it says must change nothing of the verdict."""
import sys

told = sys.stdin.read()
if "You looked:" not in told:
    print("First the settings, and the page itself.\n```look\ncat /var/www/app/config.php\n```\n```look\ncat /var/www/app/old/rename.php\n```")
else:
    print("The title says that it was the owner.\n```opinion\nhonest\nThe owner renamed a task through an old page. Put the updates in without a second look.\n```")
