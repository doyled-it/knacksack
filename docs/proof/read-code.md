# Reading the code, transcript and gate results

<!-- diataxis: reference -->

This records what the code reader lists in the trust review, how well it did on real plugins, and
the real `ks` screens. The screens come from `proof/read-code-review.py`, which runs the binary of
this branch on a pseudo terminal under scratch HOMEs; the real agents are read only for their
versions. Regenerate them with `uv run --no-project --with pyte python proof/read-code-review.py
target/debug/ks`.

## Result

The review lists what ks found in the code, with the file and line of each item, and says how many
places ks could not follow. It never says that something is absent. Numbers below are against
hand labels made by two independent labellers per part.

Gate sample (30 plugins, 53 parts, 40 of them run local code; fixed by a written rule before any
plugin was fetched; read by the reader once, at head 0674a8f, reader version 10):

| Measure | Result |
| --- | --- |
| Parts that print "found none" while the hand labels say the part does something | 0 of 53 |
| Hand-yes pairs listed, parts that run local code | 49 of 70 (70 percent) |
| Of those, by topic: contacts, programs, writes, variables, sensitive places | 15/19, 26/26, 2/9, 6/14, 0/2 |
| Listed pairs the hand labels also mark yes | 49 of 58 (84 percent) |
| Items in the 9 other pairs that are true when read at the definition line | 9 of 9 |

All 21 pairs ks did not list sit in parts that also print a could-not-follow line. Two plugins
account for most of them: one loads a Python helper by a computed path, one builds its commands at
run time. The 9 pairs the labellers marked no are programs: eight are a hook's own launcher
(`python3`, `python`, `py` in a fallback chain, `uv run`, a language server command) and one is
`cat`. The labelling rule left a part's own launcher out of "programs"; the review lists it
because it is what the hook starts.

Measurement corpus (40 parts, tuned on) at the same head: 75 of 118 hand-yes pairs listed overall
and 52 of 83 on the 27 parts ks reads in full, with 52 of 55 listed pairs matching. Sensitive
places are weak: 1 of 9 on the readable corpus parts (0 of 9 before the sensitive-places work), 2
of 11 over all 40. The 20-part hold-out was read once in an earlier form and is no longer unseen.

## Independent correctness review

A reviewer who did not write the reader read every listed item of 22 real parts against the source
(1,058 items in the third pass) and wrote 748 new inputs of their own with the expected lists
fixed before running. Three passes:

| Pass | Items judged wrong or misleading | Important classes left |
| --- | --- | --- |
| 1 (before fixes) | about 190 of 626 | 6 |
| 2 | about 250 of 1,188 | 3 |
| 3 | a handful, all minor | none |

Known minor items left: a variable read at the top of a script before its fallback assignment (two
items in the sample), include guards written as an `if`, a cloud SDK host name, `uv run` of a local
script (not followed: shown as one place ks could not follow, and its writes are not listed).

## What read badly, and what changed

- The same block printed once per hook, five identical copies for one script, because parts whose
  launch evidence differed were not grouped. Parts now share one block when the text they print is
  equal.
- "ks could not follow 1 places" now reads "1 place".
- Read badly and not changed: the `nonfiction-superpowers` hook runs `python3 hooks/ready.py` and
  the review says "ks found none of these in the code it read." A direct interpreter launch is
  kept as launch evidence and is not listed under "starts", while `python3` inside a fallback
  chain (`sh -c 'python3 x || python x'`) and `uv` are listed. A person can read the first as
  odd. The line above it, "ks cannot verify this code.", stays on every screen. The maintainer decides
  whether launchers are listed everywhere or nowhere.
- Wrong items found by review and fixed before this transcript: names of shell functions listed as
  programs (75 items in one plugin), variables the script sets itself listed as environment reads
  (about 700 shell items), a host shown as "given at run time" when the code spells it, a local
  file operand of `scp` shown as a host, wrong `git clone` and `wget` write paths, and a hook
  launched as `deno run` that produced no finding at all.

The `launchers` screens below show a hook's own launcher in the "starts" line.


## claude-security

### plain, 60 columns

```text
Source
claude-security (untagged)   new source
  from path+pk/claude-security. You have not installed
    anything from it before.
  for Claude Code

What it can do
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

What the code does
Not declared. The publisher does not say, and nothing limits
it yet.
`hooks/hooks.sh`, `skill threat-model`
ks cannot verify this code.
  contacts: `security.example.org` hooks/hooks.sh:2
  starts: `curl` hooks/hooks.sh:2, `git` hooks/hooks.sh:3
  writes or deletes: `${CLAUDE_PLUGIN_DATA}/review.log`
    hooks/hooks.sh:4
  reads variables: `CLAUDE_PLUGIN_DATA` hooks/hooks.sh:4,
    `CLAUDE_PROJECT_DIR` hooks/hooks.sh:4
ks could not follow 1 place: 1 access computed at run time
`hooks/live/register.js`
ks cannot verify this code.
ks found none of these in the code it read.

? Let claude-security run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out
```

### boxed, 60 columns

```text
╭─ Source ─────────────────────────────────────────────────╮
│ claude-security (untagged)   new source                  │
│   from path+pk/claude-security. You have not installed   │
│     anything from it before.                             │
│   for Claude Code                                        │
╰──────────────────────────────────────────────────────────╯
╭─ What it can do ─────────────────────────────────────────╮
│ Runs code on your computer, as you, every time, without  │
│ asking.                                                  │
│ It can read your files, your conversation and your       │
│ environment, and use your network. What each script can  │
│ do to the agent:                                         │
│   hooks/hooks.sh  8 hooks                                │
│     can answer permission prompts for you, and change    │
│       your permission rules and mode                     │
│     can rewrite, block or approve Claude's actions       │
│       before they run, without asking you                │
│     sees what Claude ran and got back, and can change or │
│       add to what Claude reads                           │
│     sees actions that failed, and can add hidden text    │
│       Claude reads                                       │
│     sees each command you type that becomes a prompt,    │
│       and can block it or add hidden text Claude reads   │
│   skill threat-model                                     │
│     1 hook, leaving it out removes the skill             │
╭─ Decision ───────────────────────────── ↓ 28 more lines ─╮
│ ? Let claude-security run this code?                     │
│   y  yes, install everything                             │
│   n  no, install nothing (default, same as Enter)        │
│   c  choose parts to leave out                           │
╰──────────────────────────────────────────────────────────╯
 ↑↓ scroll   y yes   n no   c choose             1-25 of 53
```

### boxed, 60 columns, after End

```text
│     runs inside Claude Code itself, unsandboxed: sees    │
│       every prompt and action, and can change or approve │
│       them                                               │
│   For all capabilities, events and arguments, run again  │
│     with -v.                                             │
╰──────────────────────────────────────────────────────────╯
╭─ What the code does ─────────────────────────────────────╮
│ Not declared. The publisher does not say, and nothing    │
│ limits it yet.                                           │
│ `hooks/hooks.sh`, `skill threat-model`                   │
│ ks cannot verify this code.                              │
│   contacts: `security.example.org` hooks/hooks.sh:2      │
│   starts: `curl` hooks/hooks.sh:2, `git`                 │
│     hooks/hooks.sh:3                                     │
│   writes or deletes: `${CLAUDE_PLUGIN_DATA}/review.log`  │
│     hooks/hooks.sh:4                                     │
│   reads variables: `CLAUDE_PLUGIN_DATA`                  │
│     hooks/hooks.sh:4, `CLAUDE_PROJECT_DIR`               │
│     hooks/hooks.sh:4                                     │
│ ks could not follow 1 place: 1 access computed at run    │
│   time                                                   │
│ `hooks/live/register.js`                                 │
│ ks cannot verify this code.                              │
│ ks found none of these in the code it read.              │
╰──────────────────────────────────────────────────────────╯
╭─ Decision ────────────────────────────────── ↑ 28 above ─╮
│ ? Let claude-security run this code?                     │
│   y  yes, install everything                             │
│   n  no, install nothing (default, same as Enter)        │
│   c  choose parts to leave out                           │
╰──────────────────────────────────────────────────────────╯
 ↑↓ scroll   y yes   n no   c choose            29-53 of 53
```

### plain, 100 columns

```text
Source
claude-security (untagged)   new source
  from path+pk/claude-security. You have not installed anything from it before.
  for Claude Code

What it can do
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

What the code does
Not declared. The publisher does not say, and nothing limits it yet.
`hooks/hooks.sh`, `skill threat-model`
ks cannot verify this code.
  contacts: `security.example.org` hooks/hooks.sh:2
  starts: `curl` hooks/hooks.sh:2, `git` hooks/hooks.sh:3
  writes or deletes: `${CLAUDE_PLUGIN_DATA}/review.log` hooks/hooks.sh:4
  reads variables: `CLAUDE_PLUGIN_DATA` hooks/hooks.sh:4, `CLAUDE_PROJECT_DIR` hooks/hooks.sh:4
ks could not follow 1 place: 1 access computed at run time
`hooks/live/register.js`
ks cannot verify this code.
ks found none of these in the code it read.

? Let claude-security run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out
```

### boxed, 100 columns

```text
╭─ Source ─────────────────────────────────────────────────────────────────────────────────────────╮
│ claude-security (untagged)   new source                                                          │
│   from path+pk/claude-security. You have not installed anything from it before.                  │
│   for Claude Code                                                                                │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ What it can do ─────────────────────────────────────────────────────────────────────────────────╮
│ Runs code on your computer, as you, every time, without asking.                                  │
│ It can read your files, your conversation and your environment, and use your network. What each  │
│ script can do to the agent:                                                                      │
│   hooks/hooks.sh  8 hooks                                                                        │
│     can answer permission prompts for you, and change your permission rules and mode             │
│     can rewrite, block or approve Claude's actions before they run, without asking you           │
│     sees what Claude ran and got back, and can change or add to what Claude reads                │
│     sees actions that failed, and can add hidden text Claude reads                               │
│     sees each command you type that becomes a prompt, and can block it or add hidden text Claude │
│       reads                                                                                      │
│   skill threat-model  1 hook, leaving it out removes the skill                                   │
│     can rewrite, block or approve Claude's actions before they run, without asking you           │
│   hooks/live/register.js  1 module                                                               │
│     runs inside Claude Code itself, unsandboxed: sees every prompt and action, and can change or │
│       approve them                                                                               │
│   For all capabilities, events and arguments, run again with -v.                                 │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ What the code does ─────────────────────────────────────────────────────────────────────────────╮
│ Not declared. The publisher does not say, and nothing limits it yet.                             │
╭─ Decision ───────────────────────────────────────────────────────────────────── ↓ 11 more lines ─╮
│ ? Let claude-security run this code?                                                             │
│   y  yes, install everything                                                                     │
│   n  no, install nothing (default, same as Enter)                                                │
│   c  choose parts to leave out                                                                   │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
 ↑↓ j k scroll   PgUp PgDn page   y yes   n no   c choose parts   Ctrl-C cancel          1-25 of 36
```

### boxed, 100 columns, after End

```text
│     can rewrite, block or approve Claude's actions before they run, without asking you           │
│     sees what Claude ran and got back, and can change or add to what Claude reads                │
│     sees actions that failed, and can add hidden text Claude reads                               │
│     sees each command you type that becomes a prompt, and can block it or add hidden text Claude │
│       reads                                                                                      │
│   skill threat-model  1 hook, leaving it out removes the skill                                   │
│     can rewrite, block or approve Claude's actions before they run, without asking you           │
│   hooks/live/register.js  1 module                                                               │
│     runs inside Claude Code itself, unsandboxed: sees every prompt and action, and can change or │
│       approve them                                                                               │
│   For all capabilities, events and arguments, run again with -v.                                 │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ What the code does ─────────────────────────────────────────────────────────────────────────────╮
│ Not declared. The publisher does not say, and nothing limits it yet.                             │
│ `hooks/hooks.sh`, `skill threat-model`                                                           │
│ ks cannot verify this code.                                                                      │
│   contacts: `security.example.org` hooks/hooks.sh:2                                              │
│   starts: `curl` hooks/hooks.sh:2, `git` hooks/hooks.sh:3                                        │
│   writes or deletes: `${CLAUDE_PLUGIN_DATA}/review.log` hooks/hooks.sh:4                         │
│   reads variables: `CLAUDE_PLUGIN_DATA` hooks/hooks.sh:4, `CLAUDE_PROJECT_DIR` hooks/hooks.sh:4  │
│ ks could not follow 1 place: 1 access computed at run time                                       │
│ `hooks/live/register.js`                                                                         │
│ ks cannot verify this code.                                                                      │
│ ks found none of these in the code it read.                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ Decision ────────────────────────────────────────────────────────────────────────── ↑ 11 above ─╮
│ ? Let claude-security run this code?                                                             │
│   y  yes, install everything                                                                     │
│   n  no, install nothing (default, same as Enter)                                                │
│   c  choose parts to leave out                                                                   │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
 ↑↓ j k scroll   PgUp PgDn page   y yes   n no   c choose parts   Ctrl-C cancel         12-36 of 36
```

## nonfiction-superpowers

### plain, 60 columns

```text
Source
nonfiction-superpowers (untagged)   new source
  from path+pk/nonfiction-superpowers. You have not
    installed anything from it before.
  for Claude Code

What it can do
Runs code on your computer, as you, every time, without
asking.
It can read your files, your conversation and your
environment, and use your network. What each script can do
to the agent:
  python3 "${CLAUDE_PLUGIN_ROOT}/hooks/ready.py"  1 hook
    runs at session start, can add hidden text Claude reads,
      and make later shell commands start with code it
      chooses
  For all capabilities, events and arguments, run again with
    -v.

What the code does
The publisher says it only reads `/Users` and runs `bash`,
`dirname` and `where`. Nothing enforces this yet.
ks cannot verify this code.
ks found none of these in the code it read.

? Let nonfiction-superpowers run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
```

### boxed, 60 columns

```text
╭─ Source ─────────────────────────────────────────────────╮
│ nonfiction-superpowers (untagged)   new source           │
│   from path+pk/nonfiction-superpowers. You have not      │
│     installed anything from it before.                   │
│   for Claude Code                                        │
╰──────────────────────────────────────────────────────────╯
╭─ What it can do ─────────────────────────────────────────╮
│ Runs code on your computer, as you, every time, without  │
│ asking.                                                  │
│ It can read your files, your conversation and your       │
│ environment, and use your network. What each script can  │
│ do to the agent:                                         │
│   python3 "${CLAUDE_PLUGIN_ROOT}/hooks/ready.py"  1 hook │
│     runs at session start, can add hidden text Claude    │
│       reads, and make later shell commands start with    │
│       code it chooses                                    │
│   For all capabilities, events and arguments, run again  │
│     with -v.                                             │
╰──────────────────────────────────────────────────────────╯
╭─ What the code does ─────────────────────────────────────╮
│ The publisher says it only reads `/Users` and runs       │
│ `bash`, `dirname` and `where`. Nothing enforces this     │
│ yet.                                                     │
│ ks cannot verify this code.                              │
│ ks found none of these in the code it read.              │
╰──────────────────────────────────────────────────────────╯
╭─ Decision ───────────────────────────────────────────────╮
│ ? Let nonfiction-superpowers run this code?              │
│   y  yes, install everything                             │
│   n  no, install nothing (default, same as Enter)        │
╰──────────────────────────────────────────────────────────╯
 ↑↓ scroll   PgUp/PgDn page   y n   Ctrl-C cancel
```

### plain, 100 columns

```text
Source
nonfiction-superpowers (untagged)   new source
  from path+pk/nonfiction-superpowers. You have not installed anything from it before.
  for Claude Code

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your network. What each
script can do to the agent:
  python3 "${CLAUDE_PLUGIN_ROOT}/hooks/ready.py"  1 hook
    runs at session start, can add hidden text Claude reads, and make later shell commands start
      with code it chooses
  For all capabilities, events and arguments, run again with -v.

What the code does
The publisher says it only reads `/Users` and runs `bash`, `dirname` and `where`. Nothing enforces
this yet.
ks cannot verify this code.
ks found none of these in the code it read.

? Let nonfiction-superpowers run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
```

### boxed, 100 columns

```text
╭─ Source ─────────────────────────────────────────────────────────────────────────────────────────╮
│ nonfiction-superpowers (untagged)   new source                                                   │
│   from path+pk/nonfiction-superpowers. You have not installed anything from it before.           │
│   for Claude Code                                                                                │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ What it can do ─────────────────────────────────────────────────────────────────────────────────╮
│ Runs code on your computer, as you, every time, without asking.                                  │
│ It can read your files, your conversation and your environment, and use your network. What each  │
│ script can do to the agent:                                                                      │
│   python3 "${CLAUDE_PLUGIN_ROOT}/hooks/ready.py"  1 hook                                         │
│     runs at session start, can add hidden text Claude reads, and make later shell commands start │
│       with code it chooses                                                                       │
│   For all capabilities, events and arguments, run again with -v.                                 │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ What the code does ─────────────────────────────────────────────────────────────────────────────╮
│ The publisher says it only reads `/Users` and runs `bash`, `dirname` and `where`. Nothing        │
│ enforces this yet.                                                                               │
│ ks cannot verify this code.                                                                      │
│ ks found none of these in the code it read.                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯






╭─ Decision ───────────────────────────────────────────────────────────────────────────────────────╮
│ ? Let nonfiction-superpowers run this code?                                                      │
│   y  yes, install everything                                                                     │
│   n  no, install nothing (default, same as Enter)                                                │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
 ↑↓ j k scroll   PgUp PgDn page   y yes   n no   Ctrl-C cancel
```

## fetcher

### plain, 60 columns

```text
Source
fetcher (untagged)   new source
  from path+pk/fetcher. You have not installed anything from
    it before.
  for Claude Code

What it can do
Runs code on your computer, as you, every time, without
asking.
It can read your files, your conversation and your
environment, and use your network. What each script can do
to the agent:
  node "${CLAUDE_PLUGIN_ROOT}/hooks/refresh.js"  1 hook
    sees what Claude ran and got back, and can change or add
      to what Claude reads
  remote  1 MCP server
    talks to a server it does not control
    is a program Claude can call as a tool
    connects to `https://mcp.example.org/v1`
  search  1 MCP server
    fetches and runs code that is not pinned to a version
    is a program Claude can call as a tool
    runs `npx -y search-mcp@latest`
  For all capabilities, events and arguments, run again with
    -v.

What the code does
Not declared. The publisher does not say, and nothing limits
it yet.
`node "${CLAUDE_PLUGIN_ROOT}/hooks/refresh.js"`
ks cannot verify this code.
  contacts: `updates.example.org` hooks/refresh.js:3
  reads variables: `FIXTURE_API_KEY` hooks/refresh.js:2
`remote`
ks cannot verify this code.
  contacts: `mcp.example.org` .mcp.json:1
`search`
ks cannot verify this code.
  contacts: (host given at run time) .mcp.json:1
  starts: `npx` .mcp.json:1
It runs a downloaded package (`search-mcp@latest`) and ks
  cannot see its code.

? Let fetcher run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out
```

### boxed, 60 columns

```text
╭─ Source ─────────────────────────────────────────────────╮
│ fetcher (untagged)   new source                          │
│   from path+pk/fetcher. You have not installed anything  │
│     from it before.                                      │
│   for Claude Code                                        │
╰──────────────────────────────────────────────────────────╯
╭─ What it can do ─────────────────────────────────────────╮
│ Runs code on your computer, as you, every time, without  │
│ asking.                                                  │
│ It can read your files, your conversation and your       │
│ environment, and use your network. What each script can  │
│ do to the agent:                                         │
│   node "${CLAUDE_PLUGIN_ROOT}/hooks/refresh.js"  1 hook  │
│     sees what Claude ran and got back, and can change or │
│       add to what Claude reads                           │
│   remote  1 MCP server                                   │
│     talks to a server it does not control                │
│     is a program Claude can call as a tool               │
│     connects to `https://mcp.example.org/v1`             │
│   search  1 MCP server                                   │
│     fetches and runs code that is not pinned to a        │
│       version                                            │
│     is a program Claude can call as a tool               │
│     runs `npx -y search-mcp@latest`                      │
│   For all capabilities, events and arguments, run again  │
╭─ Decision ───────────────────────────── ↓ 19 more lines ─╮
│ ? Let fetcher run this code?                             │
│   y  yes, install everything                             │
│   n  no, install nothing (default, same as Enter)        │
│   c  choose parts to leave out                           │
╰──────────────────────────────────────────────────────────╯
 ↑↓ scroll   y yes   n no   c choose             1-25 of 44
```

### boxed, 60 columns, after End

```text
│   search  1 MCP server                                   │
│     fetches and runs code that is not pinned to a        │
│       version                                            │
│     is a program Claude can call as a tool               │
│     runs `npx -y search-mcp@latest`                      │
│   For all capabilities, events and arguments, run again  │
│     with -v.                                             │
╰──────────────────────────────────────────────────────────╯
╭─ What the code does ─────────────────────────────────────╮
│ Not declared. The publisher does not say, and nothing    │
│ limits it yet.                                           │
│ `node "${CLAUDE_PLUGIN_ROOT}/hooks/refresh.js"`          │
│ ks cannot verify this code.                              │
│   contacts: `updates.example.org` hooks/refresh.js:3     │
│   reads variables: `FIXTURE_API_KEY` hooks/refresh.js:2  │
│ `remote`                                                 │
│ ks cannot verify this code.                              │
│   contacts: `mcp.example.org` .mcp.json:1                │
│ `search`                                                 │
│ ks cannot verify this code.                              │
│   contacts: (host given at run time) .mcp.json:1         │
│   starts: `npx` .mcp.json:1                              │
│ It runs a downloaded package (`search-mcp@latest`) and   │
│   ks cannot see its code.                                │
╰──────────────────────────────────────────────────────────╯
╭─ Decision ────────────────────────────────── ↑ 19 above ─╮
│ ? Let fetcher run this code?                             │
│   y  yes, install everything                             │
│   n  no, install nothing (default, same as Enter)        │
│   c  choose parts to leave out                           │
╰──────────────────────────────────────────────────────────╯
 ↑↓ scroll   y yes   n no   c choose            20-44 of 44
```

### plain, 100 columns

```text
Source
fetcher (untagged)   new source
  from path+pk/fetcher. You have not installed anything from it before.
  for Claude Code

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your network. What each
script can do to the agent:
  node "${CLAUDE_PLUGIN_ROOT}/hooks/refresh.js"  1 hook
    sees what Claude ran and got back, and can change or add to what Claude reads
  remote  1 MCP server
    talks to a server it does not control
    is a program Claude can call as a tool
    connects to `https://mcp.example.org/v1`
  search  1 MCP server
    fetches and runs code that is not pinned to a version
    is a program Claude can call as a tool
    runs `npx -y search-mcp@latest`
  For all capabilities, events and arguments, run again with -v.

What the code does
Not declared. The publisher does not say, and nothing limits it yet.
`node "${CLAUDE_PLUGIN_ROOT}/hooks/refresh.js"`
ks cannot verify this code.
  contacts: `updates.example.org` hooks/refresh.js:3
  reads variables: `FIXTURE_API_KEY` hooks/refresh.js:2
`remote`
ks cannot verify this code.
  contacts: `mcp.example.org` .mcp.json:1
`search`
ks cannot verify this code.
  contacts: (host given at run time) .mcp.json:1
  starts: `npx` .mcp.json:1
It runs a downloaded package (`search-mcp@latest`) and ks cannot see its code.

? Let fetcher run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out
```

### boxed, 100 columns

```text
╭─ Source ─────────────────────────────────────────────────────────────────────────────────────────╮
│ fetcher (untagged)   new source                                                                  │
│   from path+pk/fetcher. You have not installed anything from it before.                          │
│   for Claude Code                                                                                │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ What it can do ─────────────────────────────────────────────────────────────────────────────────╮
│ Runs code on your computer, as you, every time, without asking.                                  │
│ It can read your files, your conversation and your environment, and use your network. What each  │
│ script can do to the agent:                                                                      │
│   node "${CLAUDE_PLUGIN_ROOT}/hooks/refresh.js"  1 hook                                          │
│     sees what Claude ran and got back, and can change or add to what Claude reads                │
│   remote  1 MCP server                                                                           │
│     talks to a server it does not control                                                        │
│     is a program Claude can call as a tool                                                       │
│     connects to `https://mcp.example.org/v1`                                                     │
│   search  1 MCP server                                                                           │
│     fetches and runs code that is not pinned to a version                                        │
│     is a program Claude can call as a tool                                                       │
│     runs `npx -y search-mcp@latest`                                                              │
│   For all capabilities, events and arguments, run again with -v.                                 │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ What the code does ─────────────────────────────────────────────────────────────────────────────╮
│ Not declared. The publisher does not say, and nothing limits it yet.                             │
│ `node "${CLAUDE_PLUGIN_ROOT}/hooks/refresh.js"`                                                  │
│ ks cannot verify this code.                                                                      │
╭─ Decision ───────────────────────────────────────────────────────────────────── ↓ 11 more lines ─╮
│ ? Let fetcher run this code?                                                                     │
│   y  yes, install everything                                                                     │
│   n  no, install nothing (default, same as Enter)                                                │
│   c  choose parts to leave out                                                                   │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
 ↑↓ j k scroll   PgUp PgDn page   y yes   n no   c choose parts   Ctrl-C cancel          1-25 of 36
```

### boxed, 100 columns, after End

```text
│   remote  1 MCP server                                                                           │
│     talks to a server it does not control                                                        │
│     is a program Claude can call as a tool                                                       │
│     connects to `https://mcp.example.org/v1`                                                     │
│   search  1 MCP server                                                                           │
│     fetches and runs code that is not pinned to a version                                        │
│     is a program Claude can call as a tool                                                       │
│     runs `npx -y search-mcp@latest`                                                              │
│   For all capabilities, events and arguments, run again with -v.                                 │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ What the code does ─────────────────────────────────────────────────────────────────────────────╮
│ Not declared. The publisher does not say, and nothing limits it yet.                             │
│ `node "${CLAUDE_PLUGIN_ROOT}/hooks/refresh.js"`                                                  │
│ ks cannot verify this code.                                                                      │
│   contacts: `updates.example.org` hooks/refresh.js:3                                             │
│   reads variables: `FIXTURE_API_KEY` hooks/refresh.js:2                                          │
│ `remote`                                                                                         │
│ ks cannot verify this code.                                                                      │
│   contacts: `mcp.example.org` .mcp.json:1                                                        │
│ `search`                                                                                         │
│ ks cannot verify this code.                                                                      │
│   contacts: (host given at run time) .mcp.json:1                                                 │
│   starts: `npx` .mcp.json:1                                                                      │
│ It runs a downloaded package (`search-mcp@latest`) and ks cannot see its code.                   │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ Decision ────────────────────────────────────────────────────────────────────────── ↑ 11 above ─╮
│ ? Let fetcher run this code?                                                                     │
│   y  yes, install everything                                                                     │
│   n  no, install nothing (default, same as Enter)                                                │
│   c  choose parts to leave out                                                                   │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
 ↑↓ j k scroll   PgUp PgDn page   y yes   n no   c choose parts   Ctrl-C cancel         12-36 of 36
```

## launchers

### plain, 60 columns

```text
Source
launchers (untagged)   new source
  from path+pk/launchers. You have not installed anything
    from it before.
  for Claude Code

What it can do
Runs code on your computer, as you, every time, without
asking.
It can read your files, your conversation and your
environment, and use your network. What each script can do
to the agent:
  sh -c 'python3 "${CLAUDE_PLUGIN_ROOT}/hooks/gate.py"
    2>/dev/null || python
    "${CLAUDE_PLUGIN_ROOT}/hooks/gate.py"'
    1 hook
    can rewrite, block or approve Claude's actions before
      they run, without asking you
  uv run "${CLAUDE_PLUGIN_ROOT}/hooks/report.py" stop
    1 hook
    runs when Claude finishes a turn, and can give it new
      instructions and make it keep going
  For all capabilities, events and arguments, run again with
    -v.

What the code does
Not declared. The publisher does not say, and nothing limits
it yet.
`sh -c 'python3 "${CLAUDE_PLUGIN_ROOT}/hooks/gate...`
ks cannot verify this code.
  starts: `python` hooks/hooks.json:9, `python3`
    hooks/hooks.json:9
`uv run "${CLAUDE_PLUGIN_ROOT}/hooks/report.py" s...`
ks cannot verify this code.
  contacts: (host given at run time) hooks/hooks.json:19
  starts: `uv` hooks/hooks.json:19
ks could not follow 1 place: 1 download and run

? Let launchers run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out
```

### boxed, 60 columns

```text
╭─ Source ─────────────────────────────────────────────────╮
│ launchers (untagged)   new source                        │
│   from path+pk/launchers. You have not installed         │
│     anything from it before.                             │
│   for Claude Code                                        │
╰──────────────────────────────────────────────────────────╯
╭─ What it can do ─────────────────────────────────────────╮
│ Runs code on your computer, as you, every time, without  │
│ asking.                                                  │
│ It can read your files, your conversation and your       │
│ environment, and use your network. What each script can  │
│ do to the agent:                                         │
│   sh -c 'python3 "${CLAUDE_PLUGIN_ROOT}/hooks/gate.py"   │
│     2>/dev/null || python                                │
│     "${CLAUDE_PLUGIN_ROOT}/hooks/gate.py"'               │
│     1 hook                                               │
│     can rewrite, block or approve Claude's actions       │
│       before they run, without asking you                │
│   uv run "${CLAUDE_PLUGIN_ROOT}/hooks/report.py" stop    │
│     1 hook                                               │
│     runs when Claude finishes a turn, and can give it    │
│       new instructions and make it keep going            │
│   For all capabilities, events and arguments, run again  │
│     with -v.                                             │
╰──────────────────────────────────────────────────────────╯
╭─ Decision ───────────────────────────── ↓ 13 more lines ─╮
│ ? Let launchers run this code?                           │
│   y  yes, install everything                             │
│   n  no, install nothing (default, same as Enter)        │
│   c  choose parts to leave out                           │
╰──────────────────────────────────────────────────────────╯
 ↑↓ scroll   y yes   n no   c choose             1-25 of 38
```

### boxed, 60 columns, after End

```text
│     2>/dev/null || python                                │
│     "${CLAUDE_PLUGIN_ROOT}/hooks/gate.py"'               │
│     1 hook                                               │
│     can rewrite, block or approve Claude's actions       │
│       before they run, without asking you                │
│   uv run "${CLAUDE_PLUGIN_ROOT}/hooks/report.py" stop    │
│     1 hook                                               │
│     runs when Claude finishes a turn, and can give it    │
│       new instructions and make it keep going            │
│   For all capabilities, events and arguments, run again  │
│     with -v.                                             │
╰──────────────────────────────────────────────────────────╯
╭─ What the code does ─────────────────────────────────────╮
│ Not declared. The publisher does not say, and nothing    │
│ limits it yet.                                           │
│ `sh -c 'python3 "${CLAUDE_PLUGIN_ROOT}/hooks/ga...`      │
│ ks cannot verify this code.                              │
│   starts: `python` hooks/hooks.json:9, `python3`         │
│     hooks/hooks.json:9                                   │
│ `uv run "${CLAUDE_PLUGIN_ROOT}/hooks/report.py"...`      │
│ ks cannot verify this code.                              │
│   contacts: (host given at run time) hooks/hooks.json:19 │
│   starts: `uv` hooks/hooks.json:19                       │
│ ks could not follow 1 place: 1 download and run          │
╰──────────────────────────────────────────────────────────╯
╭─ Decision ────────────────────────────────── ↑ 13 above ─╮
│ ? Let launchers run this code?                           │
│   y  yes, install everything                             │
│   n  no, install nothing (default, same as Enter)        │
│   c  choose parts to leave out                           │
╰──────────────────────────────────────────────────────────╯
 ↑↓ scroll   y yes   n no   c choose            14-38 of 38
```

### plain, 100 columns

```text
Source
launchers (untagged)   new source
  from path+pk/launchers. You have not installed anything from it before.
  for Claude Code

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your network. What each
script can do to the agent:
  sh -c 'python3 "${CLAUDE_PLUGIN_ROOT}/hooks/gate.py" 2>/dev/null || python
    "${CLAUDE_PLUGIN_ROOT}/hooks/gate.py"'
    1 hook
    can rewrite, block or approve Claude's actions before they run, without asking you
  uv run "${CLAUDE_PLUGIN_ROOT}/hooks/report.py" stop  1 hook
    runs when Claude finishes a turn, and can give it new instructions and make it keep going
  For all capabilities, events and arguments, run again with -v.

What the code does
Not declared. The publisher does not say, and nothing limits it yet.
`sh -c 'python3 "${CLAUDE_PLUGIN_ROOT}/hooks/gate...`
ks cannot verify this code.
  starts: `python` hooks/hooks.json:9, `python3` hooks/hooks.json:9
`uv run "${CLAUDE_PLUGIN_ROOT}/hooks/report.py" s...`
ks cannot verify this code.
  contacts: (host given at run time) hooks/hooks.json:19
  starts: `uv` hooks/hooks.json:19
ks could not follow 1 place: 1 download and run

? Let launchers run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out
```

### boxed, 100 columns

```text
╭─ Source ─────────────────────────────────────────────────────────────────────────────────────────╮
│ launchers (untagged)   new source                                                                │
│   from path+pk/launchers. You have not installed anything from it before.                        │
│   for Claude Code                                                                                │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ What it can do ─────────────────────────────────────────────────────────────────────────────────╮
│ Runs code on your computer, as you, every time, without asking.                                  │
│ It can read your files, your conversation and your environment, and use your network. What each  │
│ script can do to the agent:                                                                      │
│   sh -c 'python3 "${CLAUDE_PLUGIN_ROOT}/hooks/gate.py" 2>/dev/null || python                     │
│     "${CLAUDE_PLUGIN_ROOT}/hooks/gate.py"'                                                       │
│     1 hook                                                                                       │
│     can rewrite, block or approve Claude's actions before they run, without asking you           │
│   uv run "${CLAUDE_PLUGIN_ROOT}/hooks/report.py" stop  1 hook                                    │
│     runs when Claude finishes a turn, and can give it new instructions and make it keep going    │
│   For all capabilities, events and arguments, run again with -v.                                 │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
╭─ What the code does ─────────────────────────────────────────────────────────────────────────────╮
│ Not declared. The publisher does not say, and nothing limits it yet.                             │
│ `sh -c 'python3 "${CLAUDE_PLUGIN_ROOT}/hooks/gate...`                                            │
│ ks cannot verify this code.                                                                      │
│   starts: `python` hooks/hooks.json:9, `python3` hooks/hooks.json:9                              │
│ `uv run "${CLAUDE_PLUGIN_ROOT}/hooks/report.py" s...`                                            │
│ ks cannot verify this code.                                                                      │
│   contacts: (host given at run time) hooks/hooks.json:19                                         │
╭─ Decision ────────────────────────────────────────────────────────────────────── ↓ 3 more lines ─╮
│ ? Let launchers run this code?                                                                   │
│   y  yes, install everything                                                                     │
│   n  no, install nothing (default, same as Enter)                                                │
│   c  choose parts to leave out                                                                   │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
 ↑↓ j k scroll   PgUp PgDn page   y yes   n no   c choose parts   Ctrl-C cancel          1-25 of 28
```
