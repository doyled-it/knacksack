"""Prepare disposable sandbox proof cases and launch the loopback fixture listener."""

import base64
import json
import shutil
import ssl
import subprocess
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

PROOF = Path(__file__).resolve().parent


def table(ports=(), empty=False):
    return {
        "fs": {
            "read": []
            if empty
            else ["~/fixture/allowed/input", "~/fixture/ordinary-program"],
            "write": [] if empty else ["~/fixture/allowed"],
        },
        "net": [] if empty else sorted(f"localhost:{port}" for port in ports),
        "env": [] if empty else ["PROOF_PRESENT"],
        "exec": []
        if empty
        else sorted(
            {
                p
                for name in ("python3", "node", "git", "curl")
                if (p := shutil.which(name))
            }
        ),
    }


def prepare(root, port, tls_port):
    market = root / "market"
    shutil.copytree(PROOF / "fixture" / "marketplace", market)
    plugin = market / "plugins" / "proofkit"
    for path in plugin.glob(".*-plugin/plugin.json"):
        path.write_text(path.read_text().replace("@VERSION@", "1.0.0"))
    (root / "allowed").mkdir()
    (root / "forbidden").mkdir()
    (root / "allowed" / "input").write_text("declared marker")
    (root / "forbidden" / "secret").write_text("scratch marker")
    forbidden_program = root / "ordinary-program"
    forbidden_program.write_text("#!/bin/sh\nprintf 'undeclared program ran\\n'\n")
    forbidden_program.chmod(0o755)
    tools = {name: shutil.which(name) for name in ("python3", "node", "curl", "git")}
    (plugin / "probe.json").write_text(
        json.dumps(
            {
                "root": str(root),
                "port": port,
                "tls_port": tls_port,
                "tools": tools,
            }
        )
    )
    for file in ("sandbox-part.py", "sandbox-node.cjs"):
        shutil.copyfile(PROOF / file, plugin / "bin" / file)
    hooks = {}
    for event, modes in (
        ("SessionStart", ("session", "empty", "undeclared")),
        ("PreToolUse", ("pretool",)),
    ):
        hooks[event] = [
            {
                "hooks": [
                    {
                        "type": "command",
                        "command": f'{tools["python3"]} "${{CLAUDE_PLUGIN_ROOT}}/bin/sandbox-part.py" {mode}',
                    }
                    for mode in modes
                ]
            }
        ]
    (plugin / "hooks" / "hooks.json").write_text(json.dumps({"hooks": hooks}))
    servers = {
        "proof-python": {
            "command": tools["python3"],
            "args": ["bin/sandbox-part.py", "mcp"],
        },
    }
    if tools["node"]:
        servers["proof-node"] = {
            "command": tools["node"],
            "args": ["bin/sandbox-node.cjs"],
        }
    for file, prefix in (
        (".mcp.json", "${CLAUDE_PLUGIN_ROOT}/"),
        (".codex-mcp.json", "./"),
    ):
        config = {}
        for name, server in servers.items():
            cmd = dict(server, args=[prefix + server["args"][0], *server["args"][1:]])
            if file == ".codex-mcp.json":
                cmd["cwd"] = "."
            config[name] = cmd
        (plugin / file).write_text(json.dumps({"mcpServers": config}))
    manifest = ["[package]", 'name = "proofkit"', 'version = "1.0.0"']
    declared = table((port, tls_port))
    for section, powers in [
        ('hooks."hooks/hooks.json:session_start:0:0"', declared),
        ('hooks."hooks/hooks.json:session_start:0:1"', table(empty=True)),
        ('hooks."hooks/hooks.json:pre_tool_use:0:0"', declared),
        *((f"mcp.{name}", declared) for name in servers),
    ]:
        manifest.extend(["", f"[{section}]"])
        for key in ("net", "env", "exec"):
            manifest.append(f"{key} = {json.dumps(powers[key])}")
        manifest.append(f"[{section}.fs]")
        for key, paths in powers["fs"].items():
            manifest.append(f"{key} = {json.dumps(paths)}")
    (plugin / "ks.toml").write_text("\n".join(manifest) + "\n")


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b"fixture reached\n")


def listen(root, protocol):
    server = HTTPServer(("127.0.0.1", 0), Handler)
    if protocol == "https":
        key, cert = (root / name for name in ("fixture.key", "fixture.crt"))
        subprocess.run(
            [
                "openssl",
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-subj",
                "/CN=localhost",
                "-addext",
                "subjectAltName=DNS:localhost",
                "-days",
                "1",
                "-keyout",
                key,
                "-out",
                cert,
            ],
            check=True,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=30,
        )
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(cert, key)
        server.socket = context.wrap_socket(server.socket, server_side=True)
    (root / f"{protocol}.port").write_text(str(server.server_port) + "\n")
    server.serve_forever()


if __name__ == "__main__":
    mode, directory, *args = sys.argv[1:]
    root = Path(directory)
    if mode == "prepare":
        prepare(root, *map(int, args))
    elif mode == "listen":
        listen(root, *args)
    else:
        powers = table(args, empty=mode == "empty")
        print(
            base64.urlsafe_b64encode(json.dumps(powers).encode()).decode().rstrip("=")
        )
