# Powers transcript

This historical transcript records earlier prompt wording. See [the sync reference](../sync.md#executable-part-approvals) for the current trust review and picker.

<!-- diataxis: reference -->


Recorded with the real Claude Code and Codex CLIs under `env -i HOME=<scratch>`. The audit compares real-home agent config hashes and directory counts before and after each command.

Build with `cargo build --release --locked --bin ks`, then run `proof/powers.sh | proof/sync-commands-clean.sh` from the repository root.

## Environment

```text
HOME=<scratch>
$ claude --version
HOME=<scratch>
2.1.348 (Claude Code)
[exit 0]
[real-home audit: agent config identical]
$ codex --version
HOME=<scratch>
codex-cli 0.170.0
[exit 0]
[real-home audit: agent config identical]
$ ks --version
knacksack 0.1.0
[exit 0]
[real-home audit: agent config identical]
```

## 1. Decline and accept the first install

These update scenarios target Claude Code. Codex also tracks trust for the whole installed plugin, so its own confirmation can change on a skills-only update.

```text
HOME=<scratch>
$ ks add hooky --git https://example.test/hooky.git --agent claude (terminal, answer: n)
hooky 1.0.0, for Claude Code:
  1. hook: session_start (hooks/hooks.json) runs `"${PLUGIN_ROOT}/bin/demo-hook.sh"`
    new
    The publisher says it only connects to `example.test` and runs `git`. Nothing enforces this yet.
  2. MCP server: demo-mcp runs `python3 ${CLAUDE_PLUGIN_ROOT}/bin/mcp-server.py`
    new
    does not say what it may do: assume it can read and write anything and reach any server
Enter s to skip selected hooks or MCP servers.
Install these? [y/N/s] n
error: installation declined
  help: answer s at the prompt to skip a part, or pass `--without <part>`
[exit 1]
[real-home audit: agent config identical]
After decline: no ks.toml, ks.lock or agent state.
$ ks add hooky --git https://example.test/hooky.git --agent claude (terminal, answer: y)
hooky 1.0.0, for Claude Code:
  1. hook: session_start (hooks/hooks.json) runs `"${PLUGIN_ROOT}/bin/demo-hook.sh"`
    new
    The publisher says it only connects to `example.test` and runs `git`. Nothing enforces this yet.
  2. MCP server: demo-mcp runs `python3 ${CLAUDE_PLUGIN_ROOT}/bin/mcp-server.py`
    new
    does not say what it may do: assume it can read and write anything and reach any server
Enter s to skip selected hooks or MCP servers.
Install these? [y/N/s] y
Installed 1 package in 2.71s
warning: untested claude version
  cause: 2.1.348 (Claude Code)
warning: restart Claude Code to load the changes
note: created <scratch>/work/project/ks.toml
note: hooky's hook: session_start (hooks/hooks.json) is new
note: hooky's MCP server: demo-mcp is new
[exit 0]
[real-home audit: agent config identical]
```

## 2. Skill text and version bump

Nothing asks. The update prints no per-part lines and the restart warning gives no cause, because no hook or MCP server changed.

```text
HOME=<scratch>
Approvals before the update:
[[package.approval]]
kind = "hook"
id = "hooks/hooks.json:session_start:0:0"
digest = "sha256:b0fbb9d5cfabfc25206e0771eaabf54f60788a677440985d146e6d24fe819a09"
powers = "sha256:6fc257c7bec3361774d15c518dc07e194d2345cbba3080428670eea5cf527026"
[[package.approval]]
kind = "mcp"
id = "demo-mcp"
digest = "sha256:644bce77ae3eafecd2c44697dfc0ec9eec3e60ef829cfffc20e41fd4365cf810"
powers = "sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee"
$ ks update
hooky 1.0.0 -> 1.0.1
Updated 1 package in 2.47s
warning: untested claude version
  cause: 2.1.348 (Claude Code)
warning: restart Claude Code to load the changes
[exit 0]
[real-home audit: agent config identical]
Approvals after the update:
[[package.approval]]
kind = "hook"
id = "hooks/hooks.json:session_start:0:0"
digest = "sha256:b0fbb9d5cfabfc25206e0771eaabf54f60788a677440985d146e6d24fe819a09"
powers = "sha256:6fc257c7bec3361774d15c518dc07e194d2345cbba3080428670eea5cf527026"
[[package.approval]]
kind = "mcp"
id = "demo-mcp"
digest = "sha256:644bce77ae3eafecd2c44697dfc0ec9eec3e60ef829cfffc20e41fd4365cf810"
powers = "sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee"
Approval entries are identical.
```

## 3. Edit the hook script

The hook and the MCP server both need approval because a script belongs to the shared code set.

```text
HOME=<scratch>
$ ks update (terminal, answer: y)
hooky 1.0.1 -> 1.0.2
hooky's hook: session_start (hooks/hooks.json) (code shipped with this package changed since you approved 1.0.1)
hooky's MCP server: demo-mcp (code shipped with this package changed since you approved 1.0.1)
hooky 1.0.2, for Claude Code:
  1. hook: session_start (hooks/hooks.json) runs `"${PLUGIN_ROOT}/bin/demo-hook.sh"`
    code shipped with this package changed since you approved 1.0.1
    The publisher says it only connects to `example.test` and runs `git`. Nothing enforces this yet.
  2. MCP server: demo-mcp runs `python3 ${CLAUDE_PLUGIN_ROOT}/bin/mcp-server.py`
    code shipped with this package changed since you approved 1.0.1
    does not say what it may do: assume it can read and write anything and reach any server
Enter s to skip selected hooks or MCP servers.
Install these? [y/N/s] y
Updated 1 package in 2.42s
warning: untested claude version
  cause: 2.1.348 (Claude Code)
warning: restart Claude Code to load the changes
  cause: the previous version of a hook or MCP server may run once more
  help: two restarts may be needed to load the new version
[exit 0]
[real-home audit: agent config identical]
```

## 4. Edit the hook definition

Changing only the command string changes the hook definition. The MCP server keeps its approval.

```text
HOME=<scratch>
$ ks update (terminal, answer: y)
hooky 1.0.2 -> 1.0.3
hooky's MCP server: demo-mcp is unchanged since 1.0.2
hooky's hook: session_start (hooks/hooks.json) (the definition changed since you approved 1.0.2)
hooky 1.0.3, for Claude Code:
  1. hook: session_start (hooks/hooks.json) runs `"${PLUGIN_ROOT}/bin/demo-hook.sh" --quiet`
    the definition changed since you approved 1.0.2
    The publisher says it only connects to `example.test` and runs `git`. Nothing enforces this yet.
Enter s to skip selected hooks or MCP servers.
Install these? [y/N/s] y
Updated 1 package in 2.65s
warning: untested claude version
  cause: 2.1.348 (Claude Code)
warning: restart Claude Code to load the changes
  cause: the previous version of a hook or MCP server may run once more
  help: two restarts may be needed to load the new version
[exit 0]
[real-home audit: agent config identical]
```

## 5. Add a host to the hook powers

```text
HOME=<scratch>
$ ks update (terminal, answer: y)
hooky 1.0.3 -> 1.0.4
hooky's MCP server: demo-mcp is unchanged since 1.0.3
hooky's hook: session_start (hooks/hooks.json) (the declared powers changed since you approved 1.0.3)
  the publisher now also says it connects to `example.org`
  Nothing enforces this yet.
hooky 1.0.4, for Claude Code:
  1. hook: session_start (hooks/hooks.json) runs `"${PLUGIN_ROOT}/bin/demo-hook.sh" --quiet`
    the declared powers changed since you approved 1.0.3
    The publisher says it only connects to `example.org` and `example.test` and runs `git`. Nothing enforces this yet.
Enter s to skip selected hooks or MCP servers.
Install these? [y/N/s] y
Updated 1 package in 2.09s
warning: untested claude version
  cause: 2.1.348 (Claude Code)
warning: restart Claude Code to load the changes
[exit 0]
[real-home audit: agent config identical]
$ ks why hooky
hooky (direct requirement in ks.toml)
  hook: session_start (hooks/hooks.json)
    The publisher says it only connects to `example.org` and `example.test` and runs `git`. Nothing enforces this yet.
  MCP server: demo-mcp
    does not say what it may do: assume it can read and write anything and reach any server
[exit 0]
[real-home audit: agent config identical]
$ ks why hooky -v
hooky (direct requirement in ks.toml)
  hook: session_start (hooks/hooks.json)
    The publisher says it only connects to `example.org` and `example.test` and runs `git`. Nothing enforces this yet.
    Declared entries:
      connects to `example.org`
      connects to `example.test`
      runs `git`
  MCP server: demo-mcp
    does not say what it may do: assume it can read and write anything and reach any server
[exit 0]
[real-home audit: agent config identical]
```

## 6. Skip the hook on a fresh install

```text
HOME=<scratch>
$ ks add hooky --git https://example.test/hooky.git (terminal, answer: s:1)
hooky 1.0.4, for Claude Code and Codex:
  1. hook: session_start (hooks/hooks.json) runs `"${PLUGIN_ROOT}/bin/demo-hook.sh" --quiet`
    new
    The publisher says it only connects to `example.org` and `example.test` and runs `git`. Nothing enforces this yet.
  2. MCP server: demo-mcp runs `python3 ${CLAUDE_PLUGIN_ROOT}/bin/mcp-server.py`
    new
    does not say what it may do: assume it can read and write anything and reach any server
Enter s to skip selected hooks or MCP servers.
Install these? [y/N/s] s

Skipping removes a part for every agent.
Skip which? (numbers, for example 1,3) 1
Installed 1 package in 4.31s
warning: untested claude version
  cause: 2.1.348 (Claude Code)
warning: restart Claude Code to load the changes
warning: restart Codex to load the changes
warning: Codex does not start MCP servers from project plugins
  cause: demo-mcp from hooky will not run in Codex
  help: run `ks add -g hooky --agent codex --git https://example.test/hooky` to
        use it in Codex
note: created <scratch>/work/skip/ks.toml
note: hooky's MCP server: demo-mcp is new
[exit 0]
[real-home audit: agent config identical]
[dependencies]
hooky = { git = "https://example.test/hooky.git", version = "^1.0.4", without = ["hook:session_start"] }
[[package.approval]]
kind = "mcp"
id = "demo-mcp"
digest = "sha256:d9156dc1744ff4f1eedfe88e5e214ca7a637a9352c372450ce7b27e09c0f3022"
powers = "sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee"
$ Codex app-server hooks/list
HOME=<scratch>
{"method": "hooks/list", "result": {"data": [{"cwd": "<scratch>/work/skip", "hooks": [], "warnings": [], "errors": []}]}}
[exit 0]
[real-home audit: agent config identical]
```

## 7. Check review warnings and an invalid table

```text
HOME=<scratch>
$ ks check --against HEAD~1
warning: hooky 1.0.4: approval for hook session_start (hooks/hooks.json) changed, its declared powers changed
Checked 1 project in 400ms
  1 warning
[exit 0]
[real-home audit: agent config identical]
$ ks check
error: powers table `[hooks.missing]` in `ks.toml` has no matching hook
  cause: real hook IDs: none
  help: remove the table or correct the component name in `ks.toml`
[exit 1]
[real-home audit: agent config identical]
$ ks check
warning: `hook:stop` matches no part of `hooky` in `ks.toml`
[exit 0]
[real-home audit: agent config identical]
```

## 8. Registry verification

The tests assert an `unknown_executable` response (HTTP 422), an undeclared flag for the inline hook even with another hook declared, and a hold when an undeclared hook script changes.

```text
HOME=<scratch>
$ cargo test --locked -p registry-service --lib verify::tests::rejects_powers_tables_for_unknown_executables -- --exact --nocapture

running 1 test
test verify::tests::rejects_powers_tables_for_unknown_executables ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 109 filtered out; finished in 0.02s

$ cargo test --locked -p registry-service --lib verify::tests::a_declared_hook_does_not_hide_an_undeclared_inline_hook_or_server -- --exact --nocapture

running 1 test
test verify::tests::a_declared_hook_does_not_hide_an_undeclared_inline_hook_or_server ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 109 filtered out; finished in 0.00s

$ cargo test --locked -p registry-service --lib verify::tests::a_changed_script_under_undeclared_hooks_is_held_like_a_declared_one -- --exact --nocapture

running 1 test
test verify::tests::a_changed_script_under_undeclared_hooks_is_held_like_a_declared_one ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 109 filtered out; finished in 0.01s

```

## What read badly, and what changed

- The prompt offered `s` without saying what it did. It now says `Enter s to skip selected hooks or MCP servers.` before asking for an answer.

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
