#!/usr/bin/env python3
"""Rewrite the proof plugin so every hook and stdio MCP server command runs
through ks-exec, the way knacksack's generated copy would.

usage: wrap_marketplace.py MARKETPLACE_DIR WRITABLE_DIR
"""
import json
import shutil
import sys
from pathlib import Path

root = Path(sys.argv[1]) / "plugins" / "proofkit"
writable = sys.argv[2]
shutil.copy(Path(__file__).with_name("ks-exec-standin.sh"), root / "bin" / "ks-exec")
(root / "bin" / "ks-exec").chmod(0o755)

hooks_file = root / "hooks" / "hooks.json"
hooks = json.loads(hooks_file.read_text())
for groups in hooks["hooks"].values():
    for group in groups:
        for h in group["hooks"]:
            h["command"] = '"${CLAUDE_PLUGIN_ROOT:-${PLUGIN_ROOT}}/bin/ks-exec" --write "%s" -- %s' % (writable, h["command"])
hooks_file.write_text(json.dumps(hooks, indent=2))

for name, prefix, extra in ((".mcp.json", "${CLAUDE_PLUGIN_ROOT}/bin/ks-exec", []), (".codex-mcp.json", "./bin/ks-exec", [])):
    f = root / name
    cfg = json.loads(f.read_text())
    for server in cfg["mcpServers"].values():
        server["args"] = ["--", server["command"]] + server["args"]
        server["command"] = prefix
    f.write_text(json.dumps(cfg, indent=2))
