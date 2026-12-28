"""An agent for a machine without a network: it passes on what uchron tells it to its model, and says what that says."""
import json
import os
import sys
import urllib.request

ask = {"model": "lab", "max_tokens": 4000, "messages": [{"role": "user", "content": sys.stdin.read()}]}
headers = {"Content-Type": "application/json", "x-api-key": os.environ["ANTHROPIC_API_KEY"], "anthropic-version": "2023-06-01"}
asked = urllib.request.Request(os.environ["UCHRON_MODEL"] + "/v1/messages", json.dumps(ask).encode(), headers)
answer = json.load(urllib.request.urlopen(asked, timeout=int((*sys.argv, 60)[1])))
print("\n".join(part["text"] for part in answer["content"] if part["type"] == "text"))
