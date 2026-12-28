# Sync commands transcript

<!-- diataxis: reference -->

Recorded output of the built `ks` binary driving the real Claude Code and Codex CLIs on macOS. Every agent command ran under `env -i HOME=<scratch>`. Paths below show `<scratch>` for the scratch HOME.

## Environment

```text
HOME=<scratch>
ks: knacksack 0.1.0
$ claude --version
HOME=<scratch>
2.1.358 (Claude Code)
[real-home audit: agent config identical]
$ codex --version
HOME=<scratch>
codex-cli 0.170.0
[real-home audit: agent config identical]
git: git version 2.50.1 (Apple Git-155)
machine: Darwin arm64, load averages 32.65 30.94 22.32
scratch HOME: <scratch>
```

## 1. First install, the trust prompt and its decline

`hooky` has a skill, a hook and a stdio MCP server, so adding it asks once. The first answer is no: nothing is written.

```text
HOME=<scratch>
$ ks add hooky --git https://example.test/hooky.git   (terminal, answer: n)
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Fetching packages  2.0s
Preparing packages  2.4s
Source
hooky 1.0.0   new source
  from git+https://example.test/hooky. You have not installed anything from it
    before.
  for Claude Code and Codex

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your
network. What each script can do to the agent:
  "${PLUGIN_ROOT}/bin/demo-hook.sh"  1 hook
    On Claude Code:
      runs at session start, can add hidden text Claude reads, and make later
        shell commands start with code it chooses
    On Codex:
      runs when a session starts, and can add hidden text Codex reads
  demo-mcp  1 MCP server
    On Claude Code:
      is a program Claude can call as a tool
    On Codex:
      is a program Codex can call as a tool
    runs `python3 ${CLAUDE_PLUGIN_ROOT}/bin/mcp-server.py`
  For all capabilities, events and arguments, run again with -v.

What the code does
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
--- files after the decline
ls: <scratch>/.claude: No such file or directory
ls: <scratch>/state/agents: No such file or directory
<scratch>/work/proj:
```

Without a terminal and without `--trust` the command refuses and writes nothing.

```text
HOME=<scratch>
$ ks add hooky --git https://example.test/hooky.git
error: hooky's hook and MCP server need confirmation on this machine
  help: run `ks add hooky --git https://example.test/hooky.git` in a terminal,
        or run `ks add hooky --git https://example.test/hooky.git --trust`
[exit 1]
[real-home audit: agent config identical]
```

Answering yes installs into both agents.

```text
HOME=<scratch>
$ ks add hooky --git https://example.test/hooky.git   (terminal, answer: y)
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Fetching packages  0.8s
Preparing packages  1.3s
Source
hooky 1.0.0   new source
  from git+https://example.test/hooky. You have not installed anything from it
    before.
  for Claude Code and Codex

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your
network. What each script can do to the agent:
  "${PLUGIN_ROOT}/bin/demo-hook.sh"  1 hook
    On Claude Code:
      runs at session start, can add hidden text Claude reads, and make later
        shell commands start with code it chooses
    On Codex:
      runs when a session starts, and can add hidden text Codex reads
  demo-mcp  1 MCP server
    On Claude Code:
      is a program Claude can call as a tool
    On Codex:
      is a program Codex can call as a tool
    runs `python3 ${CLAUDE_PLUGIN_ROOT}/bin/mcp-server.py`
  For all capabilities, events and arguments, run again with -v.

What the code does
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
Applying  1.5s
Applying codex (2 of 2)  6.5s
Resolved 1 package in 1.34s
Installed 1 package in 6.75s
 + hooky 1.0.0 (Claude Code, Codex)

Next  restart Claude Code and Codex to load the changes

Problem  Codex does not start MCP servers from project plugins
         cause: demo-mcp from hooky will not run in Codex
         help: run
               `ks add -g hooky --agent codex --git https://example.test/hooky`
               to use it in Codex
note: created <scratch>/work/proj/ks.toml
[exit 0]
[real-home audit: agent config identical]
--- ks.toml
[dependencies]
hooky = { git = "https://example.test/hooky.git", version = "^1.0.0" }
--- ks.lock
# This file is generated by ks. Do not edit by hand.
# Format: docs/lock.md

version = 1

[[package]]
name = "hooky"
version = "1.0.0"
source = "git+https://example.test/hooky"
commit = "34505440b76039bb953c213f71ee68f7802b8bad"
checksum = "sha256:dedba13087f7e716de9c58c699a18f27ce1c7f4404f10738eb0a401d167a0352"

[[package.approval]]
kind = "hook"
id = "hooks/hooks.json:session_start:0:0"
digest = "sha256:b0fbb9d5cfabfc25206e0771eaabf54f60788a677440985d146e6d24fe819a09"
powers = "sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee"

[[package.approval]]
kind = "mcp"
id = "demo-mcp"
digest = "sha256:644bce77ae3eafecd2c44697dfc0ec9eec3e60ef829cfffc20e41fd4365cf810"
powers = "sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee"
```

What the agents were told (settings the adapters wrote in the scratch HOME):

```text
HOME=<scratch>
--- <scratch>/.claude: no project settings file in the user folder is rewritten except the marketplace registration
{"extraKnownMarketplaces": {"ks-p-43fee919": {"source":{"source":"directory","path":"<scratch>/state/agents/claude/p-43fee919/marketplace-1"}}}}

--- project .claude/settings.local.json
{"enabledPlugins": {"hooky@ks-p-43fee919": true}}

--- <scratch>/.codex/config.toml
[projects."<scratch>/work/proj"]
trust_level = "trusted"

[marketplaces.ks-p-43fee919]
source_type = "local"
source = "<scratch>/state/agents/codex/p-43fee919/marketplace-1"

[plugins."hooky@ks-p-43fee919"]
enabled = false

[hooks.state."hooky@ks-p-43fee919:hooks/hooks.json:session_start:0:0"]
trusted_hash = "sha256:3d9ef310c59420ca20ea3c251071c43cef8f2aa7cd726de60d49882536e09f50"
trusted_content_hash = "sha256:0408fa9316677cdcedc7e1a8a0992afc3135ebc8bd3ec16fb652291cb114af84"
--- project .codex/config.toml
[plugins."hooky@ks-p-43fee919"]
enabled = true
```

```text
HOME=<scratch>
--- files under <home> newer than the stamp (informational) ---
pruned roots (relative to the home): Library,Documents,Downloads,Desktop,Movies,Music,Public,Applications,.docker,.cargo,.rustup,.npm,.gradle,.m2,.local/share/uv,.config/gitlab-watch,.config/claude-handoff,.codex/sessions,.codex/.tmp,.codex/logs_*,.codex/state_*,.codex/thread_history_*,.codex/models_cache.json,.codex/history.jsonl,.codex/tmp,.claude.json,.claude.json.lock,.codex/cloud-config-bundle-cache.json,.cache,.Trash,projects,Pictures,orca,.claude/projects,.claude/sessions,.claude/history.jsonl,.claude/file-history,.claude/backups,.claude/remote-settings.json,.claude/remote-settings.json.synced-at,.claude/remote-settings.json.signature.json,.claude/policy-limits*,.claude/shell-snapshots,.claude/todos,.claude/session-env,.claude/paste-cache,.claude/plans,.claude/tasks,.claude/downloads,.claude/cache,.claude/debug,.claude/logs,
(~/Library is pruned above except its Keychains folder, where an agent sign-in would write. The OS touches login.keychain-db all day, so a bare mtime there proves nothing; no sign-in command is ever run:)
--- end of list ---
--- agent config hashes and plugin directory counts in the real home ---
PASS: agent config hashes and plugin directory counts match
```

## 2. A no-op sync, and its timing

```text
HOME=<scratch>
$ ks sync
Audited 1 package in 33ms
[exit 0]
[real-home audit: agent config identical]
```

Thirty consecutive runs of the no-op `ks sync`, with two baselines measured in the same loop: `ks --version` (process start and argument parsing only) and `/usr/bin/true` (the cost of starting any process while the machine is this busy). Wall time per run in milliseconds, release build.

```text
HOME=<scratch>
load averages at start: 46.97 34.90 24.26
ks sync (no-op)    runs 30  min 26.7  median 37.7  p90 51.2  worst 115.6
ks --version       runs 30  min 22.5  median 42.9  p90 63.2  worst 95.6
/usr/bin/true      runs 30  min 16.1  median 20.6  p90 43.4  worst 60.0
load averages at end: 47.77 35.27 24.46
```

## 3. add a skill, then tree, why and list

```text
HOME=<scratch>
$ ks add plain --git https://example.test/plain.git
Resolved 2 packages in 4.30s
Installed 1 package in 8.09s
 + plain 1.0.0 (Claude Code, Codex)

Next  restart Claude Code and Codex to load the changes
[exit 0]
[real-home audit: agent config identical]
$ ks tree
hooky 1.0.0
plain 1.0.0
[exit 0]
$ ks why plain
plain (direct requirement in ks.toml)
[exit 0]
$ ks list
hooky  1.0.0  git+https://example.test/hooky  claude: installed  codex: installed
plain  1.0.0  git+https://example.test/plain  claude: installed  codex: installed
[exit 0]
```

## 4. A fresh machine from the committed lock

A second scratch HOME gets only `ks.toml` and `ks.lock`. The lock holds the approvals, and the prompt explains why this machine still needs to confirm the parts.

```text
HOME=<scratch>
$ ks sync   (terminal, answer: n)
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Fetching packages  0.0s
Preparing packages  2.1s
Source
hooky 1.0.0   new source
  from git+https://example.test/hooky. You have not installed anything from it
    before.
  for Claude Code and Codex
  the lock approves this; confirm it on this machine

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your
network. What each script can do to the agent:
  "${PLUGIN_ROOT}/bin/demo-hook.sh"  1 hook
    On Claude Code:
      runs at session start, can add hidden text Claude reads, and make later
        shell commands start with code it chooses
    On Codex:
      runs when a session starts, and can add hidden text Codex reads
  demo-mcp  1 MCP server
    On Claude Code:
      is a program Claude can call as a tool
    On Codex:
      is a program Codex can call as a tool
    runs `python3 ${CLAUDE_PLUGIN_ROOT}/bin/mcp-server.py`
  For all capabilities, events and arguments, run again with -v.

What the code does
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
  help: leave a part out with `without = [...]` in ks.toml
[exit 1]
[real-home audit: agent config identical]
--- nothing was installed:
ls: <scratch>/state/agents: No such file or directory
$ ks sync --locked
error: hooky's hook and MCP server need confirmation on this machine
  help: run `ks sync` in a terminal, or run `ks sync --trust`
[exit 1]
[real-home audit: agent config identical]
```

Unattended, with `--trust`, as CI would run it. The lock is not edited.

```text
HOME=<scratch>
$ ks sync --locked --trust
Resolved 2 packages in 0ms
Installed 2 packages in 6.55s
 + hooky 1.0.0 (Claude Code, Codex)
 + plain 1.0.0 (Claude Code, Codex)

Next  restart Claude Code and Codex to load the changes

Problem  Codex does not start MCP servers from project plugins
         cause: demo-mcp from hooky will not run in Codex
         help: run
               `ks add -g hooky --agent codex --git https://example.test/hooky`
               to use it in Codex
[exit 0]
[real-home audit: agent config identical]
ks.lock unchanged
$ ks sync
Audited 2 packages in 3ms
[exit 0]
[real-home audit: agent config identical]
$ ks list
hooky  1.0.0  git+https://example.test/hooky  claude: installed  codex: installed
plain  1.0.0  git+https://example.test/plain  claude: installed  codex: installed
[exit 0]
```

```text
HOME=<scratch>
--- files under <home> newer than the stamp (informational) ---
pruned roots (relative to the home): Library,Documents,Downloads,Desktop,Movies,Music,Public,Applications,.docker,.cargo,.rustup,.npm,.gradle,.m2,.local/share/uv,.config/gitlab-watch,.config/claude-handoff,.codex/sessions,.codex/.tmp,.codex/logs_*,.codex/state_*,.codex/thread_history_*,.codex/models_cache.json,.codex/history.jsonl,.codex/tmp,.claude.json,.claude.json.lock,.codex/cloud-config-bundle-cache.json,.cache,.Trash,projects,Pictures,orca,.claude/projects,.claude/sessions,.claude/history.jsonl,.claude/file-history,.claude/backups,.claude/remote-settings.json,.claude/remote-settings.json.synced-at,.claude/remote-settings.json.signature.json,.claude/policy-limits*,.claude/shell-snapshots,.claude/todos,.claude/session-env,.claude/paste-cache,.claude/plans,.claude/tasks,.claude/downloads,.claude/cache,.claude/debug,.claude/logs,
(~/Library is pruned above except its Keychains folder, where an agent sign-in would write. The OS touches login.keychain-db all day, so a bare mtime there proves nothing; no sign-in command is ever run:)
--- end of list ---
--- agent config hashes and plugin directory counts in the real home ---
PASS: agent config hashes and plugin directory counts match
```

## 5. update, with a diff and an approvals diff

Both fixture repositories publish 1.1.0. In `hooky` the hook command and shared scripts changed.

```text
HOME=<scratch>
$ ks outdated
Package  Current  Compatible  Latest  Registry
hooky    1.0.0    1.1.0       1.1.0   -
plain    1.0.0    1.1.0       1.1.0   -
[exit 0]
$ ks update --dry-run
hooky 1.0.0 -> 1.1.0
plain 1.0.0 -> 1.1.0
hooky's hook: session_start (hooks/hooks.json) (code shipped with this package and the part's definition changed since you approved 1.0.0)
hooky's MCP server: demo-mcp (code shipped with this package changed since you approved 1.0.0)
Hooks and MCP servers that need your confirmation
Source
hooky 1.1.0   known source
  from git+https://example.test/hooky.
  for Claude Code and Codex
  Changed since you approved 1.0.0: code shipped with this package and the
    part's definition changed
  Changed since you approved 1.0.0: code shipped with this package changed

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
  demo-mcp  1 MCP server
    On Claude Code:
      is a program Claude can call as a tool
    On Codex:
      is a program Codex can call as a tool
    runs `python3 ${CLAUDE_PLUGIN_ROOT}/bin/mcp-server.py`
  For all capabilities, events and arguments, run again with -v.

What the code does
Not declared. The publisher does not say, and ks does not limit it.
ks cannot verify this code.
`"${PLUGIN_ROOT}/bin/demo-hook.sh" --quiet`
  starts: `bin/demo-hook.sh` hooks/hooks.json:1
`demo-mcp`
  starts: `python3` .mcp.json:1
  ks could not follow 1 place: 1 access computed at run time
[exit 0]
[real-home audit: agent config identical]
--- dry run wrote nothing:
2
```

Declining leaves the lock and the agents as they were.

```text
HOME=<scratch>
$ ks update   (terminal, answer: n)
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Fetching packages  3.2s
Preparing packages  3.7s
hooky 1.0.0 -> 1.1.0
plain 1.0.0 -> 1.1.0
hooky's hook: session_start (hooks/hooks.json) (code shipped with this package and the part's definition changed since you approved 1.0.0)
hooky's MCP server: demo-mcp (code shipped with this package changed since you approved 1.0.0)
Source
hooky 1.1.0   known source
  from git+https://example.test/hooky.
  for Claude Code and Codex
  Changed since you approved 1.0.0: code shipped with this package and the
    part's definition changed
  Changed since you approved 1.0.0: code shipped with this package changed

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
  demo-mcp  1 MCP server
    On Claude Code:
      is a program Claude can call as a tool
    On Codex:
      is a program Codex can call as a tool
    runs `python3 ${CLAUDE_PLUGIN_ROOT}/bin/mcp-server.py`
  For all capabilities, events and arguments, run again with -v.

What the code does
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
Let hooky run this code? no
error: installation declined
  help: leave a part out with `without = [...]` in ks.toml
[exit 1]
[real-home audit: agent config identical]
2
```

Accepting updates the lock, the generated marketplaces and Codex.

```text
HOME=<scratch>
$ ks update   (terminal, answer: y)
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Fetching packages  1.6s
Preparing packages  2.1s
hooky 1.0.0 -> 1.1.0
plain 1.0.0 -> 1.1.0
hooky's hook: session_start (hooks/hooks.json) (code shipped with this package and the part's definition changed since you approved 1.0.0)
hooky's MCP server: demo-mcp (code shipped with this package changed since you approved 1.0.0)
Source
hooky 1.1.0   known source
  from git+https://example.test/hooky.
  for Claude Code and Codex
  Changed since you approved 1.0.0: code shipped with this package and the
    part's definition changed
  Changed since you approved 1.0.0: code shipped with this package changed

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
  demo-mcp  1 MCP server
    On Claude Code:
      is a program Claude can call as a tool
    On Codex:
      is a program Codex can call as a tool
    runs `python3 ${CLAUDE_PLUGIN_ROOT}/bin/mcp-server.py`
  For all capabilities, events and arguments, run again with -v.

What the code does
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
Let hooky run this code? yes
Applying  2.3s
Resolved 2 packages in 2.15s
Updated 2 packages in 7.21s
 ~ hooky 1.1.0 (Claude Code, Codex)
 ~ plain 1.1.0 (Claude Code, Codex)

Next  restart Claude Code and Codex to load the changes
         help: the previous version of a hook or MCP server may run once more
         help: two restarts may be needed to load the new version

Problem  Codex does not start MCP servers from project plugins
         cause: demo-mcp from hooky will not run in Codex
         help: run
               `ks add -g hooky --agent codex --git https://example.test/hooky`
               to use it in Codex
[exit 0]
[real-home audit: agent config identical]
$ ks list
hooky  1.1.0  git+https://example.test/hooky  claude: installed  codex: installed
plain  1.1.0  git+https://example.test/plain  claude: installed  codex: installed
[exit 0]
$ ks sync
Audited 2 packages in 3ms
[exit 0]
[real-home audit: agent config identical]
```

```text
HOME=<scratch>
--- files under <home> newer than the stamp (informational) ---
pruned roots (relative to the home): Library,Documents,Downloads,Desktop,Movies,Music,Public,Applications,.docker,.cargo,.rustup,.npm,.gradle,.m2,.local/share/uv,.config/gitlab-watch,.config/claude-handoff,.codex/sessions,.codex/.tmp,.codex/logs_*,.codex/state_*,.codex/thread_history_*,.codex/models_cache.json,.codex/history.jsonl,.codex/tmp,.claude.json,.claude.json.lock,.codex/cloud-config-bundle-cache.json,.cache,.Trash,projects,Pictures,orca,.claude/projects,.claude/sessions,.claude/history.jsonl,.claude/file-history,.claude/backups,.claude/remote-settings.json,.claude/remote-settings.json.synced-at,.claude/remote-settings.json.signature.json,.claude/policy-limits*,.claude/shell-snapshots,.claude/todos,.claude/session-env,.claude/paste-cache,.claude/plans,.claude/tasks,.claude/downloads,.claude/cache,.claude/debug,.claude/logs,
(~/Library is pruned above except its Keychains folder, where an agent sign-in would write. The OS touches login.keychain-db all day, so a bare mtime there proves nothing; no sign-in command is ever run:)
--- end of list ---
--- agent config hashes and plugin directory counts in the real home ---
PASS: agent config hashes and plugin directory counts match
```

## 6. --locked exits 4 when the lock would change

```text
HOME=<scratch>
$ ks sync --locked
error: ks.lock is out of date
  help: run `ks sync`
[exit 4]
[real-home audit: agent config identical]
ks.lock unchanged
```

## 7. remove

```text
HOME=<scratch>
$ ks remove plain
Resolved 1 package in 0ms
Removed 1 dependency in 1.57s
 - plain 1.1.0 (Claude Code, Codex)

Next  restart Claude Code and Codex to stop the removed plugins
[exit 0]
[real-home audit: agent config identical]
$ ks list
hooky  1.1.0  git+https://example.test/hooky  claude: installed  codex: installed
[exit 0]
$ ks sync
Audited 1 package in 2ms
[exit 0]
[real-home audit: agent config identical]
```

```text
HOME=<scratch>
--- files under <home> newer than the stamp (informational) ---
pruned roots (relative to the home): Library,Documents,Downloads,Desktop,Movies,Music,Public,Applications,.docker,.cargo,.rustup,.npm,.gradle,.m2,.local/share/uv,.config/gitlab-watch,.config/claude-handoff,.codex/sessions,.codex/.tmp,.codex/logs_*,.codex/state_*,.codex/thread_history_*,.codex/models_cache.json,.codex/history.jsonl,.codex/tmp,.claude.json,.claude.json.lock,.codex/cloud-config-bundle-cache.json,.cache,.Trash,projects,Pictures,orca,.claude/projects,.claude/sessions,.claude/history.jsonl,.claude/file-history,.claude/backups,.claude/remote-settings.json,.claude/remote-settings.json.synced-at,.claude/remote-settings.json.signature.json,.claude/policy-limits*,.claude/shell-snapshots,.claude/todos,.claude/session-env,.claude/paste-cache,.claude/plans,.claude/tasks,.claude/downloads,.claude/cache,.claude/debug,.claude/logs,
(~/Library is pruned above except its Keychains folder, where an agent sign-in would write. The OS touches login.keychain-db all day, so a bare mtime there proves nothing; no sign-in command is ever run:)
--- end of list ---
--- agent config hashes and plugin directory counts in the real home ---
PASS: agent config hashes and plugin directory counts match
```

## 8. A registry package offline: fail closed, then --skip-registry-check

The lock names a registry package whose tree is already in the local store, so no download is needed. The registry address is unreachable. The package is not installed on this machine yet, so it has to be checked first and the run stops before any change. `--skip-registry-check` installs from the lock, still verifies the tree checksum, and prints one warning.

```text
HOME=<scratch>
[dependencies]
hooky = { git = "https://example.test/hooky.git", version = "^1.0.0" }
regplain = { registry = "team/regplain", version = "^1.1.0" }

[[package]]
name = "regplain"
version = "1.1.0"
source = "git+https://github.com/team/regplain"
via = "registry:team/regplain"
commit = "08b67af16bb089fa673af6032628f0fbf4303315"
checksum = "sha256:d6dd211445cc43ae4bbf406ed16574047b0e5131fdf0efb6c6c9c5f961cf3fdd"
$ ks sync
error: could not reach the registry
  cause: could not check the registry for yanks
  cause: could not fetch registry file v1/keys.json: the registry HTTP request
         failed
  help: reconnect, or run `ks sync --skip-registry-check` to install from the
        lock without the check
[exit 1]
[real-home audit: agent config identical]
--- nothing changed:
$ ks list
hooky     1.1.0  git+https://example.test/hooky        claude: installed  codex: installed
regplain  1.1.0  git+https://github.com/team/regplain  claude: missing    codex: missing
[exit 0]
$ ks sync --skip-registry-check
Resolved 2 packages in 0ms
Installed 1 package in 2.81s
 + regplain 1.1.0 (Claude Code, Codex)

Next  restart Claude Code and Codex to load the changes

Problem  registry recheck skipped
         cause: not checked for yanks: regplain
[exit 0]
[real-home audit: agent config identical]
$ ks list
hooky     1.1.0  git+https://example.test/hooky        claude: installed  codex: installed
regplain  1.1.0  git+https://github.com/team/regplain  claude: installed  codex: installed
[exit 0]
```

## 9. outdated

```text
HOME=<scratch>
$ ks outdated
Package   Current  Compatible  Latest  Registry
hooky     1.1.0    1.1.0       1.1.0   -
regplain  1.1.0    -           -       not configured
[exit 0]
```

## 10. Global scope, and what real Codex does with it

A third scratch HOME installs `hooky` with `--global`. Codex loads a plugin's MCP server only when the plugin is enabled in the user config, which global scope does. The project-scope runs above enable the plugin in the project's `.codex/config.toml`; there Codex loads the hook and the skill but not the MCP server. The project-scope install in section 1 says so once, with the command that fixes it.

```text
HOME=<scratch>
$ ks add --global hooky --git https://example.test/hooky.git   (terminal, answer: y)
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Fetching packages  1.6s
Preparing packages  2.3s
Source
hooky 1.1.0   new source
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
  demo-mcp  1 MCP server
    On Claude Code:
      is a program Claude can call as a tool
    On Codex:
      is a program Codex can call as a tool
    runs `python3 ${CLAUDE_PLUGIN_ROOT}/bin/mcp-server.py`
  For all capabilities, events and arguments, run again with -v.

What the code does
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
Let hooky run this code? yes
Applying  2.6s
Applying codex (2 of 2)  7.8s
Resolved 1 package in 2.37s
Installed 1 package in 8.58s
 + hooky 1.1.0 (Claude Code, Codex)

Next  restart Claude Code and Codex to load the changes
note: created <scratch>/config/ks.toml
[exit 0]
[real-home audit: agent config identical]
$ ks list --global
hooky  1.1.0  git+https://example.test/hooky  claude: installed  codex: installed
[exit 0]
$ ks sync --global
Audited 1 package in 4ms
[exit 0]
[real-home audit: agent config identical]
--- what Codex reports for the MCP server (mcpServerStatus/list, no model, no login):
[real-home audit: agent config identical]
server: demo-mcp from hooky tools: ['ping']
--- files ks wrote for global scope:
<scratch>/config/ks.toml
<scratch>/config/ks.lock
```

```text
HOME=<scratch>
--- files under <home> newer than the stamp (informational) ---
pruned roots (relative to the home): Library,Documents,Downloads,Desktop,Movies,Music,Public,Applications,.docker,.cargo,.rustup,.npm,.gradle,.m2,.local/share/uv,.config/gitlab-watch,.config/claude-handoff,.codex/sessions,.codex/.tmp,.codex/logs_*,.codex/state_*,.codex/thread_history_*,.codex/models_cache.json,.codex/history.jsonl,.codex/tmp,.claude.json,.claude.json.lock,.codex/cloud-config-bundle-cache.json,.cache,.Trash,projects,Pictures,orca,.claude/projects,.claude/sessions,.claude/history.jsonl,.claude/file-history,.claude/backups,.claude/remote-settings.json,.claude/remote-settings.json.synced-at,.claude/remote-settings.json.signature.json,.claude/policy-limits*,.claude/shell-snapshots,.claude/todos,.claude/session-env,.claude/paste-cache,.claude/plans,.claude/tasks,.claude/downloads,.claude/cache,.claude/debug,.claude/logs,
(~/Library is pruned above except its Keychains folder, where an agent sign-in would write. The OS touches login.keychain-db all day, so a bare mtime there proves nothing; no sign-in command is ever run:)
--- end of list ---
--- agent config hashes and plugin directory counts in the real home ---
PASS: agent config hashes and plugin directory counts match
```

Each one-line audit compares real-home agent config hashes and directory counts around the preceding command. The broader mtime scans also pick up writes from other live sessions and the OS. Every agent command uses the scratch HOME and runs without signing in.

## Findings

The timing block includes two process-launch baselines and the machine's load averages. Project scope on Codex 0.170.0 loads the hook and the skill. Its MCP server loads in global scope. This update changes shared scripts, so both the hook and the MCP server ask again. [The powers transcript](powers.md) exercises edits that preserve an approval.

## What read badly, and what changed

- The old trust prompt printed one long line per part with the raw hook ID and a trailing "powers not declared". The current review gives the source, capabilities and code findings their own headings. It shows why each package needs confirmation, the hook and server commands, and the publisher's declarations. Use `-v` or `--json` to see the raw part IDs. The version after the command in an earlier recording came from the fixture's hook arguments. The fixture now omits that argument.
- Fixed: `ks update` printed "added approval" and then "dropped approval" for the same part, and the prompt called it "new". A part in both locks now gets one reason line, such as `the code it runs changed since you approved 1.0.0` or `the lock approves this; confirm it on this machine`. `new` is only for a part the old lock lacked and `removed` only for a part a surviving package dropped.
- Fixed: "Executable parts that need confirmation" and "executable parts need confirmation" were jargon. The dry-run heading says "Hooks and MCP servers that need your confirmation", and the error without a terminal names them: `hooky's hook and MCP server need confirmation on this machine`.
- Fixed: "restart the agent to load the changes" printed twice, the second time with no cause, and it carried the "previous version ... may run once more" cause on a skill-only add and on removing a skill. It now prints once for each agent that changed, names Claude Code or Codex, and adds the cause only when an installed hook or MCP package was changed or removed.
- Fixed: "codex verification finding: MCP server ... is missing from Codex" printed after every project-scope command, including ones that did not touch the package. Codex 0.170.0 never starts MCP servers from a plugin enabled only in a project, so verification no longer expects one there. Installing or updating such a package warns once, in words, and names the command that gives the server to Codex. A real verification finding now reads `<agent> does not match what ks installed`.
- Fixed: "registry recheck skipped" listed bare package names. The cause now reads `not checked for yanks: regplain`.
- Fixed: `ks outdated` put "unreachable: no registry is configured" in an extra column after Registry. The Registry column now says `not configured` (or `unreachable`, with the detail in the note), and the columns stay aligned.
- Fixed: `ks list` columns did not line up once a longer package name appeared. They now align across all rows, including the per-agent columns.
- Not changed: two hooks on the same event in one file show the same label. Their commands differ, and `-v` shows the full IDs.
- Not changed: the `ks add -g` command in the Codex warning uses the package's canonical Git address, which may lack a trailing `.git`.
