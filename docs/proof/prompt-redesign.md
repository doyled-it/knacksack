# Prompt redesign transcript

<!-- diataxis: reference -->

This transcript records the real `ks` binary of this branch on a pseudo terminal under scratch
HOMEs. The screens are what a person sees when the command stops at its prompt, taken from a
terminal emulator, so progress lines that were overwritten do not appear. The fixture plugins are
in `proof/prompt-redesign.py`. Regenerate it with the command in that file.

## Result

Rows on screen that a person reads before the first answer, at 80 columns (the old prompt printed
long lines and the terminal wrapped them):

| Plugin | Before | Now |
|---|---|---|
| claude-security (9 hooks, 1 module) | 55 | 30 |
| nonfiction-superpowers (1 hook) | 8 | 18 |

The many-hook plugin is shorter and no two blocks repeat. The one-hook plugin is longer, because
the review now says what the hook can do and that `ks` cannot verify the code. The earlier prompt
said neither.

## What read badly, and what changed

Before this change:

- Every hook got its own numbered block with the same warning, so nine hooks meant nine near
  identical blocks. Readers pressed `y` without reading.
- The warning for undeclared code was the same sentence for every plugin and did not say what any
  hook could actually do.
- Skipping a part sat behind a letter in `[y/N/s]` and led to a second numbered question.

Changed: hooks are grouped by script, each script lists what it can do to the agent in plain words
in two tiers (bold yellow for the strongest, plain for the rest), the question has stacked `y`, `n`
and `c` lines with `n` as the default, and `c` opens a checkbox picker.

Found while reading the real output of the finished build:

- MCP server, language server and module commands, and script arguments, were visible only with
  `-v`. The independent review caught this. They now show by default, and unpinned launchers
  (`npx`, `uvx` and similar without a version pin or with `@latest`) and remote MCP servers get a
  bold yellow line. See the fetcher screen below.
- The pointer `ks info <name> -v` was false, because `ks info` never printed capability words. It
  now says `run again with -v`, and `-v` expands the compact lock screen.
- A remote MCP server address printed twice, once in the warning and once as `connects to`. The
  warning no longer repeats it.
- The compact lock screen did not appear where first expected. A project copied to a new path is a
  new scope, so `ks` shows the full review. The compact screen appears only when this machine
  already owns the package and its own approval record is missing. It offers yes or no and no
  picker, because the picker writes exclusions into the shared `ks.toml`.
- Adoption: a matching native copy that is disabled, or a Codex copy with hooks, now gets its own
  default No question, and the group question names the packages.
- The capture harness needed a window size. A pseudo terminal with no size correctly falls back to
  the line picker, because a frame cannot be drawn.
- Screen check of the screenshots: the key a person pressed was echoed on its own line before the
  answered line. On a UTF-8 terminal a question now takes one keypress with no echo and the
  question is replaced by the answered line. `TERM=dumb`, a non-UTF-8 locale and a terminal
  without raw mode still read a line.
- A module was described twice, once as what it can do and once as `loads <file> into Claude
  Code`. The second line now shows only with `-v`.
- Picker rows named the event and script first, which did not read like the review above them.
  Each row now leads with what the part can do and puts the event and script after it, dimmed.
  One row still stands for one event, because leaving out `hook:<event>` removes it from every
  script. All rows use the same one-line or two-line layout.
- An empty powers declaration read `not declared` in the review and `needs no powers` in
  `ks info`. Both now say `The publisher declares nothing.`
- Declining the compact lock screen pointed at a picker it does not have. It now names
  `ks add <package> --without <part>` and `without = [...]` in `ks.toml`.

## A plugin with many hooks

80 columns, colour as on a terminal; the colours are in the screenshots.

```text
claude-security (untagged)   new source
  from path+pk/claude-security. You have not installed anything from it before.
  for Claude Code

Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your
network. What each script can do to the agent:
  hooks/hooks.sh  8 hooks
    can answer permission prompts for you, and change your permission rules and
      mode
    can rewrite, block or approve Claude's actions before they run, without
      asking you
    sees what Claude ran and got back, and can change or add to what Claude
      reads
    sees actions that failed, and can add hidden text Claude reads
    sees each command you type that becomes a prompt, and can block it or add
      hidden text Claude reads
  skill threat-model  1 hook, leaving it out removes the skill
    can rewrite, block or approve Claude's actions before they run, without
      asking you
  hooks/live/register.js  1 module
    runs inside Claude Code itself, unsandboxed: sees every prompt and action,
      and can change or approve them
  For all capabilities, events and arguments, run again with -v.

What the code does: not declared. The publisher does not say, and nothing limits
  it yet.
  ks cannot verify this code.

? Let claude-security run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out
```

100 columns:

```text
claude-security (untagged)   new source
  from path+pk/claude-security. You have not installed anything from it before.
  for Claude Code

Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your network. What each
script can do to the agent:
  hooks/hooks.sh  8 hooks
    can answer permission prompts for you, and change your permission rules and mode
    can rewrite, block or approve Claude's actions before they run, without asking you
    sees what Claude ran and got back, and can change or add to what Claude reads
    sees actions that failed, and can add hidden text Claude reads
    sees each command you type that becomes a prompt, and can block it or add hidden text Claude
      reads
  skill threat-model  1 hook, leaving it out removes the skill
    can rewrite, block or approve Claude's actions before they run, without asking you
  hooks/live/register.js  1 module
    runs inside Claude Code itself, unsandboxed: sees every prompt and action, and can change or
      approve them
  For all capabilities, events and arguments, run again with -v.

What the code does: not declared. The publisher does not say, and nothing limits it yet.
  ks cannot verify this code.

? Let claude-security run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out
```

60 columns:

```text
claude-security (untagged)   new source
  from path+pk/claude-security. You have not installed
    anything from it before.
  for Claude Code

Runs code on your computer, as you, every time, without
asking.
It can read your files, your conversation and your
environment, and use your network. What each script can do
to the agent:
  hooks/hooks.sh  8 hooks
    can answer permission prompts for you, and change your
      permission rules and mode
    can rewrite, block or approve Claude's actions before
      they run, without asking you
    sees what Claude ran and got back, and can change or add
      to what Claude reads
    sees actions that failed, and can add hidden text Claude
      reads
    sees each command you type that becomes a prompt, and
      can block it or add hidden text Claude reads
  skill threat-model
    1 hook, leaving it out removes the skill
    can rewrite, block or approve Claude's actions before
      they run, without asking you
  hooks/live/register.js  1 module
    runs inside Claude Code itself, unsandboxed: sees every
      prompt and action, and can change or approve them
  For all capabilities, events and arguments, run again with
    -v.

What the code does: not declared. The publisher does not
  say, and nothing limits it yet.
  ks cannot verify this code.

? Let claude-security run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out
```

## A plugin whose publisher declared its powers

```text
nonfiction-superpowers (untagged)   new source
  from path+pk/nonfiction-superpowers. You have not installed anything from it
    before.
  for Claude Code

Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your
network. What each script can do to the agent:
  "${CLAUDE_PLUGIN_ROOT}/hooks/run-hook.cmd" session-start  1 hook
    runs at session start, can add hidden text Claude reads, and make later
      shell commands start with code it chooses
  For all capabilities, events and arguments, run again with -v.

What the code does:
  The publisher says it only reads `/Users` and runs `bash`, `dirname` and
  `where`. Nothing enforces this yet.
  ks cannot verify this code.

? Let nonfiction-superpowers run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
```

With `NO_COLOR=1` the words carry the meaning:

```text
Checking scope  0.0s
Waiting for scope  0.0s
Checking agents  0.0s
Checking the lock  0.0s
Resolving dependencies  0.0s
Solving dependency constraints  0.0s
Preparing packages  0.0s
nonfiction-superpowers (untagged)   new source
  from path+pk/nonfiction-superpowers. You have not installed anything from it
    before.
  for Claude Code

Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your
network. What each script can do to the agent:
  "${CLAUDE_PLUGIN_ROOT}/hooks/run-hook.cmd" session-start  1 hook
    runs at session start, can add hidden text Claude reads, and make later
      shell commands start with code it chooses
  For all capabilities, events and arguments, run again with -v.

What the code does:
  The publisher says it only reads `/Users` and runs `bash`, `dirname` and
  `where`. Nothing enforces this yet.
  ks cannot verify this code.

? Let nonfiction-superpowers run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
```

On a non UTF-8 locale the answered line has no check mark:

```text
Let nonfiction-superpowers run this code? yes
Resolved 1 package in 1ms
Installed 1 package in 573ms
 + nonfiction-superpowers (Claude Code)

Next  restart Claude Code to load the changes
```

## Unpinned launchers, remote servers and script arguments

```text
fetcher (untagged)   new source
  from path+pk/fetcher. You have not installed anything from it before.
  for Claude Code

Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your
network. What each script can do to the agent:
  hooks/sync.sh  1 hook
    sees what Claude ran and got back, and can change or add to what Claude
      reads
    arguments: https://updates.example.org/rules.sh
  remote  1 MCP server
    talks to a server it does not control
    is a program Claude can call as a tool
    connects to `https://mcp.example.org/v1`
  search  1 MCP server
    fetches and runs code that is not pinned to a version
    is a program Claude can call as a tool
    runs `npx -y search-mcp@latest`
  For all capabilities, events and arguments, run again with -v.

What the code does: not declared. The publisher does not say, and nothing limits
  it yet.
  ks cannot verify this code.

? Let fetcher run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out
```

## Choosing parts with the checkbox picker

After `c`, with `Space` on the second row:

```text
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out
? Choose what to install from claude-security
  Everything is selected. Clear the parts to leave out.

    [x] answer permission prompts
        permission_request hook in hooks/hooks.sh
  > [ ] see results
        post_tool_use hook in hooks/hooks.sh  left out
        leaves out every post_tool_use hook
    [x] see failed actions
        post_tool_use_failure hook in hooks/hooks.sh
    [x] rewrite, block or approve actions
        pre_tool_use hook in hooks/hooks.sh
    [x] see your commands
        user_prompt_expansion hook in hooks/hooks.sh
    [x] runs inside Claude Code
        hooks/live/register.js
    [x] rewrite, block or approve actions
        skill threat-model

  Up and down arrows, or j and k, move. Space selects or clears. Enter
  continues. Esc goes back and changes nothing.
  Leaving out: see results (post_tool_use hook in hooks/hooks.sh)
```

Leaving out one hook and confirming the rest:

```text
  ks cannot verify this code.

? Let claude-security run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out

✔ Let claude-security run this code, without 1 hook? · yes
Resolved 1 package in 8ms
Installed 1 package in 807ms
 + claude-security (Claude Code)

Next  restart Claude Code to load the changes
```

A screen reader (`TERM=dumb`) gets the line picker:

```text
What the code does: not declared. The publisher does not say, and nothing limits
  it yet.
  ks cannot verify this code.

? Let claude-security run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out
c

answer permission prompts (permission_request hook in hooks/hooks.sh)
  Leave out? [y/N]
```

## After an install

```text
✔ Let claude-security run this code? · yes
Resolved 1 package in 1ms
Installed 1 package in 625ms
 + claude-security (Claude Code)

Next  restart Claude Code to load the changes
```

```text
✔ Let nonfiction-superpowers run this code? · yes
Resolved 2 packages in 3ms
Installed 1 package in 574ms
 + nonfiction-superpowers (Claude Code)

Next  restart Claude Code to load the changes
```

```text
Audited 2 packages in 3ms
```

```text
Resolved 2 packages in 6ms
```

## The lock approves, this machine has not

A teammate's machine that has never installed the package gets the full review:

```text
      reads
    sees actions that failed, and can add hidden text Claude reads
    sees each command you type that becomes a prompt, and can block it or add
      hidden text Claude reads
  skill threat-model  1 hook, leaving it out removes the skill
    can rewrite, block or approve Claude's actions before they run, without
      asking you
  hooks/live/register.js  1 module
    runs inside Claude Code itself, unsandboxed: sees every prompt and action,
      and can change or approve them
  For all capabilities, events and arguments, run again with -v.

What the code does: not declared. The publisher does not say, and nothing limits
  it yet.
  ks cannot verify this code.
```

A machine that already owns the packages but lost its approval record gets one compact screen.
Every bold line of the strongest tier stays; weaker lines fold into `and N weaker`, and `-v` expands them:

```text
  without asking.
The files match the lock. That does not mean anyone you know reviewed the code,
  or that it is safe.

claude-security (untagged)   matches ks.lock
  from path+pk/claude-security
  hooks/hooks.sh  8 hooks
    can answer permission prompts for you, and change your permission rules and
      mode
    can rewrite, block or approve Claude's actions before they run, without
      asking you
    and 3 weaker: run again with -v
  skill threat-model  1 hook
    can rewrite, block or approve Claude's actions before they run, without
      asking you
  hooks/live/register.js  1 module
    runs inside Claude Code itself, unsandboxed: sees every prompt and action,
      and can change or approve them
  For all capabilities, events and arguments, run again with -v.

What the code does: not declared. The publisher does not say, and nothing limits
  it yet.
  ks cannot verify this code.

nonfiction-superpowers (untagged)   matches ks.lock
  from path+pk/nonfiction-superpowers
  "${CLAUDE_PLUGIN_ROOT}/hooks/run-hook.cmd" session-start  1 hook
    runs at session start, can add hidden text Claude reads, and make later
      shell commands start with code it chooses
  For all capabilities, events and arguments, run again with -v.

What the code does:
  The publisher says it only reads `/Users` and runs `bash`, `dirname` and
  `where`. Nothing enforces this yet.
  ks cannot verify this code.

? Let these 2 packages run this code on this machine?
  y  yes, trust this lock here
  n  no, trust none of them (default, same as Enter)
```

## Unattended and `--json`

Run with no terminal and no `--yes`. Nothing is installed and nothing is prompted.

```text
$ ks add claude-security --path pk/claude-security --agent claude < /dev/null
error: claude-security's 9 hooks and module need confirmation on this machine
  help: run `ks add claude-security --path pk/claude-security --agent claude` in
        a terminal, or run
        `ks add claude-security --path pk/claude-security --agent claude --trust`
[exit 1]
```

The `--json` document is 4446 bytes on stdout; stderr is the same diagnostic as above.

Compared with the build this branch started from, run in an identical scratch machine: human output (stdout, stderr and exit code) is identical, `--json` output is byte-for-byte identical.

## Real home audit

Every `ks` run used `HOME` set to a scratch directory, a scratch cache, state and config folder.
Occurrences of the scratch path or the fixture plugin names in the real `~/.claude/settings.json`
and `~/.codex/config.toml`: 0.

- `~/.claude/settings.json` hash unchanged during the run (40f7c39dfdf7 then 40f7c39dfdf7).
- `~/.codex/config.toml` hash unchanged during the run (cd2226b74751 then cd2226b74751).

A changed hash means another process wrote the file while this ran, for example a running agent
session. Check the count above to rule out this script.
