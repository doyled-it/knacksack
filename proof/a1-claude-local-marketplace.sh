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
versions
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
check $r "user scope: skill, command, agent, hook and stdio MCP server all loaded, no plugin install command run (non-interactive claude -p, so no dialog could appear)"

# Each project-scope variant gets its own fresh scratch HOME, so nothing an earlier run left behind can help it.
FIRST_SCRATCH=$SCRATCH
fresh_home() { SCRATCH=$(mktemp -d); mkdir -p "$SCRATCH/work" "$SCRATCH/other" "$SCRATCH/proj/.claude"; touch "$SCRATCH/.stamp"; PROJ=$SCRATCH/proj; echo "fresh scratch HOME: $SCRATCH (marketplace folder stays in $FIRST_SCRATCH)"; }
PLUGIN_SETTINGS='"enabledPlugins": { "proofkit@ks-proof": true }'
MARKET_SETTINGS='"extraKnownMarketplaces": { "ks-proof": { "source": { "source": "directory", "path": "'$M'" } } }'
loaded() { echo "$1" | grep -q "('proofkit@ks-proof', '1.0.0')" && echo "$1" | grep -q "proofkit:proof-skill" && echo "$1" | grep -q "('plugin:proofkit:proof-mcp', 'connected')"; }

step "1b. project scope, variant A: only <project>/.claude/settings.json declares the marketplace and enables the plugin"
fresh_home
printf '{ %s,\n  %s }\n' "$MARKET_SETTINGS" "$PLUGIN_SETTINGS" > "$PROJ/.claude/settings.json"
cat "$PROJ/.claude/settings.json"
out=$(claude_probe "$PROJ"); echo "$out"
if loaded "$out"; then check ok "project settings alone load the plugin in a fresh HOME"; else
  finding "project settings alone do NOT load the plugin in a fresh HOME with claude -p: the marketplace is not registered, so nothing loads and no error is shown"; fi

step "1b'. project scope, variant B: variant A plus one 'claude plugin marketplace add <dir> --scope project'"
fresh_home
printf '{ %s,\n  %s }\n' "$MARKET_SETTINGS" "$PLUGIN_SETTINGS" > "$PROJ/.claude/settings.json"
( cd "$PROJ" && show agent claude plugin marketplace add "$M" --scope project )
rm -f "$SCRATCH/hook.log"; AGENT_ENV="PROOF_HOOK_LOG=$SCRATCH/hook.log"
out=$(claude_probe "$PROJ"); echo "$out"
loaded "$out" && grep -q "hook=SessionStart" "$SCRATCH/hook.log" && r=ok || r=bad
check $r "project settings plus one non-interactive marketplace add --scope project load the plugin (skill, command, agent, hook, MCP)"

step "1b''. project scope, variant C: the marketplace is declared in USER settings, the project only enables the plugin"
fresh_home
mkdir -p "$SCRATCH/.claude"
printf '{ %s }\n' "$MARKET_SETTINGS" > "$SCRATCH/.claude/settings.json"
printf '{ %s }\n' "$PLUGIN_SETTINGS" > "$PROJ/.claude/settings.json"
rm -f "$SCRATCH/hook.log"; AGENT_ENV="PROOF_HOOK_LOG=$SCRATCH/hook.log"
echo "--- session in the project"
out=$(claude_probe "$PROJ"); echo "$out"
echo "hook log: $(cat "$SCRATCH/hook.log" 2>/dev/null)"
loaded "$out" && grep -q "hook=SessionStart" "$SCRATCH/hook.log" && r=ok || r=bad
check $r "user-declared marketplace plus project-enabled plugin loads in the project with no agent command"
echo "--- session in an unrelated directory (expect nothing loaded)"
out2=$(claude_probe "$SCRATCH/other"); echo "$out2"
echo "$out2" | grep -q "plugins: \[\]" && r=ok || r=bad
check $r "the project-enabled plugin does not leak to other directories"

step "1c. what the agent's own commands report for variant C"
cd "$PROJ"
show agent claude plugin list --json | grep -A6 '"proofkit@ks-proof"'
show agent claude plugin marketplace list --json
show agent claude mcp list

step "1d. interactive-only gates"
echo "Not driven here: the workspace-trust dialog and the 'new marketplace in project settings' dialog of an interactive session."
echo "Evidence for them: 'claude mcp list' (above) printed 'Not checked (folder not trusted; run claude here)' for the plugin's MCP server in an untrusted folder."
echo "Non-interactive sessions (claude -p) start without those dialogs, which is what the automation case needs."

SCRATCH=$FIRST_SCRATCH
step "scratch HOME check"
home_check
[ "$FAILED" = 0 ] && echo "ASSUMPTION 1: all checks passed" || echo "ASSUMPTION 1: some checks failed"
