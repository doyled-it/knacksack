#!/bin/sh
# Assumption 2: Codex has a project-scope equivalent for plugins and marketplaces.
set -u
PROOF_DIR=$(cd "$(dirname "$0")" && pwd)
. "$PROOF_DIR/lib.sh"
scratch_init
FAILED=0
echo "codex: $(codex --version)"
echo "scratch HOME: $SCRATCH"

# Show, per directory, which marketplaces and plugins a Codex session there sees.
SHOW_PLUGINS='
if m == "plugin/list":
    print("  plugin/list:", [(mk["name"], [(p["id"], "installed" if p["installed"] else "available", "enabled" if p["enabled"] else "disabled") for p in mk["plugins"]]) for mk in r["marketplaces"]], r["marketplaceLoadErrors"] or "")
elif m == "skills/list":
    print("  plugin skills:", [s["name"] for e in r["data"] for s in e["skills"] if s.get("pluginId")])
'
CALLS='[["plugin/list",{"cwds":["$cwd"]}],["skills/list",{"cwds":["$cwd"],"forceReload":true}]]'
look() { echo "- session in $1:"; rpc "$2" "$CALLS" "$SHOW_PLUGINS"; }

PROJ=$SCRATCH/proj
OTHER=$SCRATCH/other
mkdir -p "$PROJ/.codex" "$OTHER"
( cd "$PROJ" && git init -q . )
make_marketplace "$PROJ" 1.0.0   # the project repository is itself the marketplace root
PROJ_REAL=$(cd "$PROJ" && pwd -P)

step "2a. repo-local marketplace: <project>/.agents/plugins/marketplace.json, project not trusted"
look "the project" "$PROJ"
step "2a'. same, project marked trusted in the user config"
mkdir -p "$SCRATCH/.codex"
printf '[projects."%s"]\ntrust_level = "trusted"\n' "$PROJ_REAL" > "$SCRATCH/.codex/config.toml"
look "the project" "$PROJ"
look "an unrelated directory" "$OTHER"

step "2b. install is user scope: register the marketplace and install, then look again"
cd "$PROJ"
show agent codex plugin marketplace add "$PROJ"
show agent codex plugin add proofkit@ks-proof
echo "--- user config.toml now:"; sed "s#$SCRATCH#<scratch>#g" "$SCRATCH/.codex/config.toml"
look "the project" "$PROJ"
look "an unrelated directory" "$OTHER"

step "2c. project-level enable and disable: <project>/.codex/config.toml with [plugins.\"proofkit@ks-proof\"]"
echo "--- project config disables, user config enables"
printf '[plugins."proofkit@ks-proof"]\nenabled = false\n' > "$PROJ/.codex/config.toml"
look "the project" "$PROJ"
look "an unrelated directory" "$OTHER"
out_dis=$(rpc "$PROJ" "$CALLS" "$SHOW_PLUGINS")
echo "$out_dis" | grep -q "'disabled'" && echo "$out_dis" | grep -q "plugin skills: \[\]" && r=ok || r=bad
check $r "project config turns the plugin off for that project"
echo "--- user config disables, project config enables"
sed -i '' 's/enabled = true/enabled = false/' "$SCRATCH/.codex/config.toml"
printf '[plugins."proofkit@ks-proof"]\nenabled = true\n' > "$PROJ/.codex/config.toml"
look "the project" "$PROJ"
look "an unrelated directory" "$OTHER"
out_en=$(rpc "$PROJ" "$CALLS" "$SHOW_PLUGINS")
echo "$out_en" | grep -q "plugin skills: \['proofkit:proof-skill'" && r=ok || r=bad
check $r "project config turns the plugin on for that project only"
out_other=$(rpc "$OTHER" "$CALLS" "$SHOW_PLUGINS")
echo "$out_other" | grep -q "plugin skills: \[\]" && r=ok || r=bad
check $r "the same plugin stays off in other directories"

step "2d. can a project config register a marketplace or install a plugin by itself"
S2=$(mktemp -d); mkdir -p "$S2/work" "$S2/proj/.codex"
( cd "$S2/proj" && git init -q . )
mkdir -p "$S2/.codex"
printf '[projects."%s"]\ntrust_level = "trusted"\n' "$(cd "$S2/proj" && pwd -P)" > "$S2/.codex/config.toml"
make_marketplace "$S2/managed/ks-proof" 1.0.0
cat > "$S2/proj/.codex/config.toml" <<T
[marketplaces.ks-proof]
source_type = "local"
source = "$S2/managed/ks-proof"

[plugins."proofkit@ks-proof"]
enabled = true
T
echo "--- fresh scratch HOME ($S2), only the project config names the marketplace and plugin"
SAVED=$SCRATCH
SCRATCH=$S2; touch "$S2/.stamp"
look "the project" "$S2/proj"
SCRATCH=$SAVED
echo "$(rpc "$S2/proj" "$CALLS" "$SHOW_PLUGINS" 2>/dev/null | head -0)" >/dev/null
rm -rf "$S2"

step "scratch HOME check"
home_check
[ "$FAILED" = 0 ] && echo "ASSUMPTION 2: all checks passed" || echo "ASSUMPTION 2: some checks failed"
