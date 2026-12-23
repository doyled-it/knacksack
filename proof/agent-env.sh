#!/bin/sh
# shellcheck source-path=SCRIPTDIR
# Records the environment variables Claude Code and Codex give to a plugin hook and a
# stdio MCP server, under a scratch HOME, with no login and no real model. The agent is
# started with a nearly empty environment plus a few sentinel variables, so the result
# separates what the agent adds from what it passes through.
# usage: proof/agent-env.sh [OUT_DIR]   (OUT_DIR gets one sorted name list per source)
set -eu
PROOF_DIR=$(cd "$(dirname "$0")" && pwd)
. "$PROOF_DIR/lib.sh"
own_scratch=0
if [ -z "${SCRATCH:-}" ]; then own_scratch=1; fi
scratch_init
AGENT_TIMEOUT=${AGENT_TIMEOUT:-180}
FAKE_PID=
# shellcheck disable=SC2329
cleanup() {
  if [ -n "$FAKE_PID" ]; then stop_fake_model || :; fi
  if [ "$own_scratch" -eq 1 ]; then rm -rf "$SCRATCH"; fi
}
trap cleanup 0
trap 'exit 130' INT
trap 'exit 143' TERM

audit() {
  home_guard_snapshot "$SCRATCH/env.before"
  audit_rc=0
  "$@" || audit_rc=$?
  home_guard_snapshot "$SCRATCH/env.after"
  if ! cmp -s "$SCRATCH/env.before" "$SCRATCH/env.after" ||
     ! cmp -s "$SCRATCH/guard.before" "$SCRATCH/env.after"; then
    echo '[real-home audit: CHANGED, stopping]' >&2
    exit 90
  fi
  echo '[real-home audit: agent config hashes and plugin directory counts match]' >&2
  return "$audit_rc"
}
OUT=${1:-$SCRATCH/env-out}
mkdir -p "$OUT"
M=$SCRATCH/managed/ks-proof
ENVDIR=$SCRATCH/envdump
mkdir -p "$ENVDIR"
audit agent claude --version
audit agent codex --version
echo "scratch HOME: $SCRATCH"

make_marketplace "$M" 1.0.0
# The fixture hook and server also dump their environment (names and values) to a file.
cat > "$M/plugins/proofkit/bin/proof-hook.sh" <<'H'
#!/bin/sh
env | sort > "${PROOF_ENV_DIR:?}/hook-$1.env"
cat >/dev/null
echo '{}'
exit 0
H
chmod +x "$M/plugins/proofkit/bin/proof-hook.sh"
python3 - "$M/plugins/proofkit/bin/proof-mcp.py" "$ENVDIR" <<'P'
import sys
p = sys.argv[1]
envdir = sys.argv[2]
s = open(p).read()
dump = 'open(os.path.join(%r, "mcp-%%d.env" %% os.getpid()), "w").write("\\n".join(sorted("%%s=%%s" %% kv for kv in os.environ.items())))' % envdir
s = s.replace('import json\nimport sys\n', 'import json\nimport os\nimport sys\n\n' + dump + '\n', 1)
open(p, "w").write(s)
P

step "Claude Code: SessionStart hook and stdio MCP server"
mkdir -p "$SCRATCH/.claude"
cat > "$SCRATCH/.claude/settings.json" <<J
{
  "extraKnownMarketplaces": { "ks-proof": { "source": { "source": "directory", "path": "$M" } } },
  "enabledPlugins": { "proofkit@ks-proof": true }
}
J
AGENT_ENV="PROOF_ENV_DIR=$ENVDIR PROOF_AGENT=claude SENTINEL_SECRET_TOKEN=s1 AWS_SECRET_ACCESS_KEY=s2 HTTPS_PROXY=http://proxy.example.org:3128 SSL_CERT_FILE=/etc/ssl/cert.pem"
audit claude_probe "$SCRATCH/work" > "$SCRATCH/claude.out"
tail -5 "$SCRATCH/claude.out"
f=$ENVDIR/hook-SessionStart.env
[ -f "$f" ] && cp "$f" "$OUT/claude-$(basename "$f")" || echo "missing $f"

step "Codex: hooks and stdio MCP server"
cd "$SCRATCH/work"
audit agent codex plugin marketplace add "$M" >/dev/null
audit agent codex plugin add proofkit@ks-proof >/dev/null
# shellcheck disable=SC2016
audit rpc "$SCRATCH/work" '[["hooks/list",{"cwds":["$cwd"]}]]' 'print("\n".join("[hooks.state.\"%s\"]\ntrusted_hash = \"%s\"\ntrusted_content_hash = \"%s\"\n" % ((h["key"],) + tuple(h["currentHash"].split("/"))) for h in r["data"][0]["hooks"]))' >> "$SCRATCH/.codex/config.toml"
AGENT_ENV="PROOF_ENV_DIR=$ENVDIR PROOF_AGENT=codex SENTINEL_SECRET_TOKEN=s1 AWS_SECRET_ACCESS_KEY=s2 HTTPS_PROXY=http://proxy.example.org:3128 SSL_CERT_FILE=/etc/ssl/cert.pem"
# shellcheck disable=SC2016
audit rpc "$SCRATCH/work" '[["mcpServerStatus/list",{}],["mcpServer/tool/call",{"server":"proof-mcp","threadId":"$thread","tool":"ping","arguments":{}}]]' 'pass' >/dev/null
start_fake_model "$SCRATCH/requests.log" exec_command '{"cmd":"echo from-the-tool-call"}'
audit codex_turn "$SCRATCH/work" "say hello" > "$SCRATCH/codex.out"
grep -e '^hook:' "$SCRATCH/codex.out" | head
stop_fake_model || :
FAKE_PID=
for f in "$ENVDIR"/hook-SessionStart.env "$ENVDIR"/hook-PreToolUse.env; do
  [ -f "$f" ] && cp "$f" "$OUT/codex-$(basename "$f")" || echo "missing $f"
done
i=0; for f in "$ENVDIR"/mcp-*.env; do [ -f "$f" ] || continue; i=$((i + 1)); cp "$f" "$OUT/mcp-$i.env"; done
# Claude's PreToolUse hook needs a model reply, so only SessionStart is recorded for it.
ls "$OUT"
echo "real-home audit:"
home_check
