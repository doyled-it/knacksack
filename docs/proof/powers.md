# Powers transcript

<!-- diataxis: reference -->


Recorded with the real Claude Code and Codex CLIs under `env -i HOME=<scratch>`. The audit compares real-home agent config hashes and directory counts before and after each command.

Build with `cargo build --release --locked --bin ks`, then run `proof/powers.sh | proof/sync-commands-clean.sh` from the repository root.

## Environment

```text
HOME=<scratch>
$ claude --version
HOME=<scratch>
2.1.358 (Claude Code)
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
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Fetching packages  1.2s
Preparing packages  1.5s
Source
hooky 1.0.0   new source
  from git+https://example.test/hooky. You have not installed anything from it
    before.
  for Claude Code

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your
network. What each script can do to the agent:
  "${PLUGIN_ROOT}/bin/demo-hook.sh"  1 hook
    runs at session start, can add hidden text Claude reads, and make later
      shell commands start with code it chooses
    The publisher says it only connects to `example.test` and runs `git`.
  demo-mcp  1 MCP server
    is a program Claude can call as a tool
    runs `python3 ${CLAUDE_PLUGIN_ROOT}/bin/mcp-server.py`
  For all capabilities, events and arguments, run again with -v.

What the code does
1 of 2 parts declares nothing: demo-mcp.
`"${PLUGIN_ROOT}/bin/demo-hook.sh"`
  Sandboxing is off for this run because the launch probe could not start a
  sandboxed command.
`demo-mcp`
  Not declared. The publisher does not say, and ks does not limit it.
ks cannot verify this code.
`"${PLUGIN_ROOT}/bin/demo-hook.sh"`
  starts: `bin/demo-hook.sh` hooks/hooks.json:1
`demo-mcp`
  starts: `python3` .mcp.json:1
  ks could not follow 1 place: 1 access computed at run time

? Let hooky run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out
Let hooky run this code? no
error: installation declined
  help: choose parts to leave out at the prompt, or pass `--without <part>`
[exit 1]
[real-home audit: agent config identical]
After decline: no ks.toml, ks.lock or agent state.
$ ks add hooky --git https://example.test/hooky.git --agent claude (terminal, answer: y)
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Fetching packages  0.4s
Preparing packages  0.6s
Source
hooky 1.0.0   new source
  from git+https://example.test/hooky. You have not installed anything from it
    before.
  for Claude Code

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your
network. What each script can do to the agent:
  "${PLUGIN_ROOT}/bin/demo-hook.sh"  1 hook
    runs at session start, can add hidden text Claude reads, and make later
      shell commands start with code it chooses
    The publisher says it only connects to `example.test` and runs `git`.
  demo-mcp  1 MCP server
    is a program Claude can call as a tool
    runs `python3 ${CLAUDE_PLUGIN_ROOT}/bin/mcp-server.py`
  For all capabilities, events and arguments, run again with -v.

What the code does
1 of 2 parts declares nothing: demo-mcp.
`"${PLUGIN_ROOT}/bin/demo-hook.sh"`
  Sandboxing is off for this run because the launch probe could not start a
  sandboxed command.
`demo-mcp`
  Not declared. The publisher does not say, and ks does not limit it.
ks cannot verify this code.
`"${PLUGIN_ROOT}/bin/demo-hook.sh"`
  starts: `bin/demo-hook.sh` hooks/hooks.json:1
`demo-mcp`
  starts: `python3` .mcp.json:1
  ks could not follow 1 place: 1 access computed at run time

? Let hooky run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out
Let hooky run this code? yes
Applying  0.7s
Resolved 1 package in 610ms
Installed 1 package in 1.55s
 + hooky 1.0.0 (Claude Code)

Next  restart Claude Code to load the changes

Problem  sandboxing is off for new or changed commands in this run
         cause: the launch probe exited with code 71: sandbox-exec:
                sandbox_apply: Operation not permitted
         help: run `ks sync` from an environment that can start the sandbox.
               Existing wrapped commands may fail to start in this environment
note: created <scratch>/work/project/ks.toml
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
Resolved 1 package in 1.22s
Updated 1 package in 2.94s
 ~ hooky 1.0.1 (Claude Code)

Next  restart Claude Code to load the changes

Problem  sandboxing is off for new or changed commands in this run
         cause: the launch probe exited with code 71: sandbox-exec:
                sandbox_apply: Operation not permitted
         help: run `ks sync` from an environment that can start the sandbox.
               Existing wrapped commands may fail to start in this environment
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
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Fetching packages  2.0s
Preparing packages  2.2s
hooky 1.0.1 -> 1.0.2
hooky's hook: session_start (hooks/hooks.json) (code shipped with this package changed since you approved 1.0.1)
hooky's MCP server: demo-mcp (code shipped with this package changed since you approved 1.0.1)
Source
hooky 1.0.2   known source
  from git+https://example.test/hooky.
  for Claude Code
  Changed since you approved 1.0.1: code shipped with this package changed

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your
network. What each script can do to the agent:
  "${PLUGIN_ROOT}/bin/demo-hook.sh"  1 hook
    runs at session start, can add hidden text Claude reads, and make later
      shell commands start with code it chooses
    The publisher says it only connects to `example.test` and runs `git`.
  demo-mcp  1 MCP server
    is a program Claude can call as a tool
    runs `python3 ${CLAUDE_PLUGIN_ROOT}/bin/mcp-server.py`
  For all capabilities, events and arguments, run again with -v.

What the code does
1 of 2 parts declares nothing: demo-mcp.
`"${PLUGIN_ROOT}/bin/demo-hook.sh"`
  Sandboxing is off for this run because the launch probe could not start a
  sandboxed command.
`demo-mcp`
  Not declared. The publisher does not say, and ks does not limit it.
ks cannot verify this code.
`"${PLUGIN_ROOT}/bin/demo-hook.sh"`
  starts: `bin/demo-hook.sh` hooks/hooks.json:1
`demo-mcp`
  starts: `python3` .mcp.json:1
  ks could not follow 1 place: 1 access computed at run time

? Let hooky run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out
Let hooky run this code? yes
Applying  2.4s
Resolved 1 package in 2.25s
Updated 1 package in 3.36s
 ~ hooky 1.0.2 (Claude Code)

Next  restart Claude Code to load the changes
         help: the previous version of a hook or MCP server may run once more
         help: two restarts may be needed to load the new version

Problem  sandboxing is off for new or changed commands in this run
         cause: the launch probe exited with code 71: sandbox-exec:
                sandbox_apply: Operation not permitted
         help: run `ks sync` from an environment that can start the sandbox.
               Existing wrapped commands may fail to start in this environment
[exit 0]
[real-home audit: agent config identical]
```

## 4. Edit the hook definition

Changing only the command string changes the hook definition. The MCP server keeps its approval.

```text
HOME=<scratch>
$ ks update (terminal, answer: y)
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Fetching packages  0.8s
Preparing packages  1.0s
hooky 1.0.2 -> 1.0.3
hooky's MCP server: demo-mcp is unchanged since 1.0.2
hooky's hook: session_start (hooks/hooks.json) (the definition changed since you approved 1.0.2)
Source
hooky 1.0.3   known source
  from git+https://example.test/hooky.
  for Claude Code
  Changed since you approved 1.0.2: the definition changed

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your
network. What each script can do to the agent:
  "${PLUGIN_ROOT}/bin/demo-hook.sh" --quiet  1 hook
    runs at session start, can add hidden text Claude reads, and make later
      shell commands start with code it chooses
  For all capabilities, events and arguments, run again with -v.

What the code does
The publisher says it only connects to `example.test` and runs `git`.
Sandboxing is off for this run because the launch probe could not start a
sandboxed command.
ks cannot verify this code.
  starts: `bin/demo-hook.sh` hooks/hooks.json:1

? Let hooky run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
Let hooky run this code? yes
Applying  1.1s
Resolved 1 package in 1.02s
Updated 1 package in 1.87s
 ~ hooky 1.0.3 (Claude Code)

Next  restart Claude Code to load the changes
         help: the previous version of a hook or MCP server may run once more
         help: two restarts may be needed to load the new version

Problem  sandboxing is off for new or changed commands in this run
         cause: the launch probe exited with code 71: sandbox-exec:
                sandbox_apply: Operation not permitted
         help: run `ks sync` from an environment that can start the sandbox.
               Existing wrapped commands may fail to start in this environment
[exit 0]
[real-home audit: agent config identical]
```

## 5. Add a host to the hook powers

```text
HOME=<scratch>
$ ks update (terminal, answer: y)
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Fetching packages  0.9s
Preparing packages  1.2s
hooky 1.0.3 -> 1.0.4
hooky's MCP server: demo-mcp is unchanged since 1.0.3
hooky's hook: session_start (hooks/hooks.json) (the declared powers changed since you approved 1.0.3)
  the publisher now also says it connects to `example.org`
  Nothing enforces this yet.
Source
hooky 1.0.4   known source
  from git+https://example.test/hooky.
  for Claude Code
  Changed since you approved 1.0.3: the declared powers changed

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your
network. What each script can do to the agent:
  "${PLUGIN_ROOT}/bin/demo-hook.sh" --quiet  1 hook
    runs at session start, can add hidden text Claude reads, and make later
      shell commands start with code it chooses
  For all capabilities, events and arguments, run again with -v.

What the code does
The publisher says it only connects to `example.org` and `example.test` and runs
`git`.
Sandboxing is off for this run because the launch probe could not start a
sandboxed command.
ks cannot verify this code.
  starts: `bin/demo-hook.sh` hooks/hooks.json:1

? Let hooky run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
Let hooky run this code? yes
Applying  1.3s
Resolved 1 package in 1.23s
Updated 1 package in 1.95s
 ~ hooky 1.0.4 (Claude Code)

Next  restart Claude Code to load the changes

Problem  sandboxing is off for new or changed commands in this run
         cause: the launch probe exited with code 71: sandbox-exec:
                sandbox_apply: Operation not permitted
         help: run `ks sync` from an environment that can start the sandbox.
               Existing wrapped commands may fail to start in this environment
[exit 0]
[real-home audit: agent config identical]
$ ks why hooky
hooky (direct requirement in ks.toml)
  hook: session_start (hooks/hooks.json)
    runs `"${PLUGIN_ROOT}/bin/demo-hook.sh" --quiet`
    The publisher says it only connects to `example.org` and `example.test` and
    runs `git`.
    Sandboxing is off for this run because the launch probe could not start a
    sandboxed command.
  MCP server: demo-mcp
    runs `python3 ${CLAUDE_PLUGIN_ROOT}/bin/mcp-server.py`
    Not declared. The publisher does not say, and ks does not limit it.
  ks cannot verify this code.
  `hook: session_start (hooks/hooks.json)`
    starts: `bin/demo-hook.sh` hooks/hooks.json:1
  `MCP server: demo-mcp`
    starts: `python3` .mcp.json:1
    ks could not follow 1 place: 1 access computed at run time
[exit 0]
[real-home audit: agent config identical]
$ ks why hooky -v
hooky (direct requirement in ks.toml)
  hook: hooks/hooks.json:session_start:0:0
    runs `"${PLUGIN_ROOT}/bin/demo-hook.sh" --quiet`
    The publisher says it only connects to `example.org` and `example.test` and
    runs `git`.
    Declared entries:
      connects to `example.org`
      connects to `example.test`
      runs `git`
    Sandboxing is off for this run because the launch probe could not start a
    sandboxed command.
  MCP server: demo-mcp
    runs `python3 ${CLAUDE_PLUGIN_ROOT}/bin/mcp-server.py`
    Not declared. The publisher does not say, and ks does not limit it.
  ks cannot verify this code.
  `hook: hooks/hooks.json:session_start:0:0`
    starts: `bin/demo-hook.sh` hooks/hooks.json:1
  `MCP server: demo-mcp`
    starts: `python3` .mcp.json:1
    ks could not follow 1 place: 1 access computed at run time
      access computed at run time bin/mcp-server.py:15
[exit 0]
[real-home audit: agent config identical]
```

## 6. Skip the hook on a fresh install

```text
HOME=<scratch>
$ ks add hooky --git https://example.test/hooky.git (terminal, answer: c;y;n;y)
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Fetching packages  1.0s
Preparing packages  1.2s
Source
hooky 1.0.4   new source
  from git+https://example.test/hooky. You have not installed anything from it
    before.
  for Claude Code and Codex

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your
network. What each script can do to the agent:
  "${PLUGIN_ROOT}/bin/demo-hook.sh" --quiet  1 hook
    On Claude Code:
      runs at session start, can add hidden text Claude reads, and make later
        shell commands start with code it chooses
    On Codex:
      runs when a session starts, and can add hidden text Codex reads
    The publisher says it only connects to `example.org` and `example.test` and
    runs `git`.
  demo-mcp  1 MCP server
    On Claude Code:
      is a program Claude can call as a tool
    On Codex:
      is a program Codex can call as a tool
    runs `python3 ${CLAUDE_PLUGIN_ROOT}/bin/mcp-server.py`
  For all capabilities, events and arguments, run again with -v.

What the code does
1 of 2 parts declares nothing: demo-mcp.
`"${PLUGIN_ROOT}/bin/demo-hook.sh" --quiet`
  Sandboxing is off for this run because the launch probe could not start a
  sandboxed command.
`demo-mcp`
  Not declared. The publisher does not say, and ks does not limit it.
ks cannot verify this code.
`"${PLUGIN_ROOT}/bin/demo-hook.sh" --quiet`
  starts: `bin/demo-hook.sh` hooks/hooks.json:1
`demo-mcp`
  starts: `python3` .mcp.json:1
  ks could not follow 1 place: 1 access computed at run time

? Let hooky run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out

run at session start (session_start hook in "${PLUGIN_ROOT}/bin/demo-hook.sh"
  --quiet)
  Leave out? [y/N] 
MCP server (demo-mcp)
  Leave out? [y/N] 

? Let hooky run this code, without 1 hook?
  Left out: run at session start (session_start hook in
    "${PLUGIN_ROOT}/bin/demo-hook.sh" --quiet)
  y  yes, install the rest
  n  no, install nothing (default, same as Enter)
  c  change what is left out
Let hooky run this code, without 1 hook? yes
Preparing packages  1.3s
Applying  1.4s
Resolved 1 package in 1.21s
Installed 1 package in 2.68s
 + hooky 1.0.4 (Claude Code, Codex)

Next  restart Claude Code and Codex to load the changes

Problem  sandboxing is off for new or changed commands in this run
         cause: the launch probe exited with code 71: sandbox-exec:
                sandbox_apply: Operation not permitted
         help: run `ks sync` from an environment that can start the sandbox.
               Existing wrapped commands may fail to start in this environment

Problem  Codex does not start MCP servers from project plugins
         cause: demo-mcp from hooky will not run in Codex
         help: run
               `ks add -g hooky --agent codex --git https://example.test/hooky`
               to use it in Codex
note: created <scratch>/work/skip/ks.toml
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
Checked 1 project in 219ms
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

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 123 filtered out; finished in 0.02s

$ cargo test --locked -p registry-service --lib verify::tests::a_declared_hook_does_not_hide_an_undeclared_inline_hook_or_server -- --exact --nocapture

running 1 test
test verify::tests::a_declared_hook_does_not_hide_an_undeclared_inline_hook_or_server ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 123 filtered out; finished in 0.00s

$ cargo test --locked -p registry-service --lib verify::tests::a_changed_script_under_undeclared_hooks_is_held_like_a_declared_one -- --exact --nocapture

running 1 test
test verify::tests::a_changed_script_under_undeclared_hooks_is_held_like_a_declared_one ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 123 filtered out; finished in 0.01s

```

## What read badly, and what changed

- The prompt offers `c` to choose parts to leave out, then asks for confirmation before installing the remaining parts.

- The lock review printed two long digests and left readers to infer what changed. It now names the kind of change. Add `-v` to see the digests.
- After a hook script edit, the MCP server said the code it runs changed. Both parts now say code shipped with the package changed. A shared code change affects every executable part in the package.
- Skipping a hook left a space before the new comma in the manifest. Appending the exclusion now keeps the spacing at the closing brace and places the comma next to the version.

- The prompt said "reads nothing, writes nothing, connects to `example.test`" as plain fact, above the declared list. A hook that reads `~/.ssh` and declares no files would have been described as reading nothing. The review now attributes the declaration to the publisher and shows the sandbox status separately. Add `-v` to see the full declaration.
- A skills-only update printed two "is unchanged since" lines and warned that the previous hook may run once more, although no hook changed. When nothing asks, the update prints no per-part lines (`-v` shows them). The restart warning gives its cause and its two-restart help only when the definition or code of a hook or MCP server for that agent changed or the part was removed.
- `ks check --against` printed "changed approval for hook: session_start (hooks/hooks.json) (its declared powers changed)". It now reads "hooky 1.0.4: approval for hook session_start (hooks/hooks.json) changed, its declared powers changed".
- The first-install decline pointed to a manifest that did not exist yet. The help for `ks add` now offers `s` at the prompt or `--without <part>` on the command line.

### Not changed

- Shell lines in command Markdown bodies stay under the agent's tool prompts. They do not enter the shared code digest.
- Other agents' manifests, such as `gemini-extension.json`, are shared code inputs. A version bump in one of those files can ask again for every part.
- `ks check --against` reads lock files, which store the digest of each powers declaration. The warning can identify a powers change. The added host or file path is available in the update review.

See the [executable-parts rule](../executable-parts.md) and the [sync reference](../sync.md).
