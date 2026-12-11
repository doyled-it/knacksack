#!/bin/sh
# Assumption 5: hooks and stdio MCP servers still work when their commands are
# rewritten to run through `knacksack exec` in a sandbox, on both agents, with
# acceptable latency. ks-exec-standin.sh is the stand-in (macOS Seatbelt).
set -u
PROOF_DIR=$(cd "$(dirname "$0")" && pwd)
. "$PROOF_DIR/lib.sh"
scratch_init
FAILED=0
M=$SCRATCH/managed/ks-proof
ALLOWED=$SCRATCH/allowed
FORBIDDEN=$SCRATCH/forbidden
mkdir -p "$ALLOWED" "$FORBIDDEN"
echo "claude: $(claude --version)   codex: $(codex --version)   $(sw_vers -productName) $(sw_vers -productVersion)"
echo "scratch HOME: $SCRATCH"

step "5a. the stand-in's contract (no agent involved)"
T=$ALLOWED
out=$(echo '{"a":1}' | "$PROOF_DIR/ks-exec-standin.sh" --write "$T" -- sh -c 'cat | wc -c | tr -d " "; echo ok > "'$T'/w" && echo wrote-allowed; echo no > "'$FORBIDDEN'/w" 2>/dev/null && echo wrote-forbidden || echo write-denied; curl -sS -m 3 http://example.com >/dev/null 2>&1 && echo net-allowed || echo net-denied; exit 7')
code=$?
echo "$out"; echo "exit status: $code"
[ "$code" = 7 ] && echo "$out" | grep -q "^8$" && echo "$out" | grep -q write-denied && echo "$out" | grep -q net-denied && echo "$out" | grep -q wrote-allowed && r=ok || r=bad
check $r "stdin, exit status pass through; declared write allowed; undeclared write and network denied"

make_marketplace "$M" 1.0.0
python3 "$PROOF_DIR/wrap_marketplace.py" "$M" "$ALLOWED"
echo "--- rewritten hook and MCP commands:"
grep -h '"command"' "$M/plugins/proofkit/hooks/hooks.json" | sed "s#$SCRATCH#<scratch>#g"
cat "$M/plugins/proofkit/.mcp.json" "$M/plugins/proofkit/.codex-mcp.json"

step "5b. Claude Code: wrapped hook and wrapped stdio MCP server"
mkdir -p "$SCRATCH/.claude"
cat > "$SCRATCH/.claude/settings.json" <<J
{
  "extraKnownMarketplaces": { "ks-proof": { "source": { "source": "directory", "path": "$M" } } },
  "enabledPlugins": { "proofkit@ks-proof": true }
}
J
rm -f "$ALLOWED/hook.log"
AGENT_ENV="PROOF_HOOK_LOG=$ALLOWED/hook.log PROOF_TRY_WRITE=$FORBIDDEN/x"
out=$(claude_probe "$SCRATCH/work"); echo "$out"
echo "hook log:"; cat "$ALLOWED/hook.log" 2>/dev/null
echo "$out" | grep -q "SessionStart -> success" && grep -q "hook=SessionStart" "$ALLOWED/hook.log" && grep -q "stdin_bytes=4" "$ALLOWED/hook.log" && grep -q "forbidden_write=denied" "$ALLOWED/hook.log" && r=ok || r=bad
check $r "Claude Code: wrapped hook ran, got its stdin, exited 0; its undeclared write was denied"
echo "$out" | grep -q "('plugin:proofkit:proof-mcp', 'connected')" && r=ok || r=bad
check $r "Claude Code: stdio MCP server started through ks-exec and connected"
finding "Claude's PreToolUse hook goes through the same wrapper but is not run here: Claude needs a model reply to reach a tool call and no stand-in for its API was built."

step "5c. Codex: wrapped hooks and wrapped stdio MCP server"
cd "$SCRATCH/work"
show agent codex plugin marketplace add "$M" | tail -1
show agent codex plugin add proofkit@ks-proof | tail -1
rpc "$SCRATCH/work" '[["hooks/list",{"cwds":["$cwd"]}]]' 'print("\n".join("[hooks.state.\"%s\"]\ntrusted_hash = \"%s\"\ntrusted_content_hash = \"%s\"\n" % ((h["key"],) + tuple(h["currentHash"].split("/"))) for h in r["data"][0]["hooks"]))' >> "$SCRATCH/.codex/config.toml"
rm -f "$ALLOWED/hook.log"
rpc "$SCRATCH/work" '[["mcpServerStatus/list",{}],["mcpServer/tool/call",{"server":"proof-mcp","threadId":"$thread","tool":"ping","arguments":{}}]]' '
if m == "mcpServerStatus/list":
    print("server status:", [(s["name"], list(s["tools"]), s["toolsError"]) for s in r["data"]])
else:
    print("tool call:", r["content"] if r else e)
' | tee "$SCRATCH/mcp.out"
grep -q "PONG-1.0.0" "$SCRATCH/mcp.out" && r=ok || r=bad
check $r "Codex: stdio MCP server started through ks-exec and answered a tool call"
AGENT_ENV="PROOF_HOOK_LOG=$ALLOWED/hook.log PROOF_TRY_WRITE=$FORBIDDEN/x"
start_fake_model "$SCRATCH/requests.log" exec_command '{"cmd":"echo from-the-tool-call"}'
codex_turn "$SCRATCH/work" "say hello" | grep -e '^hook:' -e 'from-the-tool-call' -e '^done'
stop_fake_model
echo "hook log:"; cat "$ALLOWED/hook.log" 2>/dev/null
grep -q "hook=SessionStart" "$ALLOWED/hook.log" && grep -q "hook=PreToolUse" "$ALLOWED/hook.log" && r=ok || r=bad
check $r "Codex: wrapped SessionStart and PreToolUse hooks ran"
[ "$(grep -c 'forbidden_write=denied' "$ALLOWED/hook.log")" = 2 ] && [ ! -e "$FORBIDDEN/x" ] && r=ok || r=bad
check $r "Codex: the hooks' undeclared write was denied both times"

step "5d. latency added by the wrapper (30 runs each, hook fed a 500 byte JSON body on stdin)"
P=$M/plugins/proofkit/bin
cc -o "$SCRATCH/sandbox_init_probe" "$PROOF_DIR/sandbox_init_probe.c" && NATIVE=$SCRATCH/sandbox_init_probe || NATIVE=
python3 - "$P" "$ALLOWED" "$NATIVE" <<'P'
import statistics, subprocess, sys, time, os
bin_dir, allowed, native = sys.argv[1], sys.argv[2], sys.argv[3]
env = dict(os.environ, PROOF_HOOK_LOG=os.path.join(allowed, "lat.log"))
body = b'{"x":"' + b"a" * 480 + b'"}'
def run(cmd):
    t = []
    for _ in range(30):
        s = time.perf_counter()
        subprocess.run(cmd, input=body, env=env, stdout=subprocess.DEVNULL, check=True)
        t.append((time.perf_counter() - s) * 1000)
    return t
direct = run([bin_dir + "/proof-hook.sh", "PreToolUse"])
wrapped = run([bin_dir + "/ks-exec", "--write", allowed, "--", bin_dir + "/proof-hook.sh", "PreToolUse"])
bare = run(["/usr/bin/true"])
seat = run([bin_dir + "/ks-exec", "--write", allowed, "--", "/usr/bin/true"])
if native:
    nat = run([native, allowed, "--", "/usr/bin/true"])
    nat.sort()
    print("%-16s median %.1f ms   p90 %.1f ms   (in-process sandbox_init, as a native knacksack exec would apply it)" % ("true via native", statistics.median(nat), nat[26]))
    print("added by native sandbox_init for /usr/bin/true: %.1f ms" % (statistics.median(nat) - statistics.median(bare)))
for name, t in (("direct", direct), ("through ks-exec", wrapped), ("/usr/bin/true", bare), ("true via ks-exec", seat)):
    t.sort()
    print("%-16s median %.1f ms   p90 %.1f ms" % (name, statistics.median(t), t[26]))
print("added at the median for the hook: %.1f ms; for /usr/bin/true: %.1f ms (design target: under 20 ms)" % (statistics.median(wrapped) - statistics.median(direct), statistics.median(seat) - statistics.median(bare)))
P
finding "Not covered by the stand-in: routing network through a local proxy that allows declared hosts (the stand-in only denies all network); Linux (bubblewrap or Landlock); the real knacksack exec binary, which is Rust and will start faster or slower than sandbox-exec plus a shell."

step "scratch HOME check"
home_check
[ "$FAILED" = 0 ] && echo "ASSUMPTION 5: all checks passed" || echo "ASSUMPTION 5: some checks failed"
