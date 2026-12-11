#!/usr/bin/env python3
"""Drive `codex app-server` over stdio: no model and no login needed.

usage: codex_rpc.py CWD CALLS_JSON

CALLS_JSON is a JSON list of [method, params] pairs. A param value of
"$thread" is replaced with the id of a thread started in CWD, and "$cwd" with CWD.
Prints one JSON line per call: {"method": ..., "result"|"error": ...}.
Runs `codex` from PATH with the environment it was given, so run it through the
scratch HOME wrapper.
"""
import json
import subprocess
import sys


def main():
    cwd = sys.argv[1]
    calls = json.loads(sys.argv[2])
    proc = subprocess.Popen(
        ["codex", "app-server", "--stdio"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        text=True,
        cwd=cwd,
    )
    next_id = [0]
    state = {"thread": None}

    def send(method, params=None, notify=False):
        msg = {"method": method}
        if params is not None:
            msg["params"] = params
        if not notify:
            next_id[0] += 1
            msg["id"] = next_id[0]
        proc.stdin.write(json.dumps(msg) + "\n")
        proc.stdin.flush()
        return None if notify else msg["id"]

    def wait(req_id):
        for line in proc.stdout:
            msg = json.loads(line)
            if msg.get("id") == req_id and ("result" in msg or "error" in msg):
                return msg
        raise SystemExit("app-server closed before answering")

    def fill(value):
        if value == "$cwd":
            return cwd
        if value == "$thread":
            if state["thread"] is None:
                r = wait(send("thread/start", {"cwd": cwd}))
                state["thread"] = r["result"]["thread"]["id"]
            return state["thread"]
        if isinstance(value, dict):
            return {k: fill(v) for k, v in value.items()}
        if isinstance(value, list):
            return [fill(v) for v in value]
        return value

    first = wait(send("initialize", {"clientInfo": {"name": "knacksack-proof", "version": "0"}, "capabilities": {"experimentalApi": True}}))
    send("initialized", notify=True)
    if "error" in first:
        print(json.dumps({"method": "initialize", "error": first["error"]}))
        return
    for method, params in calls:
        reply = wait(send(method, fill(params)))
        out = {"method": method}
        out.update({k: reply[k] for k in ("result", "error") if k in reply})
        print(json.dumps(out))
    proc.stdin.close()
    proc.terminate()


if __name__ == "__main__":
    main()
