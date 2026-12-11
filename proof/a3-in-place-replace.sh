#!/bin/sh
# Assumption 3: both agents load a plugin whose files live in a folder knacksack
# manages and can replace in place when the version changes.
set -u
PROOF_DIR=$(cd "$(dirname "$0")" && pwd)
. "$PROOF_DIR/lib.sh"
scratch_init
FAILED=0
M=$SCRATCH/managed/ks-proof
echo "claude: $(claude --version)   codex: $(codex --version)"
echo "scratch HOME: $SCRATCH"
make_marketplace "$M" 1.0.0

step "3a. Claude Code: register, enable, start a session on 1.0.0"
mkdir -p "$SCRATCH/.claude"
cat > "$SCRATCH/.claude/settings.json" <<J
{
  "extraKnownMarketplaces": { "ks-proof": { "source": { "source": "directory", "path": "$M" } } },
  "enabledPlugins": { "proofkit@ks-proof": true }
}
J
rm -f "$SCRATCH/hook.log"
AGENT_ENV="PROOF_HOOK_LOG=$SCRATCH/hook.log"
claude_probe "$SCRATCH/work" | grep -e '^plugins' -e '^hook events'
cat "$SCRATCH/hook.log"

step "3b. Claude Code: replace the plugin folder in place with 1.1.0, run no claude command, start a new session"
# Same steps a managed update would take: build the new tree beside the old one, then swap the directory.
make_marketplace "$M.new" 1.1.0
mv "$M" "$M.old" && mv "$M.new" "$M" && rm -rf "$M.old"
grep -h version "$M/plugins/proofkit/.claude-plugin/plugin.json"
out=$(claude_probe "$SCRATCH/work"); echo "$out" | grep -e '^plugins' -e '^hook events'
cat "$SCRATCH/hook.log"
echo "$out" | grep -q "('proofkit@ks-proof', '1.1.0')" && tail -1 "$SCRATCH/hook.log" | grep -q "version=1.1.0" && r=ok || r=bad
check $r "Claude Code runs the new version after an in-place swap with no agent command"

step "3c. Claude Code: edit a file in place without changing the version"
sed -i '' 's/PROOF-SKILL-1.1.0/PROOF-SKILL-EDITED/' "$M/plugins/proofkit/skills/proof-skill/SKILL.md"
grep -h PROOF "$M/plugins/proofkit/skills/proof-skill/SKILL.md"
echo "(a session shows the skill's description, not its body, so the edit is read back from the plugin path Claude reports:)"
claude_probe "$SCRATCH/work" | grep -e '^plugins'
( cd "$SCRATCH/work" && agent claude plugin details proofkit@ks-proof 2>&1 | grep -v '^HOME=' | sed "s#$SCRATCH#<scratch>#g" | head -12 )

step "3d. Codex: register, install, look at the install on 1.0.0"
make_marketplace "$M" 1.0.0
cd "$SCRATCH/work"
show agent codex plugin marketplace add "$M"
show agent codex plugin add proofkit@ks-proof --json
CALLS='[["skills/list",{"cwds":["$cwd"],"forceReload":true}],["plugin/read",{"marketplacePath":"'$M'/.agents/plugins/marketplace.json","pluginName":"proofkit"}]]'
SHOWV='
if m == "skills/list":
    print("  skill path:", [s["path"].replace("'"$SCRATCH"'", "<scratch>") for e in r["data"] for s in e["skills"] if s.get("pluginId") and "proof-skill" in s["name"]])
else:
    print("  installed version:", r["plugin"]["summary"]["localVersion"])
'
rpc "$SCRATCH/work" "$CALLS" "$SHOWV"

step "3e. Codex: replace the managed folder in place with 1.1.0, run no codex command, look again"
make_marketplace "$M.new" 1.1.0
mv "$M" "$M.old" && mv "$M.new" "$M" && rm -rf "$M.old"
rpc "$SCRATCH/work" "$CALLS" "$SHOWV"
out=$(rpc "$SCRATCH/work" "$CALLS" "$SHOWV")
echo "$out" | grep -q "cache/ks-proof/proofkit/1.0.0/skills" && r=ok || r=bad
check $r "after an in-place swap Codex still serves the OLD cached copy (plugin/read reads the marketplace source, skills/list reads the cache), so one codex command is needed"

step "3f. Codex: re-run plugin add after the swap"
show agent codex plugin add proofkit@ks-proof --json
rpc "$SCRATCH/work" "$CALLS" "$SHOWV"
out=$(rpc "$SCRATCH/work" "$CALLS" "$SHOWV")
echo "$out" | grep -q "cache/ks-proof/proofkit/1.1.0/skills" && r=ok || r=bad
check $r "after plugin add, Codex loads the skill from the 1.1.0 install"
echo "--- cache folder:"; ls "$SCRATCH/.codex/plugins/cache/ks-proof/proofkit"

step "3g. Codex: same version, changed content, then plugin add again"
sed -i '' 's/PROOF-SKILL-1.1.0/PROOF-SKILL-EDITED/' "$M/plugins/proofkit/skills/proof-skill/SKILL.md"
echo "cache before: $(grep -h PROOF "$SCRATCH/.codex/plugins/cache/ks-proof/proofkit/1.1.0/skills/proof-skill/SKILL.md")"
show agent codex plugin add proofkit@ks-proof --json | tail -3
echo "cache after:  $(grep -h PROOF "$SCRATCH/.codex/plugins/cache/ks-proof/proofkit/1.1.0/skills/proof-skill/SKILL.md")"
grep -q EDITED "$SCRATCH/.codex/plugins/cache/ks-proof/proofkit/1.1.0/skills/proof-skill/SKILL.md" && r=ok || r=bad
check $r "same-version content change reaches the Codex cache on plugin add (if bad: knacksack must bump the version on every content change)"

step "scratch HOME check"
home_check
[ "$FAILED" = 0 ] && echo "ASSUMPTION 3: all checks passed" || echo "ASSUMPTION 3: some checks failed"
