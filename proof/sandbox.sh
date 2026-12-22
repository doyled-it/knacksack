#!/bin/sh
# shellcheck source-path=SCRIPTDIR disable=SC2030,SC2031
# Usage: proof/sandbox.sh [path-to-ks] | proof/sync-commands-clean.sh > docs/proof/sandbox.md
set -eu
PROOF_DIR=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$PROOF_DIR/.." && pwd)
. "$PROOF_DIR/lib.sh"
KS=${1:-$REPO/target/release/ks}
KS=$(cd "$(dirname "$KS")" && pwd)/$(basename "$KS")
test -x "$KS"
SCRATCH=$(cd "$(mktemp -d)" && pwd -P)
scratch_init
export SCRATCH
AGENT_TIMEOUT=${AGENT_TIMEOUT:-180}
AGENT_ENV="NO_COLOR=1 COLUMNS=80 KNACKSACK_NO_FULLSCREEN=1 KNACKSACK_CONFIG_DIR=$SCRATCH/config KNACKSACK_STATE_DIR=$SCRATCH/state KNACKSACK_CACHE_DIR=$SCRATCH/cache GIT_CONFIG_NOSYSTEM=1 GIT_TERMINAL_PROMPT=0 PROOF_PRESENT=fixture-present PROOF_ABSENT=fixture-absent DISABLE_TELEMETRY=1 DISABLE_ERROR_REPORTING=1 DISABLE_NONESSENTIAL_TRAFFIC=1 DO_NOT_TRACK=1"
AGENT_ENV="$AGENT_ENV TMPDIR=$SCRATCH/tmp"
BASE_ENV=$AGENT_ENV
HTTP_PID=
HTTPS_PID=
FAKE_PID=
FAILED=0
OS=$(uname -s)
MODE=${SANDBOX_PROOF_MODE:-real}
PYTHON=$(command -v python3)
FIXTURE=$SCRATCH/fixture
PLUGIN=$FIXTURE/market/plugins/proofkit
mkdir -p "$FIXTURE" "$SCRATCH/config" "$SCRATCH/.codex" "$SCRATCH/tmp"

heading() { printf '\n## %s\n\n```text\n' "$*"; }
endblock() { printf '```\n'; }
clean() {
  sed -e "s|$SCRATCH|<scratch>|g" -e "s|$REPO|<repo>|g" -e "s|$REAL_HOME|<home>|g"
}
# shellcheck disable=SC2329
finish() {
  final_status=$?
  trap - 0
  for proof_pid in "$FAKE_PID" "$HTTP_PID" "$HTTPS_PID"; do
    if [ -n "$proof_pid" ]; then
      kill "$proof_pid" 2>/dev/null || :
      wait "$proof_pid" 2>/dev/null || :
    fi
  done
  rm -rf "$SCRATCH"
  exit "$final_status"
}
trap finish 0
trap 'exit 130' INT
trap 'exit 143' TERM

# Preserve exit status and inherited stdout pipe. Seatbelt can reject fstat on
# file-backed stdout outside the part's grants.
record() {
  display=$1
  shift
  "$PYTHON" -I -c 'import shlex, sys; print("$", shlex.join(sys.argv[1:]))' "$@" | clean
  home_guard_snapshot "$SCRATCH/guard.cmd.before"
  (
    rc=0
    agent "$@" </dev/null 2>&1 || rc=$?
    printf '%s\n' "$rc" > "$SCRATCH/command.status"
  ) | cat > "$SCRATCH/command.out"
  LAST_STATUS=$(cat "$SCRATCH/command.status")
  home_guard_snapshot "$SCRATCH/guard.cmd.after"
  if ! cmp -s "$SCRATCH/guard.cmd.before" "$SCRATCH/guard.cmd.after" ||
     ! cmp -s "$SCRATCH/guard.before" "$SCRATCH/guard.cmd.after"; then
    echo '[real-home audit: CHANGED, stopping]'
    exit 90
  fi
  case $display in
    claude)
      grep '^HOME=' "$SCRATCH/command.out" | clean
      "$PYTHON" -I "$PROOF_DIR/claude_probe.py" proofkit < "$SCRATCH/command.out" | clean
      "$PYTHON" -I "$PROOF_DIR/sandbox-output.py" claude "$SCRATCH/command.out" | clean ;;
    codex)
      "$PYTHON" -I "$PROOF_DIR/sandbox-output.py" codex "$SCRATCH/command.out" | clean ;;
    *)
      if [ "$display" = json ] || [ "$display" = rpc ]; then
        "$PYTHON" -I "$PROOF_DIR/sandbox-output.py" "$display" "$SCRATCH/command.out" | clean
      else
        clean < "$SCRATCH/command.out"
      fi ;;
  esac
  printf '[exit %s]\n' "$LAST_STATUS"
  echo '[real-home audit: agent config hashes and plugin directory counts match]'
}
run() { record text "$KS" "$@"; }
expect_exit() {
  if [ "$LAST_STATUS" -eq "$1" ]; then check ok "$2"; else check bad "$2"; fi
}
wait_ready() {
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    if [ -s "$1" ]; then return; fi
    sleep 1
  done
  echo "Fixture listener failed to start." >&2
  exit 1
}
fresh_scope() {
  previous_scratch=$SCRATCH
  SCRATCH=$SCRATCH/$1
  mkdir -p "$SCRATCH/config" "$SCRATCH/tmp" "$SCRATCH/.codex"
  cp "$previous_scratch/config/ks.toml" "$SCRATCH/config/ks.toml"
  cp "$previous_scratch/guard.before" "$SCRATCH/guard.before"
  cp "$previous_scratch/.stamp" "$SCRATCH/.stamp"
  scratch_init
  cd "$SCRATCH/work"
  BASE_ENV=$(printf '%s\n' "$BASE_ENV" | sed "s|$previous_scratch|$SCRATCH|g")
  AGENT_ENV=$BASE_ENV
  printf '[features]\nhooks = true\n\n[projects."%s"]\ntrust_level = "trusted"\n' "$PWD" > "$SCRATCH/.codex/config.toml"
  printf '{"hasCompletedOnboarding":true}\n' > "$SCRATCH/.claude.json"
}
launcher_state() {
  "$PYTHON" -I "$PROOF_DIR/sandbox-output.py" wrappers "$SCRATCH" | clean
}
hook_files() {
  if ! "$PYTHON" -I "$PROOF_DIR/sandbox-output.py" files "$FIXTURE" "$SCRATCH" "$1" \
      > "$SCRATCH/check.out"; then
    FAILED=1
  fi
  clean < "$SCRATCH/check.out"
}
agent_turn() {
  target=$1 phase=$2
  case $target in
    claude)
      tool=Bash
      args='{"command":"printf sandbox-tool-ran","description":"Print fixture marker"}'
      case $phase in
        python) tool=mcp:proof-python; args='{}' ;;
        node) tool=mcp:proof-node; args='{}' ;;
      esac
      start_fake_model "$SCRATCH/model-$target-$phase.jsonl" "$tool" "$args"
      AGENT_ENV="$BASE_ENV ENABLE_TOOL_SEARCH=false ANTHROPIC_BASE_URL=http://127.0.0.1:$FAKE_PORT ANTHROPIC_API_KEY=fixture-not-a-token"
      record claude claude -p 'Run the fixture tool.' --model sonnet --output-format stream-json \
        --verbose --include-hook-events --permission-mode dontAsk \
        --allowedTools 'Bash,mcp__plugin_proofkit_proof-python__check_powers,mcp__plugin_proofkit_proof-node__check_powers'
      ;;
    codex)
      start_fake_model "$SCRATCH/model-$target-$phase.jsonl" exec_command '{"cmd":"printf sandbox-tool-ran"}'
      AGENT_ENV=$BASE_ENV
      record codex codex exec --json --enable hooks --skip-git-repo-check \
        -c 'model_provider="fixture"' \
        -c "model_providers.fixture={name=\"fixture\",base_url=\"http://127.0.0.1:$FAKE_PORT/v1\",wire_api=\"responses\",requires_openai_auth=false}" \
        -c 'model="fake-model"' 'Run the fixture tool.'
      ;;
  esac
  expect_exit 0 "$target $phase turn completed"
  stop_fake_model || :
  FAKE_PID=
  AGENT_ENV=$BASE_ENV
  hook_files "$phase"
}

if [ "${SANDBOX_PROOF_SECTION:-}" != child ]; then
  printf '# Sandbox launch transcript\n\n<!-- diataxis: reference -->\n'
fi
heading "$OS $(uname -m), uid $(id -u), $MODE"
uname -r
if [ "$OS" = Linux ]; then
  "$PYTHON" -I -c 'import ctypes; print("Landlock ABI", ctypes.CDLL(None).syscall(444, 0, 0, 1))'
fi
run --version
endblock
"$PYTHON" -I "$PROOF_DIR/sandbox-fixture.py" listen "$FIXTURE" http &
HTTP_PID=$!
"$PYTHON" -I "$PROOF_DIR/sandbox-fixture.py" listen "$FIXTURE" https &
HTTPS_PID=$!
wait_ready "$FIXTURE/http.port"
wait_ready "$FIXTURE/https.port"
port=$(cat "$FIXTURE/http.port")
tls_port=$(cat "$FIXTURE/https.port")
"$PYTHON" -I "$PROOF_DIR/sandbox-fixture.py" prepare "$FIXTURE" "$port" "$tls_port"

if [ "${SANDBOX_PROOF_DIRECT:-1}" = 1 ]; then
heading "$OS direct launch"
cd "$PLUGIN"
full=$("$PYTHON" -I "$PROOF_DIR/sandbox-fixture.py" full "$FIXTURE" "$port" "$tls_port")
empty=$("$PYTHON" -I "$PROOF_DIR/sandbox-fixture.py" empty "$FIXTURE")
run exec --powers "$full" --part proof:direct --plugin-dir "$PLUGIN" -- "$PYTHON" "$PLUGIN/bin/sandbox-part.py" mcp-node
expect_exit 0 "declared direct launch"
cp "$SCRATCH/command.out" "$SCRATCH/direct.out"
run exec --powers "$empty" --part proof:empty --plugin-dir "$PLUGIN" -- "$PYTHON" "$PLUGIN/bin/sandbox-part.py" mcp-node
expect_exit 0 "empty direct launch"
"$PYTHON" -I "$PROOF_DIR/sandbox-output.py" contract "$OS" "$SCRATCH/direct.out" "$SCRATCH/command.out" || FAILED=1
run exec --powers "$full" --part proof:https --plugin-dir "$PLUGIN" -- curl -sS --max-time 5 \
  --cacert "$FIXTURE/fixture.crt" "https://localhost:$tls_port/"
record text curl -sS --max-time 5 --cacert "$FIXTURE/fixture.crt" "https://localhost:$tls_port/"
if [ "$OS" = Darwin ]; then
  run exec --powers "$full" --part proof:native-ca --plugin-dir "$PLUGIN" -- curl -sS \
    --max-time 5 --ca-native "https://localhost:$tls_port/"
  echo 'The local server uses a self-signed certificate. This does not establish whether curl opened the keychain.'
  keychain=/System/Library/Keychains/SystemRootCertificates.keychain
  run exec --powers "$empty" --part proof:keychain --plugin-dir "$PLUGIN" -- \
    /usr/bin/security find-certificate -c 'ISRG Root X1' "$keychain"
  record text /usr/bin/security find-certificate -c 'ISRG Root X1' "$keychain"
fi
endblock
fi

if [ "$MODE" = fake ]; then
  mkdir -p "$SCRATCH/bin"
  printf '#!/bin/sh\ncase "$*" in "--version") echo "2.1.200 (fixture)" ;; "plugin list --json"*) echo "[]" ;; *) exit 1 ;; esac\n' > "$SCRATCH/bin/claude"
  chmod +x "$SCRATCH/bin/claude"
  PATH=$SCRATCH/bin:/usr/bin:/bin
  export PATH
  targets=claude
elif command -v claude >/dev/null && command -v codex >/dev/null; then
  targets=claude,codex
else
  targets=
fi
cd "$SCRATCH/work"
printf '[features]\nhooks = true\n\n[projects."%s"]\ntrust_level = "trusted"\n' "$PWD" > "$SCRATCH/.codex/config.toml"
printf '{"hasCompletedOnboarding":true}\n' > "$SCRATCH/.claude.json"

if [ -n "$targets" ]; then
  cat > "$SCRATCH/config/ks.toml" <<TOML
[marketplaces]
fixture = { path = "$FIXTURE/market" }
[dependencies]
proofkit = { marketplace = "fixture", agents = ["claude"$(if [ "$targets" = claude,codex ]; then printf ', "codex"'; fi)] }
TOML
  heading "$OS load probe and sync ($MODE)"
  if [ "$MODE" = real ]; then
    record text claude --version
    record text codex --version
  fi
  if [ "$OS" = Darwin ]; then
    (
      fresh_scope nested
      record text sandbox-exec -p '(version 1)(allow default)' "$KS" -g sync --trust
      launcher_state
    ) || exit "$?"
  fi
  if [ "$OS" = Darwin ]; then
    record text "$PYTHON" -I "$PROOF_DIR/pty-answer.py" y "$KS" -g sync
  else
    run -g sync --trust
  fi
  expect_exit 0 "sync with plain review"
  launcher_state
  if [ "$OS" = Darwin ]; then
    run -g info --local proofkit
    run -g why proofkit
  fi
  record json "$KS" -g info --local proofkit --json
  endblock

  if [ "$MODE" = real ]; then
    heading "$OS wrapped hooks and MCP turns"
    agent_turn claude hook
    agent_turn codex hook
    agent_turn claude python
    if command -v node >/dev/null; then agent_turn claude node; fi
    # shellcheck disable=SC2016
    record rpc "$PYTHON" -I "$PROOF_DIR/codex_rpc.py" "$PWD" \
      '[["hooks/list",{"cwds":["$cwd"]}],["mcpServerStatus/list",{}],["mcpServer/tool/call",{"server":"proof-python","threadId":"$thread","tool":"check_powers","arguments":{}}],["mcpServer/tool/call",{"server":"proof-node","threadId":"$thread","tool":"check_powers","arguments":{}}]]'
    hook_files rpc
    endblock
  fi

  heading "$OS missing launcher, doctor and recovery"
  launcher=$SCRATCH/state/bin/ks
  if [ -L "$launcher" ]; then
    ln -sfn "$SCRATCH/missing-ks" "$launcher"
    # shellcheck disable=SC2016
    record text /bin/sh -c '"$1" exec --blocking' fixture "$launcher"
    expect_exit 127 "missing launcher returns 127"
    if [ "$MODE" = real ]; then
      agent_turn claude missing
      agent_turn codex missing
    fi
    run -g doctor
    run -g doctor --fix
    readlink "$launcher" | clean
    run -g sync --trust
    launcher_state
  else
    echo 'NOT DONE: no launcher link resulted from sync.'
    run -g doctor
    FAILED=1
  fi
  endblock

  heading "$OS sandbox disabled"
  if [ "$MODE" = real ]; then
    launcher_state > "$SCRATCH/wrappers.before"
    run -g sync --no-sandbox
    expect_exit 0 "unattended sandbox switch deferred"
    if grep -Fq 'Codex hook trust' "$SCRATCH/command.out"; then
      check ok "unattended sync warned about Codex hook trust"
    else
      check bad "unattended sync warned about Codex hook trust"
    fi
    launcher_state > "$SCRATCH/wrappers.after"
    if cmp -s "$SCRATCH/wrappers.before" "$SCRATCH/wrappers.after"; then
      check ok "unattended sync kept both wrapped generations"
    else
      check bad "unattended sync kept both wrapped generations"
    fi
    record text "$PYTHON" -I "$PROOF_DIR/pty-answer.py" y "$KS" -g sync --no-sandbox
    expect_exit 0 "accepted the sandbox switch"
    if grep -Fq 'this hook needs a Codex trust grant' "$SCRATCH/command.out"; then
      check ok "the sandbox switch reviewed the new Codex hook commands"
    else
      check bad "the sandbox switch reviewed the new Codex hook commands"
    fi
  else
    run -g sync --no-sandbox --trust
  fi
  launcher_state
  if [ "$OS" = Darwin ]; then run -g info --local proofkit; fi
  if [ "$MODE" = real ]; then
    agent_turn claude off
    agent_turn codex off
  fi
  endblock

  if [ "$MODE" = real ] && [ "$OS" = Darwin ]; then
    heading "$OS sandbox restored"
    record text "$PYTHON" -I "$PROOF_DIR/pty-answer.py" y "$KS" -g sync
    expect_exit 0 "accepted the switch back to wrapped hooks"
    launcher_state
    agent_turn claude hook
    agent_turn codex hook
    endblock
  fi

  if [ "$MODE" = real ]; then
    heading "$OS fresh installation with sandbox disabled"
    (
      fresh_scope off
      run -g sync --no-sandbox --trust
      launcher_state
      agent_turn claude off
      agent_turn codex off
      exit "$FAILED"
    ) || {
      off_status=$?
      if [ "$off_status" -eq 90 ]; then exit 90; fi
      FAILED=1
    }
    endblock
  fi
else
  printf '\n## %s real-agent proof\n\nNOT DONE: both real agent executables are required.\n' "$OS"
  FAILED=1
fi

if [ "${SANDBOX_PROOF_LATENCY:-1}" = 1 ]; then
  heading "$OS latency"
  printf '$ proof/sandbox-latency.sh %s 100\n' "$KS" | clean
  latency_status=0
  "$PROOF_DIR/sandbox-latency.sh" "$KS" 100 > "$SCRATCH/latency.out" 2>&1 || latency_status=$?
  clean < "$SCRATCH/latency.out"
  printf '[exit %s]\n' "$latency_status"
  if [ "$latency_status" -ne 0 ]; then FAILED=1; fi
  endblock
fi

heading "$OS final real-home audit"
audit_status=0
home_check > "$SCRATCH/home.out" 2>&1 || audit_status=$?
clean < "$SCRATCH/home.out"
endblock
if [ "$audit_status" -ne 0 ]; then exit 90; fi

if [ "$OS" = Darwin ] && [ "${SANDBOX_PROOF_LINUX:-1}" = 1 ]; then
  linux_status=0
  "$PROOF_DIR/sandbox-docker.sh" || linux_status=$?
  if [ "$linux_status" -eq 90 ]; then exit 90; fi
  if [ "$linux_status" -ne 0 ]; then FAILED=1; fi
fi
exit "$FAILED"
