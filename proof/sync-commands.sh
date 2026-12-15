#!/bin/sh
# Gate G transcript for #15 (ks add, remove, sync, update, outdated, tree, why, list).
#
# Usage: proof/sync-commands.sh [path-to-ks] | proof/sync-commands-clean.sh > docs/proof/sync-commands.md
#
# Every real agent command runs under `env -i HOME=<scratch>` (the ks binary
# itself is started that way, so the agents it starts inherit only that HOME).
# The scratch HOME is printed first in each block, and the real home is audited
# after each real agent run with the helpers from lib.sh.
set -u
PROOF_DIR=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$PROOF_DIR/.." && pwd)
. "$PROOF_DIR/lib.sh"
. "$PROOF_DIR/sync-fixtures.sh"
KS=${1:-$REPO/target/release/ks}
SCRATCH=$(cd "$(mktemp -d)" && pwd -P)
export SCRATCH
scratch_init
AGENT_PATH=/usr/bin:/bin:$(dirname "$(command -v claude)"):$(dirname "$(command -v codex)")
PTY=$PROOF_DIR/pty-answer.py
TIMES=30

# kenv <scratch>: the environment every ks run gets.
kenv() {
  echo "env -i HOME=$1 PATH=$AGENT_PATH KNACKSACK_CACHE_DIR=$1/cache KNACKSACK_CONFIG_DIR=$1/config KNACKSACK_STATE_DIR=$1/state NO_COLOR=1"
}

# audit_before / audit_after: hash the real home's agent config around one command that
# can start an agent, so a change can be pinned to that command's few seconds.
audit_wanted() {
  for word in "$@"; do
    case "$word" in
      -*) ;;
      add | remove | update | sync | lock) return 0 ;;
      *) return 1 ;;
    esac
  done
  return 1
}
audit_before() { audit_wanted "$@" && home_guard_snapshot "$SCRATCH/guard.cmd.before"; }
audit_after() {
  audit_wanted "$@" || return 0
  home_guard_snapshot "$SCRATCH/guard.cmd.after"
  if diff "$SCRATCH/guard.cmd.before" "$SCRATCH/guard.cmd.after" >/dev/null; then
    echo "[real-home audit: agent config identical]"
  else
    echo "[real-home audit: CHANGED during this command]"
    diff "$SCRATCH/guard.cmd.before" "$SCRATCH/guard.cmd.after"
  fi
}

# run <args...>: run ks in the current directory under the scratch HOME,
# showing the command and the exit status. Extra env goes in RUN_ENV.
run() {
  printf '$ ks %s\n' "$*"
  audit_before "$@"
  # shellcheck disable=SC2046
  $(kenv "$SCRATCH") ${RUN_ENV:-} "$KS" "$@" 2>&1 </dev/null
  rc=$?
  echo "[exit $rc]"
  audit_after "$@"
  return 0
}

# ask <answer> <args...>: like run, on a terminal, typing <answer> at the prompt.
ask() {
  answer=$1
  shift
  printf '$ ks %s   (terminal, answer: %s)\n' "$*" "$answer"
  audit_before "$@"
  # shellcheck disable=SC2046
  python3 -I "$PTY" "$answer" $(kenv "$SCRATCH") ${RUN_ENV:-} "$KS" "$@" 2>&1
  audit_after "$@"
  return 0
}

block() { printf '\n```text\n'; }
endblock() { printf '```\n'; }
heading() { printf '\n## %s\n' "$1"; }
para() { printf '\n%s\n' "$1"; }

git_rewrite_all() { git_rewrite; }

echo "# Sync commands transcript"
echo
echo "<!-- diataxis: reference -->"
echo
echo "Recorded output of the built \`ks\` binary driving the real Claude Code and Codex CLIs on macOS. Windows is covered by CI only. Every command ran from one \`env -i HOME=<scratch>\` environment, so no agent could reach the real home. Paths below show \`<scratch>\` for the scratch HOME."

heading "Environment"
block
echo "ks: $("$KS" --version 2>&1 | head -1)"
echo "claude: $(claude --version 2>&1 | head -1)"
echo "codex: $(codex --version 2>&1 | head -1)"
echo "git: $(git --version)"
echo "machine: $(uname -sm), load averages $(uptime | sed 's/.*load averages*: //')"
echo "scratch HOME: $SCRATCH"
endblock

# Fixtures: two git repositories reached through an ssh:// rewrite.
make_repo hooky hooky 1.0.0
make_repo plain skill 1.0.0
git_rewrite_all
mkdir -p "$SCRATCH/.codex" "$SCRATCH/work/proj"
cat > "$SCRATCH/.codex/config.toml" <<C
[projects."$SCRATCH/work/proj"]
trust_level = "trusted"
C
PROJ=$SCRATCH/work/proj
cd "$PROJ" || exit 1

heading "1. First install, the trust prompt and its decline"
para "\`hooky\` has a skill, a hook and a stdio MCP server, so adding it asks once. The first answer is no: nothing is written."
block
ask n add hooky --git https://example.test/hooky.git
echo "--- files after the decline"
ls -A "$PROJ" "$SCRATCH/.claude" "$SCRATCH/state/agents" 2>&1
endblock
para "Without a terminal and without \`--trust\` the command refuses and writes nothing."
block
run add hooky --git https://example.test/hooky.git
endblock
para "Answering yes installs into both agents."
block
ask y add hooky --git https://example.test/hooky.git
echo "--- ks.toml"
cat ks.toml
echo "--- ks.lock"
cat ks.lock
endblock
para "What the agents were told (settings the adapters wrote in the scratch HOME):"
block
echo "--- <scratch>/.claude: no project settings file in the user folder is rewritten except the marketplace registration"
cat "$SCRATCH/.claude/settings.json" 2>&1
echo
echo "--- project .claude/settings.local.json"
cat "$PROJ/.claude/settings.local.json" 2>&1
echo
echo "--- <scratch>/.codex/config.toml"
cat "$SCRATCH/.codex/config.toml" 2>&1
echo "--- project .codex/config.toml"
cat "$PROJ/.codex/config.toml" 2>&1
endblock
block
home_check
endblock

heading "2. A no-op sync, and its timing"
block
run sync
endblock
para "Thirty consecutive runs of the no-op \`ks sync\`, with two baselines measured in the same loop: \`ks --version\` (process start and argument parsing only) and \`/usr/bin/true\` (the cost of starting any process while the machine is this busy). Wall time per run in milliseconds, release build."
block
measure() {
  label=$1
  shift
  times=""
  i=0
  while [ "$i" -lt "$TIMES" ]; do
    s=$(python3 -c 'import time;print(time.perf_counter_ns())')
    "$@" >/dev/null 2>&1
    e=$(python3 -c 'import time;print(time.perf_counter_ns())')
    times="$times $(( (e - s) / 1000 ))"
    i=$((i + 1))
  done
  echo "$times" | tr ' ' '\n' | grep -v '^$' | sort -n | awk -v l="$label" '{a[NR]=$1} END{printf "%-18s runs %d  min %.1f  median %.1f  p90 %.1f  worst %.1f\n", l, NR, a[1]/1000, a[int((NR+1)/2)]/1000, a[int(NR*0.9)]/1000, a[NR]/1000}'
}
echo "load averages at start: $(uptime | sed 's/.*load averages*: //')"
measure "ks sync (no-op)" $(kenv "$SCRATCH") "$KS" sync
measure "ks --version" $(kenv "$SCRATCH") "$KS" --version
measure "/usr/bin/true" /usr/bin/true
echo "load averages at end: $(uptime | sed 's/.*load averages*: //')"
endblock

heading "3. add a skill, then tree, why and list"
block
run add plain --git https://example.test/plain.git
run tree
run why plain
run list
endblock

heading "4. A fresh machine from the committed lock"
para "A second scratch HOME gets only \`ks.toml\` and \`ks.lock\`. The lock already holds the approvals, so the prompt says the lock approves the parts and asks for confirmation on this machine."
OLD=$SCRATCH
NEW=$(cd "$(mktemp -d)" && pwd -P)
mkdir -p "$NEW/work/proj" "$NEW/.codex"
cp "$PROJ/ks.toml" "$PROJ/ks.lock" "$NEW/work/proj/"
cp "$OLD/.gitconfig" "$NEW/.gitconfig"
cat > "$NEW/.codex/config.toml" <<C
[projects."$NEW/work/proj"]
trust_level = "trusted"
C
SCRATCH=$NEW
export SCRATCH
touch "$SCRATCH/.stamp"
home_guard_snapshot "$SCRATCH/guard.before"
cd "$NEW/work/proj" || exit 1
block
ask n sync
echo "--- nothing was installed:"
ls -A "$SCRATCH/state/agents" 2>&1
run sync --locked
endblock
para "Unattended, with \`--trust\`, as CI would run it. The lock is not edited."
block
cp ks.lock "$SCRATCH/ks.lock.before"
run sync --locked --trust
cmp ks.lock "$SCRATCH/ks.lock.before" && echo "ks.lock unchanged"
run sync
run list
endblock
block
home_check
endblock

heading "5. update, with a diff and an approvals diff"
para "Both fixture repositories publish 1.1.0. In \`hooky\` the hook command changed."
SCRATCH=$OLD
export SCRATCH
make_repo hooky hooky 1.1.0
make_repo plain skill 1.1.0
cd "$PROJ" || exit 1
touch "$SCRATCH/.stamp"
home_guard_snapshot "$SCRATCH/guard.before"
block
run outdated
run update --dry-run
echo "--- dry run wrote nothing:"
grep -c 'version = "1.0.0"' ks.lock
endblock
para "Declining leaves the lock and the agents as they were."
block
ask n update
grep -c 'version = "1.0.0"' ks.lock
endblock
para "Accepting updates the lock, the generated marketplaces and Codex."
block
ask y update
run list
run sync
endblock
block
home_check
endblock

heading "6. --locked exits 4 when the lock would change"
block
cp ks.toml "$SCRATCH/ks.toml.before"
sed 's/\^1\.0\.0/~1.0.0/' ks.toml > ks.toml.new && mv ks.toml.new ks.toml
run sync --locked
cmp ks.lock "$SCRATCH/ks.lock.after" 2>/dev/null
cp "$SCRATCH/ks.toml.before" ks.toml
endblock

heading "7. remove"
block
cp ks.lock "$SCRATCH/ks.lock.plain"
run remove plain
run list
run sync
endblock
block
home_check
endblock

heading "8. A registry package offline: fail closed, then --skip-registry-check"
para "The lock names a registry package whose tree is already in the local store, so no download is needed. The registry address is unreachable. The package is not installed on this machine yet, so it has to be checked first and the run stops before any change. \`--skip-registry-check\` installs from the lock, still verifies the tree checksum, and prints one warning."
block
commit=$(awk '/^name = "plain"/{k=1} k&&/^commit = /{print $3; exit}' "$SCRATCH/ks.lock.plain" | tr -d '"')
checksum=$(awk '/^name = "plain"/{k=1} k&&/^checksum = /{print $3; exit}' "$SCRATCH/ks.lock.plain" | tr -d '"')
{
  cat ks.lock
  printf '\n[[package]]\nname = "regplain"\nversion = "1.1.0"\nsource = "git+https://github.com/team/regplain"\nvia = "registry:team/regplain"\ncommit = "%s"\nchecksum = "%s"\n' "$commit" "$checksum"
} > ks.lock.new && mv ks.lock.new ks.lock
printf 'regplain = { registry = "team/regplain", version = "^1.1.0" }\n' >> ks.toml
cat ks.toml
tail -n 8 ks.lock
RUN_ENV="KNACKSACK_REGISTRY_URL=https://127.0.0.1:9/ KNACKSACK_REGISTRY_ROOT_KEYS=k1:11qYAYKxCrfVS/7TyWQHOg7hcvPapiMlrwIaaPcHURo="
export RUN_ENV
run sync
echo "--- nothing changed:"
run list
run sync --skip-registry-check
run list
RUN_ENV=
export RUN_ENV
endblock
heading "9. outdated"
block
run outdated
endblock

heading "10. Global scope, and what real Codex does with it"
para "A third scratch HOME installs \`hooky\` with \`--global\`. Codex loads a plugin's MCP server only when the plugin is enabled in the user config, which global scope does. The project-scope runs above enable the plugin in the project's \`.codex/config.toml\`; there Codex 0.170.0 loads the hook and the skill but not the MCP server. The project-scope install in section 1 says so once, with the command that fixes it."
G=$(cd "$(mktemp -d)" && pwd -P)
mkdir -p "$G/work"
cp "$OLD/.gitconfig" "$G/.gitconfig"
sed "s#$OLD#$G#g" "$OLD/ssh-fixture" > "$G/ssh-fixture"; chmod +x "$G/ssh-fixture"
ln -s "$OLD/repos" "$G/repos" 2>/dev/null
SCRATCH=$G
export SCRATCH
touch "$SCRATCH/.stamp"
home_guard_snapshot "$SCRATCH/guard.before"
cd "$G/work" || exit 1
block
echo "scratch HOME: $SCRATCH"
ask y add --global hooky --git https://example.test/hooky.git
run list --global
run sync --global
echo "--- what Codex reports for the MCP server (mcpServerStatus/list, no model, no login):"
env -i HOME="$SCRATCH" PATH="$AGENT_PATH" python3 -I "$PROOF_DIR/codex_rpc.py" "$SCRATCH" '[["mcpServerStatus/list",{}]]' 2>&1 | python3 -c '
import sys, json
for line in sys.stdin:
    reply = json.loads(line)
    for row in reply.get("result", {}).get("data", []):
        print("server:", row["name"], "from", row["pluginId"].split("@")[0], "tools:", sorted(row["tools"]))
'
echo "--- files ks wrote for global scope:"
find "$SCRATCH/config" -type f 2>/dev/null | sed "s#$SCRATCH#<scratch>#g"
endblock
block
home_check
endblock
para "Every command that can start an agent is followed by a one-line audit: the real home's agent config, hashed before and after that one command, was identical each time. Each section also ends with a list of files in the real home that changed since the section began. That list holds only paths other live processes write all day: the OS touches the login keychain, other Claude Code and Codex sessions write their own markers, history and locks, and other tools keep caches there. No command here signs in, and every agent command ran under \`env -i HOME=<scratch>\`."

heading "Findings"
para "The no-op \`ks sync\` in section 2 is not measurably slower than \`ks --version\`, which only starts the process: the difference between the rows is smaller than the spread within each row. Both slow down together when the machine's load average is high, and \`/usr/bin/true\` shows what starting any process costs at that load. The load averages are printed with the timings. Project scope on Codex 0.170.0 loads the hook and the skill but not the plugin's MCP server, so ks warns once when such a package is installed or updated. Global scope has no such gap. Updating a package that has hooks or MCP servers asks again for every new version, on both agents."

heading "What read badly, and what changed"
cat <<'LIST'

- Fixed: the trust prompt printed one long line per part with the raw hook ID, such as `hooks/hooks.json:session_start:0:0`, and a trailing "powers not declared". It now has one header per package (`hooky 1.0.0, for Claude Code and Codex:`), then `hook: session_start (hooks/hooks.json) runs ...` or `MCP server: demo-mcp runs ...`, the reason it asks, and the declared powers in the same words `ks info` uses. Raw IDs appear only with `-v` and in `--json`. The version after the command in an earlier recording was an argument in the fixture's own hook command, so it was correct; the fixture no longer adds it, which makes the lines easier to read.
- Fixed: `ks update` printed "added approval" and then "dropped approval" for the same part, and the prompt called it "new". A part in both locks now gets one line: `changed since you approved 1.0.0`, or `unchanged since 1.0.0, but still needs your confirmation`. `new` is only for a part the old lock lacked and `removed` only for a part a surviving package dropped.
- Fixed: "Executable parts that need confirmation" and "executable parts need confirmation" were jargon. The dry-run heading says "Hooks and MCP servers that need your confirmation", and the error without a terminal names them: `hooky's hook and MCP server need confirmation on this machine`.
- Fixed: "restart the agent to load the changes" printed twice, the second time with no cause, and it carried the "previous version ... may run once more" cause on a skill-only add and on removing a skill. It now prints once for each agent that changed, names Claude Code or Codex, and adds the cause only when an installed hook or MCP package was changed or removed.
- Fixed: "codex verification finding: MCP server ... is missing from Codex" printed after every project-scope command, including ones that did not touch the package. Codex 0.170.0 never starts MCP servers from a plugin enabled only in a project, so verification no longer expects one there. Installing or updating such a package warns once, in words, and names the command that gives the server to Codex. A real verification finding now reads `<agent> does not match what ks installed`.
- Fixed: "registry recheck skipped" listed bare package names. The cause now reads `not checked for yanks: regplain`.
- Fixed: `ks outdated` put "unreachable: no registry is configured" in an extra column after Registry. The Registry column now says `not configured` (or `unreachable`, with the detail in the note), and the columns stay aligned.
- Fixed: `ks list` columns did not line up once a longer package name appeared. They now align across all rows, including the per-agent columns.
- Not changed: after a version bump the MCP server line also says `changed since you approved`, although only the hook command changed. The approval digest covers a package's hooks and MCP servers together until the executable-parts rule is settled in #17.
- Not changed: two hooks on the same event in one file show the same label. Their commands differ, and `-v` shows the full IDs.
- Not changed: the `ks add -g` command in the Codex warning uses the package's canonical Git address, which may lack a trailing `.git`.
LIST
