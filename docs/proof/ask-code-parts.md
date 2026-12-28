# Ask before executable parts

<!-- diataxis: reference -->

Build with `cargo build --release --locked`. From the repository root, run
`proof/ask-code-parts.sh | proof/sync-commands-clean.sh > docs/proof/ask-code-parts.md`.
The fixtures use local Git repositories and path packages. The agent CLIs inherit a scratch
HOME with no credentials. The audits compare the real agent configuration
before and after each command and across the full run.

Claude Code was used offline. The transcript checks the files `ks` installs
and the agent's plugin listing. Running Claude Code frontmatter hooks in a
session was outside this check because the scratch home has no login.

## Environment

```text
HOME=<scratch>
$ sw_vers
ProductName:		macOS
ProductVersion:		26.7.1
BuildVersion:		25G241
[exit 0]
[real-home audit: agent config identical]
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
HOME=<scratch>
knacksack 0.1.0
[exit 0]
[real-home audit: agent config identical]
```

## 1. Decline an LSP-only install, then accept it

```text
HOME=<scratch>
$ ks add lsp-only --git https://example.test/lsp-only.git --agent claude (terminal, answer: n)
HOME=<scratch>
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Solving dependency constraints  5.0s
Fetching packages  5.0s
Preparing packages  5.2s
Source
lsp-only 1.1.0   new source
  from git+https://example.test/lsp-only. You have not installed anything from it before.
  for Claude Code

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your network. What each
script can do to the agent:
  pyright-lsp  1 language server
    reads your code and feeds Claude messages about it after each edit
    runs `/usr/bin/true --stdio`
  For all capabilities, events and arguments, run again with -v.

What the code does
Not declared. The publisher does not say, and ks does not limit it.
ks cannot verify this code.
  starts: `/usr/bin/true` .lsp.json:1
  ks could not follow 1 place: 1 program it has no reading for

? Let lsp-only run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
Let lsp-only run this code? no
error: installation declined
  help: choose parts to leave out at the prompt, or pass `--without <part>`
[exit 1]
[real-home audit: agent config identical]
After decline: no manifest, lock, installed agent state, or agent settings.
$ ks add lsp-only --git https://example.test/lsp-only.git --agent claude (terminal, answer: y)
HOME=<scratch>
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Fetching packages  0.4s
Preparing packages  0.8s
Source
lsp-only 1.1.0   new source
  from git+https://example.test/lsp-only. You have not installed anything from it before.
  for Claude Code

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your network. What each
script can do to the agent:
  pyright-lsp  1 language server
    reads your code and feeds Claude messages about it after each edit
    runs `/usr/bin/true --stdio`
  For all capabilities, events and arguments, run again with -v.

What the code does
Not declared. The publisher does not say, and ks does not limit it.
ks cannot verify this code.
  starts: `/usr/bin/true` .lsp.json:1
  ks could not follow 1 place: 1 program it has no reading for

? Let lsp-only run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
Let lsp-only run this code? yes
Applying  0.9s
Resolved 1 package in 853ms
Installed 1 package in 2.18s
 + lsp-only 1.1.0 (Claude Code)

Next  restart Claude Code to load the changes
note: created <scratch>/work/lsp/ks.toml
[exit 0]
[real-home audit: agent config identical]
Recorded lock approval:
[[package.approval]]
kind = "lsp"
id = "pyright-lsp"
digest = "sha256:61b3edd1f3ecb0f7ec38dad5d12ca4d44f9415549c47ace5b2111e35259a190c"
powers = "sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee"
settings.local.json
$ claude plugin list --json
HOME=<scratch>
[
  {
    "id": "cc-plugin-agents-md@builtin",
    "version": "unknown",
    "scope": "user",
    "enabled": true,
    "hasUserConfig": true,
    "displayName": "AGENTS.md",
    "summary": "AGENTS.md as project instructions",
    "category": "model-input",
    "defaultEnabled": true
  },
  {
    "id": "cc-plugin-flag-gate@builtin",
    "version": "unknown",
    "scope": "user",
    "enabled": true,
    "displayName": "Plugin feature flags",
    "summary": "Limits flags to official plugins",
    "category": "background",
    "defaultEnabled": true
  },
  {
    "id": "cc-plugin-flag@builtin",
    "version": "unknown",
    "scope": "user",
    "enabled": true,
    "displayName": "Steady feature flags",
    "summary": "Keeps a flag the same all session",
    "category": "background",
    "defaultEnabled": true
  },
  {
    "id": "cc-plugin-plugin-authoring@builtin",
    "version": "unknown",
    "scope": "user",
    "enabled": true,
    "displayName": "Plugin authoring",
    "summary": "How to write and debug plugins",
    "category": "skills-and-agents",
    "defaultEnabled": true
  },
  {
    "id": "cc-plugin-privacy@builtin",
    "version": "unknown",
    "scope": "user",
    "enabled": true,
    "hasUserConfig": true,
    "displayName": "Privacy",
    "summary": "Blocks your email as a client ID",
    "category": "security",
    "defaultEnabled": true
  },
  {
    "id": "cc-plugin-telemetry@builtin",
    "version": "unknown",
    "scope": "user",
    "enabled": true,
    "displayName": "Plugin telemetry",
    "summary": "Lets plugins log analytics events",
    "category": "background",
    "defaultEnabled": true
  },
  {
    "id": "cc-plugin-verbs@builtin",
    "version": "unknown",
    "scope": "user",
    "enabled": true,
    "displayName": "Spinner verbs",
    "summary": "The words beside the spinner",
    "category": "interface",
    "defaultEnabled": true
  }
]
[exit 0]
[real-home audit: agent config identical]
```

## 2. One prompt for all seven parts on Claude Code

```text
HOME=<scratch>
$ ks add all-parts --git https://example.test/all-parts.git --agent claude (terminal, answer: n)
HOME=<scratch>
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Fetching packages  2.8s
Preparing packages  3.2s
Source
all-parts 1.1.0   new source
  from git+https://example.test/all-parts. You have not installed anything from it before.
  for Claude Code

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your network. What each
script can do to the agent:
  "${PLUGIN_ROOT}/code/start.sh"  1 hook
    runs at session start, can add hidden text Claude reads, and make later shell commands start
      with code it chooses
  skill review-code  1 hook, leaving it out removes the skill
    can rewrite, block or approve Claude's actions before they run, without asking you
  demo-mcp  1 MCP server
    is a program Claude can call as a tool
    runs `/usr/bin/true`
  pyright-lsp  1 language server
    reads your code and feeds Claude messages about it after each edit
    runs `/usr/bin/true --stdio`
  demo-monitor  1 monitor
    starts by itself and feeds Claude text it reacts to
    runs `/usr/bin/true`
  code/mod.js  1 module
    runs inside Claude Code itself, unsandboxed: sees every prompt and action, and can change or
      approve them
  statusLine  1 status line
    runs a command every few seconds with your session details, to draw Claude's status line
    runs `/usr/bin/true`
  For all capabilities, events and arguments, run again with -v.

What the code does
`"${PLUGIN_ROOT}/code/start.sh"`, `demo-mcp`, `demo-monitor`, `pyright-lsp`, `skill review-code`,
  `statusLine`
  Not declared. The publisher does not say, and ks does not limit it.
`code/mod.js`
  Declared only. ks cannot sandbox this kind of part yet.
ks cannot verify this code.
`"${PLUGIN_ROOT}/code/start.sh"`
  starts: `code/start.sh` hooks/hooks.json:1
`skill review-code`, `demo-mcp`, `pyright-lsp`, `demo-monitor`, `statusLine`
  starts: `/usr/bin/true` skills/review-code/SKILL.md:1
  ks could not follow 5 places: 5 programs it has no reading for
`code/mod.js`
  ks found none of these in the code it read.

? Let all-parts run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out
Let all-parts run this code? no
error: installation declined
  help: choose parts to leave out at the prompt, or pass `--without <part>`
[exit 1]
[real-home audit: agent config identical]
$ ks add all-parts --git https://example.test/all-parts.git --agent claude (terminal, answer: y)
HOME=<scratch>
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Fetching packages  0.8s
Preparing packages  1.2s
Source
all-parts 1.1.0   new source
  from git+https://example.test/all-parts. You have not installed anything from it before.
  for Claude Code

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your network. What each
script can do to the agent:
  "${PLUGIN_ROOT}/code/start.sh"  1 hook
    runs at session start, can add hidden text Claude reads, and make later shell commands start
      with code it chooses
  skill review-code  1 hook, leaving it out removes the skill
    can rewrite, block or approve Claude's actions before they run, without asking you
  demo-mcp  1 MCP server
    is a program Claude can call as a tool
    runs `/usr/bin/true`
  pyright-lsp  1 language server
    reads your code and feeds Claude messages about it after each edit
    runs `/usr/bin/true --stdio`
  demo-monitor  1 monitor
    starts by itself and feeds Claude text it reacts to
    runs `/usr/bin/true`
  code/mod.js  1 module
    runs inside Claude Code itself, unsandboxed: sees every prompt and action, and can change or
      approve them
  statusLine  1 status line
    runs a command every few seconds with your session details, to draw Claude's status line
    runs `/usr/bin/true`
  For all capabilities, events and arguments, run again with -v.

What the code does
`"${PLUGIN_ROOT}/code/start.sh"`, `demo-mcp`, `demo-monitor`, `pyright-lsp`, `skill review-code`,
  `statusLine`
  Not declared. The publisher does not say, and ks does not limit it.
`code/mod.js`
  Declared only. ks cannot sandbox this kind of part yet.
ks cannot verify this code.
`"${PLUGIN_ROOT}/code/start.sh"`
  starts: `code/start.sh` hooks/hooks.json:1
`skill review-code`, `demo-mcp`, `pyright-lsp`, `demo-monitor`, `statusLine`
  starts: `/usr/bin/true` skills/review-code/SKILL.md:1
  ks could not follow 5 places: 5 programs it has no reading for
`code/mod.js`
  ks found none of these in the code it read.

? Let all-parts run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out
Let all-parts run this code? yes
Applying  1.4s
Resolved 1 package in 1.28s
Installed 1 package in 2.78s
 + all-parts 1.1.0 (Claude Code)

Next  restart Claude Code to load the changes
note: created <scratch>/work/all-claude/ks.toml
[exit 0]
[real-home audit: agent config identical]
$ ks info --local all-parts
HOME=<scratch>
Source
all-parts 1.1.0   matches ks.lock
  from git+https://example.test/all-parts
  for Claude Code

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your network. What each
script can do to the agent:
  "${PLUGIN_ROOT}/code/start.sh"  1 hook
    runs at session start, can add hidden text Claude reads, and make later shell commands start
      with code it chooses
  skill review-code  1 hook, leaving it out removes the skill
    can rewrite, block or approve Claude's actions before they run, without asking you
  demo-mcp  1 MCP server
    is a program Claude can call as a tool
    runs `/usr/bin/true`
  pyright-lsp  1 language server
    reads your code and feeds Claude messages about it after each edit
    runs `/usr/bin/true --stdio`
  demo-monitor  1 monitor
    starts by itself and feeds Claude text it reacts to
    runs `/usr/bin/true`
  code/mod.js  1 module
    runs inside Claude Code itself, unsandboxed: sees every prompt and action, and can change or
      approve them
  statusLine  1 status line
    runs a command every few seconds with your session details, to draw Claude's status line
    runs `/usr/bin/true`
  For all capabilities, events and arguments, run again with -v.

What the code does
`"${PLUGIN_ROOT}/code/start.sh"`, `demo-mcp`, `demo-monitor`, `pyright-lsp`, `skill review-code`,
  `statusLine`
  Not declared. The publisher does not say, and ks does not limit it.
`code/mod.js`
  Declared only. ks cannot sandbox this kind of part yet.
ks cannot verify this code.
`"${PLUGIN_ROOT}/code/start.sh"`
  starts: `code/start.sh` hooks/hooks.json:1
`skill review-code`, `demo-mcp`, `pyright-lsp`, `demo-monitor`, `statusLine`
  starts: `/usr/bin/true` skills/review-code/SKILL.md:1
  ks could not follow 5 places: 5 programs it has no reading for
`code/mod.js`
  ks found none of these in the code it read.
[exit 0]
[real-home audit: agent config identical]
$ ks why all-parts
HOME=<scratch>
all-parts (direct requirement in ks.toml)
  hook: session_start (hooks/hooks.json)
    runs `"${PLUGIN_ROOT}/code/start.sh"`
    Not declared. The publisher does not say, and ks does not limit it.
  hook: pre_tool_use in skill review-code (skills/review-code/SKILL.md)
    runs `/usr/bin/true initial`
    Not declared. The publisher does not say, and ks does not limit it.
  MCP server: demo-mcp
    runs `/usr/bin/true`
    Not declared. The publisher does not say, and ks does not limit it.
  language server: pyright-lsp (.lsp.json)
    runs `/usr/bin/true --stdio`
    Not declared. The publisher does not say, and ks does not limit it.
  monitor: demo-monitor (monitors/monitors.json)
    runs `/usr/bin/true`
    Not declared. The publisher does not say, and ks does not limit it.
  module: code/mod.js
    loads code into Claude Code
    Declared only. ks cannot sandbox this kind of part yet.
  status line: statusLine (settings.json)
    runs `/usr/bin/true`
    Not declared. The publisher does not say, and ks does not limit it.
  ks cannot verify this code.
  `hook: session_start (hooks/hooks.json)`
    starts: `code/start.sh` hooks/hooks.json:1
  `hook: pre_tool_use in skill review-code (skills/...`, `MCP server: demo-mcp`,
    `language server: pyright-lsp (.lsp.json)`, `monitor: demo-monitor (monitors/monitors.json)`,
    `status line: statusLine (settings.json)`
    starts: `/usr/bin/true` skills/review-code/SKILL.md:1
    ks could not follow 5 places: 5 programs it has no reading for
  `module: code/mod.js`
    ks found none of these in the code it read.
[exit 0]
[real-home audit: agent config identical]
```

## 3. Install the same plugin and the LSP-only plugin on Codex

```text
HOME=<scratch>
$ ks add all-parts --git https://example.test/all-parts.git --agent codex (terminal, answer: y)
HOME=<scratch>
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Fetching packages  0.7s
Preparing packages  1.1s
Source
all-parts 1.1.0   known source
  from git+https://example.test/all-parts.
  for Codex

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your network. What each
script can do to the agent:
  "${PLUGIN_ROOT}/code/start.sh"  1 hook
    runs when a session starts, and can add hidden text Codex reads
  skill review-code  1 hook, leaving it out removes the skill
    Codex does not run this.
  demo-mcp  1 MCP server
    is a program Codex can call as a tool
    runs `/usr/bin/true`
  pyright-lsp  1 language server
    Codex does not run this.
    runs `/usr/bin/true --stdio`
  demo-monitor  1 monitor
    Codex does not run this.
    runs `/usr/bin/true`
  code/mod.js  1 module
    Codex does not run this.
  statusLine  1 status line
    Codex does not run this.
    runs `/usr/bin/true`
  For all capabilities, events and arguments, run again with -v.

What the code does
Not declared. The publisher does not say, and ks does not limit it.
ks cannot verify this code.
`"${PLUGIN_ROOT}/code/start.sh"`
  starts: `code/start.sh` hooks/hooks.json:1
`demo-mcp`
  starts: `/usr/bin/true` .mcp.json:1
  ks could not follow 1 place: 1 program it has no reading for

? Let all-parts run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out
Let all-parts run this code? yes
Applying  1.5s
Resolved 1 package in 1.10s
Installed 1 package in 3.36s
 + all-parts 1.1.0 (Codex)

Next  restart Codex to load the changes

Problem  Codex does not start MCP servers from project plugins
         cause: demo-mcp from all-parts will not run in Codex
         help: run `ks add -g all-parts --agent codex --git https://example.test/all-parts` to use
               it in Codex
note: created <scratch>/work/all-codex/ks.toml
[exit 0]
[real-home audit: agent config identical]
Recorded lock approvals:
[[package.approval]]
kind = "hook"
id = "hooks/hooks.json:session_start:0:0"
digest = "sha256:72a2d0862de313a80e195991e878faab886f039fb368ffcfe38dd2aace2e4c43"
powers = "sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee"
[[package.approval]]
kind = "mcp"
id = "demo-mcp"
digest = "sha256:2808a4a0c33ff736181d22f2ac21482d1e2eb95ef587f2d94f702f599024e7df"
powers = "sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee"
$ ks info --local all-parts
HOME=<scratch>
Source
all-parts 1.1.0   matches ks.lock
  from git+https://example.test/all-parts
  for Codex

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your network. What each
script can do to the agent:
  "${PLUGIN_ROOT}/code/start.sh"  1 hook
    runs when a session starts, and can add hidden text Codex reads
  demo-mcp  1 MCP server
    is a program Codex can call as a tool
    runs `/usr/bin/true`
  For all capabilities, events and arguments, run again with -v.

What the code does
Not declared. The publisher does not say, and ks does not limit it.
ks cannot verify this code.
`"${PLUGIN_ROOT}/code/start.sh"`
  starts: `code/start.sh` hooks/hooks.json:1
`demo-mcp`
  starts: `/usr/bin/true` .mcp.json:1
  ks could not follow 1 place: 1 program it has no reading for

  hook: pre_tool_use in skill review-code (skills/review-code/SKILL.md): not run; Codex does not load this
  language server: pyright-lsp (.lsp.json): not run; Codex does not load this
  monitor: demo-monitor (monitors/monitors.json): not run; Codex does not load this
  module: code/mod.js: not run; Codex does not load this
  status line: statusLine (settings.json): not run; Codex does not load this
[exit 0]
[real-home audit: agent config identical]
$ ks list -v
HOME=<scratch>
all-parts  1.1.0  git+https://example.test/all-parts  claude: -  codex: installed
  hook: hooks/hooks.json:session_start:0:0
    Not declared. The publisher does not say, and ks does not limit it.
  MCP server: demo-mcp
[exit 0]
[real-home audit: agent config identical]
$ python3 -I proof/codex_rpc.py <scratch>/work/all-codex '[["hooks/list",{"cwds":["$cwd"]}]]'
HOME=<scratch>
{"method": "hooks/list", "result": {"data": [{"cwd": "<scratch>/work/all-codex", "hooks": [{"key": "all-parts@ks-p-b9df064b:hooks/hooks.json:session_start:0:0", "eventName": "sessionStart", "handlerType": "command", "command": "\"<scratch>/.codex/plugins/cache/ks-p-b9df064b/all-parts/1.1.0/code/start.sh\"", "async": false, "matcher": null, "timeoutSec": 600, "statusMessage": null, "additionalContextLimit": null, "sourcePath": "<scratch>/.codex/plugins/cache/ks-p-b9df064b/all-parts/1.1.0/hooks/hooks.json", "source": "plugin", "pluginId": "all-parts@ks-p-b9df064b", "environmentId": null, "displayOrder": 0, "enabled": true, "isManaged": false, "currentHash": "sha256:f8550d51fffd3f505ca71fb47d29b722bd928aa2890543a667b9a7d9a5734e89/sha256:4ff4bb48b3244dde6ca3948248d1ff0344d5151b7e304d704d3dfed2974d9474", "trustStatus": "trusted"}], "warnings": [], "errors": []}]}}
[exit 0]
[real-home audit: agent config identical]
```

```text
HOME=<scratch>
$ ks add lsp-only --git https://example.test/lsp-only.git --agent codex
HOME=<scratch>
Resolved 1 package in 1.08s
Installed 1 package in 1.69s
 + lsp-only 1.1.0 (Codex)

Next  restart Codex to load the changes
note: created <scratch>/work/lsp-codex/ks.toml
[exit 0]
[real-home audit: agent config identical]
No lock approval recorded.
$ ks info --local lsp-only
HOME=<scratch>
Source
lsp-only 1.1.0   matches ks.lock
  from git+https://example.test/lsp-only
  for Codex

Runs no code of its own.

  language server: pyright-lsp (.lsp.json): not run; Codex does not load this
[exit 0]
[real-home audit: agent config identical]
$ ks list -v
HOME=<scratch>
lsp-only  1.1.0  git+https://example.test/lsp-only  claude: -  codex: installed
[exit 0]
[real-home audit: agent config identical]
```

## 4. Hooks in plugin agent files

```text
HOME=<scratch>
$ ks add agent-hook --git https://example.test/agent-hook.git --agent claude
HOME=<scratch>
Resolved 1 package in 1.77s
Installed 1 package in 2.85s
 + agent-hook 1.1.0 (Claude Code)

Next  restart Claude Code to load the changes
note: created <scratch>/work/ignored/ks.toml
[exit 0]
[real-home audit: agent config identical]
No lock approval recorded.
$ ks info --local agent-hook
HOME=<scratch>
Source
agent-hook 1.1.0   matches ks.lock
  from git+https://example.test/agent-hook
  for Claude Code

Runs no code of its own.

  hook: pre_tool_use in agent review-code (agents/review-code.md): not asked about; Claude Code ignores hooks in plugin agents
[exit 0]
[real-home audit: agent config identical]
```

## 5. Change a skill hook command, then change only the body

```text
HOME=<scratch>
$ ks add skill-hook --git https://example.test/skill-hook.git --agent claude (terminal, answer: y)
HOME=<scratch>
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Fetching packages  0.9s
Preparing packages  1.2s
Source
skill-hook 1.1.0   new source
  from git+https://example.test/skill-hook. You have not installed anything from it before.
  for Claude Code

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your network. What each
script can do to the agent:
  skill review-code  1 hook, leaving it out removes the skill
    can rewrite, block or approve Claude's actions before they run, without asking you
  For all capabilities, events and arguments, run again with -v.

What the code does
Not declared. The publisher does not say, and ks does not limit it.
ks cannot verify this code.
  starts: `/usr/bin/true` skills/review-code/SKILL.md:1
  ks could not follow 1 place: 1 program it has no reading for

? Let skill-hook run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
Let skill-hook run this code? yes
Applying  1.3s
Resolved 1 package in 1.21s
Installed 1 package in 2.15s
 + skill-hook 1.1.0 (Claude Code)

Next  restart Claude Code to load the changes
note: created <scratch>/work/update/ks.toml
[exit 0]
[real-home audit: agent config identical]
$ ks update (terminal, answer: y)
HOME=<scratch>
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Fetching packages  0.7s
Preparing packages  0.9s
skill-hook 1.1.0 -> 1.1.1
skill-hook's hook: pre_tool_use in skill review-code (skills/review-code/SKILL.md) (code shipped with this package and the part's definition changed since you approved 1.1.0)
Source
skill-hook 1.1.1   known source
  from git+https://example.test/skill-hook.
  for Claude Code
  Changed since you approved 1.1.0: code shipped with this package and the part's definition changed

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your network. What each
script can do to the agent:
  skill review-code  1 hook, leaving it out removes the skill
    can rewrite, block or approve Claude's actions before they run, without asking you
  For all capabilities, events and arguments, run again with -v.

What the code does
Not declared. The publisher does not say, and ks does not limit it.
ks cannot verify this code.
  starts: `/usr/bin/true` skills/review-code/SKILL.md:1
  ks could not follow 1 place: 1 program it has no reading for

? Let skill-hook run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
Let skill-hook run this code? yes
Applying  1.0s
Resolved 1 package in 985ms
Updated 1 package in 1.76s
 ~ skill-hook 1.1.1 (Claude Code)

Next  restart Claude Code to load the changes
         help: the previous version of a hook or MCP server may run once more
         help: two restarts may be needed to load the new version
[exit 0]
[real-home audit: agent config identical]
$ ks update
HOME=<scratch>
skill-hook 1.1.1 -> 1.1.2
Resolved 1 package in 1.11s
Updated 1 package in 1.85s
 ~ skill-hook 1.1.2 (Claude Code)

Next  restart Claude Code to load the changes
[exit 0]
[real-home audit: agent config identical]
The lock approval is identical after the body-only edit.
```

## 6. Skip the skill for both agents

```text
HOME=<scratch>
$ ks add skip-skill --git https://example.test/skip-skill.git (terminal, answer: c;y;n;y)
HOME=<scratch>
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Fetching packages  1.0s
Preparing packages  1.2s
Source
skip-skill 1.1.0   new source
  from git+https://example.test/skip-skill. You have not installed anything from it before.
  for Claude Code

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your network. What each
script can do to the agent:
  skill review-code  1 hook, leaving it out removes the skill
    can rewrite, block or approve Claude's actions before they run, without asking you
  skill skip-skill  1 hook, leaving it out removes the skill
    can rewrite, block or approve Claude's actions before they run, without asking you
  For all capabilities, events and arguments, run again with -v.

What the code does
Not declared. The publisher does not say, and ks does not limit it.
ks cannot verify this code.
  starts: `/usr/bin/true` skills/review-code/SKILL.md:1
  ks could not follow 2 places: 2 programs it has no reading for

? Let skip-skill run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out

rewrite, block or approve actions (skill review-code)
  leaves out the whole skill review-code
  Leave out? [y/N] 
rewrite, block or approve actions (skill skip-skill)
  leaves out the whole skill skip-skill
  Leave out? [y/N] 

? Let skip-skill run this code, without 1 skill?
  Left out: rewrite, block or approve actions (skill review-code)
  y  yes, install the rest
  n  no, install nothing (default, same as Enter)
  c  change what is left out
Let skip-skill run this code, without 1 skill? yes
Preparing packages  1.3s
Applying  1.4s
Resolved 1 package in 1.26s
Installed 1 package in 2.70s
 + skip-skill 1.1.0 (Claude Code, Codex)

Next  restart Claude Code and Codex to load the changes
note: created <scratch>/work/skip/ks.toml
[exit 0]
[real-home audit: agent config identical]
skip-skill = { git = "https://example.test/skip-skill.git", version = "^1.1.0", without = ["skills/review-code"] }
$ ks list -v
HOME=<scratch>
skip-skill  1.1.0  git+https://example.test/skip-skill  claude: installed  codex: installed
  hook: skills/skip-skill/SKILL.md:pre_tool_use:0:0
    Not declared. The publisher does not say, and ks does not limit it.
[exit 0]
[real-home audit: agent config identical]
Installed fixture skill: <scratch>/state/agents/claude/p-1e757ba9/marketplace-1/plugins/skip-skill/skills/skip-skill/SKILL.md
Absent after skip: <scratch>/state/agents/claude/p-1e757ba9/marketplace-1/plugins/skip-skill/skills/review-code
Installed fixture skill: <scratch>/.codex/plugins/cache/ks-p-1e757ba9/skip-skill/1.1.0/skills/skip-skill/SKILL.md
Absent after skip: <scratch>/.codex/plugins/cache/ks-p-1e757ba9/skip-skill/1.1.0/skills/review-code
$ ks sync
HOME=<scratch>
Audited 1 package in 2ms
[exit 0]
[real-home audit: agent config identical]
```

```text
HOME=<scratch>
$ ks add loose-hook --git https://example.test/loose-hook.git --agent claude (terminal, answer: n)
HOME=<scratch>
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Fetching packages  0.8s
Preparing packages  1.0s
Source
loose-hook 1.1.0   new source
  from git+https://example.test/loose-hook. You have not installed anything from it before.
  for Claude Code

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your network. What each
script can do to the agent:
  skill loose-hook  1 hook, cannot be left out on its own
    can rewrite, block or approve Claude's actions before they run, without asking you
  For all capabilities, events and arguments, run again with -v.

What the code does
Not declared. The publisher does not say, and ks does not limit it.
ks cannot verify this code.
  starts: `/usr/bin/true` skills/loose-hook/reference.md:1
  ks could not follow 1 place: 1 program it has no reading for

? Let loose-hook run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
Let loose-hook run this code? no
error: installation declined
[exit 1]
[real-home audit: agent config identical]
```

## 7. Review the LSP approval in a Git diff

```text
HOME=<scratch>
$ ks check --against HEAD
HOME=<scratch>
warning: lsp-only 1.1.0: approval for language server pyright-lsp added
Checked 1 project in 193ms
  1 warning
[exit 0]
[real-home audit: agent config identical]
```

## 8. Refuse invalid part loaders without prompting

```text
HOME=<scratch>
$ ks sync --agent claude
HOME=<scratch>
error: cannot read executable parts for package "bad-lsp"
  cause: cannot parse built plugin parts: cannot read plugin parts at
         <scratch>/cache/store/v1/trees/49/49274a1106f9b50221be095ad260da906ac22722e4cfafcffc69d8810d2fa936:
         cannot read loader ".lsp.json": EOF while parsing a value at line 2 column 0
  help: fix the reported component in the package source, then run `ks lock`
[exit 1]
[real-home audit: agent config identical]
```

```text
HOME=<scratch>
$ ks sync --agent claude
HOME=<scratch>
error: cannot read executable parts for package "bad-yaml"
  cause: cannot parse built plugin parts: cannot read plugin parts at
         <scratch>/cache/store/v1/trees/40/4075a4a098adf0a271f6a67bdb04c8600ef9d8b02a37dd7149d3bd4e4402c7b4:
         cannot read loader "skills/bad-yaml/SKILL.md": invalid frontmatter YAML: while parsing a
         flow sequence, expected ',' or ']' at byte 19 line 2 column 1
  help: fix the reported component in the package source, then run `ks lock`
[exit 1]
[real-home audit: agent config identical]
```

```text
HOME=<scratch>
$ ks sync --agent claude
HOME=<scratch>
error: cannot read executable parts for package "bad-settings"
  cause: cannot parse built plugin parts: cannot read plugin parts at
         <scratch>/cache/store/v1/trees/af/af1a8db55a227ee9d55c8cc66fff5ec3f1b4fbd4e4806a7a4aeccfdd4e07b342:
         cannot read loader "settings.json": hooks in plugin settings.json are not supported
  help: fix the reported component in the package source, then run `ks lock`
[exit 1]
[real-home audit: agent config identical]
```

## 9. Review a hook in a bare skill support file

```text
HOME=<scratch>
$ ks add bare --path bare --agent claude -v (terminal, answer: n)
HOME=<scratch>
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Preparing packages  0.0s
Source
bare (untagged)   new source
  from path+bare. You have not installed anything from it before.
  for Claude Code

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your network. What each
script can do to the agent:
  skill frontmatter  1 hook, cannot be left out on its own
    can rewrite, block or approve Claude's actions before they run, without asking you
    Details (-v), pre_tool_use:
      runs `/usr/bin/true support`
      hook: references/review.md:pre_tool_use:0:0

What the code does
Not declared. The publisher does not say, and ks does not limit it.
ks cannot verify this code.
  starts: `/usr/bin/true` references/review.md:1
  ks could not follow 1 place: 1 program it has no reading for
    program it has no reading for references/review.md:1

? Let bare run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
Let bare run this code? no
error: installation declined
[exit 1]
[real-home audit: agent config identical]
```

## 10. Show an HTTP header helper and hook command details

```text
HOME=<scratch>
$ ks add details --path details --agent claude -v (terminal, answer: n)
HOME=<scratch>
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Preparing packages  0.0s
Source
details (untagged)   new source
  from path+details. You have not installed anything from it before.
  for Claude Code

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your network. What each
script can do to the agent:
  /usr/bin/true  1 hook
    runs when Claude finishes a turn, and can give it new instructions and make it keep going
    arguments: `two words` `` 1
    Details (-v), stop:
      runs `/usr/bin/true` with arguments `["two words","",1]`
      hook: hooks/hooks.json:stop:0:0
  /usr/bin/true  1 hook
    runs when Claude finishes a turn, and can give it new instructions and make it keep going
    Details (-v), stop:
      runs `/usr/bin/true` with shell `bash`
      hook: hooks/hooks.json:stop:0:1
  http hook
    sends everything the event sees to a web address
    runs when Claude finishes a turn, and can give it new instructions and make it keep going
    sends to `https://example.test/hook`
    Details (-v), stop:
      sends an HTTP request to `https://example.test/hook` with cwd `work` and envFile `hook.env`
      hook: hooks/hooks.json:stop:0:2
  prompt hook
    asks a model about what the event sees, and acts on its answer
    runs when Claude finishes a turn, and can give it new instructions and make it keep going
    Details (-v), stop:
      is a `prompt` hook that ks cannot show
      hook: hooks/hooks.json:stop:0:3
  agent hook
    asks a model about what the event sees, and acts on its answer
    runs when Claude finishes a turn, and can give it new instructions and make it keep going
    Details (-v), stop:
      is an `agent` hook that ks cannot show
      hook: hooks/hooks.json:stop:0:4
  mcp_tool hook
    calls a tool on an MCP server with what the event sees
    runs when Claude finishes a turn, and can give it new instructions and make it keep going
    Details (-v), stop:
      is a `mcp_tool` hook that ks cannot show
      hook: hooks/hooks.json:stop:0:5
  remote  1 MCP server
    talks to a server it does not control
    is a program Claude can call as a tool
    connects to `https://example.test/mcp` and runs `/usr/bin/true proof-headers` for its headers
  stdio  1 MCP server
    is a program Claude can call as a tool
    runs `/usr/bin/true "two words" 1 {"mode":"proof"} [2,3]`
  statusLine  1 status line
    runs a command every few seconds with your session details, to draw Claude's status line
    runs `/usr/bin/true status`

What the code does
`/usr/bin/true`, `statusLine`, `stdio`
  Not declared. The publisher does not say, and ks does not limit it.
`http hook`
  Reached by the agent itself. ks can only show the address: `https://example.test/hook`
`agent hook`, `mcp_tool hook`, `prompt hook`
  Declared only. ks cannot sandbox this kind of part yet.
`remote`
  Not declared. The publisher does not say, and ks does not limit it.
ks cannot verify this code.
`/usr/bin/true`
  starts: `/usr/bin/true` hooks/hooks.json:1
  ks could not follow 2 places: 1 program it has no reading for, 1 file it did not read
    program it has no reading for hooks/hooks.json:1
    file it did not read hooks/hooks.json:1
`/usr/bin/true`, `statusLine`
  starts: `/usr/bin/true` hooks/hooks.json:1, `/usr/bin/true` settings.json:1
  ks could not follow 2 places: 2 programs it has no reading for
    program it has no reading for hooks/hooks.json:1
    program it has no reading for settings.json:1
`http hook`
  ks could not follow 2 places: 1 working directory outside the package, 1 file it did not read
    working directory outside the package hooks/hooks.json:1
    file it did not read hooks/hooks.json:1
`prompt hook`, `agent hook`, `mcp_tool hook`, `stdio`
  ks did not read this code.
  ks could not follow 2 places: 2 files it did not read
    file it did not read .mcp.json:1
    file it did not read hooks/hooks.json:1
`remote`
  contacts: `example.test` .mcp.json:1
  starts: `/usr/bin/true` .mcp.json:1
  ks could not follow 1 place: 1 program it has no reading for
    program it has no reading for .mcp.json:1

? Let details run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out
Let details run this code? no
error: installation declined
  help: choose parts to leave out at the prompt, or pass `--without <part>`
[exit 1]
[real-home audit: agent config identical]
$ ks lock
HOME=<scratch>
Resolved 1 package in 3ms
Locked 1 package in 12ms
 + details
[exit 0]
[real-home audit: agent config identical]
$ ks why details
HOME=<scratch>
details (direct requirement in ks.toml)
  hook: stop (hooks/hooks.json)
    runs `/usr/bin/true` with arguments `["two words","",1]`
    Not declared. The publisher does not say, and ks does not limit it.
  hook: stop (hooks/hooks.json)
    runs `/usr/bin/true` with shell `bash`
    Not declared. The publisher does not say, and ks does not limit it.
  hook: stop (hooks/hooks.json)
    sends an HTTP request to `https://example.test/hook` with cwd `work` and envFile `hook.env`
    Reached by the agent itself. ks can only show the address: `https://example.test/hook`
  hook: stop (hooks/hooks.json)
    is a `prompt` hook that ks cannot show
    Declared only. ks cannot sandbox this kind of part yet.
  hook: stop (hooks/hooks.json)
    is an `agent` hook that ks cannot show
    Declared only. ks cannot sandbox this kind of part yet.
  hook: stop (hooks/hooks.json)
    is a `mcp_tool` hook that ks cannot show
    Declared only. ks cannot sandbox this kind of part yet.
  MCP server: remote
    connects to `https://example.test/mcp` and runs `/usr/bin/true proof-headers` for its headers
    Not declared. The publisher does not say, and ks does not limit it.
  MCP server: stdio
    runs `/usr/bin/true "two words" 1 {"mode":"proof"} [2,3]`
    Not declared. The publisher does not say, and ks does not limit it.
  status line: statusLine (settings.json)
    runs `/usr/bin/true status`
    Not declared. The publisher does not say, and ks does not limit it.
  ks cannot verify this code.
  `hook: stop (hooks/hooks.json)`
    starts: `/usr/bin/true` hooks/hooks.json:1
    ks could not follow 2 places: 1 program it has no reading for, 1 file it did not read
  `hook: stop (hooks/hooks.json)`, `status line: statusLine (settings.json)`
    starts: `/usr/bin/true` hooks/hooks.json:1
    ks could not follow 2 places: 2 programs it has no reading for
  `hook: stop (hooks/hooks.json)`
    ks could not follow 2 places: 1 working directory outside the package, 1 file it did not read
  `hook: stop (hooks/hooks.json)`, `MCP server: stdio`
    ks did not read this code.
    ks could not follow 2 places: 2 files it did not read
  `MCP server: remote`
    contacts: `example.test` .mcp.json:1
    starts: `/usr/bin/true` .mcp.json:1
    ks could not follow 1 place: 1 program it has no reading for
[exit 0]
[real-home audit: agent config identical]
$ ks info --local details -v
HOME=<scratch>
Source
details (untagged)   matches ks.lock
  from path+details
  for Claude Code

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your network. What each
script can do to the agent:
  /usr/bin/true  1 hook
    runs when Claude finishes a turn, and can give it new instructions and make it keep going
    arguments: `two words` `` 1
    Details (-v), stop:
      runs `/usr/bin/true` with arguments `["two words","",1]`
      hook: hooks/hooks.json:stop:0:0
  /usr/bin/true  1 hook
    runs when Claude finishes a turn, and can give it new instructions and make it keep going
    Details (-v), stop:
      runs `/usr/bin/true` with shell `bash`
      hook: hooks/hooks.json:stop:0:1
  http hook
    sends everything the event sees to a web address
    runs when Claude finishes a turn, and can give it new instructions and make it keep going
    sends to `https://example.test/hook`
    Details (-v), stop:
      sends an HTTP request to `https://example.test/hook` with cwd `work` and envFile `hook.env`
      hook: hooks/hooks.json:stop:0:2
  prompt hook
    asks a model about what the event sees, and acts on its answer
    runs when Claude finishes a turn, and can give it new instructions and make it keep going
    Details (-v), stop:
      is a `prompt` hook that ks cannot show
      hook: hooks/hooks.json:stop:0:3
  agent hook
    asks a model about what the event sees, and acts on its answer
    runs when Claude finishes a turn, and can give it new instructions and make it keep going
    Details (-v), stop:
      is an `agent` hook that ks cannot show
      hook: hooks/hooks.json:stop:0:4
  mcp_tool hook
    calls a tool on an MCP server with what the event sees
    runs when Claude finishes a turn, and can give it new instructions and make it keep going
    Details (-v), stop:
      is a `mcp_tool` hook that ks cannot show
      hook: hooks/hooks.json:stop:0:5
  remote  1 MCP server
    talks to a server it does not control
    is a program Claude can call as a tool
    connects to `https://example.test/mcp` and runs `/usr/bin/true proof-headers` for its headers
  stdio  1 MCP server
    is a program Claude can call as a tool
    runs `/usr/bin/true "two words" 1 {"mode":"proof"} [2,3]`
  statusLine  1 status line
    runs a command every few seconds with your session details, to draw Claude's status line
    runs `/usr/bin/true status`

What the code does
`/usr/bin/true`, `statusLine`, `stdio`
  Not declared. The publisher does not say, and ks does not limit it.
`http hook`
  Reached by the agent itself. ks can only show the address: `https://example.test/hook`
`agent hook`, `mcp_tool hook`, `prompt hook`
  Declared only. ks cannot sandbox this kind of part yet.
`remote`
  Not declared. The publisher does not say, and ks does not limit it.
ks cannot verify this code.
`/usr/bin/true`
  starts: `/usr/bin/true` hooks/hooks.json:1
  ks could not follow 2 places: 1 program it has no reading for, 1 file it did not read
    program it has no reading for hooks/hooks.json:1
    file it did not read hooks/hooks.json:1
`/usr/bin/true`, `statusLine`
  starts: `/usr/bin/true` hooks/hooks.json:1, `/usr/bin/true` settings.json:1
  ks could not follow 2 places: 2 programs it has no reading for
    program it has no reading for hooks/hooks.json:1
    program it has no reading for settings.json:1
`http hook`
  ks could not follow 2 places: 1 working directory outside the package, 1 file it did not read
    working directory outside the package hooks/hooks.json:1
    file it did not read hooks/hooks.json:1
`prompt hook`, `agent hook`, `mcp_tool hook`, `stdio`
  ks did not read this code.
  ks could not follow 2 places: 2 files it did not read
    file it did not read .mcp.json:1
    file it did not read hooks/hooks.json:1
`remote`
  contacts: `example.test` .mcp.json:1
  starts: `/usr/bin/true` .mcp.json:1
  ks could not follow 1 place: 1 program it has no reading for
    program it has no reading for .mcp.json:1

  hook: hooks/hooks.json:stop:0:0, Claude Code only
    runs `/usr/bin/true` with arguments `["two words","",1]`
    Digest: sha256:a06a47b19750bb671bd1af8d0cfaf6c5f4fa93e1df27222e0ea9ea47ea6e9b93
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  hook: hooks/hooks.json:stop:0:1, Claude Code only
    runs `/usr/bin/true` with shell `bash`
    Digest: sha256:58e85457fc58146999cccbcc847f53cf9b632555177d9610889385fd7ee020d7
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  hook: hooks/hooks.json:stop:0:2, Claude Code only
    sends an HTTP request to `https://example.test/hook` with cwd `work` and envFile `hook.env`
    Digest: sha256:af2ccff23ea208fb50640c74e407a18ec25199547646251eec6eb1934097d886
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  hook: hooks/hooks.json:stop:0:3, Claude Code only
    is a `prompt` hook that ks cannot show
    Digest: sha256:3aae60859696aa8b62232b8a5c2084f5d89fa8d8eabd77e5e2b1fa285066d118
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  hook: hooks/hooks.json:stop:0:4, Claude Code only
    is an `agent` hook that ks cannot show
    Digest: sha256:868638cda1f568ab637ae8cad7ac46b2c6a16f8a303d5bbe5c6cfd51da1dfcf1
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  hook: hooks/hooks.json:stop:0:5, Claude Code only
    is a `mcp_tool` hook that ks cannot show
    Digest: sha256:ec60b182f998cc8c0907cc42be984a321e5c7273a00e2637e9dc26515a7bef92
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  MCP server: remote, Claude Code only
    connects to `https://example.test/mcp` and runs `/usr/bin/true proof-headers` for its headers
    Digest: sha256:04eacc498d0056e54b1312860f5e3d6ce7d34c3a01b5b8fc982b91c333a4238a
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  MCP server: stdio, Claude Code only
    runs `/usr/bin/true "two words" 1 {"mode":"proof"} [2,3]`
    Digest: sha256:8f9eb3db89933ae91bded8b71ba1e679f86e55132a5cfce19fff1a8ceca52fd0
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  status line: statusLine (settings.json), Claude Code only
    runs `/usr/bin/true status`
    Digest: sha256:ad9ca873772548b91c9adffedb66e1b4aa325c6690a2dfb58f8f9fb22ecb5489
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
[exit 0]
[real-home audit: agent config identical]
```

## 11. Explain why an installation tree cannot be read

```text
HOME=<scratch>
$ ks lock
HOME=<scratch>
error: cannot read executable parts for package "linked"
  cause: cannot read loader "skills/linked": cannot copy plugin symlink
  help: fix the reported component in the package source, then run `ks lock`
[exit 1]
[real-home audit: agent config identical]
Seeded a matching lock entry to exercise a query of an older lock.
$ ks why linked
HOME=<scratch>
linked (direct requirement in ks.toml)
  could not read this package to list the parts that run code
    cannot read loader "skills/linked": cannot copy plugin symlink
[exit 0]
[real-home audit: agent config identical]
$ ks list -v
HOME=<scratch>
linked  untagged  path+linked  claude: missing  codex: missing
  could not read this package to list the parts that run code
    cannot read loader "skills/linked": cannot copy plugin symlink
[exit 0]
[real-home audit: agent config identical]
$ ks info --local linked
HOME=<scratch>
error: could not read this package to list the parts that run code
  cause: cannot read loader "skills/linked": cannot copy plugin symlink
[exit 1]
[real-home audit: agent config identical]
```

## 12. Check executable powers for a Codex-only package

```text
HOME=<scratch>
$ cat ks.toml
[package]
name = "checked"
version = "1.0.0"
agents = ["codex"]
[exit 0]
[real-home audit: agent config identical]
$ ks check --json
HOME=<scratch>
{"status":"ok","problems":[],"warnings":[],"code":[]}
[exit 0]
[real-home audit: agent config identical]
```

## 13. Refuse malformed README frontmatter across lock, check and preview

The bare skill starts with a mixed-case `Skill.md`. Run `ks check` inside
`malformed/` and the other two commands from the consuming project. Quoting
the README description fixes its YAML. Moving the README outside the skill
folder also avoids parsing it as skill content.

```text
HOME=<scratch>
$ ks lock
HOME=<scratch>
error: cannot read executable parts for package "malformed"
  cause: cannot read loader "README.md": invalid frontmatter YAML: mapping values are not allowed in
         this context at byte 21 line 1 column 22
  help: fix the reported component in the package source, then run `ks lock`
[exit 1]
[real-home audit: agent config identical]
$ ks check
HOME=<scratch>
error: cannot inspect executable parts in `ks.toml`
  cause: cannot read loader "README.md": invalid frontmatter YAML: mapping values are not allowed in
         this context at byte 21 line 1 column 22
  help: repair the indicated executable loader and run ks check again
[exit 1]
[real-home audit: agent config identical]
$ ks sync --agent claude --dry-run
HOME=<scratch>
error: cannot read executable parts for package "malformed"
  cause: cannot parse built plugin parts: cannot read plugin parts at
         <scratch>/ks-sync-aYSlOx/store/v1/trees/fc/fc85063f87716845c2759aeabb0bb7a9a7a57f3040a1823aa30f747bdf37e29c:
         cannot read loader "README.md": invalid frontmatter YAML: mapping values are not allowed in
         this context at byte 21 line 1 column 22
  help: fix the reported component in the package source, then run `ks lock`
[exit 1]
[real-home audit: agent config identical]
Workaround: description: "Use when: setting up hooks"
$ ks lock
HOME=<scratch>
Resolved 1 package in 2ms
Locked 1 package in 6ms
 + malformed
[exit 0]
[real-home audit: agent config identical]
$ ks check
HOME=<scratch>
Checked 1 skill in 1ms
[exit 0]
[real-home audit: agent config identical]
$ ks sync --agent claude --dry-run
HOME=<scratch>
claude (project)
  Build marketplace generation 1
  Register marketplace generation 1
  Enable plugin malformed@ks-p-979fbf14
[exit 0]
[real-home audit: agent config identical]
```

## 14. Refuse a stray event beside the hooks map

```text
HOME=<scratch>
$ ks sync --agent claude --dry-run
HOME=<scratch>
error: cannot read executable parts for package "stray"
  cause: cannot parse built plugin parts: cannot read plugin parts at
         <scratch>/ks-sync-BFuHu6/store/v1/trees/69/69ab1cca9d490d9bae346380ae9c82f061d8c52e7133ece8970941cbf6cd7dd6:
         cannot read loader "hooks/hooks.json": unexpected key "Stop" next to hooks
  help: fix the reported component in the package source, then run `ks lock`
[exit 1]
[real-home audit: agent config identical]
```

## Registry tests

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

- Scenario 2 shows the language server as `pyright-lsp` in local info.
  `ks why` includes the loader path, `.lsp.json`.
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
  for prompt, agent and MCP tool hooks. The example uses `info --local -v`
  to display the command details. The command lists keep the number, object
  and array arguments in JSON.
- `ks why` shows the declaration status for each part. The review groups
  parts that share the same status.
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

```text
HOME=<scratch>
--- files under <home> newer than the stamp (informational) ---
pruned roots (relative to the home): Library,Documents,Downloads,Desktop,Movies,Music,Public,Applications,.docker,.cargo,.rustup,.npm,.gradle,.m2,.local/share/uv,.config/gitlab-watch,.config/claude-handoff,.codex/sessions,.codex/.tmp,.codex/logs_*,.codex/state_*,.codex/thread_history_*,.codex/models_cache.json,.codex/history.jsonl,.codex/tmp,.claude.json,.claude.json.lock,.codex/cloud-config-bundle-cache.json,.cache,.Trash,projects,Pictures,orca,.claude/projects,.claude/sessions,.claude/history.jsonl,.claude/file-history,.claude/backups,.claude/remote-settings.json,.claude/remote-settings.json.synced-at,.claude/remote-settings.json.signature.json,.claude/policy-limits*,.claude/shell-snapshots,.claude/todos,.claude/session-env,.claude/paste-cache,.claude/plans,.claude/tasks,.claude/downloads,.claude/cache,.claude/debug,.claude/logs,
<home>/.claude/skills/synced/<id>_<id>/manifest.json
<home>/.claude/skills/synced/<id>_<id>/.last-complete-round
(~/Library is pruned above except its Keychains folder, where an agent sign-in would write. The OS touches login.keychain-db all day, so a bare mtime there proves nothing; no sign-in command is ever run:)
<home>/Library/Keychains
<home>/Library/Keychains/login.keychain-db
<home>/Library/Keychains/<id>/keychain-2.db-wal
<home>/Library/Keychains/<id>/keychain-2.db
--- end of list ---
--- agent config hashes and plugin directory counts in the real home ---
PASS: agent config hashes and plugin directory counts match
```
