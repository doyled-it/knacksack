#!/bin/sh
# Assumption 1: Claude Code loads a plugin from a local directory marketplace
# registered through extraKnownMarketplaces and enabled through enabledPlugins,
# at user and project scope, without interactive prompts.
set -u
PROOF_DIR=$(cd "$(dirname "$0")" && pwd)
. "$PROOF_DIR/lib.sh"
scratch_init
FAILED=0
M=$SCRATCH/managed/ks-proof
make_marketplace "$M" 1.0.0
echo "claude: $(claude --version)"
echo "scratch HOME: $SCRATCH"

step "1a. user scope: settings.json in the scratch HOME declares and enables"
mkdir -p "$SCRATCH/.claude"
cat > "$SCRATCH/.claude/settings.json" <<J
{
  "extraKnownMarketplaces": { "ks-proof": { "source": { "source": "directory", "path": "$M" } } },
  "enabledPlugins": { "proofkit@ks-proof": true }
}
J
cat "$SCRATCH/.claude/settings.json"
rm -f "$SCRATCH/hook.log"
AGENT_ENV="PROOF_HOOK_LOG=$SCRATCH/hook.log"
out=$(claude_probe "$SCRATCH/work"); echo "$out"
echo "hook log: $(cat "$SCRATCH/hook.log" 2>/dev/null)"
echo "$out" | grep -q "('proofkit@ks-proof', '1.0.0')" && echo "$out" | grep -q "proofkit:proof-skill" \
  && echo "$out" | grep -q "proofkit:proof-cmd" && echo "$out" | grep -q "proofkit:proof-agent" \
  && echo "$out" | grep -q "('plugin:proofkit:proof-mcp', 'connected')" && grep -q "hook=SessionStart" "$SCRATCH/hook.log" \
  && r=ok || r=bad
check $r "user scope: skill, command, agent, hook and stdio MCP server all loaded, no prompt, no plugin install command run"

step "1b. project scope: only <project>/.claude/settings.json declares and enables"
rm -f "$SCRATCH/.claude/settings.json"
PROJ=$SCRATCH/proj
mkdir -p "$PROJ/.claude" "$SCRATCH/other"
cat > "$PROJ/.claude/settings.json" <<J
{
  "extraKnownMarketplaces": { "ks-proof": { "source": { "source": "directory", "path": "$M" } } },
  "enabledPlugins": { "proofkit@ks-proof": true }
}
J
rm -f "$SCRATCH/hook.log"
echo "--- session in the project"
out=$(claude_probe "$PROJ"); echo "$out"
echo "hook log: $(cat "$SCRATCH/hook.log" 2>/dev/null)"
echo "$out" | grep -q "('proofkit@ks-proof', '1.0.0')" && echo "$out" | grep -q "proofkit:proof-skill" \
  && echo "$out" | grep -q "('plugin:proofkit:proof-mcp', 'connected')" && grep -q "hook=SessionStart" "$SCRATCH/hook.log" \
  && r=ok || r=bad
check $r "project scope: plugin loaded in the project"
echo "--- session in an unrelated directory (expect nothing loaded)"
out2=$(claude_probe "$SCRATCH/other"); echo "$out2"
echo "$out2" | grep -q "plugins: \[\]" && r=ok || r=bad
check $r "project scope does not leak to other directories"

step "1c. what the agent's own commands report for the same state"
cd "$PROJ"
show agent claude plugin list --json | grep -A6 '"proofkit@ks-proof"'
show agent claude plugin marketplace list --json
show agent claude mcp list

step "1d. interactive-only gates"
echo "Not driven here: the workspace-trust dialog and the 'new marketplace in project settings' dialog of an interactive session."
echo "Evidence for them: 'claude mcp list' (above) printed 'Not checked (folder not trusted; run claude here)' for the plugin's MCP server in an untrusted folder."
echo "Non-interactive sessions (claude -p) start without those dialogs, which is what the automation case needs."

step "scratch HOME check"
home_check
[ "$FAILED" = 0 ] && echo "ASSUMPTION 1: all checks passed" || echo "ASSUMPTION 1: some checks failed"
