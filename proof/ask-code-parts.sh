#!/bin/sh
# Usage: proof/ask-code-parts.sh [path-to-ks] | proof/sync-commands-clean.sh > docs/proof/ask-code-parts.md
set -eu
PROOF_DIR=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$PROOF_DIR/.." && pwd)
# shellcheck source=proof/lib.sh
. "$PROOF_DIR/lib.sh"
# shellcheck source=proof/sync-fixtures.sh
. "$PROOF_DIR/sync-fixtures.sh"
# shellcheck source=proof/part-fixtures.sh
. "$PROOF_DIR/part-fixtures.sh"
KS=${1:-$REPO/target/release/ks}
KS=$(cd "$(dirname "$KS")" && pwd)/$(basename "$KS")
test -x "$KS"
CLAUDE=$(command -v claude)
CODEX=$(command -v codex)
PATH=/usr/bin:/bin:$(dirname "$CLAUDE"):$(dirname "$CODEX"):$PATH
export PATH
SCRATCH=$(cd "$(mktemp -d)" && pwd -P)
scratch_init
printf 'HOME=%s\n' "$SCRATCH" >&2

block() { printf '\n```text\nHOME=%s\n' "$SCRATCH"; }
endblock() { printf '```\n'; }
heading() { printf '\n## %s\n' "$1"; }

# Preserve the failure while showing the final audit even on an early exit.
finish() {
  result=$?
  block
  home_check
  endblock
  cmp -s "$SCRATCH/guard.before" "$SCRATCH/guard.after" || result=1
  exit "$result"
}
trap finish EXIT

record() {
  expected=$1
  shift
  home_guard_snapshot "$SCRATCH/guard.cmd.before"
  rc=0
  "$@" > "$SCRATCH/command.out" 2>&1 </dev/null || rc=$?
  cat "$SCRATCH/command.out"
  case "$*" in *"$PROOF_DIR/pty-answer.py"*) ;; *) printf '[exit %s]\n' "$rc" ;; esac
  home_guard_snapshot "$SCRATCH/guard.cmd.after"
  if cmp -s "$SCRATCH/guard.cmd.before" "$SCRATCH/guard.cmd.after"; then
    echo '[real-home audit: agent config identical]'
  else
    echo '[real-home audit: agent config CHANGED]'
    exit 1
  fi
  if seen 'Hooks need review'; then
    echo 'Stopped at Hooks need review.' >&2
    exit 1
  fi
  if [ "$rc" -ne "$expected" ]; then
    echo "Expected exit $expected, got $rc." >&2
    exit 1
  fi
}

ks_env() {
  AGENT_ENV="NO_COLOR=1 COLUMNS=100 GIT_TERMINAL_PROMPT=0 KNACKSACK_CACHE_DIR=$SCRATCH/cache KNACKSACK_CONFIG_DIR=$SCRATCH/config KNACKSACK_STATE_DIR=$SCRATCH/state" agent "$@"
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
absent() { if seen "$1"; then echo "Unexpected output: $1" >&2; exit 1; fi; }
prompt_count() { test "$(grep -c 'Install these?' "$SCRATCH/command.out")" -eq "$1"; }
approvals() { sed -n '/^\[\[package.approval\]\]/,+4p' ks.lock; }

project() {
  mkdir -p "$SCRATCH/work/$1"
  cd "$SCRATCH/work/$1"
}

trust_project() {
  mkdir -p "$SCRATCH/.codex"
  printf '\n[projects."%s"]\ntrust_level = "trusted"\n' "$PWD" >> "$SCRATCH/.codex/config.toml"
}

printf '# Ask before executable parts\n\n<!-- diataxis: reference -->\n\n'
cat <<'MD'
Build with `cargo build --release --locked`. From the repository root, run
`proof/ask-code-parts.sh | proof/sync-commands-clean.sh > docs/proof/ask-code-parts.md`.
The fixtures use local Git repositories. The agent CLIs inherit a scratch
HOME with no credentials. The audits compare the real agent configuration
before and after each command and across the full run.

Claude Code was used offline. The transcript checks the files `ks` installs
and the agent's plugin listing. Running Claude Code frontmatter hooks in a
session was outside this check because the scratch home has no login.
MD

heading 'Environment'
block
printf '$ sw_vers\n'
record 0 sw_vers
printf '$ claude --version\n'
record 0 agent claude --version
printf '$ codex --version\n'
record 0 agent codex --version
run 0 --version
endblock

part_fixtures

heading '1. Decline an LSP-only install, then accept it'
project lsp
block
ask 1 n add lsp-only --git https://example.test/lsp-only.git --agent claude
prompt_count 1
seen 'language server: pyright-lsp (.lsp.json)'
for path in ks.toml ks.lock .claude "$SCRATCH/state/agents" "$SCRATCH/.claude/settings.json"; do
  test ! -e "$path"
done
echo 'After decline: no manifest, lock, installed agent state, or agent settings.'
git init -q -b main
printf 'version = 1\n' > ks.lock
git add ks.lock
fixture_commit "$PWD" 'record the lock before adding a language server'
ask 0 y add lsp-only --git https://example.test/lsp-only.git --agent claude
prompt_count 1
echo 'Recorded lock approval:'
approvals
approvals | grep -Fq 'kind = "lsp"'
ls -1 .claude
echo '$ claude plugin list --json'
record 0 agent claude plugin list --json
endblock

heading '2. One prompt for all seven parts on Claude Code'
project all-claude
block
ask 1 n add all-parts --git https://example.test/all-parts.git --agent claude
prompt_count 1
for path in ks.toml ks.lock .claude; do test ! -e "$path"; done
ask 0 y add all-parts --git https://example.test/all-parts.git --agent claude
prompt_count 1
for label in 'hook: session_start' 'hook: pre_tool_use in skill review-code' 'MCP server: demo-mcp' 'language server: pyright-lsp' 'module: code/mod.js' 'monitor: demo-monitor' 'status line: statusLine'; do
  seen "$label"
done
test "$(approvals | grep -c '^kind =')" -eq 7
run 0 info --local all-parts
run 0 why all-parts
endblock

heading '3. Install the same plugin and the LSP-only plugin on Codex'
project all-codex
trust_project
block
ask 0 y add all-parts --git https://example.test/all-parts.git --agent codex
prompt_count 1
seen 'hook: session_start'
seen 'MCP server: demo-mcp'
absent 'Codex does not match what ks installed'
for label in 'language server:' 'module:' 'monitor:' 'status line:' 'in skill review-code'; do absent "$label"; done
echo 'Recorded lock approvals:'
approvals
test "$(approvals | grep -c '^kind =')" -eq 2
run 0 info --local all-parts
seen 'Codex does not load this'
run 0 list -v
# shellcheck disable=SC2016
request='[["hooks/list",{"cwds":["$cwd"]}]]'
printf "$ python3 -I proof/codex_rpc.py %s '%s'\n" "$PWD" "$request"
record 0 agent python3 -I "$PROOF_DIR/codex_rpc.py" "$PWD" "$request"
seen 'hooks/hooks.json:session_start:0:0'
seen '"trustStatus": "trusted"'
absent 'failed to parse plugin hooks config'
endblock

project lsp-codex
trust_project
block
run 0 add lsp-only --git https://example.test/lsp-only.git --agent codex
absent 'Install these?'
test -z "$(approvals)"
echo 'No lock approval recorded.'
run 0 info --local lsp-only
seen 'Codex does not load this'
run 0 list -v
endblock

heading '4. Hooks in plugin agent files'
project ignored
block
run 0 add agent-hook --git https://example.test/agent-hook.git --agent claude
absent 'Install these?'
test -z "$(approvals)"
echo 'No lock approval recorded.'
run 0 info --local agent-hook
seen 'Claude Code ignores hooks in plugin agents'
endblock

heading '5. Change a skill hook command, then change only the body'
project update
block
ask 0 y add skill-hook --git https://example.test/skill-hook.git --agent claude
skill_repo=$SCRATCH/repo-work/skill-hook
part_frontmatter "$skill_repo/skills/review-code/SKILL.md" changed
release_parts "$skill_repo" 1.1.1
ask 0 y update
prompt_count 1
seen "code shipped with this package and the part's definition changed since you approved 1.1.0"
approvals > "$SCRATCH/approval.before"
printf '\nNew instructions in the body.\n' >> "$skill_repo/skills/review-code/SKILL.md"
release_parts "$skill_repo" 1.1.2
run 0 update
absent 'Install these?'
approvals > "$SCRATCH/approval.after"
cmp "$SCRATCH/approval.before" "$SCRATCH/approval.after"
echo 'The lock approval is identical after the body-only edit.'
endblock

heading '6. Skip the skill for both agents'
project skip
trust_project
block
ask 0 s:1 add skip-skill --git https://example.test/skip-skill.git
seen 'skipping this hook leaves out skill review-code'
grep -F 'without = ["skills/review-code"]' ks.toml
run 0 list -v
for agent_tree in "$SCRATCH/state/agents/claude" "$SCRATCH/.codex/plugins/cache"; do
  installed=$(find "$agent_tree" -type f -path '*/skip-skill/*/skills/skip-skill/SKILL.md' -o -type f -path '*/skip-skill/skills/skip-skill/SKILL.md')
  test -n "$installed"
  printf 'Installed fixture skill: %s\n' "$installed"
  skills=$(dirname "$(dirname "$installed")")
  test ! -e "$skills/review-code"
  printf 'Absent after skip: %s/review-code\n' "$skills"
done
run 0 sync
absent 'Install these?'
endblock

project loose
block
ask 1 n add loose-hook --git https://example.test/loose-hook.git --agent claude
seen 'cannot be skipped on its own'
seen '[y/N]'
endblock

heading '7. Review the LSP approval in a Git diff'
project lsp
block
run 0 check --against HEAD
seen 'approval for language server pyright-lsp added'
endblock

heading '8. Refuse invalid part loaders without prompting'
for fixture in bad-lsp bad-yaml bad-settings; do
  project "$fixture"
  block
  printf '[dependencies]\n%s = { git = "https://example.test/%s.git" }\n' "$fixture" "$fixture" > ks.toml
  run 1 sync --agent claude
  absent 'Install these?'
  case "$fixture" in
    bad-lsp) seen '.lsp.json' ;;
    bad-yaml) seen 'skills/bad-yaml/SKILL.md' ;;
    bad-settings) seen 'hooks in plugin settings.json are not supported' ;;
  esac
  test ! -e ks.lock
  test ! -e .claude
  endblock
done

heading 'Registry tests'
cat <<'MD'

No registry was contacted by this transcript. The signed fixtures and service
tests exercise the registry side.

| Test | Assertion |
| --- | --- |
| `verify::tests::new_executable_kinds_produce_records_flags_and_holds` | Declared LSP and module records, undeclared flags for the new kinds, and a hold when an executable changes. |
| `verify::tests::powers_cannot_be_declared_for_a_part_ignored_by_all_agents` | The service rejects declarations for ignored plugin agent hooks. |
| `commands::registry_read::tests::search_marks_new_executable_kinds_from_records_and_flags` | Signed records and flags produce `[lsp]`, `[monitor]`, `[module]` and `[setting]` markers and JSON fields. |
| `commands::registry_read::tests::info_hides_undeclared_ids_and_content_digest_unless_verbose_and_json_keeps_them` | Default info displays kind labels. Verbose info and JSON retain the IDs and digest. |
| `registry_client::proof_tests::info_and_outdated_use_signed_parts_even_with_a_locked_short_name` | A signed loopback response shows the LSP in info and filters outdated notes by the lock's agent targets. |

## CI coverage

CI runs workspace tests on macOS, Linux and Windows, on both x86-64 and arm64.
This table describes test eligibility. The real-agent transcript above ran on
macOS. The Linux and Windows results come from CI.

| Test | Fields or lines checked | CI eligibility |
| --- | --- | --- |
| `output::sync::tests::prompt_accepts_only_a_bounded_yes_from_its_reader` | Exact `Install these? [y/N]` text and answers. | All six |
| `output::sync::tests::prompt_skips_numbered_groups_and_retries_invalid_numbers` | Exact skip instructions and choices. | All six |
| `output::sync::tests::the_prompt_shows_the_grouped_review_then_asks_once` | Whole grouped hook and MCP prompt. | All six |
| `sync::trust::tests::the_unattended_error_names_the_parts_that_need_confirmation` | Exact error and terminal or `--trust` help. | All six |
| `sync::trust::tests::prompt_names_every_hook_in_the_event_when_one_was_already_approved` | Exact whole-event skip group and count of already approved hooks. | All six |
| `sync::trust::tests::describe_skip_scope_counts_skill_and_command_hooks` | Exact skip scope lines for skills and commands. | All six |
| `sync::trust::tests::the_review_groups_parts_by_package_with_short_lines` | Exact package header and short part descriptions. | All six |
| `sync::trust::tests::raw_part_ids_appear_only_with_verbose` | Exact verbose hook ID and command. | All six |
| `sync::trust::tests::each_package_and_agent_set_gets_its_own_header` | Exact grouping and local confirmation line. | All six |
| `sync::trust::tests::the_reason_explains_an_unchanged_approval_that_still_needs_confirmation` | Exact changed, local and Codex confirmation reasons. | All six |
| `sync::trust::tests::a_hook_type_ks_cannot_show_and_an_http_mcp_server_read_in_words` | Exact text for an unsupported hook handler and a remote MCP server. | All six |
| `sync::trust::tests::{lsp,monitor,module,setting}_only_blocked_headline` | Exact unattended refusal for each Claude-only kind. | All six |
| `every_executable_kind_appears_in_one_review_and_in_json` | One group, exact command descriptions and JSON part IDs. | All six |
| `lsp_only_review_names_the_server` | Exact review heading and language-server command. | All six |
| `loose_frontmatter_hook_explains_it_cannot_be_skipped` | Skip limitation in the unattended review. | All six |
| `local_info_lists_ignored_hooks_and_single_agent_parts` | Ignored agent-hook reason and Claude-only LSP label. | All six |
| `local_info_respects_targets_and_registry_short_names_keep_their_meaning` | Exact Codex ignore line and registry short-name routing. | All six |
| `local_info_falls_back_to_lock_only_labels_when_the_tree_is_unavailable` | Exact lock-only LSP label and absent loader path. | All six |
| `lock_listings_name_every_kind` | Ordered lock approval kinds and IDs, `why`, and verbose `list`. | All six |
| `agents::codex::generated::tests::generated_hook_loaders_omit_claude_modules` | Generated loader retains its ordinary hook and the source file keeps its module. | All six |
| `lock::tests::lock_round_trips_all_approval_kinds` | Lock reader and writer preserve each kind, ID and digest. | All six |
| `sync::tests::locked_lsp_only_install_declines_before_writes_then_audits_offline` | One LSP review, preserved lock, local approval and offline audit. | All six |
| `registry_client::proof_tests::info_and_outdated_use_signed_parts_even_with_a_locked_short_name` | Exact signed registry info label and two outdated notes. | All six |
| `commands::registry_read::tests::executables_read_as_a_person_would` | Exact registry info labels for all executable kinds. | All six |
| `compares_approval_changes_at_a_git_ref` in `crates/knacksack/tests/check.rs` | Exact added language-server approval and changed approval reasons. | All six |
| `locked_preserves_an_approval_carried_across_a_path_skill_edit` in `crates/knacksack/tests/lock.rs` | A body-only skill edit keeps the existing lock approval. | All six |
| `commands::registry_read::tests::info_hides_undeclared_ids_and_content_digest_unless_verbose_and_json_keeps_them` | Exact undeclared-kind lines and verbose IDs. | All six |
| `codex_only_add_does_not_review_claude_parts` | Empty approval set on a Codex-only add. | macOS and Linux. Uses a shell fake for the Codex CLI. |
| `codex_installs_plugins_with_lsp_monitors_or_bin_without_approvals` | Installs Codex plugins with no approval for Claude-only parts. | macOS and Linux. Uses a shell fake for the Codex CLI. |
| `executable_package_requires_approval_and_trust_records_it_in_locked_order` | Exact unattended help, three approvals and no secret values in review. | macOS and Linux. Installs through shell fakes. |
| `interactive_frontmatter_skip_labels_are_exact` | Exact standalone skill, command and loose-hook skip lines. | macOS and Linux. Uses a PTY. |
| `interactive_skill_skip_lists_every_hook_it_leaves_out` | Exact whole-skill skip group and manifest exclusion. | macOS and Linux. Uses a PTY. |
| `interactive_review_shows_monitor_module_and_setting_commands` | Exact numbered commands and skip instruction. | macOS and Linux. Uses a PTY. |
| `accepted_review_does_not_repeat_new_part_notes` | One LSP line across the prompt and accepted install. | macOS and Linux. Uses a PTY. |
| `executable_part_prompt_transcript` | One interactive question, with and without a skip choice. | Ignored in CI. Manual PTY test on macOS or Linux. |

The unqualified test names are in `crates/knacksack/tests/sync.rs`.

## What read badly, and what changed

- **Before:** The review said `language server: pyright-lsp (.lsp.json)` was
  `new`, then the successful install printed
  `note: lsp-only's language server: pyright-lsp (.lsp.json) is new`.
  The all-parts install repeated seven such notes.
  **After:** The prompt names the new parts once. The install reports its
  result and restart warning. Unattended installs and verbose output retain
  the new-part notes.
- **Before:** Codex returned “unknown field `modules`, expected
  `description` or `hooks`” from its loader and omitted the ordinary
  SessionStart hook from `hooks/list`.
  **After:** The generated Codex loader omits the Claude-only key. The hook
  keeps its file path, approval ID and command. The real Codex query above
  reports it as trusted.
- **Before:** The update guide said a change that touches only skills asks
  nothing. The renamed frontmatter command in scenario 5 asked again.
  **After:** The guide distinguishes changes to a Markdown body from changes
  to hashed frontmatter, which also changes the package's shared code.
  The concepts, migration, adoption and planned-work pages mention approvals
  for executable parts beyond loader hooks and MCP servers.

### Not changed

- The reviewed parts repeat the undeclared-powers line. Each fixture part
  has its own declaration status, and the line also appears in information
  commands where people may inspect only one part.
- Update prints an approval diff before asking. The diff and prompt give
  readers different context. The diff shows the revision and what changed.
  The prompt includes the command and the publisher's declaration.
- Loader errors include the cache path and the loader's package-relative path.
  The transcript keeps both so readers can see which copy failed validation.
- The Codex project MCP warning describes a runtime limit. The approval
  keeps the recorded MCP part visible when the package is inspected.
- A file under `bin/`, a script under `workflows/*.js`, shell lines in
  Markdown bodies and `allowed-tools` have no dedicated part IDs. Hooks in
  plugin agent files stay visible with Claude Code's ignore reason. The
  [executable-parts reference](../executable-parts.md) records these limits
  and the YAML crate choice and RustSec check dated 2026-12-15.

## Documentation audit

The approval examples above exercise `info --local`, `why`, `list -v`,
`add`, `sync`, `update` and `check --against`. The checksum reference
checks the published digest vectors. The workspace command-reference test
compares the visible commands and their long flags, including `--local`,
with the reference page. The docs site build checks links, HTML and table
layout.

The offline docs replay used scratch fixtures for the getting-started
sequence and the authoring sequence through the version checks. It also ran
the local package queries and the migration inventory commands. Registry
commands and examples needing remote repositories use signed fixtures or
local Git equivalents where available. No live publish, yank, provider
installation, or authenticated agent session was run.
MD
