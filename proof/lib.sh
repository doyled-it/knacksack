#!/bin/sh
# Shared helpers for the proof scripts. Source this file; do not run it.
#
# Every real agent command runs through `agent`, which starts it from one
# `env -i HOME=<scratch> ...` command that refuses to run unless HOME is the
# scratch directory, and prints HOME first.

PROOF_DIR=${PROOF_DIR:?set PROOF_DIR to the proof directory before sourcing lib.sh}
REAL_HOME=${REAL_HOME:-$HOME}

# Set up (or reuse) the scratch HOME and the pre-run stamp.
scratch_init() {
  if [ -z "${SCRATCH:-}" ]; then
    SCRATCH=$(mktemp -d)
  fi
  case "$SCRATCH" in "" | / | "$REAL_HOME") echo "no scratch directory; not running" >&2; exit 1 ;; esac
  [ -d "$SCRATCH" ] || { echo "scratch directory missing" >&2; exit 1; }
  [ -f "$SCRATCH/.stamp" ] || { touch "$SCRATCH/.stamp"; home_guard_snapshot "$SCRATCH/guard.before"; }
  export SCRATCH
  mkdir -p "$SCRATCH/work"
}

# agent <command> [args...]: run one command under the scratch HOME.
# AGENT_TIMEOUT=<seconds> stops the command after that long (0 or unset: no limit).
# Extra environment goes in AGENT_ENV as space-separated NAME=value pairs.
agent() {
  # shellcheck disable=SC2086
  env -i HOME="$SCRATCH" PATH="$PATH" ${AGENT_ENV:-} sh -c '
    if [ -z "$HOME" ] || [ "$HOME" != "$1" ] || [ "$HOME" = "$2" ] || [ ! -d "$HOME" ]; then
      echo "HOME is not the scratch directory; not running" >&2; exit 1
    fi
    echo "HOME=$HOME"
    shift 2
    exec perl -e "alarm shift; exec @ARGV" "${AGENT_TIMEOUT:-0}" "$@"' sandbox "$SCRATCH" "$REAL_HOME" "$@"
}

# Roots in the real home that other applications or this very session write
# to, relative to the home. They are pruned from the listing so that a real
# change stands out, and the list is printed with the result.
HOME_NOISE="Library
Documents
Downloads
Desktop
Movies
Music
Public
Applications
.docker
.cargo
.rustup
.npm
.gradle
.m2
.local/share/uv
.config/gitlab-watch
.config/claude-handoff
.codex/sessions
.codex/.tmp
.codex/logs_*
.codex/state_*
.codex/thread_history_*
.codex/models_cache.json
.codex/history.jsonl
.codex/tmp
.claude.json
.claude.json.lock
.codex/cloud-config-bundle-cache.json
.cache
.Trash
projects
Pictures
orca
.claude/projects
.claude/sessions
.claude/history.jsonl
.claude/file-history
.claude/backups
.claude/remote-settings.json
.claude/remote-settings.json.synced-at
.claude/remote-settings.json.signature.json
.claude/policy-limits*
.claude/shell-snapshots
.claude/todos
.claude/session-env
.claude/paste-cache
.claude/plans
.claude/tasks
.claude/downloads
.claude/cache
.claude/debug
.claude/logs"

# Hash the config an agent would edit if it ever reached the real home.
home_guard_snapshot() {
  out=$1
  : > "$out"
  for f in .claude/settings.json .claude/settings.local.json .claude/plugins/installed_plugins.json .claude/plugins/known_marketplaces.json .codex/config.toml .codex/hooks.json .agents/plugins/marketplace.json; do
    if [ "$f" = .codex/config.toml ] && [ -f "$REAL_HOME/$f" ]; then
      # Other live Codex sessions append a [projects."<path>"] trust table for each new
      # worktree, so those tables are left out of the hash; every other table is hashed.
      echo "$(awk '/^\[/ {skip = ($0 ~ /^\[projects\./)} !skip' "$REAL_HOME/$f" | shasum -a 256 | cut -d' ' -f1)  $REAL_HOME/$f (without [projects.*] tables)" >> "$out"
    elif [ -f "$REAL_HOME/$f" ]; then shasum -a 256 "$REAL_HOME/$f" >> "$out"; else echo "absent $f" >> "$out"; fi
  done
  for d in .claude/plugins .codex/plugins .agents; do
    if [ -d "$REAL_HOME/$d" ]; then
      echo "dir $d $(find "$REAL_HOME/$d" \( -name .in_use -o -name synced -o -name store \) -prune -o -print 2>/dev/null | wc -l | tr -d ' ') entries" >> "$out"
    else echo "absent $d" >> "$out"; fi
  done
}

home_check() {
  echo "--- files under $REAL_HOME newer than the stamp (informational) ---"
  echo "pruned roots (relative to the home): $(echo "$HOME_NOISE" | tr '\n' ',')"
  set -- -path "$SCRATCH"
  while IFS= read -r n; do set -- "$@" -o -path "$REAL_HOME/$n"; done <<EOF
$HOME_NOISE
EOF
  find "$REAL_HOME" \( "$@" -o -name .in_use \) -prune -o -newer "$SCRATCH/.stamp" -type f -print 2>&1 || :
  echo "(~/Library is pruned above except its Keychains folder, where an agent sign-in would write. The OS touches login.keychain-db all day, so a bare mtime there proves nothing; no sign-in command is ever run:)"
  find "$REAL_HOME/Library/Keychains" -newer "$SCRATCH/.stamp" -print 2>&1 || :
  echo "--- end of list ---"
  home_guard_snapshot "$SCRATCH/guard.after"
  echo "--- agent config hashes and plugin directory counts in the real home ---"
  if diff "$SCRATCH/guard.before" "$SCRATCH/guard.after"; then
    echo "PASS: agent config hashes and plugin directory counts match"
  else
    echo "FAIL: agent config hashes or plugin directory counts changed"
    return 1
  fi
}

# Copy the fixture marketplace to $1 with the version $2 filled in.
make_marketplace() {
  dest=$1 version=$2
  rm -rf "$dest"
  mkdir -p "$dest"
  cp -R "$PROOF_DIR/fixture/marketplace/." "$dest/"
  find "$dest" -type f | while read -r f; do
    sed -i.bak "s/@VERSION@/$version/g" "$f" && rm -f "$f.bak"
  done
}

# claude_probe <cwd>: start a non-interactive Claude Code session in <cwd> with no
# stdin and report what it loaded. It stops at the first model call, which needs a
# login the scratch HOME does not have, so no model is ever contacted.
claude_probe() {
  ( cd "$1" && agent claude -p "hello" --output-format stream-json --verbose --include-hook-events </dev/null 2>&1 ) \
    | grep -v '^HOME=' | python3 "$PROOF_DIR/claude_probe.py" "${2:-proofkit}"
}

# rpc <cwd> <calls-json> <python>: call `codex app-server` and print with <python>,
# which sees `m` (method), `r` (result or None) and `e` (error or None).
rpc() {
  ( cd "$1" && agent python3 "$PROOF_DIR/codex_rpc.py" "$1" "$2" 2>&1 ) | grep -v '^HOME=' | python3 -c '
import json, sys
code = sys.argv[1]
for line in sys.stdin:
    if line.startswith("{"):
        d = json.loads(line)
        m, r, e = d["method"], d.get("result"), d.get("error")
        exec(code)
    else:
        print(line.rstrip())
' "$3"
}

# Print a heading.
step() { printf '\n=== %s\n' "$*"; }

# Run a command and show it first, with the scratch HOME shortened to $HOME.
show() { echo "\$ $*"; "$@" 2>&1 | grep -v -e '^HOME=' -e 'could not create PATH aliases' | sed "s#$SCRATCH#<scratch>#g; s#/private<scratch>#<scratch>#g"; }

# Fail the script if the last claim does not hold; print PASS or FAIL lines for the report.
check() { if [ "$1" = ok ]; then echo "CHECK PASS: $2"; else echo "CHECK FAIL: $2"; FAILED=1; fi; }


# start_fake_model <log> [tool-name tool-args-json]: serve fake_model.py on a free
# port and set FAKE_PORT and FAKE_PID. Stop it with stop_fake_model.
start_fake_model() {
  FAKE_PORT=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
  python3 "$PROOF_DIR/fake_model.py" "$FAKE_PORT" "$@" &
  FAKE_PID=$!
  sleep 1
}
stop_fake_model() { kill "$FAKE_PID" 2>/dev/null; wait "$FAKE_PID" 2>/dev/null; }

# codex_turn <cwd> <prompt>: run one Codex turn against the fake model server.
codex_turn() {
  ( cd "$1" && AGENT_TIMEOUT=60 agent codex exec --skip-git-repo-check \
      -c 'model_provider="fake"' \
      -c "model_providers.fake={name=\"fake\",base_url=\"http://127.0.0.1:$FAKE_PORT/v1\",wire_api=\"responses\",requires_openai_auth=false}" \
      -c 'model="fake-model"' "$2" </dev/null 2>&1 ) | grep -v -e '^HOME=' -e 'could not create PATH aliases' -e 'Reading additional input'
}

# finding <text>: a negative result that is evidence, not a script failure.
finding() { echo "FINDING: $*"; }

# versions: print the agent versions, asked under the scratch HOME like every other agent command.
versions() {
  echo "claude: $(agent claude --version 2>&1 | tail -1)   codex: $(agent codex --version 2>&1 | grep -v -e '^HOME=' -e 'PATH aliases' | tail -1)   $(sw_vers -productName) $(sw_vers -productVersion)"
}
