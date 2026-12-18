#!/bin/sh
# Gate G transcript for #16 (ks adopt and ks doctor).
#
# Usage: proof/adopt-doctor.sh [path-to-ks] | proof/sync-commands-clean.sh > docs/proof/adopt-doctor.md
#
# Set DOCTOR_TEST_EXE to a built knacksack lib test binary to append the
# registry section (a test harness, not the shipped binary).
# Set ADOPT_PINS_ONLY=1 to run only the native revision and removal checks.
#
# Every real agent command runs under `env -i HOME=<scratch>` and the scratch HOME
# is printed first in the environment block. The real home is audited after each
# command that can start an agent, with the helpers from lib.sh.
set -u
PROOF_DIR=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$PROOF_DIR/.." && pwd)
. "$PROOF_DIR/lib.sh"
. "$PROOF_DIR/sync-fixtures.sh"
. "$PROOF_DIR/adopt-doctor-fixtures.sh"
KS=${1:-$REPO/target/release/ks}
SCRATCH=$(cd "$(mktemp -d)" && pwd -P)
export SCRATCH
scratch_init
CLAUDE_DIR=$(dirname "$(command -v claude)")
CODEX_DIR=$(dirname "$(command -v codex)")
AGENT_PATH=/usr/bin:/bin:$CLAUDE_DIR:$CODEX_DIR
# A PATH with only Claude Code on it, for the one-agent section.
mkdir -p "$SCRATCH/claude-only"
ln -s "$(command -v claude)" "$SCRATCH/claude-only/claude"
CLAUDE_ONLY_PATH=/usr/bin:/bin:$SCRATCH/claude-only
PTY=$PROOF_DIR/pty-answer.py
KS_PATH=$AGENT_PATH

kenv() {
  echo "env -i HOME=$1 PATH=$KS_PATH KNACKSACK_CACHE_DIR=$1/cache KNACKSACK_CONFIG_DIR=$1/config KNACKSACK_STATE_DIR=$1/state NO_COLOR=1"
}

audit_before() { home_guard_snapshot "$SCRATCH/guard.cmd.before"; }
audit_after() {
  home_guard_snapshot "$SCRATCH/guard.cmd.after"
  if diff "$SCRATCH/guard.cmd.before" "$SCRATCH/guard.cmd.after" >/dev/null; then
    echo "[real-home audit: agent config identical]"
  else
    echo "[real-home audit: CHANGED during this command]"
    diff "$SCRATCH/guard.cmd.before" "$SCRATCH/guard.cmd.after"
  fi
}

# run <args...>: ks under the scratch HOME, in the current directory, no terminal.
run() {
  printf '$ ks %s\n' "$*"
  audit_before
  # shellcheck disable=SC2046
  $(kenv "$SCRATCH") "$KS" "$@" 2>&1 </dev/null
  rc=$?
  echo "[exit $rc]"
  audit_after
  return 0
}

# ask <answers> <args...>: ks on a terminal; comma separated answers go to each [y/N] prompt.
ask() {
  answers=$1
  shift
  printf '$ ks %s   (terminal, answers: %s)\n' "$*" "$answers"
  audit_before
  # shellcheck disable=SC2046
  python3 -I "$PTY" "$answers" $(kenv "$SCRATCH") "$KS" "$@" 2>&1
  audit_after
  return 0
}

# native <command...>: an agent's own command under the scratch HOME, as a person would type it.
native() {
  printf '$ %s\n' "$*"
  audit_before
  agent "$@" 2>&1 </dev/null | grep -v -e '^HOME=' -e 'could not create PATH aliases'
  audit_after
}

# listings: what each agent says it has installed, one line per plugin.
listings() {
  echo "--- claude plugin list"
  agent claude plugin list --json 2>&1 </dev/null | grep -v '^HOME=' | python3 -I -c '
import json, sys
for p in json.load(sys.stdin):
    if p.get("id"):
        print("  %-22s %-8s %s" % (p["id"], p.get("scope"), "enabled" if p.get("enabled") else "disabled"))
'
  echo "--- codex plugin list"
  agent codex plugin marketplace list --json 2>&1 </dev/null | grep -v -e '^HOME=' -e 'PATH aliases' | python3 -I -c '
import json, sys
for market in json.load(sys.stdin)["marketplaces"]:
    name = market["name"]
    kind = (market.get("marketplaceSource") or {}).get("sourceType")
    if not name.endswith("-remote") and (kind is None or kind.lower() in ("local", "git")):
        print(name)
' | while IFS= read -r name; do
    agent codex plugin list --json --marketplace="$name" 2>&1 </dev/null | grep -v -e '^HOME=' -e 'PATH aliases' | python3 -I -c '
import json, sys
for p in json.load(sys.stdin).get("installed", []):
    print("  %-22s %s" % (p["pluginId"], "enabled" if p.get("enabled") else "disabled"))
'
  done
}

block() { printf '\n```text\n'; }
endblock() { printf '```\n'; }
heading() { printf '\n## %s\n' "$1"; }
para() { printf '\n%s\n' "$1"; }

adopt_pins() (
  set -e
  make_adopt_pins_repo
  git_rewrite
  printf '[url "ssh://fixture-adopt-pins/adopt-pins"]\n\tinsteadOf = https://example.test/adopt-pins\n' >> "$SCRATCH/.gitconfig"
  agent codex plugin marketplace add https://example.test/adopt-pins.git
  agent codex plugin add untagged@adopt-pins
  agent claude plugin marketplace add https://example.test/adopt-pins.git
  agent claude plugin install claude-adopt-fixture@adopt-pins --scope user
  wrapper=$SCRATCH/adopt-gate-bin
  real_agent=$(command -v claude)
  mkdir -p "$wrapper"
  {
    cat <<'SH'
#!/bin/sh
if [ "$1 $2 $3" = "plugin uninstall claude-adopt-fixture@adopt-pins" ]; then
  /usr/bin/python3 -I -c '
import json
import os
from pathlib import Path

home = Path(os.environ["HOME"])
settings = json.loads((home / ".claude/settings.json").read_text())
assert settings["enabledPlugins"]["claude-adopt-fixture@ks-global"] is True
(home / "enabled-at-removal").write_text("Managed copy enabled before removal\n")
' || exit 1
fi
SH
    printf 'exec "%s" "$@"\n' "$real_agent"
  } > "$wrapper/claude"
  chmod +x "$wrapper/claude"
  AGENT_ENV="KNACKSACK_CONFIG_DIR=$SCRATCH/adopt-config KNACKSACK_STATE_DIR=$SCRATCH/adopt-state KNACKSACK_CACHE_DIR=$SCRATCH/adopt-cache NO_COLOR=1"
  PATH="$wrapper:$PATH" agent "$KS" adopt -g --dry-run untagged claude-adopt-fixture
  PATH="$wrapper:$PATH" agent "$KS" adopt -g --yes --trust untagged claude-adopt-fixture
  cat "$SCRATCH/enabled-at-removal"
  agent "$KS" lock -g --locked
  commit=$(git -C "$SCRATCH/repo-work/adopt-pins" rev-parse HEAD)
  grep -F "commit = \"$commit\"" "$SCRATCH/adopt-config/ks.lock"
  test -z "$(git -C "$SCRATCH/repo-work/adopt-pins" tag)"
  claude_probe "$SCRATCH/work" claude-adopt-fixture
)

if [ "${ADOPT_PINS_ONLY:-0}" = 1 ]; then
  cd "$SCRATCH/work" || exit 1
  adopt_pins
  rc=$?
  home_check
  exit "$rc"
fi

echo "# Adopt and doctor transcript"
echo
echo "<!-- diataxis: reference -->"
echo
echo "Recorded output of the built \`ks\` binary driving the real Claude Code and Codex CLIs on macOS. Windows is covered by CI only. Every command ran from one \`env -i HOME=<scratch>\` environment, so no agent could reach the real home, and the real home's agent config was hashed before and after each command. Paths below show \`<scratch>\` for the scratch HOME."

heading "Environment"
block
echo "ks: $(agent "$KS" --version 2>&1 | sed -n '2p')"
echo "claude: $(agent claude --version 2>&1 | sed -n '2p')"
echo "codex: $(agent codex --version 2>&1 | sed -n '2p')"
echo "git: $(git --version)"
echo "machine: $(uname -sm)"
echo "scratch HOME: $SCRATCH"
endblock

make_repo plain skill 1.0.0
make_marketplace_repo
make_local_marketplace
git_rewrite
# ks derives a marketplace address from its canonical identity, which has no .git suffix.
printf '[url "ssh://fixture-mk/mk"]\n\tinsteadOf = https://example.test/mk\n' >> "$SCRATCH/.gitconfig"
mkdir -p "$SCRATCH/.codex" "$SCRATCH/work/proj" "$SCRATCH/work/solo"
cat > "$SCRATCH/.codex/config.toml" <<C
[projects."$SCRATCH/work/proj"]
trust_level = "trusted"
C
PROJ=$SCRATCH/work/proj
SOLO=$SCRATCH/work/solo

heading "1. Doctor on a healthy machine"
para "One package, \`plain\`, installed by ks into both agents. Doctor checks the project, then the global scope."
cd "$PROJ" || exit 1
block
run add plain --git https://example.test/plain.git
run doctor
run doctor -g
endblock

heading "2. Doctor with one agent installed"
para "Only Claude Code is on the PATH. The package does not list an agent, so Codex is a default target, not a requirement. Doctor reports a note with \`-v\` and no problem."
cd "$SOLO" || exit 1
KS_PATH=$CLAUDE_ONLY_PATH
block
run add plain --git https://example.test/plain.git
run doctor
run doctor -v
endblock
KS_PATH=$AGENT_PATH
cd "$PROJ" || exit 1

heading "3. Plugins installed with the agents' own commands"
para "The same marketplace is added to both agents and \`demo\` and \`notes\` are installed at user scope. \`projy\` is installed at project scope for Claude Code. \`localp\` comes from a marketplace that is a folder on disk."
block
native claude plugin marketplace add https://example.test/mk.git
native codex plugin marketplace add https://example.test/mk.git
native claude plugin install demo@mk-market --scope user
native claude plugin install notes@mk-market --scope user
native codex plugin add demo@mk-market
native codex plugin add notes@mk-market
( cd "$PROJ" && native claude plugin install projy@mk-market --scope project )
native claude plugin marketplace add "$SCRATCH/localmk"
native claude plugin install localp@local-market --scope user
listings
endblock

heading "4. Doctor sees them"
block
run doctor -g
run doctor -g -v
endblock

heading "5. Adopt: dry run"
para "The dry run changes nothing. It shows, for each plugin, where it came from, what \`ks.toml\` would get, and why a plugin cannot be adopted."
block
run adopt -g --dry-run
echo "--- ks.toml after the dry run"
ls "$SCRATCH/config" 2>&1
endblock

heading "6. Adopt: decline"
block
ask n adopt -g demo
listings
endblock

heading "7. Adopt: a local-folder plugin is refused"
block
run adopt -g --dry-run localp
endblock

heading "8. Adopt: the full run, the journal and a recovery"
para "Everything adoptable at user scope. After the answer, ks installs its copy, checks it, and only then removes the agent's own copy. Each removal is written to the journal first."
block
ask y adopt -g
echo "--- ks.toml (global)"
cat "$SCRATCH/config/ks.toml"
echo "--- journal"
cat "$SCRATCH/state/adopt-journal.jsonl"
listings
run list -g
run doctor -g
endblock
para "A removal is undone with the reinstall command in the journal. Here is that command for \`demo\` on Claude Code, then doctor on the result."
block
native claude plugin install demo@mk-market --scope user
run doctor -g
endblock

heading "9. Adopt: a project-scope plugin"
para "Claude Code keeps project-scope plugins in the committed \`.claude/settings.json\`. Removing the agent's copy edits that file, so adopt asks for each plugin and names it. The first run declines the removal; the second approves it."
cd "$PROJ" || exit 1
block
echo "--- .claude/settings.json before"
cat .claude/settings.json
ask "y;n" adopt
echo "--- .claude/settings.json after the declined removal"
cat .claude/settings.json
ask "y;y" adopt
echo "--- .claude/settings.json after the approved removal"
cat .claude/settings.json
echo "--- ks.toml"
cat ks.toml
endblock

heading "10. Doctor repairs a damaged install"
para "The native copy reinstalled in section 8 is removed again, so the machine is clean. Then a generated plugin folder is deleted. Doctor says what is wrong, \`--fix\` rebuilds it from the lock, and a second run finds nothing."
block
native claude plugin uninstall demo@mk-market --scope user --keep-data
owner=$(grep -l "\"project_root\": \"$PROJ\"" "$SCRATCH"/state/agents/claude/*/owner.json | head -1)
gen=$(find "$(dirname "$owner")" -type d -path '*plugins*' -name plain 2>/dev/null | head -1)
echo "deleting: ${gen#"$SCRATCH"/}"
[ -n "$gen" ] || echo "(no generated plugin folder found)"
rm -rf "$gen"
run doctor
run doctor --fix
run doctor
endblock

heading "11. Doctor offline"
block
run doctor --offline
endblock

if [ -n "${DOCTOR_TEST_EXE:-}" ]; then
  heading "12. Doctor and the registry (test harness, not the shipped binary)"
  para "The release binary speaks HTTPS only, so this section comes from an ignored test that serves a signed sample registry over loopback HTTP and runs the real doctor command in process. The lock names \`example\` 1.1.0, which the registry yanked, and \`risky\` 1.0.0, which it took down as malware."
  block
  D=$(mktemp -d)
  mkdir -p "$D/bin" "$D/home"
  env -i HOME="$D/home" PATH="$D/bin" NO_COLOR=1 COLUMNS=80 KNACKSACK_CONFIG_DIR="$D/config" KNACKSACK_CACHE_DIR="$D/cache" KNACKSACK_STATE_DIR="$D/state" \
    "$DOCTOR_TEST_EXE" --ignored --nocapture --test-threads=1 doctor_registry_transcript 2>&1 | grep -v -e '^running 1 test' -e '^test ' -e '^test result' -e '^ok$' -e '^$' -e '^## '
  rm -rf "$D"
  endblock
fi
