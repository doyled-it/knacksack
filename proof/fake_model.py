#!/usr/bin/env python3
"""A tiny stand-in for a model API, so Codex can run a turn with no login.

usage: fake_model.py PORT LOG [TOOL_NAME TOOL_ARGS_JSON]

Serves POST /v1/responses as a server-sent event stream. With a tool name, the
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
    return "".join("event: %s\ndata: %s\n\n" % (e["type"], json.dumps(e)) for e in events).encode()


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("content-length", 0)))
        with open(log, "a") as f:
            f.write(body.decode("utf-8", "replace").replace("\n", " ") + "\n")
        state["calls"] += 1
        rid = "resp_%d" % state["calls"]
        if tool and state["calls"] == 1:
            item = {"type": "function_call", "id": "fc_1", "call_id": "call_1", "name": tool, "arguments": tool_args}
        else:
            item = {"type": "message", "role": "assistant", "id": "msg_%d" % state["calls"],
                    "content": [{"type": "output_text", "text": "done"}]}
        usage = {"input_tokens": 1, "input_tokens_details": None, "output_tokens": 1,
                 "output_tokens_details": None, "total_tokens": 2}
        data = sse([
            {"type": "response.created", "response": {"id": rid}},
            {"type": "response.output_item.done", "item": item},
            {"type": "response.completed", "response": {"id": rid, "usage": usage}},
        ])
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


HTTPServer(("127.0.0.1", port), Handler).serve_forever()
