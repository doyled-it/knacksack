# Small commands transcript

<!-- diataxis: reference -->

Recorded output of the built `ks` binary for `ks init`, `ks cache clean` and `ks completions` on macOS. Windows and Linux are covered by CI only. Every command ran from one `env -i HOME=<scratch>` environment, so nothing could reach the real home, and the real home's agent config was hashed before and after each command that can start an agent. Paths below show `<scratch>` for the scratch HOME.

## What read badly, and what changed

This is the third recording. The first one, and an independent review of the code, turned up the items below. Each fixed item was recorded again.

- Fixed: a `cause:` line named two paths in one sentence (`` `a` governs `b` ``) and wrapped over three lines. Each cause now carries one path.
- Fixed: the state folder refusal put the reason Claude Code needs the folder in the middle of the sentence that named the path. It is now its own `cause:` line.
- Fixed: the first recording installed a plugin whose hook exited 127, because the shared fixture names the plugin folder the Codex way, which Claude Code does not expand. The session showed `SessionStart -> error`, so it proved nothing about hooks. The hook now uses Claude Code's variable and both sessions show `SessionStart -> success (exit 0)`.
- Fixed: the home folder comparison reported a difference that the transcript itself caused, by writing its listing inside the folder it was listing. The listings now live elsewhere.
- Fixed: the first race added four packages with `ks add` while a clean loop ran. All four failed, so nothing was left to converge. The project now lists the four packages and the rounds run `ks lock` and `ks sync`.
- Fixed (review): with `--json` and one entry that could not be removed, stdout held a success document and an error document. It now holds one error document that carries the same figures.
- Fixed (review): `ks cache clean` hung for as long as another process held the package store lock, because the sweep of staging folders waited for that lock without a limit. It now waits ten seconds, keeps the store, and says so in a warning.
- Fixed (review): on Windows the store keeps an `exec` folder of executable records, which the folder-shape check did not allow, so no package tree would ever have been removed there. The records are allowed, and each is removed with its tree.
- Fixed (review): the clean removed empty `trees`, shard and `tmp` folders that a publishing `ks` could be about to use, which made that publish fail. They stay.
- Fixed (review): a missing `publish.lock` was treated as nothing to guard. The lock file is now created and held.
- Fixed (review): a failed removal still counted as removed. With a failure and nothing freed, the output said `Nothing to remove from the cache` before the error. A cache folder that does not exist now says so by path.
- Fixed (review): the temporary file `ks init` linked into place had mode 0600, so the manifest was private to its owner. It now gets the mode a new file normally gets.
- Fixed (root review): `ks init -g` on an existing global manifest told the person to run `ks add <package>` and `ks lock`, which act on a project. It now says `ks add -g <package>` and `ks lock -g`.
- Not changed: the race above. While a clean runs, a `ks lock` that is reading a Git repository from the cache fails, and the error says `fix ks.toml at https://example.test/racea` although nothing is wrong with that file. Six rounds against a clean every 50 ms all failed. Running the same commands with the loop stopped converged at once. The cause is that `ks` holds a repository lock only while it fetches, not while it reads, so the clean cannot tell that a repository is in use. A cache-wide lock would fix it and means changes to the sync and lock code, which other work is changing. The page for the command says the failure can happen and that running the command again fixes it. The misleading error text is a separate fix in the resolver.
- Not changed: a long path in a `cause:` line sits alone on its line, because the output rules never split a path. It reads choppy next to the short `<scratch>` paths shown here.
- Not changed: Tab completion was driven through bash's completion function only. zsh was checked for registration of both names and for syntax, not by pressing Tab. Fish, PowerShell and Elvish are not installed on this machine, so those three scripts were generated and compared but not run in their shell.
- Limit: Linux and Windows are covered by CI only. The Windows executable record handling has a unit test that runs on every platform and no Windows run.

## Environment

```text
ks: knacksack 0.1.0
claude: 2.1.348 (Claude Code)
git: git version 2.54.0 (Apple Git-157)
machine: Darwin arm64
bash: GNU bash, version 3.2.57(1)-release (arm64-apple-darwin25)
zsh: zsh 5.9 (arm64-apple-darwin25.0)
scratch HOME: <scratch>
```

## 1. ks init

A project folder is a Git repository, so the search for a parent project stops there.

```text
$ ks init
Created ks.toml in <scratch>/work/proj
  next: run `ks add <package>` to install one
[exit 0]
[real-home audit: agent config identical]
$ cat ks.toml
# Packages this project installs. Add one with `ks add <name>`.
[dependencies]
$ ls -A
.git
ks.toml
```

A second run and a manifest that describes a package. Both are refused, and the files are unchanged.

```text
$ ks init
error: ks.toml already exists
  cause: ks init never changes an existing manifest, and
         `<scratch>/work/proj/ks.toml`
         is already there
  help: run `ks add <package>` to add to it, or `ks lock` to lock what it lists
[exit 1]
[real-home audit: agent config identical]
ks.toml is byte for byte the same
$ ks init
error: ks.toml already exists
  cause: ks init never changes an existing manifest, and
         `<scratch>/work/pkg/ks.toml`
         is already there
  help: this folder holds a package you author; run ks init in a project folder
        instead
[exit 1]
[real-home audit: agent config identical]
[package]
name = "sample"
version = "0.1.0"
```

A subfolder of a project, a dangling link, a leftover lock, the home folder and the global manifest.

```text
$ ks init
error: this folder is already inside a project
  cause: `<scratch>/work/proj/ks.toml`
         is the manifest of the project that holds this folder
  help: run `ks add <package>` to add to that project, or run `ks init` in a
        folder outside it
[exit 1]
[real-home audit: agent config identical]
$ ks init
error: ks.toml already exists
  cause: ks init never changes an existing manifest, and
         `<scratch>/work/linked/ks.toml`
         is already there
  help: run `ks add <package>` to add to it, or `ks lock` to lock what it lists
[exit 1]
[real-home audit: agent config identical]
ks.toml -> <scratch>/nowhere
$ ks init
error: ks.lock exists without ks.toml
  cause: a new empty manifest would not match
         `<scratch>/work/orphan/ks.lock`,
         which is left from a manifest that is gone
  help: restore ks.toml, or delete the lock to start again
[exit 1]
[real-home audit: agent config identical]
.git
ks.lock
$ ks init
error: cannot create a project manifest here
  help: run `ks init -g` for the global manifest
[exit 1]
[real-home audit: agent config identical]
$ ks init -g
Created ks.toml in <scratch>/config
  next: run `ks add -g <package>` to install one
[exit 0]
[real-home audit: agent config identical]
$ cat <scratch>/config/ks.toml
# Packages installed for your user account, in every project. Add one with `ks add -g <name>`.
[dependencies]
$ ks init -g
error: ks.toml already exists
  cause: ks init never changes an existing manifest, and
         `<scratch>/config/ks.toml`
         is already there
  help: run `ks add -g <package>` to add to it, or `ks lock -g` to lock what it
        lists
[exit 1]
[real-home audit: agent config identical]
```

JSON output, and quiet.

```text
$ ks init --json
{"status":"ok","path":"<scratch>/work/json/ks.toml","scope":"project","created":true}
[exit 0]
[real-home audit: agent config identical]
$ ks init -q
[exit 0]
[real-home audit: agent config identical]
```

## 2. ks cache clean

A project that installs `hooky` (a skill, a hook and an MCP server) for Claude Code. Claude Code starts a session and runs the hook before and after the clean.

```text
$ ks add hooky --git https://example.test/hooky.git --agent claude --trust
Installed 1 package in 3.33s
warning: restart Claude Code to load the changes
note: created <scratch>/work/app/ks.toml
note: hooky's hook: session_start (hooks/hooks.json) is new
note: hooky's MCP server: demo-mcp is new
[exit 0]
[real-home audit: agent config identical]
$ du -sk <scratch>/cache; ls <scratch>/cache
108	<scratch>/cache
git
store
--- Claude Code session before the clean
session result: terminal_reason=api_error
plugins: [('hooky@ks-p-70c888b1', '1.0.0')]
skills: ['hooky:hooky']
commands: ['hooky:hooky']
agents: []
mcp servers: [('plugin:hooky:demo-mcp', 'connected')]
mcp tools: ['mcp__plugin_hooky_demo-mcp__ping']
hook events: ['SessionStart -> success (exit 0)']
[real-home audit: agent config identical]
```

The dry run changes nothing. The clean frees the space and leaves lock files and the cache folder. A second clean finds nothing.

```text
$ ks cache clean --dry-run
Would free 3.8 KiB from the cache
[exit 0]
[real-home audit: agent config identical]
cache folder listing unchanged by --dry-run
$ ks cache clean -v
Freed 3.8 KiB from the cache in 168ms
  removed 1 package tree and 1 repository from <scratch>/cache
[exit 0]
[real-home audit: agent config identical]
$ find <scratch>/cache -type f | sort
<scratch>/cache/git/2ab4420d29014bd6/ks.lock
<scratch>/cache/store/v1/publish.lock
$ ks cache clean
Nothing to remove from the cache
[exit 0]
[real-home audit: agent config identical]
```

The installed plugin still loads in Claude Code, the hook runs, and a sync with nothing to change is a no-op. Doctor reports what it can and cannot check without the cache.

```text
--- Claude Code session after the clean
session result: terminal_reason=api_error
plugins: [('hooky@ks-p-70c888b1', '1.0.0')]
skills: ['hooky:hooky']
commands: ['hooky:hooky']
agents: []
mcp servers: [('plugin:hooky:demo-mcp', 'connected')]
mcp tools: ['mcp__plugin_hooky_demo-mcp__ping']
hook events: ['SessionStart -> success (exit 0)']
[real-home audit: agent config identical]
$ ks sync --locked
Audited 1 package in 17ms
[exit 0]
[real-home audit: agent config identical]
$ ks doctor
Machine-wide checks
note: agent versions: Claude Code 2.1.348 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
No problems found
[exit 0]
[real-home audit: agent config identical]
```

The next change fetches again. Adding `plain` needs the network (a local Git server here), and so does a repair.

```text
$ ks add plain --git https://example.test/plain.git --agent claude
Installed 1 package in 2.14s
warning: restart Claude Code to load the changes
[exit 0]
[real-home audit: agent config identical]
$ ks sync --locked
Audited 2 packages in 1ms
[exit 0]
[real-home audit: agent config identical]
```

A wrong KNACKSACK_CACHE_DIR. First the home folder, which here holds the agent state, the config folder and the state folder. The listing is taken before and after, and the two are compared.

```text
$ find <scratch> -maxdepth 3 | wc -l
140
$ ks cache clean
error: refusing to clean `<scratch>` as the cache folder
  cause: it is your home folder, which holds more than knacksack data
  help: set KNACKSACK_CACHE_DIR to a folder only knacksack uses, or unset it
[exit 1]
[real-home audit: agent config identical]
$ ks cache clean --dry-run --json
error: refusing to clean `<scratch>` as the cache folder
  cause: it is your home folder, which holds more than knacksack data
  help: set KNACKSACK_CACHE_DIR to a folder only knacksack uses, or unset it
{"status":"error","error":{"headline":"refusing to clean `<scratch>` as the cache folder","cause":["it is your home folder, which holds more than knacksack data"],"help":["set KNACKSACK_CACHE_DIR to a folder only knacksack uses, or unset it"],"code":1}}
[exit 1]
[real-home audit: agent config identical]
home folder listing identical before and after (140 entries)
```

The state folder itself, a folder inside it, and a symbolic link that points at it.

```text
$ find <scratch>/state | sort   (before)
<scratch>/state
<scratch>/state/agents
<scratch>/state/agents/claude
<scratch>/state/agents/claude/.settings-lock
<scratch>/state/agents/claude/.settings-lock/scope.lock
<scratch>/state/agents/claude/p-70c888b1
<scratch>/state/agents/claude/p-70c888b1/marketplace-1
<scratch>/state/agents/claude/p-70c888b1/marketplace-1/.claude-plugin
<scratch>/state/agents/claude/p-70c888b1/marketplace-1/.claude-plugin/marketplace.json
<scratch>/state/agents/claude/p-70c888b1/marketplace-1/plugins
<scratch>/state/agents/claude/p-70c888b1/marketplace-1/plugins/hooky
<scratch>/state/agents/claude/p-70c888b1/marketplace-1/plugins/hooky/.claude-plugin
<scratch>/state/agents/claude/p-70c888b1/marketplace-1/plugins/hooky/.claude-plugin/plugin.json
<scratch>/state/agents/claude/p-70c888b1/marketplace-1/plugins/hooky/.codex-plugin
<scratch>/state/agents/claude/p-70c888b1/marketplace-1/plugins/hooky/.codex-plugin/plugin.json
<scratch>/state/agents/claude/p-70c888b1/marketplace-1/plugins/hooky/.mcp.json
<scratch>/state/agents/claude/p-70c888b1/marketplace-1/plugins/hooky/bin
<scratch>/state/agents/claude/p-70c888b1/marketplace-1/plugins/hooky/bin/demo-hook.sh
<scratch>/state/agents/claude/p-70c888b1/marketplace-1/plugins/hooky/bin/mcp-server.py
<scratch>/state/agents/claude/p-70c888b1/marketplace-1/plugins/hooky/hooks
<scratch>/state/agents/claude/p-70c888b1/marketplace-1/plugins/hooky/hooks/hooks.json
<scratch>/state/agents/claude/p-70c888b1/marketplace-1/plugins/hooky/skills
<scratch>/state/agents/claude/p-70c888b1/marketplace-1/plugins/hooky/skills/hooky
<scratch>/state/agents/claude/p-70c888b1/marketplace-1/plugins/hooky/skills/hooky/SKILL.md
<scratch>/state/agents/claude/p-70c888b1/marketplace-2
<scratch>/state/agents/claude/p-70c888b1/marketplace-2/.claude-plugin
<scratch>/state/agents/claude/p-70c888b1/marketplace-2/.claude-plugin/marketplace.json
<scratch>/state/agents/claude/p-70c888b1/marketplace-2/plugins
<scratch>/state/agents/claude/p-70c888b1/marketplace-2/plugins/hooky
<scratch>/state/agents/claude/p-70c888b1/marketplace-2/plugins/hooky/.claude-plugin
<scratch>/state/agents/claude/p-70c888b1/marketplace-2/plugins/hooky/.claude-plugin/plugin.json
<scratch>/state/agents/claude/p-70c888b1/marketplace-2/plugins/hooky/.codex-plugin
<scratch>/state/agents/claude/p-70c888b1/marketplace-2/plugins/hooky/.codex-plugin/plugin.json
<scratch>/state/agents/claude/p-70c888b1/marketplace-2/plugins/hooky/.mcp.json
<scratch>/state/agents/claude/p-70c888b1/marketplace-2/plugins/hooky/bin
<scratch>/state/agents/claude/p-70c888b1/marketplace-2/plugins/hooky/bin/demo-hook.sh
<scratch>/state/agents/claude/p-70c888b1/marketplace-2/plugins/hooky/bin/mcp-server.py
<scratch>/state/agents/claude/p-70c888b1/marketplace-2/plugins/hooky/hooks
<scratch>/state/agents/claude/p-70c888b1/marketplace-2/plugins/hooky/hooks/hooks.json
<scratch>/state/agents/claude/p-70c888b1/marketplace-2/plugins/hooky/skills
<scratch>/state/agents/claude/p-70c888b1/marketplace-2/plugins/hooky/skills/hooky
<scratch>/state/agents/claude/p-70c888b1/marketplace-2/plugins/hooky/skills/hooky/SKILL.md
<scratch>/state/agents/claude/p-70c888b1/marketplace-2/plugins/plain
<scratch>/state/agents/claude/p-70c888b1/marketplace-2/plugins/plain/.claude-plugin
<scratch>/state/agents/claude/p-70c888b1/marketplace-2/plugins/plain/.claude-plugin/plugin.json
<scratch>/state/agents/claude/p-70c888b1/marketplace-2/plugins/plain/ks.toml
<scratch>/state/agents/claude/p-70c888b1/marketplace-2/plugins/plain/skills
<scratch>/state/agents/claude/p-70c888b1/marketplace-2/plugins/plain/skills/plain
<scratch>/state/agents/claude/p-70c888b1/marketplace-2/plugins/plain/skills/plain/SKILL.md
<scratch>/state/agents/claude/p-70c888b1/owner.json
<scratch>/state/agents/claude/p-70c888b1/scope.lock
<scratch>/state/commands
<scratch>/state/commands/p-70c888b1
<scratch>/state/commands/p-70c888b1/scope.lock
<scratch>/state/commands/p-70c888b1/synced.json
<scratch>/state/trust
<scratch>/state/trust/local-approvals.json
<scratch>/state/trust/scope.lock
$ ks cache clean
error: refusing to clean `<scratch>/state` as the cache folder
  cause: it is the state folder
         `<scratch>/state`
  cause: Claude Code loads plugins from the state folder
  help: set KNACKSACK_CACHE_DIR to a folder only knacksack uses, or unset it
[exit 1]
[real-home audit: agent config identical]
$ ks cache clean
error: refusing to clean `<scratch>/state/agents` as the cache folder
  cause: it is inside the state folder
         `<scratch>/state`
  cause: Claude Code loads plugins from the state folder
  help: set KNACKSACK_CACHE_DIR to a folder only knacksack uses, or unset it
[exit 1]
[real-home audit: agent config identical]
$ ks cache clean
error: refusing to clean `<scratch>/work/cache-link` as the cache folder
  cause: it is the state folder
         `<scratch>/state`
  cause: Claude Code loads plugins from the state folder
  help: set KNACKSACK_CACHE_DIR to a folder only knacksack uses, or unset it
[exit 1]
[real-home audit: agent config identical]
$ find <scratch>/state | sort   (after)
state folder listing identical before and after (58 entries)
```

A folder `ks` did not create. It holds a Git checkout and a note, and it is only ever touched where the shapes match.

```text
$ ks cache clean -v
Nothing to remove from the cache
note: left 2 entries in the cache folder that ks did not create
  cause: `git/project`
  cause: `notes.txt`
[exit 0]
[real-home audit: agent config identical]
folder identical before and after
```

Another ks at the same time. A project lists four Git packages. A background loop runs `ks cache clean` every 50 ms while `ks lock` and `ks sync` run against it, up to six rounds. A round can fail when the clean removes a repository that the lock is reading. The checks are that a later run converges and that the final state is whole.

```text
[dependencies]
racea = { git = "https://example.test/racea.git" }
raceb = { git = "https://example.test/raceb.git" }
racec = { git = "https://example.test/racec.git" }
raced = { git = "https://example.test/raced.git" }
--- round 1 (clean loop running)
$ ks lock
error: no version of your dependencies satisfies the requirements
  cause: your requirements need `racea`, but no matching version could be read
  cause: `1.0.0` exists but could not be read: ks.toml: `git cat-file` failed
         (exit status: 128); fatal: not a git repository: '.'; check the Git
         executable and cache, then retry the operation
  help: fix ks.toml at https://example.test/racea (commit 9db4106)
[exit 1]
[real-home audit: agent config identical]
$ ks sync --agent claude
error: no version of your dependencies satisfies the requirements
  cause: your requirements need `racea`, but no matching version could be read
  cause: `1.0.0` exists but could not be read: ks.toml: `git cat-file` failed
         (exit status: 128); fatal: not a git repository: '.'; check the Git
         executable and cache, then retry the operation
  help: fix ks.toml at https://example.test/racea (commit 9db4106)
[exit 1]
[real-home audit: agent config identical]
--- round 2 (clean loop running)
$ ks lock
error: no version of your dependencies satisfies the requirements
  cause: your requirements need `racea`, but no matching version could be read
  cause: `1.0.0` exists but could not be read: ks.toml: `git cat-file` failed
         (exit status: 128); fatal: not a git repository: '.'; check the Git
         executable and cache, then retry the operation
  help: fix ks.toml at https://example.test/racea (commit 9db4106)
[exit 1]
[real-home audit: agent config identical]
$ ks sync --agent claude
error: no version of your dependencies satisfies the requirements
  cause: your requirements need `racea`, but no matching version could be read
  cause: `1.0.0` exists but could not be read: ks.toml: `git ls-tree` failed
         (exit status: 128); fatal: not a git repository: '.'; check the Git
         executable and cache, then retry the operation
  help: fix ks.toml at https://example.test/racea (commit 9db4106)
[exit 1]
[real-home audit: agent config identical]
--- round 3 (clean loop running)
$ ks lock
error: no version of your dependencies satisfies the requirements
  cause: your requirements need `racea`, but no matching version could be read
  cause: `1.0.0` exists but could not be read: ks.toml: `git cat-file` failed
         (exit status: 128); fatal: not a git repository: '.'; check the Git
         executable and cache, then retry the operation
  help: fix ks.toml at https://example.test/racea (commit 9db4106)
[exit 1]
[real-home audit: agent config identical]
$ ks sync --agent claude
error: no version of your dependencies satisfies the requirements
  cause: your requirements need `racea`, but no matching version could be read
  cause: `1.0.0` exists but could not be read: ks.toml: `git ls-tree` failed
         (exit status: 128); fatal: not a git repository: '.'; check the Git
         executable and cache, then retry the operation
  help: fix ks.toml at https://example.test/racea (commit 9db4106)
[exit 1]
[real-home audit: agent config identical]
--- round 4 (clean loop running)
$ ks lock
error: no version of your dependencies satisfies the requirements
  cause: your requirements need `racea`, but no matching version could be read
  cause: `1.0.0` exists but could not be read: ks.toml: `git cat-file` failed
         (exit status: 128); fatal: not a git repository: '.'; check the Git
         executable and cache, then retry the operation
  help: fix ks.toml at https://example.test/racea (commit 9db4106)
[exit 1]
[real-home audit: agent config identical]
$ ks sync --agent claude
error: no version of your dependencies satisfies the requirements
  cause: your requirements need `racea`, but no matching version could be read
  cause: `1.0.0` exists but could not be read: ks.toml: `git cat-file` failed
         (exit status: 128); fatal: not a git repository: '.'; check the Git
         executable and cache, then retry the operation
  help: fix ks.toml at https://example.test/racea (commit 9db4106)
[exit 1]
[real-home audit: agent config identical]
--- round 5 (clean loop running)
$ ks lock
error: no version of your dependencies satisfies the requirements
  cause: your requirements need `racea`, but no matching version could be read
  cause: `1.0.0` exists but could not be read: ks.toml: `git ls-tree` failed
         (exit status: 128); fatal: not a git repository: '.'; check the Git
         executable and cache, then retry the operation
  help: fix ks.toml at https://example.test/racea (commit 9db4106)
[exit 1]
[real-home audit: agent config identical]
$ ks sync --agent claude
error: no version of your dependencies satisfies the requirements
  cause: your requirements need `racea`, but no matching version could be read
  cause: `1.0.0` exists but could not be read: ks.toml: `git ls-tree` failed
         (exit status: 128); fatal: not a git repository: '.'; check the Git
         executable and cache, then retry the operation
  help: fix ks.toml at https://example.test/racea (commit 9db4106)
[exit 1]
[real-home audit: agent config identical]
--- round 6 (clean loop running)
$ ks lock
error: no version of your dependencies satisfies the requirements
  cause: your requirements need `racea`, but no matching version could be read
  cause: `1.0.0` exists but could not be read: ks.toml: `git ls-tree` failed
         (exit status: 128); fatal: not a git repository: '.'; check the Git
         executable and cache, then retry the operation
  help: fix ks.toml at https://example.test/racea (commit 9db4106)
[exit 1]
[real-home audit: agent config identical]
$ ks sync --agent claude
error: no version of your dependencies satisfies the requirements
  cause: your requirements need `racea`, but no matching version could be read
  cause: `1.0.0` exists but could not be read: ks.toml: `git cat-file` failed
         (exit status: 128); fatal: not a git repository: '.'; check the Git
         executable and cache, then retry the operation
  help: fix ks.toml at https://example.test/racea (commit 9db4106)
[exit 1]
[real-home audit: agent config identical]
--- clean loop stopped
clean runs while the rounds ran: 675, exit codes:  675 exit 0;
--- converge: the same commands with no clean running
$ ks lock
Locked 4 packages in 3.88s
[exit 0]
[real-home audit: agent config identical]
$ ks sync --agent claude
Installed 4 packages in 599ms
warning: restart Claude Code to load the changes
[exit 0]
[real-home audit: agent config identical]
$ ks lock --locked
Resolved 4 packages in 0ms
[exit 0]
[real-home audit: agent config identical]
$ ks sync --locked --agent claude
Audited 4 packages in 1ms
[exit 0]
[real-home audit: agent config identical]
$ ks list
racea  1.0.0  git+https://example.test/racea  claude: installed  codex: missing
raceb  1.0.0  git+https://example.test/raceb  claude: installed  codex: missing
racec  1.0.0  git+https://example.test/racec  claude: installed  codex: missing
raced  1.0.0  git+https://example.test/raced  claude: installed  codex: missing
[exit 0]
[real-home audit: agent config identical]
$ ks doctor
Machine-wide checks
note: agent versions: Claude Code 2.1.348 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
No problems found
[exit 0]
[real-home audit: agent config identical]
```

## 3. ks completions

```text
$ ks completions bash   [exit 0, 2770 lines, stderr 0 bytes]
  knacksack completions bash prints the same text
$ ks completions elvish   [exit 0, 1306 lines, stderr 0 bytes]
  knacksack completions elvish prints the same text
$ ks completions fish   [exit 0, 870 lines, stderr 0 bytes]
  knacksack completions fish prints the same text
$ ks completions powershell   [exit 0, 1452 lines, stderr 0 bytes]
  knacksack completions powershell prints the same text
$ ks completions zsh   [exit 0, 2569 lines, stderr 0 bytes]
  knacksack completions zsh prints the same text
$ ks completions zsh | head -3
#compdef ks knacksack

autoload -U is-at-least
[exit 0]
$ ks completions bash | head -1 ; echo "${PIPESTATUS[0]}"   (closed pipe)
_ks() {
ks exit: 0
$ ks completions
error: the following required arguments were not provided:
  <SHELL>

Usage: ks completions <SHELL>

For more information, try '--help'.
[exit 2]
$ ks completions tcsh
error: invalid value 'tcsh' for '<SHELL>'
  [possible values: bash, elvish, fish, powershell, zsh]

  tip: a similar value exists: 'zsh'

For more information, try '--help'.
[exit 2]
$ ks completions bash --json | cmp - completions.bash
same text as without --json
```

The install line for bash, in the macOS system bash 3.2. `source <(...)` does not work there and `eval` does. Then Tab completion is exercised through bash's own completion function.

```text
$ /bin/bash -c 'source <(ks completions bash); complete -p ks'
/bin/bash: line 0: complete: ks: no completion specification
$ /bin/bash -c 'eval "$(ks completions bash)"; complete -p ks knacksack'
complete -o bashdefault -o default -F _ks ks
complete -o bashdefault -o default -F _knacksack knacksack
$ ask the completion function what it would offer (arguments are command, current word, previous word)
ks ca [Tab] -> cache
knacksack cache cl [Tab] -> clean
ks cache clean --d [Tab] -> --dry-run
ks completions  [Tab] -> -g -q -v -h -V --global --quiet --verbose --json --locked --color --help --version bash elvish fish powershell zsh
ks init - [Tab] -> -g -q -v -h -V --global --quiet --verbose --json --locked --color --help --version
ks __s [Tab] -> 
```

The install line for zsh, after compinit, in a scratch HOME.

```text
$ zsh -f -c 'autoload -Uz compinit && compinit -d $HOME/.zcompdump; eval "$(ks completions zsh)"; print $_comps[ks] $_comps[knacksack]'
_ks _knacksack
$ zsh -n completions.zsh   (syntax check of the saved script)
syntax ok
$ bash -n completions.bash   (syntax check of the saved script)
syntax ok
fish: not installed on this machine, not run
pwsh: not installed on this machine, not run
elvish: not installed on this machine, not run
```

[real-home audit after the whole run]
agent config in the real home: identical before and after
files newer than the pre-run stamp in the places ks would write in the real home (expect none):
none
