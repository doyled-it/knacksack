#!/usr/bin/env python3
"""Read `claude -p --output-format stream-json --verbose --include-hook-events`
on stdin and print what the session loaded from the proof plugin.

usage: claude_probe.py [PLUGIN]    (default: proofkit)
"""
import json
import sys

plugin = sys.argv[1] if len(sys.argv) > 1 else "proofkit"
init = None
hooks = []
for line in sys.stdin:
    line = line.strip()
    if not line.startswith("{"):
        continue
    try:
        msg = json.loads(line)
    except ValueError:
        continue
    if msg.get("subtype") == "init":
        init = msg
    elif msg.get("subtype") == "hook_response":
        hooks.append("%s -> %s (exit %s)" % (msg.get("hook_event"), msg.get("outcome"), msg.get("exit_code")))
    elif msg.get("type") == "result":
        print("session result: terminal_reason=%s" % msg.get("terminal_reason"))
if init is None:
    print("NO INIT EVENT: the session did not start")
    sys.exit(1)
mine = lambda items: [i for i in items if plugin in i]
print("plugins:", [(p["source"], p.get("version")) for p in init.get("plugins", []) if p["name"] == plugin])
print("skills:", mine(init.get("skills", [])))
print("commands:", mine(init.get("slash_commands", [])))
print("agents:", mine(init.get("agents", [])))
print("mcp servers:", [(m["name"], m["status"]) for m in init.get("mcp_servers", []) if plugin in m["name"]])
print("mcp tools:", mine(init.get("tools", [])))
print("hook events:", hooks or "none")
