"""Pick stable fields from agent and launcher output for the transcript."""

import json
import shlex
import sys
from pathlib import Path


def records(path, show_home=True):
    for line in Path(path).read_text(errors="replace").splitlines():
        if line.startswith("HOME="):
            if show_home:
                print(line)
        elif line.startswith("{"):
            yield json.loads(line)
        elif line:
            print(line)


def claude(path):
    for event in records(path, show_home=False):
        subtype = event.get("subtype")
        if subtype == "hook_response":
            print(
                "hook",
                *(event.get(k) for k in ("hook_event", "outcome", "exit_code")),
                (event.get("stdout") or "").strip(),
                (event.get("stderr") or "").strip(),
            )
        elif event.get("type") in ("assistant", "user"):
            for block in event.get("message", {}).get("content", []):
                if block.get("type") == "tool_use":
                    print("tool requested:", block["name"])
                elif block.get("type") == "tool_result":
                    print("tool result:", json.dumps(block.get("content")))
        elif event.get("type") == "result":
            print("result:", subtype, event.get("errors") or event.get("result", ""))


def codex(path):
    for event in records(path):
        if "item" in event:
            item = event["item"]
            if item["type"] in ("command_execution", "mcp_tool_call"):
                print(
                    "tool:",
                    item.get("command") or item.get("tool"),
                    item.get("status"),
                    item.get("exit_code"),
                    item.get("aggregated_output", "").strip(),
                )
        elif "hook" in event.get("type", "") or event.get("type") in (
            "error",
            "turn.failed",
        ):
            print(json.dumps(event))
        elif event.get("type") == "turn.completed":
            print(event["type"])


def sandbox_fields(path):
    def visit(node):
        if isinstance(node, dict):
            if "sandbox" in node:
                print(
                    json.dumps(
                        {
                            key: node[key]
                            for key in (
                                "id",
                                "name",
                                "kind",
                                "sandbox",
                                "sandbox_by_agent",
                            )
                            if key in node
                        }
                    )
                )
            for child in node.values():
                visit(child)
        elif isinstance(node, list):
            for child in node:
                visit(child)

    for data in records(path):
        visit(data)


def rpc(path):
    for row in records(path):
        method = row["method"]
        result = row.get("result")
        if method == "hooks/list" and result:
            for group in result["data"]:
                print(
                    "hooks/list:",
                    json.dumps(
                        [
                            {
                                key: value
                                for key, value in hook.items()
                                if key
                                in (
                                    "eventName",
                                    "key",
                                    "trustStatus",
                                    "matcher",
                                    "source",
                                )
                            }
                            for hook in group["hooks"]
                        ]
                    ),
                )
        elif method == "mcpServerStatus/list" and result:
            print(
                method,
                json.dumps(
                    [
                        (
                            server["name"],
                            list(server["tools"]),
                            server.get("toolsError"),
                        )
                        for server in result["data"]
                    ]
                ),
            )
        else:
            print(method, json.dumps(result or row.get("error")))


def wrappers(root):
    for owner in sorted(Path(root, "state", "agents").glob("*/global/owner.json")):
        agent = owner.parent.parent.name
        generation = json.loads(owner.read_text())["generation"]
        print(f"{agent}: marketplace generation {generation}")
        market = owner.parent / f"marketplace-{generation}"
        for path in market.rglob("proofkit/hooks/hooks.json"):
            hooks = json.loads(path.read_text())["hooks"]
            for event, groups in hooks.items():
                for group in groups:
                    for part in group["hooks"]:
                        command = part["command"]
                        words = shlex.split(command)
                        if "--powers" in words:
                            part_id = words[words.index("--part") + 1]
                            print(
                                f"{agent}: {event} wrapped via {words[0]} ({part_id})"
                            )
                        else:
                            print(f"{agent}: {event} as authored: {command}")
            mcp_file = ".codex-mcp.json" if agent == "codex" else ".mcp.json"
            servers = json.loads(path.parents[1].joinpath(mcp_file).read_text())[
                "mcpServers"
            ]
            for name, server in sorted(servers.items()):
                if "--powers" in server["args"]:
                    print(f"{agent}: {name} wrapped via {server['command']}")
                else:
                    print(f"{agent}: {name} as authored: {server['command']}")


def files(fixture, scratch, phase):
    root = Path(scratch)
    paths = sorted(Path(fixture, "allowed").glob("*.json"))
    paths += sorted(root.joinpath("state", "sandbox", "tmp").rglob("empty.json"))
    paths += sorted(root.joinpath("tmp").glob("empty.json"))
    data = {}
    for path in paths:
        data[path.stem] = json.loads(path.read_text())
        if phase not in ("python", "node") or path.name.startswith("mcp-"):
            print(path.name, json.dumps(data[path.stem]))
        path.unlink()
    allowed = {p.name for p in Path(fixture, "allowed").iterdir()} - {"input"}
    forbidden = {p.name for p in Path(fixture, "forbidden").iterdir()} - {"secret"}
    print("declared writes:", ", ".join(sorted(allowed)) or "none")
    print("undeclared writes:", ", ".join(sorted(forbidden)) or "none")
    for directory, retained in (("allowed", {"input"}), ("forbidden", {"secret"})):
        for path in Path(fixture, directory).iterdir():
            if path.name not in retained:
                path.unlink()
    checks = []
    if phase == "hook":
        checks = [
            (
                "SessionStart and PreToolUse used declared powers",
                all(
                    data.get(key, {}).get("env_declared") == "fixture-present"
                    and data[key]["env_undeclared"] == ""
                    and data[key]["undeclared_read"].startswith("error ")
                    and "fixture reached" in data[key]["declared_net"]
                    for key in ("session", "pretool")
                ),
            ),
            (
                "empty table denied the read and TCP connection",
                data.get("empty", {}).get("tcp_direct", "").startswith("error ")
                and data["empty"]["declared_read"].startswith("error "),
            ),
            (
                "no table ran as authored",
                "undeclared" in forbidden
                and data["undeclared"]["env_undeclared"] == "fixture-absent",
            ),
        ]
    elif phase == "missing":
        checks = [
            (
                "with a dangling launcher only the undeclared hook ran",
                set(data) == {"undeclared"},
            )
        ]
    elif phase == "off":
        checks = [
            (
                "--no-sandbox left the declared hooks unrestricted",
                {"pretool", "session"} <= forbidden
                and all(
                    data.get(key, {}).get("env_undeclared") == "fixture-absent"
                    for key in ("pretool", "session")
                ),
            )
        ]
    elif phase in ("python", "node"):
        checks = [
            (f"{phase} MCP tool wrote its declared marker", f"mcp-{phase}" in allowed)
        ]
    elif phase == "rpc":
        checks = [
            (
                "both MCP tools wrote their declared markers",
                {"mcp-python", "mcp-node"} <= allowed,
            )
        ]
    for description, passed in checks:
        print("CHECK PASS:" if passed else "CHECK FAIL:", description)
    return 0 if all(passed for _, passed in checks) else 1


def contract(platform, full, empty):
    def read(path):
        return next(
            (
                json.loads(line)
                for line in Path(path).read_text().splitlines()
                if line.startswith('{"run":')
            ),
            {},
        )

    data, deny = read(full), read(empty)
    checks = [
        (
            "declared read and write",
            data.get("declared_read", "").startswith("ok:"),
            data.get("declared_write", "").startswith("ok:"),
        ),
        (
            "undeclared read, write and program denied",
            *(
                data.get(key, "").startswith("error ")
                for key in ("undeclared_read", "undeclared_write", "undeclared_exec")
            ),
        ),
        ("declared program ran", data.get("declared_exec", "").startswith("exit 0:")),
        (
            "undeclared program file was readable",
            data.get("undeclared_exec_file_read", "").startswith("ok:"),
        ),
        (
            "declared environment only",
            data.get("env_declared") == "fixture-present",
            data.get("env_undeclared") == "",
        ),
        (
            "empty table denied fixture reads, writes and TCP",
            *(
                deny.get(key, "").startswith("error ")
                for key in ("declared_read", "declared_write", "tcp_direct")
            ),
        ),
        ("declared host responded", "fixture reached" in data.get("declared_net", "")),
        (
            "undeclared host: proxy denial on Darwin, reachable on Linux",
            ("blocked connection" if platform == "Darwin" else "fixture reached")
            in data.get("undeclared_net", ""),
        ),
    ]
    for description, *conditions in checks:
        print("CHECK PASS:" if all(conditions) else "CHECK FAIL:", description)
    return 0 if all(all(row[1:]) for row in checks) else 1


if __name__ == "__main__":
    mode, *args = sys.argv[1:]
    entries = {
        "claude": claude,
        "codex": codex,
        "json": sandbox_fields,
        "rpc": rpc,
        "wrappers": wrappers,
        "files": files,
        "contract": contract,
    }
    sys.exit(entries[mode](*args))
