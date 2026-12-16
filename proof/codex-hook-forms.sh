#!/bin/sh
# Exercise hook listing, execution and package-manager trust in isolated homes.
set -eu
PROOF_DIR=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
# shellcheck source=proof/lib.sh
. "$PROOF_DIR/lib.sh"
scratch_init
SCRATCH=$(cd "$SCRATCH" && pwd -P)
RUN_ROOT=$SCRATCH
# shellcheck disable=SC2016
HOOKS='[["hooks/list",{"cwds":["$cwd"]}]]'
finish() {
  set +e
  if [ -n "${FAKE_PID:-}" ]; then stop_fake_model || :; fi
  SCRATCH=$RUN_ROOT home_check
}
trap finish EXIT

M=$SCRATCH/marketplace
P=$M/plugins/forms
mkdir -p "$M/.agents/plugins" "$P/.codex-plugin" "$P/hooks" "$P/bin"
cat > "$M/.agents/plugins/marketplace.json" <<'JSON'
{"name":"ks-forms","plugins":[{"name":"forms","source":{"source":"local","path":"./plugins/forms"},"policy":{"installation":"AVAILABLE","authentication":"ON_INSTALL"},"category":"Productivity"}]}
JSON
cat > "$P/.codex-plugin/plugin.json" <<'JSON'
{"name":"forms","version":"1.0.0","description":"Hook form probe","hooks":"./hooks/hooks.json"}
JSON
cat > "$P/bin/h.sh" <<'SH'
#!/bin/sh
cat >/dev/null
printf '%s | %s | %s | %s | %s\n' "$1" "$CLAUDE_PLUGIN_ROOT" "$PLUGIN_ROOT" "${CODEX_PLUGIN_ROOT-UNSET}" "$(pwd)" >> "$PROOF_HOOK_LOG"
echo '{}'
SH
chmod +x "$P/bin/h.sh"
cat > "$P/hooks/hooks.json" <<'JSON'
{"hooks":{"SessionStart":[{"hooks":[
  {"type":"command","command":"\"${PLUGIN_ROOT}/bin/h.sh\" plugin-root-only"},
  {"type":"command","command":"\"${CLAUDE_PLUGIN_ROOT}/bin/h.sh\" claude-root-only"},
  {"type":"command","command":"\"${CLAUDE_PLUGIN_ROOT:-${PLUGIN_ROOT}}/bin/h.sh\" combined"},
  {"type":"command","command":"\"${PLUGIN_ROOT:-${CLAUDE_PLUGIN_ROOT}}/bin/h.sh\" combined-reversed"},
  {"type":"command","command":"\"${PLUGIN_ROOT}/bin/h.sh\" twice \"${PLUGIN_ROOT}\""},
  {"type":"command","command":"\"${CLAUDE_PLUGIN_ROOT}/bin/h.sh\" mixed \"${PLUGIN_ROOT}\""},
  {"type":"command","command":"'${PLUGIN_ROOT}/bin/h.sh' single-quoted"},
  {"type":"command","command":"\"${PLUGIN_ROOT}\"/bin/h.sh adjacent"},
  {"type":"command","command":"\"$PLUGIN_ROOT/bin/h.sh\" dollar-plugin-root"},
  {"type":"command","command":"\"$CLAUDE_PLUGIN_ROOT/bin/h.sh\" dollar-claude-root"},
  {"type":"command","command":"\"${CLAUDE_PLUGIN_ROOT:-/nonexistent}/bin/h.sh\" other-default"},
  {"type":"command","command":"\"${CLAUDE_PLUGIN_DATA}/bin/h.sh\" data-var || echo data-var-failed >> \"$PROOF_HOOK_LOG\""}
]}]}}
JSON

if [ "${KS_ONLY:-0}" != 1 ]; then
  cd "$SCRATCH/work"
  step "Install the fixture and inspect reported commands"
  agent codex --version
  agent codex plugin marketplace add "$M"
  agent codex plugin add forms@ks-forms --json
  rpc "$SCRATCH/work" "$HOOKS" '
for row in r["data"]:
    for h in row["hooks"]:
        print(h["trustStatus"], "|", h["command"])
'
  rpc "$SCRATCH/work" "$HOOKS" '
for row in r["data"]:
    for h in row["hooks"]:
        trust, content = h["currentHash"].split("/")
        print("[hooks.state.%s]\ntrusted_hash = %s\ntrusted_content_hash = %s" % tuple(map(json.dumps, (h["key"], trust, content))))
' > "$SCRATCH/trust.toml"
  cat "$SCRATCH/trust.toml" >> "$SCRATCH/.codex/config.toml"

  start_fake_model "$SCRATCH/requests.log"
  for scenario in clean preexported; do
    step "Run a turn with $scenario root variables"
    AGENT_ENV="PROOF_HOOK_LOG=$SCRATCH/$scenario.log"
    if [ "$scenario" = preexported ]; then
      AGENT_ENV="$AGENT_ENV CLAUDE_PLUGIN_ROOT=/evil/claude PLUGIN_ROOT=/evil/plugin"
    fi
    codex_turn "$SCRATCH/work" 'Say hello.' > "$SCRATCH/$scenario.turn"
    LC_ALL=C sort "$SCRATCH/$scenario.log" > "$SCRATCH/$scenario.sorted"
    cat "$SCRATCH/$scenario.sorted"
  done
  cmp "$SCRATCH/clean.sorted" "$SCRATCH/preexported.sorted"
  cache=$SCRATCH/.codex/plugins/cache/ks-forms/forms/1.0.0
  test "$(grep -F -c " | $cache | $cache | UNSET | $SCRATCH/work" "$SCRATCH/clean.sorted")" -eq 11
  grep -q '^data-var-failed$' "$SCRATCH/clean.sorted"
  stop_fake_model || :
  FAKE_PID=
fi

probe_ks() (
  label=$1
  binary=$2
  SCRATCH=$RUN_ROOT/$label
  mkdir -p "$SCRATCH/work" "$SCRATCH/config"
  cp -R "$P" "$SCRATCH/config/forms"
  AGENT_ENV="KNACKSACK_CONFIG_DIR=$SCRATCH/config KNACKSACK_STATE_DIR=$SCRATCH/state KNACKSACK_CACHE_DIR=$SCRATCH/cache NO_COLOR=1"
  printf '[dependencies]\nforms = { path = "forms", agents = ["codex"] }\n' > "$SCRATCH/config/ks.toml"
  cd "$SCRATCH/work"
  step "$label: ks sync -g --trust"
  agent "$binary" sync -g --trust
  step "$label: ks doctor -g"
  rc=0
  agent "$binary" doctor -g || rc=$?
  printf 'doctor exit: %s\n' "$rc"
  if [ "$label" = after ]; then test "$rc" -eq 0; fi
  step "$label: hook trust after sync"
  rpc "$SCRATCH/work" "$HOOKS" '
for row in r["data"]:
    for h in row["hooks"]:
        print(h["trustStatus"], "|", h["command"])
' > "$SCRATCH/listing.log"
  cat "$SCRATCH/listing.log"
  if [ "$label" = after ]; then
    test "$(grep -c '^trusted |' "$SCRATCH/listing.log")" -eq 10
    test "$(grep -c '^untrusted |' "$SCRATCH/listing.log")" -eq 2
  fi
)

if [ -n "${KS_BEFORE:-}" ]; then probe_ks before "$KS_BEFORE"; fi
if [ -n "${KS_AFTER:-}" ]; then probe_ks after "$KS_AFTER"; fi
