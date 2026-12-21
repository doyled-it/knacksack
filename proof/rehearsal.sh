#!/bin/sh
# Build ks with cargo build --release --locked --bin ks before running.
# Use --smoke for one root and only the opening commands of each route.
# Use --hook-audit <ks.lock> to inspect the exact Git trees without agents.
# Use --install-only to repeat the install route in a fresh scratch home.
set -eu
umask 077

PROOF_DIR=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
# shellcheck source=proof/lib.sh
. "$PROOF_DIR/lib.sh"

fail() { printf 'error: %s\n' "$*" >&2; exit 1; }

mode=full
install_only=false
case "${1:-}" in
  '') [ "$#" -eq 0 ] || fail 'unexpected argument' ;;
  --smoke) [ "$#" -eq 1 ] || fail 'unexpected argument after --smoke'; mode=smoke ;;
  --install-only) [ "$#" -eq 1 ] || fail 'unexpected argument after --install-only'; install_only=true ;;
  --hook-audit)
    [ "$#" -eq 2 ] && [ -f "$2" ] || fail 'usage: rehearsal.sh --hook-audit <ks.lock>'
    mode=hooks
    lock=$(realpath "$2")
    ;;
  *) fail 'usage: rehearsal.sh [--smoke | --install-only | --hook-audit <ks.lock>]' ;;
esac

marketplace=doyled-it-skills
market_url=https://github.com/doyled-it/doyled-it-skills
installer_url=https://github.com/doyled-it/agentic-dev-setup
# The marketplace registration reports the physical path on macOS.
run_dir=$(CDPATH='' cd -- "$(mktemp -d)" && pwd -P)
printf 'Scratch run directory: %s\n' "$run_dir"

hook_audit() {
  python3 -I - "$1" "$run_dir" <<'PY'
import json
import os
from pathlib import Path, PurePosixPath
import subprocess
import sys
import tomllib
from urllib.parse import parse_qs, urlsplit

lock, scratch = map(Path, sys.argv[1:])
env = {"HOME": str(scratch), "TMPDIR": str(scratch), "PATH": os.environ["PATH"],
       "GIT_CONFIG_NOSYSTEM": "1", "GIT_TERMINAL_PROMPT": "0"}
repos = {}
fetched = set()
findings = []
file_count = 0


def git(*args):
    return subprocess.check_output(["git", *args], env=env)


packages = tomllib.loads(lock.read_text())["package"]
for package in packages:
    name = package["name"]
    source = urlsplit(package["source"])
    if source.scheme != "git+https" or source.username or source.password:
        raise ValueError(f"expected a Git HTTPS source for {name}")
    remote = source._replace(scheme="https", query="", fragment="").geturl()
    commit = package["commit"]
    if remote not in repos:
        repos[remote] = scratch / f"audit-repo-{len(repos)}.git"
        git("init", "--bare", "--quiet", repos[remote])
    repo = repos[remote]
    if (remote, commit) not in fetched:
        git("-C", repo, "fetch", "--quiet", "--no-tags", "--depth=1", remote, commit)
        fetched.add((remote, commit))
    subdir = parse_qs(source.query).get("subdir", [""])[0]
    tree = f"{commit}:{subdir}" if subdir else commit
    paths = set(git("-C", repo, "ls-tree", "-rz", "--name-only", tree).decode().split("\0"))

    def read(path):
        return json.loads(git("-C", repo, "show", f"{commit}:{subdir + '/' if subdir else ''}{path}"))

    loaders = {path for path in paths if path.casefold() == "hooks/hooks.json"}
    for manifest in sorted(paths):
        if manifest.casefold() not in {".claude-plugin/plugin.json", ".codex-plugin/plugin.json"}:
            continue
        declared = read(manifest).get("hooks", [])
        for entry in declared if isinstance(declared, list) else [declared]:
            if not isinstance(entry, str):
                continue
            relative = PurePosixPath(entry)
            if relative.is_absolute() or ".." in relative.parts:
                raise ValueError(f"invalid hook path in {name}: {entry}")
            matches = {path for path in paths if path.casefold() == str(relative).casefold()}
            if len(matches) != 1:
                raise ValueError(f"expected one file for {name}: {entry}")
            loaders.update(matches)
    for path in sorted(loaders):
        loader = read(path)
        if not isinstance(loader, dict):
            raise ValueError(f"expected a JSON object in {name}: {path}")
        file_count += 1
        findings.extend((name, path, key) for key in sorted(loader.keys() - {"hooks", "description"}))

print(f"Scanned {file_count} hook files in {len(packages)} locked packages.")
print("| Plugin | File | Key |\n| --- | --- | --- |")
for fields in findings or [("None", "", "")]:
    print("| " + " | ".join(field.replace("|", r"\|") for field in fields) + " |")
PY
}

if [ "$mode" = hooks ]; then
  hook_audit "$lock"
  exit
fi

KS=${KS:-"$PROOF_DIR/../target/release/ks"}
[ -x "$KS" ] || fail 'build the release binary before running the rehearsal'
KS=$(realpath "$KS")
case "$run_dir" in *[[:space:]]*) fail 'use a temporary directory without spaces' ;; esac
roots='development-loop roadmap nonfiction-superpowers skill-craft interface-craft workspace-skills'
[ "$mode" = full ] || roots=nonfiction-superpowers
root_list=$(printf '%s' "$roots" | tr ' ' ',')
ks_commit=${KS_COMMIT:-$(git -C "$PROOF_DIR" rev-parse HEAD)}
printf 'Date (UTC): %s\n' "$(date -u +%F)"
printf 'ks commit: %s\n' "$ks_commit"
printf 'The confirmation prompts in this transcript show the wording at %s. The transcript includes issue #77 (landed as PR #92). Re-record the trust-prompt sections after issue #80 (open) lands.\n' "$ks_commit"
printf 'Each route starts in a new scratch HOME. Agent config hashes and plugin directory counts are checked against the real home.\n'

# Record every invocation's exit status, including commands expected to fail.
monotonic() {
  perl -MTime::HiRes=clock_gettime,CLOCK_MONOTONIC -e 'print clock_gettime(CLOCK_MONOTONIC)'
}

record() {
  expected=$1 answer=$2
  shift 2
  sequence=$((sequence + 1))
  output="$SCRATCH/command-$sequence.log"
  trace="$SCRATCH/command-$sequence.git.json"
  printf '\n$ %s\n' "$*"
  if [ "$mode" = full ]; then
    uptime
    started=$(monotonic)
  fi
  status=0
  if [ "$answer" = direct ]; then
    agent "$@" > "$output" 2>&1 || status=$?
  else
    if [ "$mode" = full ]; then
      AGENT_ENV="$AGENT_ENV GIT_TRACE2_EVENT=$trace" \
        agent python3 "$PROOF_DIR/pty-answer.py" "$answer" "$@" > "$output" 2>&1 || status=$?
    else
      agent python3 "$PROOF_DIR/pty-answer.py" "$answer" "$@" > "$output" 2>&1 || status=$?
    fi
  fi
  if [ "$mode" = full ]; then
    elapsed=$(LC_ALL=C awk -v start="$started" -v end="$(monotonic)" 'BEGIN { printf "%.2f", end - start }')
    uptime_after=$(uptime)
  fi
  # Keep the redraws from the PTY as separate readable lines.
  tr '\r' '\n' < "$output" | sed "s/$(printf '\033')\[[0-9;]*[Km]//g; /^$/d; /^\[exit [0-9][0-9]*\]$/d"
  if [ "$mode" = full ]; then
    printf '[exit %s, %s s]\n' "$status" "$elapsed"
    printf '%s\n' "$uptime_after"
    if [ -f "$trace" ]; then
      python3 -I -c 'import json,sys; print("Git processes:", sum(e.get("event") == "start" and "/" not in e["sid"] for e in map(json.loads, open(sys.argv[1]))))' "$trace"
    fi
    if [ "$answer" != direct ] && LC_ALL=C awk -v seconds="$elapsed" 'BEGIN { exit !(seconds > 2) }'; then
      python3 -I -c 'from pathlib import Path; import sys; data = Path(sys.argv[1]).read_bytes(); print("Progress redraws captured:", data.count(b"\r\x1b[2K\x1b[2m"))' "$output"
    fi
  else
    printf '[exit %s]\n' "$status"
  fi
  # Check config hashes after each command. Run the informational mtime scan
  # once per route rather than traversing the home after every command.
  HOME_NOISE='*' home_check > "$SCRATCH/audit-$sequence.log" || {
    cat "$SCRATCH/audit-$sequence.log"
    exit 1
  }
  [ "$mode" = smoke ] || tail -n 1 "$SCRATCH/audit-$sequence.log"
  case ",$expected," in *",$status,"*) ;; *) fail "expected exit $expected, got $status from $*" ;; esac
}

run_ks() {
  reply=$1
  shift
  record 0 "$reply" ks "$@"
}

legacy_inventory() {
  inventory_agent=$1
  if [ "$inventory_agent" = codex ]; then
    record 0 direct codex plugin list --json --marketplace="$marketplace"
  else
    record 0 direct "$inventory_agent" plugin list --json
  fi
  python3 -I - "$output" "$inventory_agent" "$marketplace" > "$SCRATCH/native-$inventory_agent" <<'PY'
import json
from pathlib import Path
import sys

path, agent, market = sys.argv[1:]
_, _, data = Path(path).read_text().partition("\n")
if agent == "codex":
    ids = (item["pluginId"] for item in json.loads(data)["installed"] if item["installed"])
else:
    ids = (item["id"] for item in json.loads(data) if item["scope"] == "user")
print(*sorted({key for key in ids if key.endswith("@" + market)}), sep="\n", end="")
PY
  if [ -s "$SCRATCH/native-$inventory_agent" ]; then printf '\n' >> "$SCRATCH/native-$inventory_agent"; fi
  count=$(wc -l < "$SCRATCH/native-$inventory_agent" | tr -d ' ')
  printf 'Native %s copies: %s\n' "$inventory_agent" "$count"
}

setup_route() {
  SCRATCH="$run_dir/$1"
  mkdir "$SCRATCH"
  scratch_init
  trap 'finish_route "$?"' EXIT
  cd "$SCRATCH/work"
  mkdir "$SCRATCH/bin" "$SCRATCH/tmp"
  ln -s "$KS" "$SCRATCH/bin/ks"
  PATH="$SCRATCH/bin:$PATH"
  export PATH
  export AGENT_TIMEOUT=1800
  AGENT_ENV="TERM=xterm COLUMNS=120 TMPDIR=$SCRATCH/tmp KNACKSACK_CONFIG_DIR=$SCRATCH/config KNACKSACK_STATE_DIR=$SCRATCH/state KNACKSACK_CACHE_DIR=$SCRATCH/cache"
  sequence=0
  record 0 direct claude --version
  record 0 direct codex --version
  record 0 direct git clone --quiet "${REHEARSAL_MARKETPLACE_REPO:-$market_url}" marketplace
  record 0 direct git clone --quiet "${REHEARSAL_INSTALLER_REPO:-$installer_url}" installer
  record 0 direct git -C marketplace rev-parse HEAD
  record 0 direct git -C installer rev-parse HEAD
  record 0 direct ./installer/install.sh --skip-codegraph --plugins "$root_list"
  legacy_inventory claude
  if [ "$count" -eq 0 ] || { [ "$mode" = full ] && [ "$count" -ne 17 ]; }; then
    fail "unexpected native count for claude: $count"
  fi
  legacy_inventory codex
  if [ "$count" -eq 0 ] || { [ "$mode" = full ] && [ "$count" -ne 16 ]; }; then
    fail "unexpected native count for codex: $count"
  fi
}

finish_route() {
  result=$1
  home_check || result=1
  exit "$result"
}

load_probe() {
  record 0,1 direct claude -p hello --output-format stream-json --verbose --include-hook-events
  for plugin in claude-security claude-md-management; do
    python3 "$PROOF_DIR/claude_probe.py" "$plugin" < "$output"
  done
}

frontmatter_probe() {
  record 0,1 direct claude -p 'Reply with the word ready.'
  if grep -Eiq 'not logged in|please (run )?/login|login required|authentication required' "$output"; then
    printf 'Frontmatter hook check skipped because the scratch session has no login.\n'
    return
  fi
  [ "$status" -eq 0 ] || fail 'unexpected failure while checking the scratch login'
  mkdir -p frontmatter-probe/skills/mark frontmatter-probe/.claude-plugin
  printf '{"name":"frontmatter-probe","version":"1.0.0"}\n' > frontmatter-probe/.claude-plugin/plugin.json
  cat > frontmatter-probe/skills/mark/SKILL.md <<'EOF'
---
name: mark
description: Exercise a skill hook through a Bash call.
hooks:
  PreToolUse:
    - matcher: Bash
      hooks:
        - type: command
          command: 'printf "hook ran\n" >> "$HOME/frontmatter-hook.log"'
---
Use Bash to run `printf "skill ran\\n" >> "$HOME/frontmatter-skill.log"` and report the result.
EOF
  run_ks y add -g frontmatter-probe --path "$SCRATCH/work/frontmatter-probe" --agent claude
  record 0 direct claude -p '/frontmatter-probe:mark' --allowedTools Bash
  [ -f "$SCRATCH/frontmatter-skill.log" ] || fail 'the skill did not exercise the Bash call'
  if [ -f "$SCRATCH/frontmatter-hook.log" ]; then
    printf 'The frontmatter hook wrote its marker.\n'
  else
    printf 'The Bash call ran and the frontmatter hook marker was absent.\n'
  fi
}

author_checks() (
  mkdir folder-check
  cat > folder-check/ks.toml <<'EOF'
[marketplaces]
local = { path = "../marketplace" }
[dependencies]
roadmap = { marketplace = "local" }
EOF
  cat folder-check/ks.toml
  cd folder-check
  run_ks n lock
  cd ..
  cd marketplace
  run_ks n marketplace build
  record 0,1 direct git diff --exit-code -- .claude-plugin/marketplace.json
  cd plugins/skill-craft
  record 0,1 n ks check
)

adopt_route() (
  step 'Adopt route'
  setup_route adopt
  run_ks n adopt -g --dry-run
  if [ "$mode" = full ]; then
    run_ks y adopt -g
    cat "$SCRATCH/config/ks.toml"
    awk '/^name = |^commit = /' "$SCRATCH/config/ks.lock"
    run_ks n doctor -g
    run_ks n outdated -g
    run_ks y update -g
    cd "$SCRATCH/config"
    run_ks n lock --locked
    cd "$SCRATCH/work"
    load_probe
    frontmatter_probe
  fi
)

if [ "$install_only" = false ]; then
  adopt_route
fi

step 'Install-then-remove route'
(
  setup_route install
  # Add normally locks and installs. Use a separate config with no agent on PATH
  # to generate the manifest, leaving the route's lock and install for the next commands.
  mkdir "$SCRATCH/config"
  # shellcheck disable=SC2086
  set -- $roots
  (
    PATH="$SCRATCH/bin:/usr/bin:/bin"
    if command -v claude >/dev/null || command -v codex >/dev/null; then
      fail 'an agent executable is visible in the declaration-only scope'
    fi
    AGENT_ENV="$AGENT_ENV KNACKSACK_CONFIG_DIR=$SCRATCH/declarations KNACKSACK_STATE_DIR=$SCRATCH/declaration-state KNACKSACK_CACHE_DIR=$SCRATCH/declaration-cache"
    run_ks n add -g --marketplace "$marketplace=$market_url" "$1"
    shift
    for root do
      run_ks n add -g --marketplace "$marketplace" "$root"
    done
  )
  sequence=$((sequence + $#))
  cp "$SCRATCH/declarations/ks.toml" "$SCRATCH/config/ks.toml"
  cat "$SCRATCH/config/ks.toml"
  run_ks n lock -g
  run_ks y sync -g
  if [ "$mode" = full ]; then
    run_ks n doctor -g
    load_probe
    while IFS= read -r native; do
      record 0 direct claude plugin uninstall "$native" --scope user --keep-data
    done < "$SCRATCH/native-claude"
    while IFS= read -r native; do
      record 0 direct codex plugin remove "$native"
    done < "$SCRATCH/native-codex"
    run_ks y update -g
    step 'Hook files at the final locked commits'
    record 0 direct sh "$PROOF_DIR/rehearsal.sh" --hook-audit "$SCRATCH/config/ks.lock"
    # Removing a managed root with a hook also exercises the restart message.
    run_ks y remove -g roadmap
    author_checks
  fi
)
