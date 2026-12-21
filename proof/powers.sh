#!/bin/sh
# Usage: proof/powers.sh [path-to-ks] | proof/sync-commands-clean.sh > docs/proof/powers.md
set -eu
PROOF_DIR=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$PROOF_DIR/.." && pwd)
. "$PROOF_DIR/lib.sh"
. "$PROOF_DIR/sync-fixtures.sh"
KS=${1:-$REPO/target/release/ks}
KS=$(cd "$(dirname "$KS")" && pwd)/$(basename "$KS")
CARGO=${CARGO:-cargo}
CLAUDE=$(command -v claude) || { echo "claude is required" >&2; exit 1; }
CODEX=$(command -v codex) || { echo "codex is required" >&2; exit 1; }
[ -x "$KS" ] || { echo "ks is required at $KS" >&2; exit 1; }
PATH=/usr/bin:/bin:$(dirname "$CLAUDE"):$(dirname "$CODEX"):$PATH
export PATH
SCRATCH=$(cd "$(mktemp -d)" && pwd -P)
scratch_init
FIXTURES=$SCRATCH

block() { printf '\n```text\nHOME=%s\n' "$SCRATCH"; }
endblock() { printf '```\n'; }
heading() { printf '\n## %s\n' "$1"; }
para() { printf '\n%s\n' "$1"; }

# Keep the command log for assertions, then audit before continuing.
record() {
  expected=$1
  shift
  home_guard_snapshot "$SCRATCH/guard.cmd.before"
  rc=0
  "$@" > "$SCRATCH/command.out" 2>&1 </dev/null || rc=$?
  cat "$SCRATCH/command.out"
  # The PTY helper prints its own exit status.
  if [ "$1/$2" != ks_env/python3 ]; then printf '[exit %s]\n' "$rc"; fi
  home_guard_snapshot "$SCRATCH/guard.cmd.after"
  if cmp -s "$SCRATCH/guard.cmd.before" "$SCRATCH/guard.cmd.after"; then
    echo '[real-home audit: agent config identical]'
  else
    echo '[real-home audit: agent config CHANGED]'
    exit 1
  fi
  if grep -Fq 'Hooks need review' "$SCRATCH/command.out"; then
    echo 'Stopped at Hooks need review.' >&2
    exit 1
  fi
  if [ "$rc" -ne "$expected" ]; then
    echo "Expected exit $expected, got $rc." >&2
    exit 1
  fi
}

ks_env() {
  env -i HOME="$SCRATCH" PATH="$PATH" NO_COLOR=1 COLUMNS=80 GIT_TERMINAL_PROMPT=0 \
    KNACKSACK_CACHE_DIR="$SCRATCH/cache" KNACKSACK_CONFIG_DIR="$SCRATCH/config" \
    KNACKSACK_STATE_DIR="$SCRATCH/state" "$@"
}

run() {
  expect=$1
  shift
  printf '$ ks %s\n' "$*"
  record "$expect" ks_env "$KS" "$@"
}

ask() {
  expect=$1 response=$2
  shift 2
  printf '$ ks %s (terminal, answer: %s)\n' "$*" "$response"
  record "$expect" ks_env python3 -I "$PROOF_DIR/pty-answer.py" "$response" "$KS" "$@"
}

seen() { grep -Fq "$1" "$SCRATCH/command.out"; }

approvals() { sed -n '/^\[\[package.approval\]\]/,+4p' ks.lock; }

release() {
  version=$1
  for manifest in "$HOOKY/ks.toml" "$HOOKY"/.*-plugin/plugin.json; do
    sed -E -i.bak "s/(\"?version\"? *[:=] *\")[0-9.]+/\\1$version/" "$manifest"
    rm -f "$manifest.bak"
  done
  fixture_release "$HOOKY" "$version"
}

printf '# Powers transcript\n\n<!-- diataxis: reference -->\n\n'
para 'Recorded with the real Claude Code and Codex CLIs under `env -i HOME=<scratch>`. The audit compares real-home agent config hashes and directory counts before and after each command.'
para 'Build with `cargo build --release --locked --bin ks`, then run `proof/powers.sh | proof/sync-commands-clean.sh` from the repository root.'

heading 'Environment'
block
echo '$ claude --version'
record 0 agent claude --version
echo '$ codex --version'
record 0 agent codex --version
run 0 --version
endblock

make_repo hooky powers 1.0.0
HOOKY=$SCRATCH/repo-work/hooky
git_rewrite
PROJECT=$SCRATCH/work/project
mkdir -p "$PROJECT"
cd "$PROJECT"
URL=https://example.test/hooky.git

heading '1. Decline and accept the first install'
para 'These update scenarios target Claude Code. Codex also tracks trust for the whole installed plugin, so its own confirmation can change on a skills-only update.'
block
ask 1 n add hooky --git "$URL" --agent claude
seen 'c  choose parts to leave out'
seen 'declares nothing'
seen 'The publisher says it only connects to `example.test` and runs `git`.'
seen 'Nothing enforces this yet.'
if seen 'reads nothing'; then exit 1; fi
if seen 'Declared entries'; then exit 1; fi
seen 'new'
test ! -e ks.toml && test ! -e ks.lock && test ! -d "$SCRATCH/state/agents"
echo 'After decline: no ks.toml, ks.lock or agent state.'
ask 0 y add hooky --git "$URL" --agent claude
endblock

heading '2. Skill text and version bump'
para 'Nothing asks. The update prints no per-part lines and the restart warning gives no cause, because no hook or MCP server changed.'
block
echo 'Approvals before the update:'
approvals > "$SCRATCH/approvals.before"
cat "$SCRATCH/approvals.before"
printf '\nThe skill now says goodbye.\n' >> "$HOOKY/skills/hooky/SKILL.md"
release 1.0.1
run 0 update
if seen 'unchanged since'; then exit 1; fi
if seen 'may run once more'; then exit 1; fi
echo 'Approvals after the update:'
approvals > "$SCRATCH/approvals.after"
cat "$SCRATCH/approvals.after"
cmp "$SCRATCH/approvals.before" "$SCRATCH/approvals.after"
echo 'Approval entries are identical.'
endblock

heading '3. Edit the hook script'
para 'The hook and the MCP server both need approval because a script belongs to the shared code set.'
block
printf '\n# Edit the shared script.\n' >> "$HOOKY/bin/demo-hook.sh"
release 1.0.2
ask 0 y update
test "$(grep -c "^hooky's .* (code shipped with this package changed since you approved" "$SCRATCH/command.out")" -eq 2
seen 'may run once more'
endblock

heading '4. Edit the hook definition'
para 'Changing only the command string changes the hook definition. The MCP server keeps its approval.'
block
sed -i.bak 's/demo-hook.sh\\"/demo-hook.sh\\" --quiet/' "$HOOKY/hooks/hooks.json"
rm "$HOOKY/hooks/hooks.json.bak"
release 1.0.3
ask 0 y update
seen 'the definition changed'
if seen 'demo-mcp  1 MCP server'; then exit 1; fi
endblock

# Compare the real update's lock with its committed parent.
git init -q -b main
git add ks.toml ks.lock
fixture_commit "$PROJECT" 'record approvals before the powers change'

heading '5. Add a host to the hook powers'
block
sed -i.bak 's/"example.test"/"example.test", "example.org"/' "$HOOKY/ks.toml"
rm "$HOOKY/ks.toml.bak"
release 1.0.4
ask 0 y update
seen 'the publisher now also says it connects to `example.org`'
seen 'the declared powers changed'
run 0 why hooky
if seen 'reads nothing'; then exit 1; fi
run 0 why hooky -v
seen 'Declared entries:'
endblock

heading '6. Skip the hook on a fresh install'
SCRATCH=$(cd "$(mktemp -d)" && pwd -P)
scratch_init
SKIP=$SCRATCH/work/skip
mkdir -p "$SKIP" "$SCRATCH/.codex"
cp "$FIXTURES/.gitconfig" "$SCRATCH/.gitconfig"
printf '[projects."%s"]\ntrust_level = "trusted"\n' "$SKIP" > "$SCRATCH/.codex/config.toml"
cd "$SKIP"
block
ask 0 'c;y;n;y' add hooky --git "$URL"
cat ks.toml
grep -Fq 'version = "^1.0.4", without = ["hook:session_start"]' ks.toml
approvals
test "$(approvals | grep -c '^kind = ')" -eq 1
approvals | grep -Fq 'kind = "mcp"'
echo '$ Codex app-server hooks/list'
record 0 agent python3 -I "$PROOF_DIR/codex_rpc.py" "$SKIP" '[["hooks/list",{"cwds":["$cwd"]}]]'
seen '"hooks": []'
endblock

heading '7. Check review warnings and an invalid table'
SCRATCH=$FIXTURES
cd "$PROJECT"
git add ks.toml ks.lock
fixture_commit "$PROJECT" 'record updated hook approval'
block
run 0 check --against HEAD~1
seen 'hooky 1.0.4: approval for hook session_start (hooks/hooks.json) changed, its declared powers changed'
if seen 'executable digest'; then exit 1; fi
BAD=$SCRATCH/work/bad
mkdir -p "$BAD"
cp -R "$HOOKY/skills" "$BAD/"
cat > "$BAD/ks.toml" <<'TOML'
[package]
name = "hooky"
version = "1.0.0"

[hooks.missing]
net = ["example.test"]
TOML
cd "$BAD"
run 1 check
seen 'missing'
mkdir -p "$SCRATCH/work/excluded/hooky"
cd "$SCRATCH/work/excluded"
cp -R "$BAD/skills" hooky/
printf '[package]\nname = "hooky"\nversion = "1.0.0"\n' > hooky/ks.toml
printf '[dependencies]\nhooky = { path = "hooky", without = ["hook:stop"] }\n' > ks.toml
run 0 check
seen 'hook:stop'
endblock

heading '8. Registry verification'
para 'The tests assert an `unknown_executable` response (HTTP 422), an undeclared flag for the inline hook even with another hook declared, and a hold when an undeclared hook script changes.'
cd "$REPO"
block
for test in \
  rejects_powers_tables_for_unknown_executables \
  a_declared_hook_does_not_hide_an_undeclared_inline_hook_or_server \
  a_changed_script_under_undeclared_hooks_is_held_like_a_declared_one
do
  printf '$ cargo test --locked -p registry-service --lib verify::tests::%s -- --exact --nocapture\n' "$test"
  CARGO_TERM_COLOR=never "$CARGO" test --locked -p registry-service --lib "verify::tests::$test" -- --exact --nocapture
done
endblock

heading 'What read badly, and what changed'
cat <<'MD'

- The prompt offers `c` to choose parts to leave out, then asks for confirmation before installing the remaining parts.

- The lock review printed two long digests and left readers to infer what changed. It now names the kind of change. Add `-v` to see the digests.
- After a hook script edit, the MCP server said the code it runs changed. Both parts now say code shipped with the package changed. A shared code change affects every executable part in the package.
- Skipping a hook left a space before the new comma in the manifest. Appending the exclusion now keeps the spacing at the closing brace and places the comma next to the version.

- The prompt said "reads nothing, writes nothing, connects to `example.test`" as plain fact, above the declared list. A hook that reads `~/.ssh` and declares no files would have been described as reading nothing. Every statement about powers now starts with "The publisher says" and ends with "Nothing enforces this yet.", from one constant that the sandbox work will change. The summary and the duplicate list are one line now. The list of entries is under `-v`. `ks info`, `ks why` and the update preview use the same form.
- A skills-only update printed two "is unchanged since" lines and warned that the previous hook may run once more, although no hook changed. When nothing asks, the update prints no per-part lines (`-v` shows them). The restart warning gives its cause and its two-restart help only when the definition or code of a hook or MCP server for that agent changed or the part was removed.
- `ks check --against` printed "changed approval for hook: session_start (hooks/hooks.json) (its declared powers changed)". It now reads "hooky 1.0.4: approval for hook session_start (hooks/hooks.json) changed, its declared powers changed".
- The first-install decline pointed to a manifest that did not exist yet. The help for `ks add` now offers `s` at the prompt or `--without <part>` on the command line.

### Not changed

- Shell lines in command Markdown bodies stay under the agent's tool prompts. They do not enter the shared code digest.
- Other agents' manifests, such as `gemini-extension.json`, are shared code inputs. A version bump in one of those files can ask again for every part.
- `ks check --against` reads lock files, which store the digest of each powers declaration. The warning can identify a powers change. The added host or file path is available in the update review.

See the [executable-parts rule](../executable-parts.md) and the [sync reference](../sync.md).
MD
