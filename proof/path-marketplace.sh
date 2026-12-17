#!/bin/sh
# Run after cargo build --release --locked --bin ks.
set -eu
PROOF_DIR=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$PROOF_DIR/.." && pwd)
. "$PROOF_DIR/lib.sh"
KS=${1:-$REPO/target/release/ks}
KS=$(cd "$(dirname "$KS")" && pwd)/$(basename "$KS")
test -x "$KS"
command -v claude >/dev/null
command -v codex >/dev/null
SCRATCH=$(cd "$(mktemp -d)" && pwd -P)
scratch_init
AGENT_ENV="NO_COLOR=1 COLUMNS=100 KNACKSACK_CONFIG_DIR=$SCRATCH/config KNACKSACK_STATE_DIR=$SCRATCH/state KNACKSACK_CACHE_DIR=$SCRATCH/cache GIT_CONFIG_NOSYSTEM=1"
export AGENT_ENV
mkdir -p "$SCRATCH/project" "$SCRATCH/folder-project"
mkdir -p "$SCRATCH/.codex"
printf '[projects."%s/project"]\ntrust_level = "trusted"\n' "$SCRATCH" > "$SCRATCH/.codex/config.toml"
printf '[projects."%s/folder-project"]\ntrust_level = "trusted"\n' "$SCRATCH" >> "$SCRATCH/.codex/config.toml"

endblock() { printf '```\n'; }
finish() {
  status=$?
  trap - 0
  printf '\n## Real-home audit\n\n'
  printf '%s\n\n' 'The before and after SHA-256 hashes cover Claude Code settings.json, settings.local.json, installed_plugins.json and known_marketplaces.json, Codex config.toml (excluding [projects.*] tables) and hooks.json, and .agents/plugins/marketplace.json. The guard also compares entry counts under .claude/plugins, .codex/plugins and .agents, pruning .in_use, synced and store. The file modification times below are informational.'
  printf '```text\n'
  home_check || status=1
  endblock
  exit "$status"
}
trap finish 0
run() {
  expected=$1
  shift
  printf '$ ks %s\n' "$*"
  actual=0
  agent "$KS" "$@" > "$SCRATCH/command.out" 2>&1 || actual=$?
  cat "$SCRATCH/command.out"
  printf '[exit %s]\n' "$actual"
  test "$actual" = "$expected"
}
ask() {
  printf '$ ks %s (terminal, answer: yes)\n' "$*"
  agent python3 -I "$PROOF_DIR/pty-answer.py" y "$KS" "$@" > "$SCRATCH/command.out" 2>&1 || {
    cat "$SCRATCH/command.out"
    exit 1
  }
  cat "$SCRATCH/command.out"
  grep -Fq 'hook: session_start' "$SCRATCH/command.out"
  grep -Fq 'MCP server: demo-mcp' "$SCRATCH/command.out"
}

printf '# Folder marketplace transcript\n\n<!-- diataxis: reference -->\n'
printf '\nRecorded with both agent CLIs installed and a scratch home. The Git URL resolves through a local fixture, with no external connection.\n'
printf '\n## Prepare the fixture\n\n```text\n'
agent claude --version
agent codex --version
cd "$SCRATCH"
run 0 new --marketplace skills
cd skills
for name in roadmap helper extra-1 extra-2 extra-3 extra-4 extra-5 extra-6 extra-7 extra-8 extra-9; do
  agent "$KS" new --plugin "$name" > "$SCRATCH/scaffold.out" 2>&1 || { cat "$SCRATCH/scaffold.out"; exit 1; }
done
agent python3 -I -c '
import json
from pathlib import Path

root = Path("plugins/roadmap")
(root / "hooks").mkdir(exist_ok=True)
(root / "hooks/hooks.json").write_text(json.dumps({"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": "sh \"${PLUGIN_ROOT}/demo.sh\""}]}]}}) + "\n")
(root / ".mcp.json").write_text("""{"mcpServers":{"demo-mcp":{"command":"sh","args":["-c","exit 0"]}}}\n""")
(root / "demo.sh").write_text("printf proof\n")
with (root / "ks.toml").open("a") as manifest:
    manifest.write("\n[dependencies]\nhelper = \"*\"\n")
Path(".gitignore").write_text("*.local\n")
(root / "demo.local").write_text("ignored fixture file\n")
'
run 0 marketplace build
agent git init -q -b main
agent git add -A
agent git -c user.name=Fixture -c user.email=fixture@example.org -c commit.gpgsign=false commit -qm initial
endblock

printf '\n## Install from the working tree\n\n```text\n'
cd "$SCRATCH/project"
printf '[marketplaces]\nwork = { path = "../skills" }\n[dependencies]\n' > ks.toml
cat ks.toml
ask add roadmap --marketplace work
test "$(grep -Fxc "  from the folder $SCRATCH/skills (declared as ../skills)" "$SCRATCH/command.out")" -eq 1
grep -Fq '1 Git-ignored file will be installed' "$SCRATCH/command.out"
run 0 why roadmap
run 0 list
endblock

printf '\n## Edit and sync\n\n```text\n'
printf 'printf changed\n' > ../skills/plugins/roadmap/demo.sh
run 4 lock --locked
ask sync
cd "$SCRATCH/skills"
run 0 check
endblock

printf '\n## Audit eleven plugins\n\n```text\n'
cd "$SCRATCH/project"
for index in 1 2 3 4 5 6 7 8 9; do
  printf 'extra-%s = { marketplace = "work" }\n' "$index" >> ks.toml
done
run 0 sync
run 0 sync
endblock

printf '\n## Missing folder\n\n```text\n'
mv ../skills ../skills-away
run 1 sync --locked
mv ../skills-away ../skills
endblock

printf '\n## Switch to Git\n\n```text\n'
mv ../skills/plugins/roadmap/demo.local ../demo.local
run 0 sync --trust
cp ks.toml ../folder-project/ks.toml
(
  cd ../folder-project
  run 0 sync --trust
)
agent git -C ../skills add -A
agent git -C ../skills -c user.name=Fixture -c user.email=fixture@example.org -c commit.gpgsign=false commit -qm updated
agent git clone -q --bare ../skills ../skills.git
printf '[ssh]\nvariant = simple\n[core]\nsshCommand = sh -c '\''exec git upload-pack "$HOME/skills.git"'\''\n[url "ssh://example.org/fixture"]\ninsteadOf = https://example.org/skills.git\n' > "$SCRATCH/.gitconfig"
sed -i.bak 's|{ path = "../skills" }|"https://example.org/skills.git"|' ks.toml
rm ks.toml.bak
sed -n '1,2p' ks.toml
cp ks.lock "$SCRATCH/local.lock"
run 0 lock
agent python3 -I -c '
import sys, tomllib
from pathlib import Path
def lock(path):
    return tomllib.loads(Path(path).read_text())
before, after = lock(sys.argv[1]), lock("ks.lock")
assert before["path-marketplace"] and "path-marketplace" not in after
assert all(p["source"].startswith("path+") and "commit" not in p for p in before["package"])
assert all(p["source"].startswith("git+") and p["commit"] for p in after["package"])
a = next(p for p in before["package"] if p["name"] == "roadmap")
b = next(p for p in after["package"] if p["name"] == "roadmap")
assert {p["name"]: p["checksum"] for p in before["package"]} == {p["name"]: p["checksum"] for p in after["package"]}
assert len(a["approval"]) == 2 and "approval" not in b
print("roadmap changed from {} to {}".format(a["source"], b["source"]))
print("Same tree checksum, Git commit recorded, folder record removed, approvals cleared.")
' "$SCRATCH/local.lock"
ask sync
if grep -Fq "  from the folder " "$SCRATCH/command.out"; then exit 1; fi
run 0 list
test "$(grep -c 'claude: installed  codex: installed' "$SCRATCH/command.out")" -eq 11
endblock

printf '\n## Compare no-op sync on the same eleven plugins\n\n'
printf '%s\n\n' 'Folder sync rereads and hashes every file in the selected plugin trees on each no-op sync. The cost grows with the number of files and the total bytes read. Git sync can reuse the locked commit and checksums.'
printf '```text\n'
agent python3 -I -c '
import os, resource, statistics, subprocess, sys, time

binary, folder, git = sys.argv[1:]
sources = {"Folder": folder, "Git": git}
values = {name: [] for name in sources}

def cpu():
    children = resource.getrusage(resource.RUSAGE_CHILDREN)
    return children.ru_utime + children.ru_stime

def audit(directory):
    start_cpu = cpu()
    start_wall = time.monotonic()
    result = subprocess.run([binary, "sync"], cwd=directory, capture_output=True, check=True)
    wall_ms = (time.monotonic() - start_wall) * 1000
    cpu_ms = (cpu() - start_cpu) * 1000
    assert b"Audited 11 packages" in result.stderr, result.stderr
    return wall_ms, cpu_ms

for directory in sources.values():
    audit(directory)
for i in range(20):
    for name in (("Folder", "Git") if i % 2 == 0 else ("Git", "Folder")):
        values[name].append(audit(sources[name]))
for name, runs in values.items():
    wall, child_cpu = map(statistics.median, zip(*runs))
    print(f"{name} median of 20 no-op runs: {wall:.1f} ms wall, {child_cpu:.1f} ms CPU (user + sys)")
    if name == "Folder":
        print("Folder wall median is", "under" if wall < 100 else "at or over", "100 ms")
print("Load averages:", *(f"{load:.2f}" for load in os.getloadavg()))
' "$KS" "$SCRATCH/folder-project" "$SCRATCH/project"
endblock

printf '\n## Release refuses a local dependency\n\n```text\n'
cd "$SCRATCH/skills"
printf '\n[marketplaces]\nwork = { path = "../other" }\n' >> ks.toml
printf 'external = { marketplace = "work" }\n' >> plugins/roadmap/ks.toml
run 0 marketplace build
run 0 check
agent git add -A
agent git -c user.name=Fixture -c user.email=fixture@example.org -c commit.gpgsign=false commit -qm 'local dependency'
run 1 release --plugin roadmap --no-push
grep -Fq 'uses the local marketplace' "$SCRATCH/command.out"
endblock
