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
  AGENT_ENV="TMPDIR=$SCRATCH NO_COLOR=1 COLUMNS=100 GIT_TERMINAL_PROMPT=0 KNACKSACK_CACHE_DIR=$SCRATCH/cache KNACKSACK_CONFIG_DIR=$SCRATCH/config KNACKSACK_STATE_DIR=$SCRATCH/state" agent "$@"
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
prompt_count() { test "$(grep -c '^? Let ' "$SCRATCH/command.out")" -eq "$1"; }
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
The fixtures use local Git repositories and path packages. The agent CLIs inherit a scratch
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
seen 'pyright-lsp  1 language server'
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
for label in 'runs at session start' 'skill review-code' 'demo-mcp  1 MCP server' 'pyright-lsp  1 language server' 'code/mod.js  1 module' 'demo-monitor  1 monitor' 'statusLine  1 status line'; do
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
seen 'demo-mcp  1 MCP server'
seen 'runs when a session starts'
seen 'Codex does not run this.'
absent 'Codex does not match what ks installed'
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
absent '? Let '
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
absent '? Let '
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
seen 'Changed since you approved 1.1.0:'
seen "the part's definition changed"
approvals > "$SCRATCH/approval.before"
printf '\nNew instructions in the body.\n' >> "$skill_repo/skills/review-code/SKILL.md"
release_parts "$skill_repo" 1.1.2
run 0 update
absent '? Let '
approvals > "$SCRATCH/approval.after"
cmp "$SCRATCH/approval.before" "$SCRATCH/approval.after"
echo 'The lock approval is identical after the body-only edit.'
endblock

heading '6. Skip the skill for both agents'
project skip
trust_project
block
ask 0 'c;y;n;y' add skip-skill --git https://example.test/skip-skill.git
seen 'leaves out the whole skill review-code'
seen 'yes, install the rest'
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
absent '? Let '
endblock

project loose
block
ask 1 n add loose-hook --git https://example.test/loose-hook.git --agent claude
seen 'cannot be left out on its own'
seen 'no, install nothing (default, same as Enter)'
absent 'c  choose parts to leave out'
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
  absent '? Let '
  case "$fixture" in
    bad-lsp) seen '.lsp.json' ;;
    bad-yaml) seen 'skills/bad-yaml/SKILL.md' ;;
    bad-settings) seen 'hooks in plugin settings.json are not supported' ;;
  esac
  test ! -e ks.lock
  test ! -e .claude
  endblock
done

heading '9. Review a hook in a bare skill support file'
project bare-skill
mkdir -p bare
printf '%s\n' '---' 'name: bare' 'description: Bare skill for the proof.' '---' > bare/SKILL.md
part_frontmatter bare/references/review.md support
block
ask 1 n add bare --path bare --agent claude -v
prompt_count 1
seen 'references/review.md'
seen 'cannot be left out on its own'
seen 'no, install nothing (default, same as Enter)'
absent 'c  choose parts to leave out'
endblock

heading '10. Show an HTTP header helper and hook command details'
project command-details
mkdir -p details/hooks
printf '%s\n' '{"remote":{"type":"http","url":"https://example.test/mcp","headersHelper":"/usr/bin/true proof-headers"},"stdio":{"command":"/usr/bin/true","args":["two words",1,{"mode":"proof"},[2,3]]}}' > details/.mcp.json
printf '%s\n' '{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"/usr/bin/true","args":["two words","",1]},{"type":"command","command":"/usr/bin/true","shell":"bash"},{"type":"http","url":"https://example.test/hook","cwd":"work","envFile":"hook.env"},{"type":"prompt","prompt":"Proof prompt"},{"type":"agent","prompt":"Proof agent"},{"type":"mcp_tool","server":"remote","tool":"check"}]}]}}' > details/hooks/hooks.json
printf '%s\n' '{"statusLine":{"type":"command","command":"/usr/bin/true status"}}' > details/settings.json
review_command_details() {
  # shellcheck disable=SC2016
  seen 'connects to `https://example.test/mcp` and runs `/usr/bin/true proof-headers` for its headers'
  # shellcheck disable=SC2016
  seen 'with arguments `["two words","",1]`'
  # shellcheck disable=SC2016
  seen 'with shell `bash`'
  # shellcheck disable=SC2016
  seen 'sends an HTTP request to `https://example.test/hook` with cwd `work` and envFile `hook.env`'
  # shellcheck disable=SC2016
  seen 'runs `/usr/bin/true "two words" 1 {"mode":"proof"} [2,3]`'
  # shellcheck disable=SC2016
  seen 'runs `/usr/bin/true status`'
}
block
ask 1 n add details --path details --agent claude -v
prompt_count 1
review_command_details
printf '[dependencies]\ndetails = { path = "details", agents = ["claude"] }\n' > ks.toml
run 0 lock
run 0 why details
review_command_details
run 0 info --local details -v
review_command_details
endblock

heading '11. Explain why an installation tree cannot be read'
project linked-skill
mkdir -p linked/skills linked/code
ln -s ../code linked/skills/linked
printf '[dependencies]\nlinked = { path = "linked" }\n' > ks.toml
block
run 1 lock
seen 'cannot copy plugin symlink'
# Simulate a lock written before lock validated component loaders.
digest=$(python3 -I -c 'import runpy, sys; print(runpy.run_path(sys.argv[1])["checksum"]("tree", [{"path": "skills/linked", "kind": "l", "text": "../code"}]))' "$REPO/docs/checksum-reference.py")
printf 'version = 1\n\n[[package]]\nname = "linked"\nsource = "path+linked"\nchecksum = "%s"\n' "$digest" > ks.lock
echo 'Seeded a matching lock entry to exercise a query of an older lock.'
run 0 why linked
seen 'cannot read loader "skills/linked"'
seen 'cannot copy plugin symlink'
run 0 list -v
seen 'cannot copy plugin symlink'
run 1 info --local linked
seen 'cannot copy plugin symlink'
endblock

heading '12. Check executable powers for a Codex-only package'
project codex-check
mkdir -p checked/.codex-plugin
cd checked
printf '%s\n' '[package]' 'name = "checked"' 'version = "1.0.0"' 'agents = ["codex"]' > ks.toml
printf '%s\n' '{"name":"checked","version":"1.0.0","description":"Codex check fixture"}' > .codex-plugin/plugin.json
part_lsp "$PWD"
printf '%s\n' '{"statusLine":{"type":"command","command":"/usr/bin/true"}}' > settings.json
part_frontmatter skills/review-code/SKILL.md ignored
block
echo '$ cat ks.toml'
record 0 cat ks.toml
run 0 check --json
seen '"warnings":[]'
endblock

heading '13. Refuse malformed README frontmatter across lock, check and preview'
project malformed-skill
mkdir -p malformed
printf '[dependencies]\nmalformed = { path = "malformed" }\n' > ks.toml
printf '%s\n' '[package]' 'name = "malformed"' 'version = "1.0.0"' > malformed/ks.toml
printf '%s\n' '---' 'name: malformed' 'description: Proof skill.' '---' > malformed/Skill.md
printf '%s\n' '---' 'description: Use when: setting up hooks' '---' > malformed/README.md
# shellcheck disable=SC2016
printf '\nThe bare skill starts with a mixed-case `Skill.md`. Run `ks check` inside\n`malformed/` and the other two commands from the consuming project. Quoting\nthe README description fixes its YAML. Moving the README outside the skill\nfolder also avoids parsing it as skill content.\n'
block
run 1 lock
seen 'README.md'
seen 'invalid frontmatter YAML: mapping values are not allowed in'
seen 'this context at byte 21 line 1 column 22'
(cd malformed && run 1 check)
seen 'README.md'
seen 'invalid frontmatter YAML: mapping values are not allowed in'
seen 'this context at byte 21 line 1 column 22'
run 1 sync --agent claude --dry-run
seen 'README.md'
seen 'invalid frontmatter YAML: mapping values are not allowed in'
seen 'this context at byte 21 line 1 column 22'
test ! -e ks.lock
echo 'Workaround: description: "Use when: setting up hooks"'
printf '%s\n' '---' 'description: "Use when: setting up hooks"' '---' > malformed/README.md
run 0 lock
(cd malformed && run 0 check)
run 0 sync --agent claude --dry-run
endblock

heading '14. Refuse a stray event beside the hooks map'
project stray-hook-key
mkdir -p stray/hooks
printf '%s\n' '{"hooks":{},"Stop":[{"hooks":[{"type":"command","command":"/usr/bin/true"}]}]}' > stray/hooks/hooks.json
printf '[dependencies]\nstray = { path = "stray" }\n' > ks.toml
block
run 1 sync --agent claude --dry-run
seen 'unexpected key "Stop" next to hooks'
test ! -e ks.lock
endblock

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
| `output::sync::prompt_tests::prompt_accepts_only_a_bounded_yes_from_its_reader` | Exact `Let demo run this code?` text and bounded answers. | All six |
| `output::sync::prompt_tests::choosing_parts_requires_confirmation_of_the_remaining_install` | Exact follow-up question and explicit confirmation of the remaining install. | All six |
| `output::sync::prompt_tests::the_prompt_shows_the_grouped_review_then_asks_once` | Whole grouped hook and MCP prompt. | All six |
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
| `bare_skill_queries_follow_the_install_view` | The review, lock and queries agree on the support-file hook and omit the LSP outside the installed skill. | All six |
| `bare_skill_hooks_agree_between_preview_and_install` | Hooks in bare-skill Markdown keep their package-relative paths through installation. | All six |
| `review_and_queries_show_additional_command_fields` | Exact text for headers helpers, hook arguments and shell, and server and monitor arguments. | All six |
| `queries_report_invalid_executable_loaders` | Local queries include the loader error and preserve known approvals where available. | All six |
| `queries_report_component_symlinks` | Local queries include the rejected symlink path and cause. | macOS and Linux. Uses a Unix symlink fixture. |
| `local_info_explains_when_no_parts_can_be_listed` | A missing or changed tree with no approvals gives a warning and a recovery command. | All six |
| `skipping_another_part_still_reviews_frontmatter_under_an_event_exclusion` | The skip prompt retains the frontmatter hook when a loader hook of the same event is excluded. | macOS and Linux. Uses a PTY. |
| `check_restricts_executable_powers_to_targeted_agents` in `crates/knacksack/tests/check.rs` | An authored package's agent targets control which parts need declarations. | All six |
| `markdown_in_a_bare_skill_keeps_its_path_and_runs_as_skill_frontmatter` and `skill_folders_and_manifest_skill_directories_include_nested_markdown` in `knacksack-index` | Bare skills and configured skill folders include nested Markdown. | All six |
| `manifest_component_root_paths_cover_the_package`, `manifest_component_kind_can_make_an_agent_hook_runnable` and `restricts_yaml_parsing_to_component_markdown` in `knacksack-index` | Only Markdown in a component is parsed, with the source kind determined by its component loader. | All six |
| `refuses_component_symlinks_that_could_reclassify_an_agent_hook` and `null_frontmatter_hooks_are_empty` in `knacksack-index` | Rejects symlink-based component reclassification and accepts empty YAML hooks. | All six. The symlink test uses in-memory entries. |
| `a_wrapped_mcp_loader_hashes_siblings_without_listing_them_as_servers`, `inline_server_maps_refuse_nested_wrappers`, `hook_files_refuse_flat_events_next_to_wrapped_hooks_or_modules` and `lsp_and_monitor_wrappers_reject_siblings_in_default_and_named_loaders` in `knacksack-index` | Distinguishes valid loader metadata from unsupported wrapper shapes. | All six |
| `sync::diff::tests::diff_keeps_the_lock_approval_and_reports_a_loader_failure` | An approval diff keeps the recorded part and describes why its loader could not be read. | All six |
| `verify::tests::publishes_a_hook_from_an_agent_file_when_loaded_as_a_command` | A command-loaded hook remains publishable when its path is under the agents directory. | All six |
| `unix::repair_requires_local_approval_for_each_new_executable_kind` and `unix::unsupported_hook_details_in_json_and_narrow_verbose_output` in `crates/knacksack/tests/doctor.rs` | Repair requires approval and reports agent-specific hook command details. | macOS and Linux. Use shell fake agents. |
| `unix::codex_gate_preserves_native_copy_when_a_hook_cannot_run` and `unix::executable_parts_require_separate_adoption_trust` in `crates/knacksack/tests/adopt.rs` | Adoption preserves the native copy when a hook cannot run and prompts separately for executable parts. | macOS and Linux. Use shell fake agents. |
| `checks_module_only_hook_loaders_and_module_declarations` in `crates/knacksack/tests/check.rs` | A module-only loader can declare its powers. | All six |
| `lock::tests::lock_and_tree_exclude_the_same_parts` | The lock matches install exclusions. | All six |
| `generated_canonical_manifest_collides_with_long_s_manifest` in `knacksack-index` | Generated manifests reject folded path collisions. | All six |
| `proven_hook_forms_are_supported_at_stage_and_verify` and `sync_restages_the_previous_marker_and_grants_twelve_hooks_without_rewriting_lock` in `agents::codex::trust_tests` | The adapter accepts the supported hook forms and refreshes the old marker while keeping the lock. | All six |
| `codex_scratch_home_reports_proven_hook_forms` in `agents::codex::trust_tests` | The real CLI reports the supported hook forms. | Ignored in CI. Needs the real CLI and a scratch home. |
| `lock_check_and_sync_refuse_malformed_markdown_in_skill_scope` | Lock, author check and sync report the same YAML cause for both bare skills and plugins with a whole-package skill directory. | All six |
| `prompt_and_queries_show_hook_kinds_settings_and_execution_fields` | The prompt and local queries share hook, setting and server descriptions, including JSON arguments and execution fields. | All six |
| `lock_validates_loaders_without_recording_new_approvals` in `crates/knacksack/tests/lock.rs` | Lock rejects an invalid loader and records no new approvals for a valid one. | All six |
| `hook_files_refuse_each_unknown_key` in `knacksack-index` | A stray wrapped-loader key gets a diagnostic naming the key. | All six |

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

### Review round

- Local info used to put `(Claude Code)` beside `(.lsp.json)`.
  Scenario 2 now reads `language server: pyright-lsp (.lsp.json), Claude Code only`.
  The loader path stays with the part, and the agent label follows it.
- A generic read warning left readers to guess which file failed. Scenario
  11 now gives `cannot read loader "skills/linked": cannot copy plugin symlink`
  under the headline in all three queries.
- The bare skill's hook now appears under its actual support-file path.
  The same line tells readers it cannot be left out on its own, and the prompt
  offers only yes or no.
- A URL alone did not show that the MCP server also starts a header helper.
  Scenario 10 names the helper and shows the hook arguments and shell.
- Scenario 12 records an empty warning list for a Codex-only authoring check.
  Its LSP, skill hook and command setting require no powers tables for Codex.
- The mixed plugin now exercises a literal `${PLUGIN_ROOT}` command.
  Codex reports the expanded cache path and a trusted hook, with no loader
  warnings.

### Final review round

- The local queries now explain what every discovered part does. The
  `statusLine` command is visible in scenario 2. Scenario 10 shows the
  HTTP request target, working directory and environment file, plus labels
  for prompt, agent and MCP tool hooks. Both queries show the same actions
  as the prompt. The command lists keep the number, object and array
  arguments in JSON.
- Lock now rejects the same malformed README as author check and sync
  preview. All three name `README.md` and report the mapping-value error
  at byte 21, line 1, column 22. Quoting the description lets all three
  succeed with the mixed-case `Skill.md` still in place.
- A stray `Stop` key beside `hooks` now gets a diagnostic naming the key.
  The failed preview leaves no lock.
- The symlink scenario now seeds a matching older lock after recording the
  fresh lock refusal. This keeps the query failure visible without implying
  that the current lock command still accepts the tree.
- The first preview capture exposed the machine's temporary directory in
  its diagnostic. The proof now runs previews with `TMPDIR` under the
  scratch home, so the existing path cleanup covers them.

The rerun surfaced no additional CLI defect.

### Not changed

- The transcript keeps the short progress lines printed by the plain terminal.
  They record the phases before the review and after acceptance.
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
layout. This review round changed only proof files.

The earlier offline docs replay used scratch fixtures for the getting-started
sequence and the authoring sequence through the version checks. It also ran
the local package queries and the migration inventory commands. Registry
commands and examples needing remote repositories use signed fixtures or
local Git equivalents where available. No live publish, yank, provider
installation, or authenticated agent session was run.
MD
