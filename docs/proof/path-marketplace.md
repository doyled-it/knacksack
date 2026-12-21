# Folder marketplace transcript

<!-- diataxis: reference -->

Recorded with both agent CLIs installed and a scratch home. The Git URL resolves through a local fixture, with no external connection.

## Prepare the fixture

```text
HOME=<scratch>
2.1.353 (Claude Code)
HOME=<scratch>
codex-cli 0.170.0
$ ks new --marketplace skills
HOME=<scratch>
Created marketplace `skills` in 3 files
  next: cd skills and run ks check
[exit 0]
HOME=<scratch>
$ ks marketplace build
HOME=<scratch>
Wrote 4 files, 21 unchanged
[exit 0]
HOME=<scratch>
HOME=<scratch>
HOME=<scratch>
```

## Install from the working tree

```text
[marketplaces]
work = { path = "../skills" }
[dependencies]
$ ks add roadmap --marketplace work (terminal, answer: yes)
HOME=<scratch>
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Preparing packages  0.0s
roadmap (untagged)   new source
  from path+../skills/plugins/roadmap, through path+../skills. You have not installed anything from
    it before.
  from the folder <scratch>/skills (declared as ../skills)
  for Claude Code and Codex

Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your network. What each
script can do to the agent:
  demo.sh  1 hook
    On Claude Code:
      runs at session start, can add hidden text Claude reads, and make later shell commands start
        with code it chooses
    On Codex:
      runs when a session starts, and can add hidden text Codex reads
  demo-mcp  1 MCP server
    On Claude Code:
      is a program Claude can call as a tool
    On Codex:
      is a program Codex can call as a tool
    runs `sh -c "exit 0"` / runs `sh -c "exit 0"` with cwd `.`
  For all capabilities, events and arguments, run again with -v.

What the code does: not declared. The publisher does not say, and nothing limits it yet.
  ks cannot verify this code.

? Let roadmap run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out
Let roadmap run this code? yes
Applying  0.1s
Resolved 2 packages in 2ms
Installed 2 packages in 1.27s
 + helper (Claude Code, Codex)
 + roadmap (Claude Code, Codex)

Next  restart Claude Code and Codex to load the changes

Problem  1 Git-ignored file will be installed from marketplace `../skills`

Problem  Codex does not start MCP servers from project plugins
         cause: demo-mcp from roadmap will not run in Codex
         help: run `ks add -g roadmap --agent codex` with the same source to use it in Codex
[exit 0]
$ ks why roadmap
HOME=<scratch>
roadmap (direct requirement in ks.toml)
  marketplace folder: ../skills (<scratch>/skills)
  hook: session_start (hooks/hooks.json)
    runs `sh "${PLUGIN_ROOT}/demo.sh"`
    does not say what it may do: assume it can read and write anything and reach any server
  MCP server: demo-mcp
    runs `sh -c "exit 0"` / runs `sh -c "exit 0"` with cwd `.`
    does not say what it may do: assume it can read and write anything and reach any server
[exit 0]
$ ks list
HOME=<scratch>
helper   untagged  path+../skills/plugins/helper   claude: installed  codex: installed
roadmap  untagged  path+../skills/plugins/roadmap  claude: installed  codex: installed
[exit 0]
```

## Edit and sync

```text
$ ks lock --locked
HOME=<scratch>
error: ks.lock is out of date
  cause: a folder marketplace or path package changed
  help: run `ks lock`
[exit 4]
$ ks sync (terminal, answer: yes)
HOME=<scratch>
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Preparing packages  0.0s
roadmap (untagged)   known source
  from path+../skills/plugins/roadmap, through path+../skills.
  from the folder <scratch>/skills (declared as ../skills)
  for Claude Code and Codex
  Changed since you approved path+../skills/plugins/roadmap: code shipped with this package changed

Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your network. What each
script can do to the agent:
  demo.sh  1 hook
    On Claude Code:
      runs at session start, can add hidden text Claude reads, and make later shell commands start
        with code it chooses
    On Codex:
      runs when a session starts, and can add hidden text Codex reads
  demo-mcp  1 MCP server
    On Claude Code:
      is a program Claude can call as a tool
    On Codex:
      is a program Codex can call as a tool
    runs `sh -c "exit 0"` / runs `sh -c "exit 0"` with cwd `.`
  For all capabilities, events and arguments, run again with -v.

What the code does: not declared. The publisher does not say, and nothing limits it yet.
  ks cannot verify this code.

? Let roadmap run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out
Let roadmap run this code? yes
Applying  0.1s
Resolved 2 packages in 3ms
Installed 1 package in 1.04s
 ~ roadmap (Claude Code, Codex)

Next  restart Claude Code and Codex to load the changes
         help: the previous version of a hook or MCP server may run once more
         help: two restarts may be needed to load the new version

Problem  1 Git-ignored file will be installed from marketplace `../skills`

Problem  Codex does not start MCP servers from project plugins
         cause: demo-mcp from roadmap will not run in Codex
         help: run `ks add -g roadmap --agent codex` with the same source to use it in Codex
note: roadmap's hook: session_start (hooks/hooks.json) (code shipped with this package changed since you approved path+../skills/plugins/roadmap)
note: roadmap's MCP server: demo-mcp (code shipped with this package changed since you approved path+../skills/plugins/roadmap)
[exit 0]
$ ks check
HOME=<scratch>
warning: Powers for hook `hooks/hooks.json:session_start:0:0` are undeclared. It is treated as able to read and write anything. in `plugins/roadmap`
  help: add `[hooks."hooks/hooks.json:session_start:0:0"]` in `plugins/roadmap/ks.toml` with fs,
        net, env, and exec permissions
warning: Powers for MCP server `demo-mcp` are undeclared. It is treated as able to read and write anything. in `plugins/roadmap`
  help: add `[mcp.demo-mcp]` in `plugins/roadmap/ks.toml` with fs, net, env, and exec permissions
Checked 1 marketplace and 11 plugins in 10ms
  2 warnings
[exit 0]
```

## Audit eleven plugins

```text
$ ks sync
HOME=<scratch>
Resolved 11 packages in 6ms
Installed 9 packages in 1.42s
 + extra-1 (Claude Code, Codex)
 + extra-2 (Claude Code, Codex)
 + extra-3 (Claude Code, Codex)
 + extra-4 (Claude Code, Codex)
 + extra-5 (Claude Code, Codex)
 + extra-6 (Claude Code, Codex)
 + extra-7 (Claude Code, Codex)
 + extra-8 (Claude Code, Codex)
 + extra-9 (Claude Code, Codex)

Next  restart Claude Code and Codex to load the changes
[exit 0]
$ ks sync
HOME=<scratch>
Audited 11 packages in 7ms
[exit 0]
```

## Missing folder

```text
$ ks sync --locked
HOME=<scratch>
error: cannot read the marketplace folder
  cause: the marketplace folder ../skills does not exist, declared in
         <scratch>/project/ks.toml
  help: check it out there or remove the marketplace from ks.toml
[exit 1]
```

## Switch to Git

```text
$ ks sync --trust
HOME=<scratch>
Resolved 11 packages in 11ms
Installed 1 package in 1.31s
 ~ roadmap (Claude Code, Codex)

Next  restart Claude Code and Codex to load the changes
         help: the previous version of a hook or MCP server may run once more
         help: two restarts may be needed to load the new version

Problem  Codex does not start MCP servers from project plugins
         cause: demo-mcp from roadmap will not run in Codex
         help: run `ks add -g roadmap --agent codex` with the same source to use it in Codex
note: roadmap's hook: session_start (hooks/hooks.json) (code shipped with this package changed since you approved path+../skills/plugins/roadmap)
note: roadmap's MCP server: demo-mcp (code shipped with this package changed since you approved path+../skills/plugins/roadmap)
[exit 0]
$ ks sync --trust
HOME=<scratch>
Resolved 11 packages in 8ms
Installed 11 packages in 1.65s
 + extra-1 (Claude Code, Codex)
 + extra-2 (Claude Code, Codex)
 + extra-3 (Claude Code, Codex)
 + extra-4 (Claude Code, Codex)
 + extra-5 (Claude Code, Codex)
 + extra-6 (Claude Code, Codex)
 + extra-7 (Claude Code, Codex)
 + extra-8 (Claude Code, Codex)
 + extra-9 (Claude Code, Codex)
 + helper (Claude Code, Codex)
 + roadmap (Claude Code, Codex)

Next  restart Claude Code and Codex to load the changes

Problem  Codex does not start MCP servers from project plugins
         cause: demo-mcp from roadmap will not run in Codex
         help: run `ks add -g roadmap --agent codex` with the same source to use it in Codex
note: roadmap's MCP server: demo-mcp is new
note: 1 new hook in roadmap
[exit 0]
HOME=<scratch>
HOME=<scratch>
HOME=<scratch>
[marketplaces]
work = "https://example.org/skills.git"
$ ks lock
HOME=<scratch>
Resolved 11 packages in 3.75s
Locked 11 packages in 3.76s
 ~ extra-1
 ~ extra-2
 ~ extra-3
 ~ extra-4
 ~ extra-5
 ~ extra-6
 ~ extra-7
 ~ extra-8
 ~ extra-9
 ~ helper
 ~ roadmap
[exit 0]
HOME=<scratch>
roadmap changed from path+../skills/plugins/roadmap to git+https://example.org/skills?subdir=plugins/roadmap
Same tree checksum, Git commit recorded, folder record removed, approvals cleared.
$ ks sync (terminal, answer: yes)
HOME=<scratch>
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.3s
Fetching packages  3.4s
Preparing packages  3.4s
roadmap (untagged)   new source
  from git+https://example.org/skills?subdir=plugins/roadmap. You have not installed anything from
    it before.
  for Claude Code and Codex

Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your network. What each
script can do to the agent:
  demo.sh  1 hook
    On Claude Code:
      runs at session start, can add hidden text Claude reads, and make later shell commands start
        with code it chooses
    On Codex:
      runs when a session starts, and can add hidden text Codex reads
  demo-mcp  1 MCP server
    On Claude Code:
      is a program Claude can call as a tool
    On Codex:
      is a program Codex can call as a tool
    runs `sh -c "exit 0"` / runs `sh -c "exit 0"` with cwd `.`
  For all capabilities, events and arguments, run again with -v.

What the code does: not declared. The publisher does not say, and nothing limits it yet.
  ks cannot verify this code.

? Let roadmap run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out
Let roadmap run this code? yes
Applying  3.5s
Resolved 11 packages in 3.49s
Installed 11 packages in 4.69s
 ~ extra-1 (Claude Code, Codex)
 ~ extra-2 (Claude Code, Codex)
 ~ extra-3 (Claude Code, Codex)
 ~ extra-4 (Claude Code, Codex)
 ~ extra-5 (Claude Code, Codex)
 ~ extra-6 (Claude Code, Codex)
 ~ extra-7 (Claude Code, Codex)
 ~ extra-8 (Claude Code, Codex)
 ~ extra-9 (Claude Code, Codex)
 ~ helper (Claude Code, Codex)
 ~ roadmap (Claude Code, Codex)

Next  restart Claude Code and Codex to load the changes

Problem  Codex does not start MCP servers from project plugins
         cause: demo-mcp from roadmap will not run in Codex
         help: run
               `ks add -g roadmap --agent codex --git https://example.org/skills?subdir=plugins/roadmap`
               to use it in Codex
[exit 0]
$ ks list
HOME=<scratch>
extra-1  untagged  git+https://example.org/skills?subdir=plugins/extra-1  claude: installed  codex: installed
extra-2  untagged  git+https://example.org/skills?subdir=plugins/extra-2  claude: installed  codex: installed
extra-3  untagged  git+https://example.org/skills?subdir=plugins/extra-3  claude: installed  codex: installed
extra-4  untagged  git+https://example.org/skills?subdir=plugins/extra-4  claude: installed  codex: installed
extra-5  untagged  git+https://example.org/skills?subdir=plugins/extra-5  claude: installed  codex: installed
extra-6  untagged  git+https://example.org/skills?subdir=plugins/extra-6  claude: installed  codex: installed
extra-7  untagged  git+https://example.org/skills?subdir=plugins/extra-7  claude: installed  codex: installed
extra-8  untagged  git+https://example.org/skills?subdir=plugins/extra-8  claude: installed  codex: installed
extra-9  untagged  git+https://example.org/skills?subdir=plugins/extra-9  claude: installed  codex: installed
helper   untagged  git+https://example.org/skills?subdir=plugins/helper   claude: installed  codex: installed
roadmap  untagged  git+https://example.org/skills?subdir=plugins/roadmap  claude: installed  codex: installed
[exit 0]
```

## Compare no-op sync on the same eleven plugins

Folder sync rereads and hashes every file in the selected plugin trees on each no-op sync. The cost grows with the number of files and the total bytes read. Git sync can reuse the locked commit and checksums.

```text
HOME=<scratch>
Folder median of 20 no-op runs: 11.3 ms wall, 7.6 ms CPU (user + sys)
Folder wall median is under 100 ms
Git median of 20 no-op runs: 6.9 ms wall, 3.9 ms CPU (user + sys)
Load averages: 10.00 14.12 12.90
```

## Release refuses a local dependency

```text
$ ks marketplace build
HOME=<scratch>
Wrote 0 files, 25 unchanged
[exit 0]
$ ks check
HOME=<scratch>
warning: dependency `external` uses the local marketplace `work` (`../other`) in `plugins/roadmap`
  help: use a Git source or remove the local dependency before release
warning: Powers for hook `hooks/hooks.json:session_start:0:0` are undeclared. It is treated as able to read and write anything. in `plugins/roadmap`
  help: add `[hooks."hooks/hooks.json:session_start:0:0"]` in `plugins/roadmap/ks.toml` with fs,
        net, env, and exec permissions
warning: Powers for MCP server `demo-mcp` are undeclared. It is treated as able to read and write anything. in `plugins/roadmap`
  help: add `[mcp.demo-mcp]` in `plugins/roadmap/ks.toml` with fs, net, env, and exec permissions
Checked 1 marketplace and 11 plugins in 9ms
  3 warnings
[exit 0]
HOME=<scratch>
HOME=<scratch>
$ ks release --plugin roadmap --no-push
HOME=<scratch>
error: release refused because it uses local dependencies
  cause: dependency `external` uses the local marketplace `work` (`../other`)
  help: use a Git source or remove the local dependency before release
[exit 1]
```

## Real-home audit

The before and after SHA-256 hashes cover Claude Code settings.json, settings.local.json, installed_plugins.json and known_marketplaces.json, Codex config.toml (excluding [projects.*] tables) and hooks.json, and .agents/plugins/marketplace.json. The guard also compares entry counts under .claude/plugins, .codex/plugins and .agents, pruning .in_use, synced and store. The file modification times below are informational.

```text
--- files under <home> newer than the stamp (informational) ---
pruned roots (relative to the home): Library,Documents,Downloads,Desktop,Movies,Music,Public,Applications,.docker,.cargo,.rustup,.npm,.gradle,.m2,.local/share/uv,.config/gitlab-watch,.config/claude-handoff,.codex/sessions,.codex/.tmp,.codex/logs_*,.codex/state_*,.codex/thread_history_*,.codex/models_cache.json,.codex/history.jsonl,.codex/tmp,.claude.json,.claude.json.lock,.codex/cloud-config-bundle-cache.json,.cache,.Trash,projects,Pictures,orca,.claude/projects,.claude/sessions,.claude/history.jsonl,.claude/file-history,.claude/backups,.claude/remote-settings.json,.claude/remote-settings.json.synced-at,.claude/remote-settings.json.signature.json,.claude/policy-limits*,.claude/shell-snapshots,.claude/todos,.claude/session-env,.claude/paste-cache,.claude/plans,.claude/tasks,.claude/downloads,.claude/cache,.claude/debug,.claude/logs,
(~/Library is pruned above except its Keychains folder, where an agent sign-in would write. The OS touches login.keychain-db all day, so a bare mtime there proves nothing; no sign-in command is ever run:)
--- end of list ---
--- agent config hashes and plugin directory counts in the real home ---
PASS: agent config hashes and plugin directory counts match
```
