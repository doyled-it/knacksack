#!/usr/bin/env python3
"""Minimal stdio MCP server with one tool, `ping`, for the proof."""
import json
import sys

VERSION = "@VERSION@"


def reply(msg_id, result):
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": msg_id, "result": result}) + "\n")
    sys.stdout.flush()


for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    method = msg.get("method")
    if method == "initialize":
        reply(msg["id"], {
            "protocolVersion": msg["params"].get("protocolVersion", "2024-11-05"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "proof-mcp", "version": VERSION},
        })
    elif method == "tools/list":
        reply(msg["id"], {"tools": [{
            "name": "ping",
            "description": "Returns PONG with the fixture version",
            "inputSchema": {"type": "object", "properties": {}},
        }]})
    elif method == "tools/call":
        reply(msg["id"], {"content": [{"type": "text", "text": "PONG-" + VERSION}]})
    elif "id" in msg:
        reply(msg["id"], {})
