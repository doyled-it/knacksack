#!/bin/sh
# Assumption 4: hooks, agents, commands and MCP servers in a plugin work on Codex
# when installed as a Codex plugin from a generated marketplace.
set -u
PROOF_DIR=$(cd "$(dirname "$0")" && pwd)
. "$PROOF_DIR/lib.sh"
scratch_init
FAILED=0
M=$SCRATCH/managed/ks-proof
echo "codex: $(codex --version)"
echo "scratch HOME: $SCRATCH"
make_marketplace "$M" 1.0.0
cd "$SCRATCH/work"

step "4a. install the plugin from the generated marketplace"
show agent codex plugin marketplace add "$M"
show agent codex plugin add proofkit@ks-proof --json
echo "--- files Codex copied into its cache:"
( cd "$SCRATCH/.codex/plugins/cache/ks-proof/proofkit/1.0.0" && find . -type f | sort )

step "4b. what Codex reports for the plugin (plugin/read, no model needed)"
PR='
p = r["plugin"]
print("skills:", [s["name"] for s in p["skills"]])
print("hooks:", [(h["eventName"], h["key"].split(":")[-3]) for h in p["hooks"]])
print("mcp servers:", p["mcpServers"])
print("apps:", p["apps"])
print("all fields:", sorted(p.keys()))
'
rpc "$SCRATCH/work" '[["plugin/read",{"marketplacePath":"'$M'/.agents/plugins/marketplace.json","pluginName":"proofkit"}]]' "$PR"

step "4c. commands and agents"
echo "--- skills Codex lists, with the plugin command and agent files present in the plugin:"
rpc "$SCRATCH/work" '[["skills/list",{"cwds":["$cwd"],"forceReload":true}]]' 'print([ (s["name"], s["path"].split("/cache/")[-1]) for e in r["data"] for s in e["skills"] if s.get("pluginId")])'
echo "--- the generated command skill:"
sed "s#$SCRATCH#<scratch>#g" "$SCRATCH/.codex/plugins/cache/ks-proof/proofkit/1.0.0/.codex-plugin/migrated-command-skills/source-command-proof-cmd/SKILL.md"
out=$(rpc "$SCRATCH/work" '[["skills/list",{"cwds":["$cwd"],"forceReload":true}]]' 'print([s["name"] for e in r["data"] for s in e["skills"] if s.get("pluginId")])')
echo "$out" | grep -q "source-command-proof-cmd" && r=ok || r=bad
check $r "a Claude-style commands/*.md file is exposed to Codex as a skill"
if echo "$out" | grep -q "proof-agent"; then
  check ok "a Claude-style agents/*.md file is loaded by Codex"
else
  finding "agents/proof-agent.md was copied into the Codex cache but Codex exposes no plugin agent (plugin/read has no agents field, skills/list has no agent entry); a Codex plugin has no agents component"
fi

step "4d. stdio MCP server: start it through Codex and call its tool (no model needed)"
rpc "$SCRATCH/work" '[["mcpServerStatus/list",{}],["mcpServer/tool/call",{"server":"proof-mcp","threadId":"$thread","tool":"ping","arguments":{}}]]' '
if m == "mcpServerStatus/list":
    print("server status:", [(s["name"], s["pluginId"], list(s["tools"]), s["toolsError"]) for s in r["data"]])
else:
    print("tool call:", r["content"] if r else e)
'
rpc "$SCRATCH/work" '[["mcpServer/tool/call",{"server":"proof-mcp","threadId":"$thread","tool":"ping","arguments":{}}]]' 'print(r["content"][0]["text"] if r else e)' | grep -q PONG-1.0.0 && r=ok || r=bad
check $r "the plugin's stdio MCP server starts and answers a tool call under Codex"
echo "Note: ./.codex-mcp.json uses cwd \".\" and ./bin/proof-mcp.py. Codex does not expand \${PLUGIN_ROOT} or \${CLAUDE_PLUGIN_ROOT} in MCP args (probe: run without the cwd line)."

step "4e. hooks: discovered, trust state, then run"
HOOKS='[["hooks/list",{"cwds":["$cwd"]}]]'
HSHOW='
for h in r["data"][0]["hooks"]:
    print(h["eventName"], h["trustStatus"], "enabled" if h["enabled"] else "disabled", h["command"].replace("'"$SCRATCH"'", "<scratch>"))
'
echo "--- as installed:"
rpc "$SCRATCH/work" "$HOOKS" "$HSHOW"
echo "--- trust each hook by writing its current hash into the user config, as the Codex hook-trust dialog does:"
rpc "$SCRATCH/work" "$HOOKS" 'print("\n".join("[hooks.state.\"%s\"]\ntrusted_hash = \"%s\"\ntrusted_content_hash = \"%s\"\n" % ((h["key"],) + tuple(h["currentHash"].split("/"))) for h in r["data"][0]["hooks"]))' > "$SCRATCH/trust.toml"
cat "$SCRATCH/trust.toml" >> "$SCRATCH/.codex/config.toml"
sed "s#$SCRATCH#<scratch>#g" "$SCRATCH/trust.toml"
echo "--- after trusting:"
rpc "$SCRATCH/work" "$HOOKS" "$HSHOW"
rpc "$SCRATCH/work" "$HOOKS" 'print(set(h["trustStatus"] for h in r["data"][0]["hooks"]))' | grep -q "{'trusted'}" && r=ok || r=bad
check $r "hooks of an installed plugin start untrusted and become trusted once the config holds their hash"

echo "--- run: one Codex turn against a local stand-in for the model API (no login, no real model)."
echo "    The stand-in answers the first request with an exec_command tool call, so PreToolUse has something to fire on."
rm -f "$SCRATCH/hook.log"
AGENT_ENV="PROOF_HOOK_LOG=$SCRATCH/hook.log"
start_fake_model "$SCRATCH/requests.log" exec_command '{"cmd":"echo from-the-tool-call"}'
codex_turn "$SCRATCH/work" "say hello" | sed "s#$SCRATCH#<scratch>#g" | cut -c1-200
stop_fake_model
echo "hook log:"; cat "$SCRATCH/hook.log" 2>/dev/null || echo "(empty)"
grep -q "hook=SessionStart" "$SCRATCH/hook.log" 2>/dev/null && r=ok || r=bad
check $r "Codex ran the plugin's SessionStart hook"
grep -q "hook=PreToolUse" "$SCRATCH/hook.log" 2>/dev/null && r=ok || r=bad
check $r "Codex ran the plugin's PreToolUse hook before a tool call"

step "scratch HOME check"
home_check
[ "$FAILED" = 0 ] && echo "ASSUMPTION 4: all checks passed" || echo "ASSUMPTION 4: some checks failed"
