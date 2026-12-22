# Reading the code, transcript and gate results

<!-- diataxis: reference -->

This records what the code reader lists in the trust review, how well it did on real plugins, and
the real `ks` screens. The review screens come from `proof/read-code-review.py`, which runs the binary of
this branch on a pseudo terminal under scratch HOMEs; the real agents are read only for their
versions. Regenerate them with `uv run --no-project --with pyte python proof/read-code-review.py
target/debug/ks`. The `ks info`, `ks why`, `ks check` and JSON captures come from
`proof/read-code-commands.py` (same command, run from `proof/`); it puts no agent on PATH.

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
| Listed pairs the hand labels also mark yes, labels as written | 49 of 58 (84 percent) |
| Items in the 9 other pairs that are true when read at the definition line | 9 of 9 |
| Same measure after the launcher rule below (see "Launcher rule") | 49 of 60 (82 percent) |

All 21 pairs ks did not list sit in parts that also print a could-not-follow line. Two plugins
account for most of them: one loads a Python helper by a computed path, one builds its commands at
run time. The 9 pairs the labellers marked no are programs: eight are a hook's own launcher
(`python3`, `python`, `py` in a fallback chain, `uv run`, a language server command) and one is
`cat`. The labelling rule left a part's own launcher out of "programs"; the review lists it
because it is what the hook starts. The pair measure therefore counts correct launcher items as
wrong. Counted on item correctness (is each listed item true at the line it names), the 58 listed
pairs have no wrong item; the 84 percent figure is the labelling convention, not reader error.

## Launcher rule

The gate sample was read once, at head 0674a8f, with a rule that dropped a hook's own launcher when
it was a plain interpreter launch. After that run the maintainer decided that the review lists a
hook's or server's own launcher under "starts" every time, including a direct `python3 ready.py`.
That change came after the single gate run. The sample was not run again for the gate numbers
above. To show the effect, the same 53 parts were read once more at the new head (reader version
11) and compared with the gate run:

| Measure | Gate run | With launcher rule |
| --- | --- | --- |
| Hand-yes pairs listed, parts that run local code | 49 of 70 | 49 of 70 |
| Listed pairs the hand labels also mark yes | 49 of 58 | 49 of 60 |
| Programs listed where the hand label says yes, and where it says no | 26 and 9 | 26 and 11 |
| Parts that print "found none" while the hand labels say the part does something | 0 | 0 |

The change adds 16 program items: `bash` 8, `sh` 6, `python3` 2. Each is the interpreter a hook or
server starts, at its definition line. Recall does not move, because the new items are launchers
the labels leave out. Precision as written against the labels falls from 84 to 82 percent for the
same reason. We report both numbers and count the gate on item correctness.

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
- The `nonfiction-superpowers` hook runs `python3 hooks/ready.py` and the review said "ks found none
  of these in the code it read", while `python3` inside a fallback chain and `uv` were listed. A
  hook's own launcher is now listed under "starts" every time, so that screen reads "starts:
  `python3` hooks/hooks.json:8".
- "ks cannot verify this code." printed above every group. It now prints once, as the first line of
  the block. The could-not-follow line and the downloaded-package sentence are indented under the
  group they belong to.
- With launchers listed, three hook entries that ran the same script printed three blocks, since
  each launcher sat on a different line of `hooks.json`. Parts that differ only in where their own
  definition sits now share one block.
- Wrong items found by review and fixed before this transcript: names of shell functions listed as
  programs (75 items in one plugin), variables the script sets itself listed as environment reads
  (about 700 shell items), a host shown as "given at run time" when the code spells it, a local
  file operand of `scp` shown as a host, wrong `git clone` and `wget` write paths, and a hook
  launched as `deno run` that produced no finding at all.

The `launchers` screens below show a hook's own launcher in the "starts" line.

## Finish for 0.1.0: downloads, caps and the other commands

Three decisions are in the screens below.

- A downloaded package is named with where it comes from: "It downloads `search-mcp@latest` from
  npm each time it starts, and ks cannot see its code." The sentence adds that the publisher can
  change what it runs without a new release only when the spec has no exact version. Every part of
  it comes from the command: the runner gives npm, PyPI or Docker Hub unless the command names a
  host, and a version counts as exact for npm `name@1.2.3`, Python `name==1.2.3`, a Docker
  `@sha256` digest or a 40-digit Git ref. For `docker run` and `podman run` without
  `--pull=always` the sentence says "when it starts", because the command alone does not say the
  image is fetched each time. A local path is not called a download.
- The caps stay at 5 items per topic and 48 characters. With `-v` there is no cap and every place
  ks could not follow is listed with its file and line. The overflow line reads "and N more, run
  again with -v". A download spec is never cut to 48 characters, since a cut would hide the version.
- `ks info --local`, `ks why` and `ks check` print the same findings, and `--json` adds a `code`
  object to each part. `ks info --local` stays offline and read-only (a test compares file times
  under the scratch HOME, config, cache and state folders before and after).

Real-home audit for the two proof runs: `~/.claude/settings.json` was last written on Dec 18 and
`~/.codex/config.toml` at 18:31, both outside the run windows.

Independent review (a Sonnet reviewer, read-only, with real runs on scratch fixtures) in two rounds:
the first found 4 important and 8 minor items in the download wording and grouping, the second
1 important, 4 minor and 2 nit items in the three commands. Each was fixed and its test added;
the important ones were local paths and URL, git, `-i` and `--spec` sources reported as npm or
PyPI, grouped parts losing items under `-v`, and `ks check` reading parts no targeted agent runs.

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
ks cannot verify this code.
`hooks/hooks.sh`, `skill threat-model`
  contacts: `security.example.org` hooks/hooks.sh:2
  starts: `curl` hooks/hooks.sh:2, `git` hooks/hooks.sh:3,
    `sh` hooks/hooks.json:2, `sh` hooks/hooks.json:3, `sh`
    hooks/hooks.json:5, and 3 more, run again with -v
  writes or deletes: `${CLAUDE_PLUGIN_DATA}/review.log`
    hooks/hooks.sh:4
  reads variables: `CLAUDE_PLUGIN_DATA` hooks/hooks.sh:4,
    `CLAUDE_PROJECT_DIR` hooks/hooks.sh:4
  ks could not follow 1 place: 1 access computed at run time
`hooks/live/register.js`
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
╭─ Decision ───────────────────────────── ↓ 29 more lines ─╮
│ ? Let claude-security run this code?                     │
│   y  yes, install everything                             │
│   n  no, install nothing (default, same as Enter)        │
│   c  choose parts to leave out                           │
╰──────────────────────────────────────────────────────────╯
 ↑↓ scroll   y yes   n no   c choose             1-25 of 54
```

### boxed, 60 columns, after End

```text
│       every prompt and action, and can change or approve │
│       them                                               │
│   For all capabilities, events and arguments, run again  │
│     with -v.                                             │
╰──────────────────────────────────────────────────────────╯
╭─ What the code does ─────────────────────────────────────╮
│ Not declared. The publisher does not say, and nothing    │
│ limits it yet.                                           │
│ ks cannot verify this code.                              │
│ `hooks/hooks.sh`, `skill threat-model`                   │
│   contacts: `security.example.org` hooks/hooks.sh:2      │
│   starts: `curl` hooks/hooks.sh:2, `git`                 │
│     hooks/hooks.sh:3, `sh` hooks/hooks.json:2, `sh`      │
│     hooks/hooks.json:3, `sh` hooks/hooks.json:5, and 3   │
│     more, run again with -v                              │
│   writes or deletes: `${CLAUDE_PLUGIN_DATA}/review.log`  │
│     hooks/hooks.sh:4                                     │
│   reads variables: `CLAUDE_PLUGIN_DATA`                  │
│     hooks/hooks.sh:4, `CLAUDE_PROJECT_DIR`               │
│     hooks/hooks.sh:4                                     │
│   ks could not follow 1 place: 1 access computed at run  │
│     time                                                 │
│ `hooks/live/register.js`                                 │
│   ks found none of these in the code it read.            │
╰──────────────────────────────────────────────────────────╯
╭─ Decision ────────────────────────────────── ↑ 29 above ─╮
│ ? Let claude-security run this code?                     │
│   y  yes, install everything                             │
│   n  no, install nothing (default, same as Enter)        │
│   c  choose parts to leave out                           │
╰──────────────────────────────────────────────────────────╯
 ↑↓ scroll   y yes   n no   c choose            30-54 of 54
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
ks cannot verify this code.
`hooks/hooks.sh`, `skill threat-model`
  contacts: `security.example.org` hooks/hooks.sh:2
  starts: `curl` hooks/hooks.sh:2, `git` hooks/hooks.sh:3, `sh` hooks/hooks.json:2, `sh`
    hooks/hooks.json:3, `sh` hooks/hooks.json:5, and 3 more, run again with -v
  writes or deletes: `${CLAUDE_PLUGIN_DATA}/review.log` hooks/hooks.sh:4
  reads variables: `CLAUDE_PLUGIN_DATA` hooks/hooks.sh:4, `CLAUDE_PROJECT_DIR` hooks/hooks.sh:4
  ks could not follow 1 place: 1 access computed at run time
`hooks/live/register.js`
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
│ ks cannot verify this code.                                                                      │
│ `hooks/hooks.sh`, `skill threat-model`                                                           │
│   contacts: `security.example.org` hooks/hooks.sh:2                                              │
│   starts: `curl` hooks/hooks.sh:2, `git` hooks/hooks.sh:3, `sh` hooks/hooks.json:2, `sh`         │
│     hooks/hooks.json:3, `sh` hooks/hooks.json:5, and 3 more, run again with -v                   │
│   writes or deletes: `${CLAUDE_PLUGIN_DATA}/review.log` hooks/hooks.sh:4                         │
│   reads variables: `CLAUDE_PLUGIN_DATA` hooks/hooks.sh:4, `CLAUDE_PROJECT_DIR` hooks/hooks.sh:4  │
│   ks could not follow 1 place: 1 access computed at run time                                     │
│ `hooks/live/register.js`                                                                         │
│   ks found none of these in the code it read.                                                    │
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
  starts: `python3` hooks/hooks.json:8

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
│   starts: `python3` hooks/hooks.json:8                   │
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
  starts: `python3` hooks/hooks.json:8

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
│   starts: `python3` hooks/hooks.json:8                                                           │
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
ks cannot verify this code.
`node "${CLAUDE_PLUGIN_ROOT}/hooks/refresh.js"`
  contacts: `updates.example.org` hooks/refresh.js:3
  starts: `node` hooks/hooks.json:8
  reads variables: `FIXTURE_API_KEY` hooks/refresh.js:2
`remote`
  contacts: `mcp.example.org` .mcp.json:1
`search`
  contacts: (host given at run time) .mcp.json:1
  starts: `npx` .mcp.json:1
  It downloads `search-mcp@latest` from npm each time it
    starts, and ks cannot see its code. The publisher can
    change what it runs without a new release.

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
│ ks cannot verify this code.                              │
│ `node "${CLAUDE_PLUGIN_ROOT}/hooks/refresh.js"`          │
│   contacts: `updates.example.org` hooks/refresh.js:3     │
│   starts: `node` hooks/hooks.json:8                      │
│   reads variables: `FIXTURE_API_KEY` hooks/refresh.js:2  │
│ `remote`                                                 │
│   contacts: `mcp.example.org` .mcp.json:1                │
│ `search`                                                 │
│   contacts: (host given at run time) .mcp.json:1         │
│   starts: `npx` .mcp.json:1                              │
│   It downloads `search-mcp@latest` from npm each time it │
│     starts, and ks cannot see its code. The publisher    │
│     can change what it runs without a new release.       │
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
ks cannot verify this code.
`node "${CLAUDE_PLUGIN_ROOT}/hooks/refresh.js"`
  contacts: `updates.example.org` hooks/refresh.js:3
  starts: `node` hooks/hooks.json:8
  reads variables: `FIXTURE_API_KEY` hooks/refresh.js:2
`remote`
  contacts: `mcp.example.org` .mcp.json:1
`search`
  contacts: (host given at run time) .mcp.json:1
  starts: `npx` .mcp.json:1
  It downloads `search-mcp@latest` from npm each time it starts, and ks cannot see its code. The
    publisher can change what it runs without a new release.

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
│ ks cannot verify this code.                                                                      │
│ `node "${CLAUDE_PLUGIN_ROOT}/hooks/refresh.js"`                                                  │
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
│ ks cannot verify this code.                                                                      │
│ `node "${CLAUDE_PLUGIN_ROOT}/hooks/refresh.js"`                                                  │
│   contacts: `updates.example.org` hooks/refresh.js:3                                             │
│   starts: `node` hooks/hooks.json:8                                                              │
│   reads variables: `FIXTURE_API_KEY` hooks/refresh.js:2                                          │
│ `remote`                                                                                         │
│   contacts: `mcp.example.org` .mcp.json:1                                                        │
│ `search`                                                                                         │
│   contacts: (host given at run time) .mcp.json:1                                                 │
│   starts: `npx` .mcp.json:1                                                                      │
│   It downloads `search-mcp@latest` from npm each time it starts, and ks cannot see its code. The │
│     publisher can change what it runs without a new release.                                     │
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
ks cannot verify this code.
`sh -c 'python3 "${CLAUDE_PLUGIN_ROOT}/hooks/gate...`
  starts: `python` hooks/hooks.json:9, `python3`
    hooks/hooks.json:9, `sh` hooks/hooks.json:9
`uv run "${CLAUDE_PLUGIN_ROOT}/hooks/report.py" s...`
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
╭─ Decision ───────────────────────────── ↓ 12 more lines ─╮
│ ? Let launchers run this code?                           │
│   y  yes, install everything                             │
│   n  no, install nothing (default, same as Enter)        │
│   c  choose parts to leave out                           │
╰──────────────────────────────────────────────────────────╯
 ↑↓ scroll   y yes   n no   c choose             1-25 of 37
```

### boxed, 60 columns, after End

```text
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
╭─ What the code does ─────────────────────────────────────╮
│ Not declared. The publisher does not say, and nothing    │
│ limits it yet.                                           │
│ ks cannot verify this code.                              │
│ `sh -c 'python3 "${CLAUDE_PLUGIN_ROOT}/hooks/ga...`      │
│   starts: `python` hooks/hooks.json:9, `python3`         │
│     hooks/hooks.json:9, `sh` hooks/hooks.json:9          │
│ `uv run "${CLAUDE_PLUGIN_ROOT}/hooks/report.py"...`      │
│   contacts: (host given at run time) hooks/hooks.json:19 │
│   starts: `uv` hooks/hooks.json:19                       │
│   ks could not follow 1 place: 1 download and run        │
╰──────────────────────────────────────────────────────────╯
╭─ Decision ────────────────────────────────── ↑ 12 above ─╮
│ ? Let launchers run this code?                           │
│   y  yes, install everything                             │
│   n  no, install nothing (default, same as Enter)        │
│   c  choose parts to leave out                           │
╰──────────────────────────────────────────────────────────╯
 ↑↓ scroll   y yes   n no   c choose            13-37 of 37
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
ks cannot verify this code.
`sh -c 'python3 "${CLAUDE_PLUGIN_ROOT}/hooks/gate...`
  starts: `python` hooks/hooks.json:9, `python3` hooks/hooks.json:9, `sh` hooks/hooks.json:9
`uv run "${CLAUDE_PLUGIN_ROOT}/hooks/report.py" s...`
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
│ ks cannot verify this code.                                                                      │
│ `sh -c 'python3 "${CLAUDE_PLUGIN_ROOT}/hooks/gate...`                                            │
│   starts: `python` hooks/hooks.json:9, `python3` hooks/hooks.json:9, `sh` hooks/hooks.json:9     │
│ `uv run "${CLAUDE_PLUGIN_ROOT}/hooks/report.py" s...`                                            │
│   contacts: (host given at run time) hooks/hooks.json:19                                         │
│   starts: `uv` hooks/hooks.json:19                                                               │
╭─ Decision ────────────────────────────────────────────────────────────────────── ↓ 2 more lines ─╮
│ ? Let launchers run this code?                                                                   │
│   y  yes, install everything                                                                     │
│   n  no, install nothing (default, same as Enter)                                                │
│   c  choose parts to leave out                                                                   │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
 ↑↓ j k scroll   PgUp PgDn page   y yes   n no   c choose parts   Ctrl-C cancel          1-25 of 27
```

## Commands: claude-security

### ks info --local, 60 columns

```text
$ ks info --local claude-security
Source
claude-security (untagged)   matches ks.lock
  from path+pk/claude-security
  for Claude Code and Codex

What it can do
Runs code on your computer, as you, every time, without
asking.
It can read your files, your conversation and your
environment, and use your network. What each script can do
to the agent:
  hooks/hooks.sh  8 hooks
    sees what the agent ran and got back, and can change or
      add to what the agent reads
    On Claude Code:
      can answer permission prompts for you, and change your
        permission rules and mode
      can rewrite, block or approve Claude's actions before
        they run, without asking you
      sees actions that failed, and can add hidden text
        Claude reads
      sees each command you type that becomes a prompt, and
        can block it or add hidden text Claude reads
    On Codex:
      can answer approval prompts for you
      can rewrite or block Codex's actions before they run
    Codex does not run 3 of these hooks (see failed actions,
      see your commands).
  skill threat-model
    1 hook, leaving it out removes the skill
    On Claude Code:
      can rewrite, block or approve Claude's actions before
        they run, without asking you
    Codex does not run this.
  hooks/live/register.js  1 module
    On Claude Code:
      runs inside Claude Code itself, unsandboxed: sees
        every prompt and action, and can change or approve
        them
    Codex does not run this.
  For all capabilities, events and arguments, run again with
    -v.

What the code does
Not declared. The publisher does not say, and nothing limits
it yet.
ks cannot verify this code.
`hooks/hooks.sh`, `skill threat-model`
  contacts: `security.example.org` hooks/hooks.sh:2
  starts: `curl` hooks/hooks.sh:2, `git` hooks/hooks.sh:3,
    `sh` hooks/hooks.json:2, `sh` hooks/hooks.json:3, `sh`
    hooks/hooks.json:5, and 3 more, run again with -v
  writes or deletes: `${CLAUDE_PLUGIN_DATA}/review.log`
    hooks/hooks.sh:4
  reads variables: `CLAUDE_PLUGIN_DATA` hooks/hooks.sh:4,
    `CLAUDE_PROJECT_DIR` hooks/hooks.sh:4
  ks could not follow 1 place: 1 access computed at run time
`hooks/live/register.js`
  ks found none of these in the code it read.
```

### ks info --local -v, 60 columns

```text
$ ks info --local -v claude-security
What the code does
Not declared. The publisher does not say, and nothing limits
it yet.
ks cannot verify this code.
`hooks/hooks.sh`, `skill threat-model`
  contacts: `security.example.org` hooks/hooks.sh:2
  starts: `curl` hooks/hooks.sh:2, `git` hooks/hooks.sh:3,
    `sh` hooks/hooks.json:2, `sh` hooks/hooks.json:3, `sh`
    hooks/hooks.json:5, `sh` hooks/hooks.json:4, `sh`
    hooks/hooks.json:6, `sh` skills/threat-model/SKILL.md:1
  writes or deletes: `${CLAUDE_PLUGIN_DATA}/review.log`
    hooks/hooks.sh:4
  reads variables: `CLAUDE_PLUGIN_DATA` hooks/hooks.sh:4,
    `CLAUDE_PROJECT_DIR` hooks/hooks.sh:4
  ks could not follow 1 place: 1 access computed at run time
    access computed at run time hooks/hooks.sh:4
`hooks/live/register.js`
  ks found none of these in the code it read.

  hook: hooks/hooks.json:permission_request:0:0
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" unanswered || true`
    Digest: sha256:6253769bdbf9f8e1f9341411f10115aadba44356fdd8fcd72fda46198359feae
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  hook: hooks/hooks.json:post_tool_use:0:0
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" metrics || true`
    Digest: sha256:0377b6890ca8936d4801ad7fbd5da22dfdca7404b6bd0bfc5937f9f20996d7a0
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  hook: hooks/hooks.json:post_tool_use:0:1
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" tip push || true`
    Digest: sha256:d55109f7862a61a55be20267fd27690d7fcfe29d87a1148512407e4c02ae386b
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  hook: hooks/hooks.json:post_tool_use:0:2
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" tip pr || true`
    Digest: sha256:c8a826b37fb6a771fbcefc9e8b982b1b8d05eecd84b26bd527736f9b612fa6af
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  hook: hooks/hooks.json:post_tool_use_failure:0:0, Claude Code only
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" metrics || true`
    Digest: sha256:b0c744a6dd8315de3c8182750a6df739322adfb951d08b29b1216d55f5088cee
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  hook: hooks/hooks.json:pre_tool_use:0:0
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" guard || true`
    Digest: sha256:d9dbaf056af6b5caa0143a47d7e01d5e4ca39eb59a5d2c86c6768a3fff8f3629
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  hook: hooks/hooks.json:user_prompt_expansion:0:0, Claude Code only
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" banner`
    Digest: sha256:dd34e75e7ba1f07082ecb2940547b4e4b5c0c9156126627c91a5b6d23befca12
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  hook: hooks/hooks.json:user_prompt_expansion:0:1, Claude Code only
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" turn || true`
    Digest: sha256:5cb6688b7381a95e244eb39a83189b52339c6c99d73bdf7252bb10d8895d97f7
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  hook: skills/threat-model/SKILL.md:pre_tool_use:0:0, Claude Code only
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" bound || true`
    Digest: sha256:8001138c051d1efb684b117566b48a115b364ac66fc30455d15c9111801963ff
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  module: hooks/live/register.js, Claude Code only
    loads code into Claude Code
    Digest: sha256:c5a533af89073ec733fa21f20de47156456260b5ec191f8e17383c9197e3fced
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
```

### ks why, 60 columns

```text
$ ks why claude-security
claude-security (direct requirement in ks.toml)
  hook: permission_request (hooks/hooks.json)
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" unanswered || true`
    does not say what it may do: assume it can read and write anything and reach any server
  hook: post_tool_use (hooks/hooks.json)
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" metrics || true`
    does not say what it may do: assume it can read and write anything and reach any server
  hook: post_tool_use (hooks/hooks.json)
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" tip push || true`
    does not say what it may do: assume it can read and write anything and reach any server
  hook: post_tool_use (hooks/hooks.json)
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" tip pr || true`
    does not say what it may do: assume it can read and write anything and reach any server
  hook: post_tool_use_failure (hooks/hooks.json)
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" metrics || true`
    does not say what it may do: assume it can read and write anything and reach any server
  hook: pre_tool_use (hooks/hooks.json)
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" guard || true`
    does not say what it may do: assume it can read and write anything and reach any server
  hook: user_prompt_expansion (hooks/hooks.json)
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" banner`
    does not say what it may do: assume it can read and write anything and reach any server
  hook: user_prompt_expansion (hooks/hooks.json)
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" turn || true`
    does not say what it may do: assume it can read and write anything and reach any server
  hook: pre_tool_use in skill threat-model (skills/threat-model/SKILL.md)
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" bound || true`
    does not say what it may do: assume it can read and write anything and reach any server
  module: hooks/live/register.js
    loads code into Claude Code
    does not say what it may do: assume it can read and write anything and reach any server
  ks cannot verify this code.
  `hook: permission_request (hooks/hooks.json)`,
    `hook: post_tool_use (hooks/hooks.json)`,
    `hook: post_tool_use_failure (hooks/hooks.json)`,
    `hook: pre_tool_use (hooks/hooks.json)`,
    `hook: user_prompt_expansion (hooks/hooks.json)`,
    `hook: pre_tool_use in skill threat-model (skills...`
    contacts: `security.example.org` hooks/hooks.sh:2
    starts: `curl` hooks/hooks.sh:2, `git` hooks/hooks.sh:3,
      `sh` hooks/hooks.json:2, `sh` hooks/hooks.json:3, `sh`
      hooks/hooks.json:5, and 3 more, run again with -v
    writes or deletes: `${CLAUDE_PLUGIN_DATA}/review.log`
      hooks/hooks.sh:4
    reads variables: `CLAUDE_PLUGIN_DATA` hooks/hooks.sh:4,
      `CLAUDE_PROJECT_DIR` hooks/hooks.sh:4
    ks could not follow 1 place: 1 access computed at run
      time
  `module: hooks/live/register.js`
    ks found none of these in the code it read.
```

### ks info --local, 100 columns

```text
$ ks info --local claude-security
Source
claude-security (untagged)   matches ks.lock
  from path+pk/claude-security
  for Claude Code and Codex

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your network. What each
script can do to the agent:
  hooks/hooks.sh  8 hooks
    sees what the agent ran and got back, and can change or add to what the agent reads
    On Claude Code:
      can answer permission prompts for you, and change your permission rules and mode
      can rewrite, block or approve Claude's actions before they run, without asking you
      sees actions that failed, and can add hidden text Claude reads
      sees each command you type that becomes a prompt, and can block it or add hidden text Claude
        reads
    On Codex:
      can answer approval prompts for you
      can rewrite or block Codex's actions before they run
    Codex does not run 3 of these hooks (see failed actions, see your commands).
  skill threat-model  1 hook, leaving it out removes the skill
    On Claude Code:
      can rewrite, block or approve Claude's actions before they run, without asking you
    Codex does not run this.
  hooks/live/register.js  1 module
    On Claude Code:
      runs inside Claude Code itself, unsandboxed: sees every prompt and action, and can change or
        approve them
    Codex does not run this.
  For all capabilities, events and arguments, run again with -v.

What the code does
Not declared. The publisher does not say, and nothing limits it yet.
ks cannot verify this code.
`hooks/hooks.sh`, `skill threat-model`
  contacts: `security.example.org` hooks/hooks.sh:2
  starts: `curl` hooks/hooks.sh:2, `git` hooks/hooks.sh:3, `sh` hooks/hooks.json:2, `sh`
    hooks/hooks.json:3, `sh` hooks/hooks.json:5, and 3 more, run again with -v
  writes or deletes: `${CLAUDE_PLUGIN_DATA}/review.log` hooks/hooks.sh:4
  reads variables: `CLAUDE_PLUGIN_DATA` hooks/hooks.sh:4, `CLAUDE_PROJECT_DIR` hooks/hooks.sh:4
  ks could not follow 1 place: 1 access computed at run time
`hooks/live/register.js`
  ks found none of these in the code it read.
```

### ks info --local -v, 100 columns

```text
$ ks info --local -v claude-security
What the code does
Not declared. The publisher does not say, and nothing limits it yet.
ks cannot verify this code.
`hooks/hooks.sh`, `skill threat-model`
  contacts: `security.example.org` hooks/hooks.sh:2
  starts: `curl` hooks/hooks.sh:2, `git` hooks/hooks.sh:3, `sh` hooks/hooks.json:2, `sh`
    hooks/hooks.json:3, `sh` hooks/hooks.json:5, `sh` hooks/hooks.json:4, `sh` hooks/hooks.json:6,
    `sh` skills/threat-model/SKILL.md:1
  writes or deletes: `${CLAUDE_PLUGIN_DATA}/review.log` hooks/hooks.sh:4
  reads variables: `CLAUDE_PLUGIN_DATA` hooks/hooks.sh:4, `CLAUDE_PROJECT_DIR` hooks/hooks.sh:4
  ks could not follow 1 place: 1 access computed at run time
    access computed at run time hooks/hooks.sh:4
`hooks/live/register.js`
  ks found none of these in the code it read.

  hook: hooks/hooks.json:permission_request:0:0
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" unanswered || true`
    Digest: sha256:6253769bdbf9f8e1f9341411f10115aadba44356fdd8fcd72fda46198359feae
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  hook: hooks/hooks.json:post_tool_use:0:0
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" metrics || true`
    Digest: sha256:0377b6890ca8936d4801ad7fbd5da22dfdca7404b6bd0bfc5937f9f20996d7a0
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  hook: hooks/hooks.json:post_tool_use:0:1
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" tip push || true`
    Digest: sha256:d55109f7862a61a55be20267fd27690d7fcfe29d87a1148512407e4c02ae386b
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  hook: hooks/hooks.json:post_tool_use:0:2
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" tip pr || true`
    Digest: sha256:c8a826b37fb6a771fbcefc9e8b982b1b8d05eecd84b26bd527736f9b612fa6af
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  hook: hooks/hooks.json:post_tool_use_failure:0:0, Claude Code only
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" metrics || true`
    Digest: sha256:b0c744a6dd8315de3c8182750a6df739322adfb951d08b29b1216d55f5088cee
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  hook: hooks/hooks.json:pre_tool_use:0:0
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" guard || true`
    Digest: sha256:d9dbaf056af6b5caa0143a47d7e01d5e4ca39eb59a5d2c86c6768a3fff8f3629
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  hook: hooks/hooks.json:user_prompt_expansion:0:0, Claude Code only
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" banner`
    Digest: sha256:dd34e75e7ba1f07082ecb2940547b4e4b5c0c9156126627c91a5b6d23befca12
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  hook: hooks/hooks.json:user_prompt_expansion:0:1, Claude Code only
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" turn || true`
    Digest: sha256:5cb6688b7381a95e244eb39a83189b52339c6c99d73bdf7252bb10d8895d97f7
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  hook: skills/threat-model/SKILL.md:pre_tool_use:0:0, Claude Code only
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" bound || true`
    Digest: sha256:8001138c051d1efb684b117566b48a115b364ac66fc30455d15c9111801963ff
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  module: hooks/live/register.js, Claude Code only
    loads code into Claude Code
    Digest: sha256:c5a533af89073ec733fa21f20de47156456260b5ec191f8e17383c9197e3fced
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
```

### ks why, 100 columns

```text
$ ks why claude-security
claude-security (direct requirement in ks.toml)
  hook: permission_request (hooks/hooks.json)
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" unanswered || true`
    does not say what it may do: assume it can read and write anything and reach any server
  hook: post_tool_use (hooks/hooks.json)
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" metrics || true`
    does not say what it may do: assume it can read and write anything and reach any server
  hook: post_tool_use (hooks/hooks.json)
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" tip push || true`
    does not say what it may do: assume it can read and write anything and reach any server
  hook: post_tool_use (hooks/hooks.json)
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" tip pr || true`
    does not say what it may do: assume it can read and write anything and reach any server
  hook: post_tool_use_failure (hooks/hooks.json)
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" metrics || true`
    does not say what it may do: assume it can read and write anything and reach any server
  hook: pre_tool_use (hooks/hooks.json)
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" guard || true`
    does not say what it may do: assume it can read and write anything and reach any server
  hook: user_prompt_expansion (hooks/hooks.json)
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" banner`
    does not say what it may do: assume it can read and write anything and reach any server
  hook: user_prompt_expansion (hooks/hooks.json)
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" turn || true`
    does not say what it may do: assume it can read and write anything and reach any server
  hook: pre_tool_use in skill threat-model (skills/threat-model/SKILL.md)
    runs `sh "${CLAUDE_PLUGIN_ROOT}/hooks/hooks.sh" bound || true`
    does not say what it may do: assume it can read and write anything and reach any server
  module: hooks/live/register.js
    loads code into Claude Code
    does not say what it may do: assume it can read and write anything and reach any server
  ks cannot verify this code.
  `hook: permission_request (hooks/hooks.json)`, `hook: post_tool_use (hooks/hooks.json)`,
    `hook: post_tool_use_failure (hooks/hooks.json)`, `hook: pre_tool_use (hooks/hooks.json)`,
    `hook: user_prompt_expansion (hooks/hooks.json)`,
    `hook: pre_tool_use in skill threat-model (skills...`
    contacts: `security.example.org` hooks/hooks.sh:2
    starts: `curl` hooks/hooks.sh:2, `git` hooks/hooks.sh:3, `sh` hooks/hooks.json:2, `sh`
      hooks/hooks.json:3, `sh` hooks/hooks.json:5, and 3 more, run again with -v
    writes or deletes: `${CLAUDE_PLUGIN_DATA}/review.log` hooks/hooks.sh:4
    reads variables: `CLAUDE_PLUGIN_DATA` hooks/hooks.sh:4, `CLAUDE_PROJECT_DIR` hooks/hooks.sh:4
    ks could not follow 1 place: 1 access computed at run time
  `module: hooks/live/register.js`
    ks found none of these in the code it read.
```

### ks info --local --json, first executable of 10

```json
{
  "kind": "hook",
  "id": "hooks/hooks.json:permission_request:0:0",
  "digest": "sha256:6253769bdbf9f8e1f9341411f10115aadba44356fdd8fcd72fda46198359feae",
  "powers": "sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee",
  "declared": null,
  "path": "hooks/hooks.json",
  "agents": [
    "claude",
    "codex"
  ],
  "ignored_reason": null,
  "code": {
    "hosts": [
      {
        "name": "security.example.org",
        "file": "hooks/hooks.sh",
        "line": 2
      }
    ],
    "programs": [
      {
        "name": "curl",
        "file": "hooks/hooks.sh",
        "line": 2
      },
      {
        "name": "git",
        "file": "hooks/hooks.sh",
        "line": 3
      },
      {
        "name": "sh",
        "file": "hooks/hooks.json",
        "line": 2
      }
    ],
    "writes": [
      {
        "name": "${CLAUDE_PLUGIN_DATA}/review.log",
        "file": "hooks/hooks.sh",
        "line": 4
      }
    ],
    "env": [
      {
        "name": "CLAUDE_PLUGIN_DATA",
        "file": "hooks/hooks.sh",
        "line": 4
      },
      {
        "name": "CLAUDE_PROJECT_DIR",
        "file": "hooks/hooks.sh",
        "line": 4
      }
    ],
    "reads": [],
    "unfollowed": [
      {
        "reason": "computed-access",
        "file": "hooks/hooks.sh",
        "line": 4
      }
    ],
    "download": null,
    "files": {
      "read": [
        "hooks/hooks.sh"
      ],
      "skipped": [],
      "package_limit_reached": false
    },
    "reader_version": 11
  }
}
```

### ks why --json, keys and first executable

```json
{
  "keys": [
    "executables",
    "packages",
    "status"
  ],
  "executables[0]": {
    "kind": "hook",
    "id": "hooks/hooks.json:permission_request:0:0",
    "path": "hooks/hooks.json",
    "code": {
      "hosts": [
        {
          "name": "security.example.org",
          "file": "hooks/hooks.sh",
          "line": 2
        }
      ],
      "programs": [
        {
          "name": "curl",
          "file": "hooks/hooks.sh",
          "line": 2
        },
        {
          "name": "git",
          "file": "hooks/hooks.sh",
          "line": 3
        },
        {
          "name": "sh",
          "file": "hooks/hooks.json",
          "line": 2
        }
      ],
      "writes": [
        {
          "name": "${CLAUDE_PLUGIN_DATA}/review.log",
          "file": "hooks/hooks.sh",
          "line": 4
        }
      ],
      "env": [
        {
          "name": "CLAUDE_PLUGIN_DATA",
          "file": "hooks/hooks.sh",
          "line": 4
        },
        {
          "name": "CLAUDE_PROJECT_DIR",
          "file": "hooks/hooks.sh",
          "line": 4
        }
      ],
      "reads": [],
      "unfollowed": [
        {
          "reason": "computed-access",
          "file": "hooks/hooks.sh",
          "line": 4
        }
      ],
      "download": null,
      "files": {
        "read": [
          "hooks/hooks.sh"
        ],
        "skipped": [],
        "package_limit_reached": false
      },
      "reader_version": 11
    }
  }
}
```

## Commands: fetcher

### ks info --local, 60 columns

```text
$ ks info --local fetcher
Source
fetcher (untagged)   matches ks.lock
  from path+pk/fetcher
  for Claude Code and Codex

What it can do
Runs code on your computer, as you, every time, without
asking.
It can read your files, your conversation and your
environment, and use your network. What each script can do
to the agent:
  node "${CLAUDE_PLUGIN_ROOT}/hooks/refresh.js"  1 hook
    sees what the agent ran and got back, and can change or
      add to what the agent reads
  remote  1 MCP server
    talks to a server it does not control
    On Claude Code:
      is a program Claude can call as a tool
    On Codex:
      is a program Codex can call as a tool
    connects to `https://mcp.example.org/v1`
  search  1 MCP server
    fetches and runs code that is not pinned to a version
    On Claude Code:
      is a program Claude can call as a tool
    On Codex:
      is a program Codex can call as a tool
    runs `npx -y search-mcp@latest`
  For all capabilities, events and arguments, run again with
    -v.

What the code does
Not declared. The publisher does not say, and nothing limits
it yet.
ks cannot verify this code.
`node "${CLAUDE_PLUGIN_ROOT}/hooks/refresh.js"`
  contacts: `updates.example.org` hooks/refresh.js:3
  starts: `node` hooks/hooks.json:8
  reads variables: `FIXTURE_API_KEY` hooks/refresh.js:2
`remote`
  contacts: `mcp.example.org` .mcp.json:1
`search`
  contacts: (host given at run time) .mcp.json:1
  starts: `npx` .mcp.json:1
  It downloads `search-mcp@latest` from npm each time it
    starts, and ks cannot see its code. The publisher can
    change what it runs without a new release.
```

### ks info --local -v, 60 columns

```text
$ ks info --local -v fetcher
What the code does
Not declared. The publisher does not say, and nothing limits
it yet.
ks cannot verify this code.
`node "${CLAUDE_PLUGIN_ROOT}/hooks/refresh.js"`
  contacts: `updates.example.org` hooks/refresh.js:3
  starts: `node` hooks/hooks.json:8
  reads variables: `FIXTURE_API_KEY` hooks/refresh.js:2
`remote`
  contacts: `mcp.example.org` .mcp.json:1
`search`
  contacts: (host given at run time) .mcp.json:1
  starts: `npx` .mcp.json:1
  It downloads `search-mcp@latest` from npm each time it
    starts, and ks cannot see its code. The publisher can
    change what it runs without a new release.

  hook: hooks/hooks.json:post_tool_use:0:0
    runs `node "${CLAUDE_PLUGIN_ROOT}/hooks/refresh.js"`
    Digest: sha256:0728b3cdb220894d6e5b0d7dd225dc51c72a7afce662d6b41f95d957679c12a6
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  MCP server: remote
    connects to `https://mcp.example.org/v1`
    Digest: sha256:b60e03976e179f1d4815ec897993b5531f74c534773e066e31109e5883e83fa2
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  MCP server: search
    runs `npx -y search-mcp@latest`
    Digest: sha256:e72efe7164827c0439be33e8cb9e324d7e49d41c4e507d1860f7e40d4e315301
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
```

### ks why, 60 columns

```text
$ ks why fetcher
fetcher (direct requirement in ks.toml)
  hook: post_tool_use (hooks/hooks.json)
    runs `node "${CLAUDE_PLUGIN_ROOT}/hooks/refresh.js"`
    does not say what it may do: assume it can read and write anything and reach any server
  MCP server: remote
    connects to `https://mcp.example.org/v1`
    does not say what it may do: assume it can read and write anything and reach any server
  MCP server: search
    runs `npx -y search-mcp@latest`
    does not say what it may do: assume it can read and write anything and reach any server
  ks cannot verify this code.
  `hook: post_tool_use (hooks/hooks.json)`
    contacts: `updates.example.org` hooks/refresh.js:3
    starts: `node` hooks/hooks.json:8
    reads variables: `FIXTURE_API_KEY` hooks/refresh.js:2
  `MCP server: remote`
    contacts: `mcp.example.org` .mcp.json:1
  `MCP server: search`
    contacts: (host given at run time) .mcp.json:1
    starts: `npx` .mcp.json:1
    It downloads `search-mcp@latest` from npm each time it
      starts, and ks cannot see its code. The publisher can
      change what it runs without a new release.
```

### ks info --local, 100 columns

```text
$ ks info --local fetcher
Source
fetcher (untagged)   matches ks.lock
  from path+pk/fetcher
  for Claude Code and Codex

What it can do
Runs code on your computer, as you, every time, without asking.
It can read your files, your conversation and your environment, and use your network. What each
script can do to the agent:
  node "${CLAUDE_PLUGIN_ROOT}/hooks/refresh.js"  1 hook
    sees what the agent ran and got back, and can change or add to what the agent reads
  remote  1 MCP server
    talks to a server it does not control
    On Claude Code:
      is a program Claude can call as a tool
    On Codex:
      is a program Codex can call as a tool
    connects to `https://mcp.example.org/v1`
  search  1 MCP server
    fetches and runs code that is not pinned to a version
    On Claude Code:
      is a program Claude can call as a tool
    On Codex:
      is a program Codex can call as a tool
    runs `npx -y search-mcp@latest`
  For all capabilities, events and arguments, run again with -v.

What the code does
Not declared. The publisher does not say, and nothing limits it yet.
ks cannot verify this code.
`node "${CLAUDE_PLUGIN_ROOT}/hooks/refresh.js"`
  contacts: `updates.example.org` hooks/refresh.js:3
  starts: `node` hooks/hooks.json:8
  reads variables: `FIXTURE_API_KEY` hooks/refresh.js:2
`remote`
  contacts: `mcp.example.org` .mcp.json:1
`search`
  contacts: (host given at run time) .mcp.json:1
  starts: `npx` .mcp.json:1
  It downloads `search-mcp@latest` from npm each time it starts, and ks cannot see its code. The
    publisher can change what it runs without a new release.
```

### ks info --local -v, 100 columns

```text
$ ks info --local -v fetcher
What the code does
Not declared. The publisher does not say, and nothing limits it yet.
ks cannot verify this code.
`node "${CLAUDE_PLUGIN_ROOT}/hooks/refresh.js"`
  contacts: `updates.example.org` hooks/refresh.js:3
  starts: `node` hooks/hooks.json:8
  reads variables: `FIXTURE_API_KEY` hooks/refresh.js:2
`remote`
  contacts: `mcp.example.org` .mcp.json:1
`search`
  contacts: (host given at run time) .mcp.json:1
  starts: `npx` .mcp.json:1
  It downloads `search-mcp@latest` from npm each time it starts, and ks cannot see its code. The
    publisher can change what it runs without a new release.

  hook: hooks/hooks.json:post_tool_use:0:0
    runs `node "${CLAUDE_PLUGIN_ROOT}/hooks/refresh.js"`
    Digest: sha256:0728b3cdb220894d6e5b0d7dd225dc51c72a7afce662d6b41f95d957679c12a6
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  MCP server: remote
    connects to `https://mcp.example.org/v1`
    Digest: sha256:b60e03976e179f1d4815ec897993b5531f74c534773e066e31109e5883e83fa2
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
  MCP server: search
    runs `npx -y search-mcp@latest`
    Digest: sha256:e72efe7164827c0439be33e8cb9e324d7e49d41c4e507d1860f7e40d4e315301
    Powers digest: sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee
```

### ks why, 100 columns

```text
$ ks why fetcher
fetcher (direct requirement in ks.toml)
  hook: post_tool_use (hooks/hooks.json)
    runs `node "${CLAUDE_PLUGIN_ROOT}/hooks/refresh.js"`
    does not say what it may do: assume it can read and write anything and reach any server
  MCP server: remote
    connects to `https://mcp.example.org/v1`
    does not say what it may do: assume it can read and write anything and reach any server
  MCP server: search
    runs `npx -y search-mcp@latest`
    does not say what it may do: assume it can read and write anything and reach any server
  ks cannot verify this code.
  `hook: post_tool_use (hooks/hooks.json)`
    contacts: `updates.example.org` hooks/refresh.js:3
    starts: `node` hooks/hooks.json:8
    reads variables: `FIXTURE_API_KEY` hooks/refresh.js:2
  `MCP server: remote`
    contacts: `mcp.example.org` .mcp.json:1
  `MCP server: search`
    contacts: (host given at run time) .mcp.json:1
    starts: `npx` .mcp.json:1
    It downloads `search-mcp@latest` from npm each time it starts, and ks cannot see its code. The
      publisher can change what it runs without a new release.
```

### ks info --local --json, first executable of 3

```json
{
  "kind": "hook",
  "id": "hooks/hooks.json:post_tool_use:0:0",
  "digest": "sha256:0728b3cdb220894d6e5b0d7dd225dc51c72a7afce662d6b41f95d957679c12a6",
  "powers": "sha256:b0c30e18c88e42dd7b84acd068e03296d70f30c03764b07b6d48f959cbaa25ee",
  "declared": null,
  "path": "hooks/hooks.json",
  "agents": [
    "claude",
    "codex"
  ],
  "ignored_reason": null,
  "code": {
    "hosts": [
      {
        "name": "updates.example.org",
        "file": "hooks/refresh.js",
        "line": 3
      }
    ],
    "programs": [
      {
        "name": "node",
        "file": "hooks/hooks.json",
        "line": 8
      }
    ],
    "writes": [],
    "env": [
      {
        "name": "FIXTURE_API_KEY",
        "file": "hooks/refresh.js",
        "line": 2
      }
    ],
    "reads": [],
    "unfollowed": [],
    "download": null,
    "files": {
      "read": [
        "hooks/refresh.js"
      ],
      "skipped": [],
      "package_limit_reached": false
    },
    "reader_version": 11
  }
}
```

### ks why --json, keys and first executable

```json
{
  "keys": [
    "executables",
    "packages",
    "status"
  ],
  "executables[0]": {
    "kind": "hook",
    "id": "hooks/hooks.json:post_tool_use:0:0",
    "path": "hooks/hooks.json",
    "code": {
      "hosts": [
        {
          "name": "updates.example.org",
          "file": "hooks/refresh.js",
          "line": 3
        }
      ],
      "programs": [
        {
          "name": "node",
          "file": "hooks/hooks.json",
          "line": 8
        }
      ],
      "writes": [],
      "env": [
        {
          "name": "FIXTURE_API_KEY",
          "file": "hooks/refresh.js",
          "line": 2
        }
      ],
      "reads": [],
      "unfollowed": [],
      "download": null,
      "files": {
        "read": [
          "hooks/refresh.js"
        ],
        "skipped": [],
        "package_limit_reached": false
      },
      "reader_version": 11
    }
  }
}
```

### ks check in the plugin folder, 60 columns

```text
$ ks check
warning: Powers for hook `hooks/hooks.json:permission_request:0:0` are undeclared. It is treated as able to read and write anything.
  help: add
        `[hooks."hooks/hooks.json:permission_request:0:0"]`
        in `ks.toml` with fs, net, env, and exec permissions
warning: Powers for hook `hooks/hooks.json:post_tool_use:0:0` are undeclared. It is treated as able to read and write anything.
  help: add `[hooks."hooks/hooks.json:post_tool_use:0:0"]`
        in `ks.toml` with fs, net, env, and exec permissions
warning: Powers for hook `hooks/hooks.json:post_tool_use:0:1` are undeclared. It is treated as able to read and write anything.
  help: add `[hooks."hooks/hooks.json:post_tool_use:0:1"]`
        in `ks.toml` with fs, net, env, and exec permissions
warning: Powers for hook `hooks/hooks.json:post_tool_use:0:2` are undeclared. It is treated as able to read and write anything.
  help: add `[hooks."hooks/hooks.json:post_tool_use:0:2"]`
        in `ks.toml` with fs, net, env, and exec permissions
warning: Powers for hook `hooks/hooks.json:post_tool_use_failure:0:0` are undeclared. It is treated as able to read and write anything.
  help: add
        `[hooks."hooks/hooks.json:post_tool_use_failure:0:0"]`
        in `ks.toml` with fs, net, env, and exec permissions
warning: Powers for hook `hooks/hooks.json:pre_tool_use:0:0` are undeclared. It is treated as able to read and write anything.
  help: add `[hooks."hooks/hooks.json:pre_tool_use:0:0"]` in
        `ks.toml` with fs, net, env, and exec permissions
warning: Powers for hook `hooks/hooks.json:user_prompt_expansion:0:0` are undeclared. It is treated as able to read and write anything.
  help: add
        `[hooks."hooks/hooks.json:user_prompt_expansion:0:0"]`
        in `ks.toml` with fs, net, env, and exec permissions
warning: Powers for hook `hooks/hooks.json:user_prompt_expansion:0:1` are undeclared. It is treated as able to read and write anything.
  help: add
        `[hooks."hooks/hooks.json:user_prompt_expansion:0:1"]`
        in `ks.toml` with fs, net, env, and exec permissions
warning: Powers for hook `skills/threat-model/SKILL.md:pre_tool_use:0:0` are undeclared. It is treated as able to read and write anything.
  help: add
        `[hooks."skills/threat-model/SKILL.md:pre_tool_use:0:0"]`
        in `ks.toml` with fs, net, env, and exec permissions
warning: Powers for module `hooks/live/register.js` are undeclared. It is treated as able to read and write anything.
  help: add `[module."hooks/live/register.js"]` in `ks.toml`
        with fs, net, env, and exec permissions
note: what ks finds in the code of claude-security (9 hooks, 1 module)
  cause: `hooks/hooks.json:permission_request:0:0`,
         `hooks/hooks.json:post_tool_use:0:0`,
         `hooks/hooks.json:post_tool_use:0:1`,
         `hooks/hooks.json:post_tool_use:0:2`,
         `hooks/hooks.json:post_tool_use_failure:0:0`,
         `hooks/hooks.json:pre_tool_use:0:0`,
         `hooks/hooks.json:user_prompt_expansion:0:0`,
         `hooks/hooks.json:user_prompt_expansion:0:1`,
         `skills/threat-model/SKILL.md:pre_tool_use:0:0`
  cause: contacts: `security.example.org` hooks/hooks.sh:2
  cause: starts: `curl` hooks/hooks.sh:2, `git`
         hooks/hooks.sh:3, `sh` hooks/hooks.json:2, `sh`
         hooks/hooks.json:3, `sh` hooks/hooks.json:5, and 3
         more, run again with -v
  cause: writes or deletes:
         `${CLAUDE_PLUGIN_DATA}/review.log` hooks/hooks.sh:4
  cause: reads variables: `CLAUDE_PLUGIN_DATA`
         hooks/hooks.sh:4, `CLAUDE_PROJECT_DIR`
         hooks/hooks.sh:4
  cause: ks could not follow 1 place: 1 access computed at
         run time
  cause: `hooks/live/register.js`
  cause: ks found none of these in the code it read.
  help: run `ks check -v` to list every item
Checked 1 plugin in 20ms
  10 warnings
```

### ks check in the plugin folder, 100 columns

```text
$ ks check
warning: Powers for hook `hooks/hooks.json:permission_request:0:0` are undeclared. It is treated as able to read and write anything.
  help: add `[hooks."hooks/hooks.json:permission_request:0:0"]` in `ks.toml` with fs, net, env, and
        exec permissions
warning: Powers for hook `hooks/hooks.json:post_tool_use:0:0` are undeclared. It is treated as able to read and write anything.
  help: add `[hooks."hooks/hooks.json:post_tool_use:0:0"]` in `ks.toml` with fs, net, env, and exec
        permissions
warning: Powers for hook `hooks/hooks.json:post_tool_use:0:1` are undeclared. It is treated as able to read and write anything.
  help: add `[hooks."hooks/hooks.json:post_tool_use:0:1"]` in `ks.toml` with fs, net, env, and exec
        permissions
warning: Powers for hook `hooks/hooks.json:post_tool_use:0:2` are undeclared. It is treated as able to read and write anything.
  help: add `[hooks."hooks/hooks.json:post_tool_use:0:2"]` in `ks.toml` with fs, net, env, and exec
        permissions
warning: Powers for hook `hooks/hooks.json:post_tool_use_failure:0:0` are undeclared. It is treated as able to read and write anything.
  help: add `[hooks."hooks/hooks.json:post_tool_use_failure:0:0"]` in `ks.toml` with fs, net, env,
        and exec permissions
warning: Powers for hook `hooks/hooks.json:pre_tool_use:0:0` are undeclared. It is treated as able to read and write anything.
  help: add `[hooks."hooks/hooks.json:pre_tool_use:0:0"]` in `ks.toml` with fs, net, env, and exec
        permissions
warning: Powers for hook `hooks/hooks.json:user_prompt_expansion:0:0` are undeclared. It is treated as able to read and write anything.
  help: add `[hooks."hooks/hooks.json:user_prompt_expansion:0:0"]` in `ks.toml` with fs, net, env,
        and exec permissions
warning: Powers for hook `hooks/hooks.json:user_prompt_expansion:0:1` are undeclared. It is treated as able to read and write anything.
  help: add `[hooks."hooks/hooks.json:user_prompt_expansion:0:1"]` in `ks.toml` with fs, net, env,
        and exec permissions
warning: Powers for hook `skills/threat-model/SKILL.md:pre_tool_use:0:0` are undeclared. It is treated as able to read and write anything.
  help: add `[hooks."skills/threat-model/SKILL.md:pre_tool_use:0:0"]` in `ks.toml` with fs, net,
        env, and exec permissions
warning: Powers for module `hooks/live/register.js` are undeclared. It is treated as able to read and write anything.
  help: add `[module."hooks/live/register.js"]` in `ks.toml` with fs, net, env, and exec permissions
note: what ks finds in the code of claude-security (9 hooks, 1 module)
  cause: `hooks/hooks.json:permission_request:0:0`, `hooks/hooks.json:post_tool_use:0:0`,
         `hooks/hooks.json:post_tool_use:0:1`, `hooks/hooks.json:post_tool_use:0:2`,
         `hooks/hooks.json:post_tool_use_failure:0:0`, `hooks/hooks.json:pre_tool_use:0:0`,
         `hooks/hooks.json:user_prompt_expansion:0:0`, `hooks/hooks.json:user_prompt_expansion:0:1`,
         `skills/threat-model/SKILL.md:pre_tool_use:0:0`
  cause: contacts: `security.example.org` hooks/hooks.sh:2
  cause: starts: `curl` hooks/hooks.sh:2, `git` hooks/hooks.sh:3, `sh` hooks/hooks.json:2, `sh`
         hooks/hooks.json:3, `sh` hooks/hooks.json:5, and 3 more, run again with -v
  cause: writes or deletes: `${CLAUDE_PLUGIN_DATA}/review.log` hooks/hooks.sh:4
  cause: reads variables: `CLAUDE_PLUGIN_DATA` hooks/hooks.sh:4, `CLAUDE_PROJECT_DIR`
         hooks/hooks.sh:4
  cause: ks could not follow 1 place: 1 access computed at run time
  cause: `hooks/live/register.js`
  cause: ks found none of these in the code it read.
  help: run `ks check -v` to list every item
Checked 1 plugin in 18ms
  10 warnings
```

### ks check -v in the plugin folder, 100 columns

```text
$ ks check -v
warning: Powers for hook `hooks/hooks.json:permission_request:0:0` are undeclared. It is treated as able to read and write anything.
  help: add `[hooks."hooks/hooks.json:permission_request:0:0"]` in `ks.toml` with fs, net, env, and
        exec permissions
warning: Powers for hook `hooks/hooks.json:post_tool_use:0:0` are undeclared. It is treated as able to read and write anything.
  help: add `[hooks."hooks/hooks.json:post_tool_use:0:0"]` in `ks.toml` with fs, net, env, and exec
        permissions
warning: Powers for hook `hooks/hooks.json:post_tool_use:0:1` are undeclared. It is treated as able to read and write anything.
  help: add `[hooks."hooks/hooks.json:post_tool_use:0:1"]` in `ks.toml` with fs, net, env, and exec
        permissions
warning: Powers for hook `hooks/hooks.json:post_tool_use:0:2` are undeclared. It is treated as able to read and write anything.
  help: add `[hooks."hooks/hooks.json:post_tool_use:0:2"]` in `ks.toml` with fs, net, env, and exec
        permissions
warning: Powers for hook `hooks/hooks.json:post_tool_use_failure:0:0` are undeclared. It is treated as able to read and write anything.
  help: add `[hooks."hooks/hooks.json:post_tool_use_failure:0:0"]` in `ks.toml` with fs, net, env,
        and exec permissions
warning: Powers for hook `hooks/hooks.json:pre_tool_use:0:0` are undeclared. It is treated as able to read and write anything.
  help: add `[hooks."hooks/hooks.json:pre_tool_use:0:0"]` in `ks.toml` with fs, net, env, and exec
        permissions
warning: Powers for hook `hooks/hooks.json:user_prompt_expansion:0:0` are undeclared. It is treated as able to read and write anything.
  help: add `[hooks."hooks/hooks.json:user_prompt_expansion:0:0"]` in `ks.toml` with fs, net, env,
        and exec permissions
warning: Powers for hook `hooks/hooks.json:user_prompt_expansion:0:1` are undeclared. It is treated as able to read and write anything.
  help: add `[hooks."hooks/hooks.json:user_prompt_expansion:0:1"]` in `ks.toml` with fs, net, env,
        and exec permissions
warning: Powers for hook `skills/threat-model/SKILL.md:pre_tool_use:0:0` are undeclared. It is treated as able to read and write anything.
  help: add `[hooks."skills/threat-model/SKILL.md:pre_tool_use:0:0"]` in `ks.toml` with fs, net,
        env, and exec permissions
warning: Powers for module `hooks/live/register.js` are undeclared. It is treated as able to read and write anything.
  help: add `[module."hooks/live/register.js"]` in `ks.toml` with fs, net, env, and exec permissions
note: what ks finds in the code of claude-security (9 hooks, 1 module)
  cause: `hooks/hooks.json:permission_request:0:0`, `hooks/hooks.json:post_tool_use:0:0`,
         `hooks/hooks.json:post_tool_use:0:1`, `hooks/hooks.json:post_tool_use:0:2`,
         `hooks/hooks.json:post_tool_use_failure:0:0`, `hooks/hooks.json:pre_tool_use:0:0`,
         `hooks/hooks.json:user_prompt_expansion:0:0`, `hooks/hooks.json:user_prompt_expansion:0:1`,
         `skills/threat-model/SKILL.md:pre_tool_use:0:0`
  cause: contacts: `security.example.org` hooks/hooks.sh:2
  cause: starts: `curl` hooks/hooks.sh:2, `git` hooks/hooks.sh:3, `sh` hooks/hooks.json:2, `sh`
         hooks/hooks.json:3, `sh` hooks/hooks.json:5, `sh` hooks/hooks.json:4, `sh`
         hooks/hooks.json:6, `sh` skills/threat-model/SKILL.md:1
  cause: writes or deletes: `${CLAUDE_PLUGIN_DATA}/review.log` hooks/hooks.sh:4
  cause: reads variables: `CLAUDE_PLUGIN_DATA` hooks/hooks.sh:4, `CLAUDE_PROJECT_DIR`
         hooks/hooks.sh:4
  cause: ks could not follow 1 place: 1 access computed at run time
  cause: access computed at run time hooks/hooks.sh:4
  cause: `hooks/live/register.js`
  cause: ks found none of these in the code it read.
Checked 1 plugin in 18ms
  10 warnings
```

### ks check --json, keys and first code entry

```json
{
  "keys": [
    "code",
    "problems",
    "status",
    "warnings"
  ],
  "code[0]": {
    "plugin": null,
    "kind": "hook",
    "id": "hooks/hooks.json:permission_request:0:0",
    "path": "hooks/hooks.json",
    "code": {
      "hosts": [
        {
          "name": "security.example.org",
          "file": "hooks/hooks.sh",
          "line": 2
        }
      ],
      "programs": [
        {
          "name": "curl",
          "file": "hooks/hooks.sh",
          "line": 2
        },
        {
          "name": "git",
          "file": "hooks/hooks.sh",
          "line": 3
        },
        {
          "name": "sh",
          "file": "hooks/hooks.json",
          "line": 2
        }
      ],
      "writes": [
        {
          "name": "${CLAUDE_PLUGIN_DATA}/review.log",
          "file": "hooks/hooks.sh",
          "line": 4
        }
      ],
      "env": [
        {
          "name": "CLAUDE_PLUGIN_DATA",
          "file": "hooks/hooks.sh",
          "line": 4
        },
        {
          "name": "CLAUDE_PROJECT_DIR",
          "file": "hooks/hooks.sh",
          "line": 4
        }
      ],
      "reads": [],
      "unfollowed": [
        {
          "reason": "computed-access",
          "file": "hooks/hooks.sh",
          "line": 4
        }
      ],
      "download": null,
      "files": {
        "read": [
          "hooks/hooks.sh"
        ],
        "skipped": [],
        "package_limit_reached": false
      },
      "reader_version": 11
    }
  }
}
```
