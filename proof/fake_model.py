#!/usr/bin/env python3
"""Serve local model replies so the agents can run turns without logging in.

usage: fake_model.py PORT LOG [TOOL_NAME TOOL_ARGS_JSON]

Serves /v1/responses and /v1/messages as server-sent event streams. With a tool name, the
first request is answered with one function call and later requests with a short
text reply. Every request body is appended to LOG, one JSON object per line.
"""

import json
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer

port, log = int(sys.argv[1]), sys.argv[2]
tool = sys.argv[3] if len(sys.argv) > 3 else None
tool_args = sys.argv[4] if len(sys.argv) > 4 else "{}"
state = {"calls": 0}


def sse(events):
    return "".join(
        f"event: {e['type']}\ndata: {json.dumps(e)}\n\n" for e in events
    ).encode()


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("content-length", 0)))
        with open(log, "a") as f:
            f.write(body.decode("utf-8", "replace").replace("\n", " ") + "\n")
        state["calls"] += 1
        rid = f"resp_{state['calls']}"
        if self.path.split("?", 1)[0] == "/v1/messages":
            self.send_events(claude_events(rid, json.loads(body)))
            return
        if tool and state["calls"] == 1:
            item = {
                "type": "function_call",
                "id": "fc_1",
                "call_id": "call_1",
                "name": tool,
                "arguments": tool_args,
            }
        else:
            item = {
                "type": "message",
                "role": "assistant",
                "id": f"msg_{state['calls']}",
                "content": [{"type": "output_text", "text": "done"}],
            }
        usage = {
            "input_tokens": 1,
            "input_tokens_details": None,
            "output_tokens": 1,
            "output_tokens_details": None,
            "total_tokens": 2,
        }
        self.send_events(
            [
                {"type": "response.created", "response": {"id": rid}},
                {"type": "response.output_item.done", "item": item},
                {"type": "response.completed", "response": {"id": rid, "usage": usage}},
            ]
        )

    def send_events(self, events):
        data = sse(events)
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def claude_events(rid, request):
    message = {
        "id": rid,
        "type": "message",
        "role": "assistant",
        "content": [],
        "model": request.get("model", "fake-model"),
        "stop_reason": None,
        "stop_sequence": None,
        "usage": {"input_tokens": 1, "output_tokens": 0},
    }
    tool_name = tool if state["calls"] == 1 else None
    if tool_name and tool_name.startswith("mcp:"):
        selector = tool_name.removeprefix("mcp:")
        tool_name = next(
            (
                t["name"]
                for t in request.get("tools", [])
                if selector in t["name"] and t["name"].endswith("__check_powers")
            ),
            None,
        )
    if tool_name:
        block = {
            "type": "tool_use",
            "id": "toolu_fixture",
            "name": tool_name,
            "input": {},
        }
        delta = {"type": "input_json_delta", "partial_json": tool_args}
        stop = "tool_use"
    else:
        block = {"type": "text", "text": ""}
        delta = {"type": "text_delta", "text": "done"}
        stop = "end_turn"
    return [
        {"type": "message_start", "message": message},
        {"type": "content_block_start", "index": 0, "content_block": block},
        {"type": "content_block_delta", "index": 0, "delta": delta},
        {"type": "content_block_stop", "index": 0},
        {
            "type": "message_delta",
            "delta": {"stop_reason": stop},
            "usage": {"output_tokens": 1},
        },
        {"type": "message_stop"},
    ]


HTTPServer(("127.0.0.1", port), Handler).serve_forever()
