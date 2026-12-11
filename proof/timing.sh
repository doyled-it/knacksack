#!/bin/sh
# How long one `claude plugin list --json` and one `codex plugin list --json` take
# under a scratch HOME, empty and with the proof plugin set up. Defines the cost of a no-op sync.
set -u
PROOF_DIR=$(cd "$(dirname "$0")" && pwd)
. "$PROOF_DIR/lib.sh"
scratch_init
M=$SCRATCH/managed/ks-proof
make_marketplace "$M" 1.0.0
versions
echo "scratch HOME: $SCRATCH"
cd "$SCRATCH/work"

# time_cmd <label> <command...>: 20 timed runs, one JSON-valid check, then median/p90/max.
time_cmd() {
  label=$1; shift
  python3 - "$label" "$SCRATCH" "$REAL_HOME" "$@" <<'P'
import json, os, statistics, subprocess, sys, time
label, scratch, real_home, *cmd = sys.argv[1:]
env = {"HOME": scratch, "PATH": os.environ["PATH"]}
assert scratch != real_home and os.path.isdir(scratch)
runs = []
for i in range(21):
    s = time.perf_counter()
    p = subprocess.run(cmd, env=env, cwd=scratch + "/work", capture_output=True, text=True)
    runs.append((time.perf_counter() - s) * 1000)
    if i == 0:
        json.loads(p.stdout)  # fails loudly if the output is not JSON
        first = runs[0]
runs = sorted(runs[1:])  # drop the first, cold run; report it separately
print("%-44s cold %6.0f ms   median %5.0f ms   p90 %5.0f ms   max %5.0f ms" % (label, first, statistics.median(runs), runs[17], runs[-1]))
P
}
echo "HOME=$SCRATCH (every timed command runs with env HOME set to it and nothing else but PATH)"
step "empty state"
time_cmd "claude plugin list --json" claude plugin list --json
time_cmd "codex plugin list --json" codex plugin list --json
step "with the proof marketplace registered and the plugin enabled or installed"
mkdir -p "$SCRATCH/.claude"
cat > "$SCRATCH/.claude/settings.json" <<J
{ "extraKnownMarketplaces": { "ks-proof": { "source": { "source": "directory", "path": "$M" } } },
  "enabledPlugins": { "proofkit@ks-proof": true } }
J
agent codex plugin marketplace add "$M" >/dev/null 2>&1
agent codex plugin add proofkit@ks-proof >/dev/null 2>&1
claude_probe "$SCRATCH/work" | grep "^plugins"   # one session, so Claude has registered the plugin; list --json shows it only after this
time_cmd "claude plugin list --json" claude plugin list --json
time_cmd "codex plugin list --json" codex plugin list --json
time_cmd "claude plugin list --json --available" claude plugin list --json --available
time_cmd "codex plugin list --json --available" codex plugin list --json --available
step "scratch HOME check"
home_check
