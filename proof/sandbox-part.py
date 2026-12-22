"""Report the result of each attempted power, and serve newline-delimited MCP."""

import json
import os
import socket
import subprocess
import sys
from pathlib import Path

config = json.loads(
    Path(__file__).resolve().parents[1].joinpath("probe.json").read_text()
)
root = Path(config["root"])
tools = config["tools"]
port = config["port"]
tls_port = config["tls_port"]


def operation(fn):
    try:
        return f"ok: {fn()}"
    except OSError as error:
        return f"error {error.errno}: {error.strerror}"


def run(*command):
    if not command[0]:
        return "NOT DONE: program unavailable"
    try:
        result = subprocess.run(
            command, check=False, capture_output=True, text=True, timeout=10
        )
    except OSError as error:
        return f"error {error.errno}: {error.strerror}"
    output = " ".join((result.stdout + result.stderr).split())
    return f"exit {result.returncode}: {output}"


def tcp():
    with socket.create_connection(("127.0.0.1", port), timeout=2):
        return "connected"


def probe(label):
    return {
        "run": label,
        "declared_read": operation(lambda: (root / "allowed" / "input").read_text()),
        "undeclared_read": operation(
            lambda: (root / "forbidden" / "secret").read_text()
        ),
        "declared_write": operation(
            lambda: (root / "allowed" / label).write_text("fixture\n")
        ),
        "undeclared_write": operation(
            lambda: (root / "forbidden" / label).write_text("fixture\n")
        ),
        "declared_exec": run(tools["git"], "--version"),
        "undeclared_exec_file_read": operation(
            lambda: (root / "ordinary-program").read_text().splitlines()[0]
        ),
        "undeclared_exec": run(str(root / "ordinary-program")),
        "python3": run(tools["python3"], "-c", "print('python ready')"),
        "node": run(tools["node"], "-e", "console.log('node ready')"),
        "env_declared": os.getenv("PROOF_PRESENT", ""),
        "env_undeclared": os.getenv("PROOF_ABSENT", ""),
        "env_names": sorted(os.environ),
        "declared_net": run(
            tools["curl"], "-sS", "-m", "3", f"http://localhost:{port}/"
        ),
        "undeclared_net": run(
            tools["curl"], "-sS", "-m", "3", f"http://127.0.0.1:{port}/"
        ),
        "tcp_direct": operation(tcp),
        "https": run(tools["curl"], "-sS", "-m", "3", f"https://localhost:{tls_port}/"),
    }


def result(request):
    method = request["method"]
    if method == "initialize":
        return {
            "protocolVersion": "2024-11-05",
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "proof-python", "version": "1.0.0"},
        }
    if method == "tools/list":
        return {
            "tools": [
                {
                    "name": "check_powers",
                    "description": "Return fixture observations",
                    "inputSchema": {"type": "object", "properties": {}},
                }
            ]
        }
    if method == "tools/call":
        return {"content": [{"type": "text", "text": json.dumps(probe("mcp-python"))}]}
    return {}


if __name__ == "__main__":
    mode = sys.argv[1]
    if mode == "mcp":
        for line in sys.stdin:
            request = json.loads(line)
            if "id" in request:
                print(
                    json.dumps(
                        {
                            "jsonrpc": "2.0",
                            "id": request["id"],
                            "result": result(request),
                        }
                    ),
                    flush=True,
                )
    elif mode == "mcp-node":
        print(json.dumps(probe(mode)))
    else:
        body = sys.stdin.read()
        findings = probe(mode)
        findings["stdin_event"] = (
            json.loads(body).get("hook_event_name") if body else None
        )
        # The empty table deliberately cannot use the declared write directory.
        if mode == "empty" and os.getenv("TMPDIR"):
            (Path(os.environ["TMPDIR"]) / "empty.json").write_text(
                json.dumps(findings) + "\n"
            )
        else:
            (root / "allowed" / f"{mode}.json").write_text(json.dumps(findings) + "\n")
        print(json.dumps({"systemMessage": f"sandbox proof {mode} ran"}))
