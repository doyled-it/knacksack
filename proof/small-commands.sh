#!/bin/sh
# Gate G transcript for #82 (ks init, ks cache clean, ks completions).
#
# Usage: proof/small-commands.sh [path-to-ks] | proof/sync-commands-clean.sh > docs/proof/small-commands.md
#
# Every real agent command runs under `env -i HOME=<scratch>` and the scratch HOME
# is printed first in the environment block. The real home is audited after each
# command with the helpers from lib.sh.
set -u
PROOF_DIR=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$PROOF_DIR/.." && pwd)
. "$PROOF_DIR/lib.sh"
. "$PROOF_DIR/sync-fixtures.sh"
KS=${1:-$REPO/target/release/ks}
KS=$(cd "$(dirname "$KS")" && pwd)/$(basename "$KS")
KNACKSACK=$(dirname "$KS")/knacksack
SCRATCH=$(cd "$(mktemp -d)" && pwd -P)
export SCRATCH
# Listings and other harness files live outside the scratch HOME, so they never show up in a comparison.
W=$(cd "$(mktemp -d)" && pwd -P)
scratch_init
CLAUDE_DIR=$(dirname "$(command -v claude)")
AGENT_PATH=/usr/bin:/bin:$CLAUDE_DIR
PATH=$AGENT_PATH
export PATH

kenv() {
  echo "env -i HOME=$SCRATCH PATH=$AGENT_PATH KNACKSACK_CACHE_DIR=${CACHE_DIR:-$SCRATCH/cache} KNACKSACK_CONFIG_DIR=$SCRATCH/config KNACKSACK_STATE_DIR=$SCRATCH/state NO_COLOR=1 COLUMNS=80 GIT_TERMINAL_PROMPT=0"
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
  $(kenv) "$KS" "$@" 2>&1 </dev/null
  rc=$?
  echo "[exit $rc]"
  audit_after
  return 0
}

# ksplain <args...>: ks with no environment changes and no audit (no agent starts), shown as `ks <args>`.
ksplain() {
  printf '$ ks %s\n' "$*"
  "$KS" "$@" 2>&1
  echo "[exit $?]"
}

# tree <dir>: the entries under <dir>, one level of detail, without the harness's own files.
tree() {
  (cd "$1" && find . -mindepth 1 -maxdepth "${2:-2}" -not -name 'guard.*' -not -name '.stamp' | sort)
}

block() { printf '\n```text\n'; }
endblock() { printf '```\n'; }
heading() { printf '\n## %s\n' "$1"; }
para() { printf '\n%s\n' "$1"; }

echo "# Small commands transcript"
echo
echo "<!-- diataxis: reference -->"
echo
echo "Recorded output of the built \`ks\` binary for \`ks init\`, \`ks cache clean\` and \`ks completions\` on macOS. Windows and Linux are covered by CI only. Every command ran from one \`env -i HOME=<scratch>\` environment, so nothing could reach the real home, and the real home's agent config was hashed before and after each command that can start an agent. Paths below show \`<scratch>\` for the scratch HOME."

heading "Environment"
block
echo "ks: $("$KS" --version 2>&1 | head -1)"
echo "claude: $(claude --version 2>&1 | head -1)"
echo "git: $(git --version)"
echo "machine: $(uname -sm)"
echo "bash: $(/bin/bash --version | head -1)"
echo "zsh: $(/bin/zsh --version)"
echo "scratch HOME: $SCRATCH"
endblock

make_repo hooky hooky 1.0.0
# The shared fixture names the plugin folder the Codex way, which Claude Code does not expand.
# This hook uses Claude Code's variable so it runs, and prints a line the session records.
sed -i.bak 's/\${PLUGIN_ROOT}/${CLAUDE_PLUGIN_ROOT}/' "$SCRATCH/repo-work/hooky/hooks/hooks.json"
rm -f "$SCRATCH/repo-work/hooky/hooks/hooks.json.bak"
fixture_release "$SCRATCH/repo-work/hooky" 1.0.1
make_repo plain skill 1.0.0
for n in a b c d; do make_repo "race$n" skill 1.0.0; done
git_rewrite
mkdir -p "$SCRATCH/work"

# ---------------------------------------------------------------- ks init
heading "1. ks init"
para "A project folder is a Git repository, so the search for a parent project stops there."
mkdir -p "$SCRATCH/work/proj" "$SCRATCH/work/pkg"
git init -q "$SCRATCH/work/proj"
block
cd "$SCRATCH/work/proj" || exit 1
run init
echo '$ cat ks.toml'
cat ks.toml
echo '$ ls -A'
ls -A
endblock

para "A second run and a manifest that describes a package. Both are refused, and the files are unchanged."
block
cp ks.toml "$W/ks.toml.before"
run init
cmp ks.toml "$W/ks.toml.before" && echo "ks.toml is byte for byte the same"
cd "$SCRATCH/work/pkg" || exit 1
printf '[package]\nname = "sample"\nversion = "0.1.0"\n' > ks.toml
run init
cat ks.toml
endblock

para "A subfolder of a project, a dangling link, a leftover lock, the home folder and the global manifest."
block
mkdir -p "$SCRATCH/work/proj/tools"
cd "$SCRATCH/work/proj/tools" || exit 1
run init
ls -A
mkdir -p "$SCRATCH/work/linked" && cd "$SCRATCH/work/linked" || exit 1
git init -q .
ln -s "$SCRATCH/nowhere" ks.toml
run init
ls -l ks.toml | sed 's/.* ks.toml/ks.toml/'
mkdir -p "$SCRATCH/work/orphan" && cd "$SCRATCH/work/orphan" || exit 1
git init -q .
printf 'version = 1\n' > ks.lock
run init
ls -A
cd "$SCRATCH" || exit 1
run init
run init -g
echo '$ cat <scratch>/config/ks.toml'
cat "$SCRATCH/config/ks.toml"
run init -g
endblock

para "JSON output, and quiet."
block
mkdir -p "$SCRATCH/work/json" && cd "$SCRATCH/work/json" || exit 1
git init -q .
run init --json
rm ks.toml
run init -q
endblock

# ----------------------------------------------------------- ks cache clean
heading "2. ks cache clean"
para "A project that installs \`hooky\` (a skill, a hook and an MCP server) for Claude Code. Claude Code starts a session and runs the hook before and after the clean."
mkdir -p "$SCRATCH/work/app"
cd "$SCRATCH/work/app" || exit 1
block
run add hooky --git https://example.test/hooky.git --agent claude --trust
echo '$ du -sk <scratch>/cache; ls <scratch>/cache'
du -sk "$SCRATCH/cache" | sed "s#$SCRATCH#<scratch>#"
ls "$SCRATCH/cache"
echo '--- Claude Code session before the clean'
claude_probe "$SCRATCH/work/app" hooky
audit_after
endblock

para "The dry run changes nothing. The clean frees the space and leaves lock files and the cache folder. A second clean finds nothing."
block
tree "$SCRATCH/cache" 1 > "$W/cache.before"
run cache clean --dry-run
tree "$SCRATCH/cache" 1 | diff "$W/cache.before" - && echo "cache folder listing unchanged by --dry-run"
run cache clean -v
echo '$ find <scratch>/cache -type f | sort'
find "$SCRATCH/cache" -type f | sort | sed "s#$SCRATCH#<scratch>#"
run cache clean
endblock

para "The installed plugin still loads in Claude Code, the hook runs, and a sync with nothing to change is a no-op. Doctor reports what it can and cannot check without the cache."
block
echo '--- Claude Code session after the clean'
claude_probe "$SCRATCH/work/app" hooky
audit_after
run sync --locked
run doctor
endblock

para "The next change fetches again. Adding \`plain\` needs the network (a local Git server here), and so does a repair."
block
run add plain --git https://example.test/plain.git --agent claude
run sync --locked
endblock

para "A wrong KNACKSACK_CACHE_DIR. First the home folder, which here holds the agent state, the config folder and the state folder. The listing is taken before and after, and the two are compared."
block
tree "$SCRATCH" 3 > "$W/home.before"
echo '$ find <scratch> -maxdepth 3 | wc -l'
wc -l < "$W/home.before" | tr -d ' '
( CACHE_DIR=$SCRATCH; run cache clean )
( CACHE_DIR=$SCRATCH; run cache clean --dry-run --json )
tree "$SCRATCH" 3 > "$W/home.after"
diff "$W/home.before" "$W/home.after" && echo "home folder listing identical before and after ($(wc -l < "$W/home.after" | tr -d ' ') entries)"
endblock

para "The state folder itself, a folder inside it, and a symbolic link that points at it."
block
echo '$ find <scratch>/state | sort   (before)'
find "$SCRATCH/state" | sort | sed "s#$SCRATCH#<scratch>#" > "$W/state.before"
cat "$W/state.before"
( CACHE_DIR=$SCRATCH/state; run cache clean )
( CACHE_DIR=$SCRATCH/state/agents; run cache clean )
ln -s "$SCRATCH/state" "$SCRATCH/work/cache-link"
( CACHE_DIR=$SCRATCH/work/cache-link; run cache clean )
echo '$ find <scratch>/state | sort   (after)'
find "$SCRATCH/state" | sort | sed "s#$SCRATCH#<scratch>#" > "$W/state.after"
diff "$W/state.before" "$W/state.after" && echo "state folder listing identical before and after ($(wc -l < "$W/state.after" | tr -d ' ') entries)"
endblock

para "A folder \`ks\` did not create. It holds a Git checkout and a note, and it is only ever touched where the shapes match."
block
mkdir -p "$SCRATCH/odd/git/project/src" "$SCRATCH/odd/store"
echo mine > "$SCRATCH/odd/notes.txt"
echo mine > "$SCRATCH/odd/git/project/src/main.rs"
tree "$SCRATCH/odd" 4 > "$W/odd.before"
( CACHE_DIR=$SCRATCH/odd; run cache clean -v )
tree "$SCRATCH/odd" 4 | diff "$W/odd.before" - && echo "folder identical before and after"
endblock

para "Another ks at the same time. A project lists four Git packages. A background loop runs \`ks cache clean\` every 50 ms while \`ks lock\` and \`ks sync\` run against it, up to six rounds. A round can fail when the clean removes a repository that the lock is reading. The checks are that a later run converges and that the final state is whole."
mkdir -p "$SCRATCH/work/race"
cd "$SCRATCH/work/race" || exit 1
git init -q .
"$KS" init >/dev/null 2>&1
{
  echo '[dependencies]'
  for n in a b c d; do echo "race$n = { git = \"https://example.test/race$n.git\" }"; done
} > ks.toml
rm -f "$W/clean.stop" "$W/clean.log"
(
  while [ ! -e "$W/clean.stop" ]; do
    # shellcheck disable=SC2046
    $(kenv) "$KS" cache clean >> "$W/clean.log" 2>&1
    echo "exit $?" >> "$W/clean.log"
    sleep 0.05
  done
) &
LOOP=$!
block
cat ks.toml
round=0
while [ "$round" -lt 6 ]; do
  round=$((round + 1))
  echo "--- round $round (clean loop running)"
  run lock
  lockrc=$rc
  run sync --agent claude
  syncrc=$rc
  if [ "$lockrc" -eq 0 ] && [ "$syncrc" -eq 0 ]; then break; fi
done
touch "$W/clean.stop"
wait "$LOOP"
echo "--- clean loop stopped"
echo "clean runs while the rounds ran: $(grep -c '^exit ' "$W/clean.log"), exit codes: $(grep '^exit ' "$W/clean.log" | sort | uniq -c | tr -s ' ' | tr '\n' ';')"
echo "--- converge: the same commands with no clean running"
run lock
run sync --agent claude
run lock --locked
run sync --locked --agent claude
run list
run doctor
endblock

# ---------------------------------------------------------- ks completions
heading "3. ks completions"
block
cd "$SCRATCH" || exit 1
for shell in bash elvish fish powershell zsh; do
  "$KS" completions "$shell" > "$W/completions.$shell" 2> "$W/completions.err"
  rc=$?
  printf '$ ks completions %s   [exit %s, %s lines, stderr %s bytes]\n' "$shell" "$rc" "$(wc -l < "$W/completions.$shell" | tr -d ' ')" "$(wc -c < "$W/completions.err" | tr -d ' ')"
  "$KNACKSACK" completions "$shell" | cmp - "$W/completions.$shell" && echo "  knacksack completions $shell prints the same text"
done
echo '$ ks completions zsh | head -3'
"$KS" completions zsh | head -3
echo "[exit ${?}]"
echo '$ ks completions bash | head -1 ; echo "${PIPESTATUS[0]}"   (closed pipe)'
/bin/bash -c "\"$KS\" completions bash | head -1; echo \"ks exit: \${PIPESTATUS[0]}\""
ksplain completions
ksplain completions tcsh
echo '$ ks completions bash --json | cmp - completions.bash'
"$KS" completions bash --json | cmp - "$W/completions.bash" && echo "same text as without --json"
endblock

para "The install line for bash, in the macOS system bash 3.2. \`source <(...)\` does not work there and \`eval\` does. Then Tab completion is exercised through bash's own completion function."
block
echo '$ /bin/bash -c '"'"'source <(ks completions bash); complete -p ks'"'"
/bin/bash -c "source <($KS completions bash); complete -p ks" 2>&1 | sed "s#$SCRATCH#<scratch>#g"
echo '$ /bin/bash -c '"'"'eval "$(ks completions bash)"; complete -p ks knacksack'"'"
/bin/bash -c "eval \"\$($KS completions bash)\"; complete -p ks knacksack" 2>&1
echo '$ ask the completion function what it would offer (arguments are command, current word, previous word)'
/bin/bash -c "
eval \"\$($KS completions bash)\"
try() { COMP_WORDS=(\"\$@\"); COMP_CWORD=\$((\$# - 1)); COMP_LINE=\"\$*\"; COMP_POINT=\${#COMP_LINE}; fn=_\$1; \$fn \"\$1\" \"\${COMP_WORDS[COMP_CWORD]}\" \"\${COMP_WORDS[COMP_CWORD-1]}\"; echo \"\$* [Tab] -> \${COMPREPLY[*]}\"; }
try ks ca
try knacksack cache cl
try ks cache clean --d
try ks completions ''
try ks init -
try ks __s
"
endblock

para "The install line for zsh, after compinit, in a scratch HOME."
block
mkdir -p "$SCRATCH/zhome"
echo '$ zsh -f -c '"'"'autoload -Uz compinit && compinit -d $HOME/.zcompdump; eval "$(ks completions zsh)"; print $_comps[ks] $_comps[knacksack]'"'"
env -i HOME="$SCRATCH/zhome" PATH="$AGENT_PATH:$(dirname "$KS")" /bin/zsh -f -c "autoload -Uz compinit && compinit -u -d \$HOME/.zcompdump; eval \"\$(ks completions zsh)\"; print \$_comps[ks] \$_comps[knacksack]"
echo '$ zsh -n completions.zsh   (syntax check of the saved script)'
/bin/zsh -n "$W/completions.zsh" && echo "syntax ok"
echo '$ bash -n completions.bash   (syntax check of the saved script)'
/bin/bash -n "$W/completions.bash" && echo "syntax ok"
for shell in fish pwsh elvish; do
  if command -v "$shell" >/dev/null 2>&1; then echo "$shell: found"; else echo "$shell: not installed on this machine, not run"; fi
done
endblock

echo
echo "[real-home audit after the whole run]"
home_guard_snapshot "$SCRATCH/guard.after"
if diff "$SCRATCH/guard.before" "$SCRATCH/guard.after" >/dev/null; then echo "agent config in the real home: identical before and after"; else echo "agent config in the real home: CHANGED"; fi
echo "files newer than the pre-run stamp in the places ks would write in the real home (expect none):"
found=0
for dir in .config/knacksack .cache/knacksack .local/share/knacksack "Library/Caches/knacksack" "Library/Application Support/knacksack" ks.toml ks.lock; do
  if [ -e "$REAL_HOME/$dir" ]; then
    hits=$(find "$REAL_HOME/$dir" -newer "$SCRATCH/.stamp" 2>/dev/null)
    [ -n "$hits" ] && { echo "$hits"; found=1; }
  fi
done
[ "$found" -eq 0 ] && echo "none"
