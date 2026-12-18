# Repeated migration rehearsal

This historical transcript records earlier prompt wording. See [the sync reference](../sync.md#executable-part-approvals) for the current trust review and picker.

<!-- diataxis: reference -->

| Run | Wall time | Git processes | One-minute load, start to end |
| --- | ---: | ---: | --- |
| Repeated rehearsal, adopt dry run | 103.15 s | 616 | 52.80 to 71.89 |
| Repeated rehearsal, real adopt | 278.07 s | 610 | 71.89 to 68.06 |
| First rehearsal, adopt dry run | 265 s | 953 | About 20 |
| First rehearsal, real adopt | 712 s | 1,127 | About 30 |
| Adopt-speed proof, dry run | 71.72 s | 556 | 42.15 to 34.34 |
| Adopt-speed proof, real adopt (exit 1) | 161.05 s | 550 | 31.71 to 36.26 |
| Earlier rehearsal (`af4a6bf`), adopt dry run | 78.25 s | 616 | 28.64 to 33.12 |
| Earlier rehearsal (`af4a6bf`), real adopt | 165.93 s | 610 | 32.55 to 31.49 |

This run was at one-minute loads of about 50 to 70, against about 35 to 42
in the [adopt-speed proof](adopt-speed.md) and about 20 to 30 in the first
rehearsal. The wall times are not a like-for-like comparison. Git process
counts are the fair comparison. This run's Git Trace2 starts and the
adopt-speed proof's wrapper counts both cover Git processes started by `ks`.
This run made 60 more in each adopt command, 616 against 556 and 610 against
550. We did not find out why. On `af4a6bf`, before PR #101, the same adopt
route made the same counts at roughly half the load and took less time. That is consistent
with a load effect on wall time. The earlier rehearsal stopped at Doctor on
the install route.

The skill frontmatter hook run (b) did not run because scratch Claude Code
had no login.

Recorded on macOS on December 17, 2026 with Claude Code 2.1.349 and Codex
0.170.0. The release build was `c320a29dd396cc38259a2c6ad24fc1538b789917`,
which includes PRs #97, #99, #100, and #101. The confirmation prompts in this
transcript show the wording at `c320a29`. This build includes issue #77
(landed as PR #92). The prompt will be recorded again after issue #80 (open)
lands. The transcript uses the script as committed at `17c6877`.

Each route started in a separate scratch `HOME` with its own config, state,
and cache directories. The legacy installer populated both homes with 17
Claude Code and 16 Codex native copies. The local marketplace checkout was
`3e59a3e` and the installer checkout was `9c8089b`. The [script](../../proof/rehearsal.sh)
printed scratch `HOME` for each command and checked the real home's agent config
hashes and plugin directory counts. It used the physical macOS path after an
earlier smoke run hit an ownership mismatch between `/var` and `/private/var`.
That mismatch did not recur. The script uses public repositories on GitHub.
The abridged excerpts mark omitted lines with `...`, shorten machine paths,
and show `example.org` in place of hostnames. The raw and sanitized full run
transcripts are not committed. The scratch directory holds uncommitted
per-command output (`command-N.log`), home audits (`audit-N.log`), and Git
Trace2 events (`command-N.git.json`).

## Adopt route

The earlier [adopt-speed proof](adopt-speed.md) exited 1 when verification
expected a managed Codex copy of `code-simplifier`. The package only contains
agent definitions, which Codex cannot load. With PR #100, adopt installed the
Claude Code copy and kept the native Codex copy.

```text
$ ks adopt -g --dry-run
...
  Finding native plugins  0s
...
code-simplifier@doyled-it-skills   Codex, user scope, 1.0.0
    from    https://example.org/doyled-it/doyled-it-skills
    note    not adopted: Codex cannot load this plugin's agent definitions. The native copy was
            kept.
...
note: 1 plugin copy not adopted (reasons above)
[exit 0, 103.15 s]
...
Git processes: 616
Progress redraws captured: 247
...

$ ks adopt -g
...
Adopt 17 packages (32 plugin copies) with the version or revision changes shown above? [y/N] y
...
  Removing native copies  32 of 32  workspace-skills  codex plugin marketplace  277s
note: 1 agent definition in skill-craft is Claude Code only
warning: restart Claude Code to stop the removed plugins
warning: restart Codex to stop the removed plugins
note: Claude Code rejects the name claude-md-management for a plugin outside its own marketplace; ks checked the rest of the manifest and the plugin files
note: Claude Code rejects the name claude-security for a plugin outside its own marketplace; ks checked the rest of the manifest and the plugin files
note: Reinstall journal: <scratch>/adopt/state/adopt-journal.jsonl
note: Unused marketplace doyled-it-skills in Claude Code. To remove it, run `claude plugin marketplace remove doyled-it-skills`.
note: 1 plugin copy not adopted (reasons above)
Adopted 17 packages
Removed 32 native copies
[exit 0, 278.07 s]
...
Git processes: 610
Progress redraws captured: 541
...
```

The adopted manifest declared `roadmap = { marketplace = "doyled-it-skills" }`.
The lock recorded `90bd784f0d787ec2fa92c26b1cbfe450caa25622` for it. `ks doctor -g`
reported `No problems found`. `ks outdated -g` listed the locked revisions,
and `ks lock --locked` exited 0. `ks update -g` found no newer commit and
reported `No package changes`, so it did not exercise a real update.

Claude Code's load probe reported `claude-security@ks-global` 0.13.1 and
`claude-md-management@ks-global` 1.0.0. That confirmed the two managed plugins
loaded even though the manifest validator reserves their names. The separate
print-mode probe returned `Not logged in · Please run /login` and exit 1.
The skill frontmatter hook run (b) was skipped because there was no login
under scratch `HOME`. No credentials were copied.

## Install-then-remove route

The first `ks add` declared the marketplace. Five more calls added the
other roots using its alias. Those calls wrote the manifest in a separate
scope with no agents on `PATH`. The rehearsal copied the manifest to the
install scope, then ran `ks lock -g` and `ks sync -g` with all native copies
still present.

```text
$ ks lock -g
...
Locked 17 packages in 37.15s
[exit 0, 37.34 s]
...
Progress redraws captured: 102
...

$ ks sync -g
...
Installed 17 packages in 53.70s
warning: restart Claude Code to load the changes
note: 3 hooks in claude-security do not run on Codex (-v lists them)
  cause: Codex 0.170.0 has no post tool use failure hook (1 hook)
  cause: Codex 0.170.0 has no user prompt expansion hook (2 hooks)
note: 17 agent definitions in claude-security are Claude Code only
note: 1 agent definition in skill-craft is Claude Code only
warning: restart Codex to load the changes
note: 1 agent definition in code-simplifier is Claude Code only. code-simplifier is not installed for Codex
[exit 0, 54.24 s]
...
Progress redraws captured: 104
...

$ ks doctor -g
...
Global scope
note: 3 hooks in claude-security do not run on Codex (-v lists them)
  cause: Codex 0.170.0 has no post tool use failure hook (1 hook)
  cause: Codex 0.170.0 has no user prompt expansion hook (2 hooks)
note: code-simplifier is not installed for Codex: it only has agent definitions, which Codex does not load
Machine-wide checks
...
... 32 warnings: in Codex or Claude, the same name is installed outside ks and in ks
note: agent versions: Claude Code 2.1.349 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
[exit 0, 31.89 s]
...
Progress redraws captured: 40
...
```

Before PR #101, Doctor exited 1 on these three hooks. The install review now
excludes them from the Codex target. The hooks remain available to Claude
Code. Doctor explains the compatibility difference and exits 0.

All 33 native removals exited 0. This route explicitly removed the native Codex
`code-simplifier` copy even though Codex had no managed replacement. The
subsequent `ks update -g` found no newer commit and reported `No package
changes`, so it did not exercise a real update.

### Hook files at the final locked commits

The hook-file key scan (a) examined four hook files among the 17 locked
packages, including files named in plugin manifests. This is the complete
list of keys beyond `hooks` and `description`.

| Plugin | File | Key |
| --- | --- | --- |
| `claude-security` | `hooks/hooks.json` | `modules` |

The earlier scan found the same key. It is a Claude Code module declaration.
PR #99 resolved its `./live/register.js` entry relative to the hook file, so
`claude-security` now passes lock and sync. The review reported
`module: hooks/live/register.js loads code into Claude Code (for Claude Code)`.

## First rehearsal, now

| Finding | Result in this rehearsal | Fix |
| --- | --- | --- |
| 1. Hooks reported as missing on a healthy Codex install | Fixed for these packages. Doctor replaced three `claude-security` errors with one compatibility note and exited 0. | #90, #99, #101 |
| 2. Untagged Codex copies skipped | Fixed for eligible copies. Adopt exited 0 and removed 32 native copies across both agents. It kept the agent-only Codex copy by design. | #89, #100 |
| 3. Reserved `claude-*` names blocked adoption | Fixed. The gate reported the reserved-name exceptions, and the load probe listed both managed plugins. | #89 |
| 4. Adopt pinned future updates | Fixed in the manifest. `roadmap` had a marketplace declaration with no pin, its commit stayed in `ks.lock`, and `ks lock --locked` passed. No newer commit was available in this run. | #89 |
| 5. Marketplace build dropped fields | Not exercised by this data. Covered by the [regression tests](../../crates/knacksack/tests/marketplace.rs). The rebuild reported `Wrote 0 files, 24 unchanged` and the catalog diff exited 0. The rehearsal catalog had no entry `category`, `author`, or `dependencies` fields. | #88 |
| 6. Long waits were silent | Fixed. The adopt PTY captured 247 dry-run and 541 real-run redraws. Git counts fell from 953 to 616 for dry adopt and from 1,127 to 610 for real adopt. Different loads make the wall times unsuitable for a like-for-like comparison. | #93, #97 |
| 7. Adopt summary mixed packages and copies | Fixed. `Adopted 17 packages` and `Removed 32 native copies` followed the summary of the one copy kept. | #94, #100 |
| 8. An unpushed marketplace could not be used | Fixed. With `local = { path = "../marketplace" }`, `ks lock` reported `Locked 7 packages`. | #95 |
| 9. Adding a marketplace required hand editing | Fixed. `ks add --marketplace alias=url` wrote the marketplace and first dependency. The remaining `add` calls used the alias. | #94 |
| 10. Repeated install and Doctor warnings | Partly fixed. Agent-definition and unsupported-hook notices are grouped. Doctor still printed 32 same-name warnings while both installation sets were present. | #94, #101 |
| 11. Advice dropped mixed-component plugins | Fixed. `ks check` said `the plugin still installs on Codex` for `skill-craft` and exited 0. | #94 |
| 12. Trust wording repeated broad powers warnings | Open. `does not say what it may do` still repeats for parts with undeclared powers. | Issue #77 (landed as PR #92), issue #80 (open) |
| 13. Removal warned about the previous version's hooks | Fixed. Both adopt and managed removal said `restart Claude Code to stop the removed plugins`, with an equivalent Codex warning. | #94 |
| 14. Live session mtimes drowned out the home audit | Fixed. The informational list still contained entries. Only the config hashes and directory counts determine pass or fail. | #94 |

## What read badly, and what changed

1. **Fixed in this run.** `Codex does not match what ks installed` used to
   repeat with raw hook IDs. The grouped note names `claude-security` and
   counts the unsupported event types. Verbose output can list the hooks.
2. **Fixed in this run.** `restart Codex first and check again` no longer
   appears as a cause for these unsupported events. Neither a restart nor
   `ks doctor -g --fix` would add support for the events.
3. **Open.** `the same name is installed outside ks and in ks` appeared 32
   times while the two sets coexisted. Count duplicates by agent and put the
   per-package details in verbose output.
4. **Open.** `local edits could not be checked because the native and selected
   versions could not be matched` repeated in both adopt previews. Report the
   count once and keep the per-copy details available.
5. **Open.** `It has no loaded-plugin query` describes an internal interface.
   Say that `ks` checked the files but could not confirm what Claude Code loaded.
6. **Open.** `mcp-server-dev ... user scope, local` and the compound version
   label such as `03ee161f621d-c616a5e9` leave the source unclear. Label the
   installed source or revision explicitly.
7. **Open.** `Installed 0 packages` followed manifest edits with no eligible
   agent. Say that the manifest and lock were written and no agent was available.
8. **Open from the earlier attempt.** `For more information, try '--help'.`
   after the multi-package rejection points at generic usage. The harness now
   calls `add` once per package. The validation message could show a valid example.
9. **Open.** A progress line clipped the argument `workspace-skills` while
   showing the same package in the status label. Keep the complete label and
   omit the clipped command argument.
10. **Open.** `does not say what it may do` repeats for each undeclared part.
    Group the common warning under its package and keep each part visible.

## Command ledger and real-home audits

Both route summaries printed
`PASS: agent config hashes and plugin directory counts match`. All 76
per-command audits passed. The audit hashes the real home's agent settings,
hook configuration, and the installed-plugin and marketplace records it checks.
The Codex config hash excludes `[projects.*]` trust tables, which other live
sessions update. The directory counts prune `.in_use`, `synced`, and `store`.

The informational mtime list was not empty. It included live session files
under `.claude/skills/synced`, `.claude/plugins/synced`, and
`.claude/plugins/store`, as well as Codex SQLite `-shm` and `-wal` files and
Keychains entries. The script explains that macOS touches the login keychain
during normal use. The mtime list does not determine pass or fail.

Load columns contain one-, five-, and fifteen-minute averages. Each `ks`
command that took more than two seconds has its recorded terminal redraw
count. The other commands were run directly and have no `ks` redraw count.
The three exit 1 entries are the print-mode load and login probes that reached
authentication without credentials.

### Adopt route

| Command | Exit | Seconds | Load before | Load after | Redraws | Home audit |
| --- | ---: | ---: | --- | --- | ---: | --- |
| `claude --version` | 0 | 0.10 | 63.10 / 35.82 / 29.97 | 63.10 / 35.82 / 29.97 |  | Pass |
| `codex --version` | 0 | 0.43 | 63.10 / 35.82 / 29.97 | 64.06 / 36.47 / 30.23 |  | Pass |
| `git clone --quiet <legacy-checkouts>/doyled-it-skills marketplace` | 0 | 0.37 | 64.06 / 36.47 / 30.23 | 64.06 / 36.47 / 30.23 |  | Pass |
| `git clone --quiet <legacy-checkouts>/agentic-dev-setup installer` | 0 | 0.96 | 64.06 / 36.47 / 30.23 | 64.06 / 36.47 / 30.23 |  | Pass |
| `git -C marketplace rev-parse HEAD` | 0 | 0.20 | 63.25 / 36.76 / 30.37 | 63.25 / 36.76 / 30.37 |  | Pass |
| `git -C installer rev-parse HEAD` | 0 | 0.09 | 63.25 / 36.76 / 30.37 | 63.25 / 36.76 / 30.37 |  | Pass |
| `./installer/install.sh --skip-codegraph --plugins development-loop,roadmap,nonfiction-superpowers,skill-craft,interface-craft,workspace-skills` | 0 | 142.98 | 61.79 / 36.90 / 30.46 | 49.63 / 42.26 / 33.73 |  | Pass |
| `claude plugin list --json` | 0 | 4.22 | 50.22 / 42.51 / 33.87 | 50.20 / 42.63 / 33.96 |  | Pass |
| `codex plugin list --json` | 0 | 0.20 | 51.31 / 42.98 / 34.14 | 51.31 / 42.98 / 34.14 |  | Pass |
| `ks adopt -g --dry-run` | 0 | 103.15 | 52.80 / 43.43 / 34.35 | 71.89 / 52.37 / 38.86 | 247 | Pass |
| `ks adopt -g` | 0 | 278.07 | 71.89 / 52.37 / 38.86 | 68.06 / 66.32 / 49.59 | 541 | Pass |
| `ks doctor -g` | 0 | 6.96 | 67.73 / 66.28 / 49.68 | 66.87 / 66.13 / 49.72 | 13 | Pass |
| `ks outdated -g` | 0 | 5.45 | 68.40 / 66.46 / 49.93 | 66.69 / 66.14 / 49.92 | 12 | Pass |
| `ks update -g` | 0 | 10.81 | 66.69 / 66.14 / 49.92 | 64.38 / 65.67 / 49.94 | 33 | Pass |
| `ks lock --locked` | 0 | 10.12 | 62.59 / 65.28 / 49.89 | 59.70 / 64.57 / 49.82 | 26 | Pass |
| `claude -p hello --output-format stream-json --verbose --include-hook-events` | 1 | 1.83 | 59.70 / 64.57 / 49.82 | 58.53 / 64.25 / 49.80 |  | Pass |
| `claude -p Reply with the word ready.` | 1 | 1.60 | 58.53 / 64.25 / 49.80 | 58.53 / 64.25 / 49.80 |  | Pass |

### Install-then-remove route

| Command | Exit | Seconds | Load before | Load after | Redraws | Home audit |
| --- | ---: | ---: | --- | --- | ---: | --- |
| `claude --version` | 0 | 0.06 | 54.99 / 62.88 / 49.80 | 54.99 / 62.88 / 49.80 |  | Pass |
| `codex --version` | 0 | 0.05 | 54.99 / 62.88 / 49.80 | 54.99 / 62.88 / 49.80 |  | Pass |
| `git clone --quiet <legacy-checkouts>/doyled-it-skills marketplace` | 0 | 1.26 | 53.07 / 62.35 / 49.69 | 53.07 / 62.35 / 49.69 |  | Pass |
| `git clone --quiet <legacy-checkouts>/agentic-dev-setup installer` | 0 | 0.50 | 51.38 / 61.84 / 49.59 | 51.38 / 61.84 / 49.59 |  | Pass |
| `git -C marketplace rev-parse HEAD` | 0 | 0.31 | 49.91 / 61.37 / 49.49 | 49.91 / 61.37 / 49.49 |  | Pass |
| `git -C installer rev-parse HEAD` | 0 | 0.29 | 47.60 / 60.69 / 49.32 | 47.60 / 60.69 / 49.32 |  | Pass |
| `./installer/install.sh --skip-codegraph --plugins development-loop,roadmap,nonfiction-superpowers,skill-craft,interface-craft,workspace-skills` | 0 | 137.03 | 48.11 / 60.58 / 49.35 | 58.92 / 59.52 / 50.51 |  | Pass |
| `claude plugin list --json` | 0 | 1.23 | 58.52 / 59.43 / 50.53 | 58.52 / 59.43 / 50.53 |  | Pass |
| `codex plugin list --json` | 0 | 0.17 | 58.52 / 59.43 / 50.53 | 58.52 / 59.43 / 50.53 |  | Pass |
| `ks add -g --marketplace doyled-it-skills=https://example.org/doyled-it/doyled-it-skills development-loop` | 0 | 7.22 | 56.00 / 58.89 / 50.39 | 54.40 / 58.51 / 50.30 | 20 | Pass |
| `ks add -g --marketplace doyled-it-skills roadmap` | 0 | 4.85 | 54.40 / 58.51 / 50.30 | 52.60 / 58.07 / 50.20 | 15 | Pass |
| `ks add -g --marketplace doyled-it-skills nonfiction-superpowers` | 0 | 4.66 | 52.80 / 58.02 / 50.22 | 58.10 / 59.03 / 50.63 | 14 | Pass |
| `ks add -g --marketplace doyled-it-skills skill-craft` | 0 | 7.74 | 58.10 / 59.03 / 50.63 | 59.05 / 59.22 / 50.74 | 25 | Pass |
| `ks add -g --marketplace doyled-it-skills interface-craft` | 0 | 8.24 | 56.64 / 58.71 / 50.61 | 54.41 / 58.16 / 50.51 | 23 | Pass |
| `ks add -g --marketplace doyled-it-skills workspace-skills` | 0 | 25.03 | 54.41 / 58.16 / 50.51 | 62.01 / 59.62 / 51.25 | 59 | Pass |
| `ks lock -g` | 0 | 37.34 | 62.65 / 59.79 / 51.36 | 50.47 / 57.09 / 50.72 | 102 | Pass |
| `ks sync -g` | 0 | 54.24 | 54.60 / 57.83 / 51.02 | 63.64 / 60.43 / 52.44 | 104 | Pass |
| `ks doctor -g` | 0 | 31.89 | 63.64 / 60.43 / 52.44 | 62.48 / 60.35 / 52.72 | 40 | Pass |
| `claude -p hello --output-format stream-json --verbose --include-hook-events` | 1 | 1.44 | 62.48 / 60.35 / 52.72 | 62.48 / 60.35 / 52.72 |  | Pass |
| `claude plugin uninstall claude-md-management@doyled-it-skills --scope user --keep-data` | 0 | 0.86 | 60.68 / 60.01 / 52.65 | 60.68 / 60.01 / 52.65 |  | Pass |
| `claude plugin uninstall claude-security@doyled-it-skills --scope user --keep-data` | 0 | 2.54 | 60.68 / 60.01 / 52.65 | 60.68 / 60.01 / 52.65 |  | Pass |
| `claude plugin uninstall code-review@doyled-it-skills --scope user --keep-data` | 0 | 2.09 | 58.30 / 59.53 / 52.52 | 58.30 / 59.53 / 52.52 |  | Pass |
| `claude plugin uninstall code-simplifier@doyled-it-skills --scope user --keep-data` | 0 | 1.64 | 56.91 / 59.22 / 52.45 | 56.91 / 59.22 / 52.45 |  | Pass |
| `claude plugin uninstall codegraph@doyled-it-skills --scope user --keep-data` | 0 | 2.02 | 55.64 / 58.92 / 52.38 | 55.64 / 58.92 / 52.38 |  | Pass |
| `claude plugin uninstall cross-repo-completeness@doyled-it-skills --scope user --keep-data` | 0 | 3.42 | 55.11 / 58.75 / 52.36 | 59.42 / 59.59 / 52.70 |  | Pass |
| `claude plugin uninstall development-loop@doyled-it-skills --scope user --keep-data` | 0 | 2.29 | 58.11 / 59.31 / 52.64 | 58.11 / 59.31 / 52.64 |  | Pass |
| `claude plugin uninstall interface-craft@doyled-it-skills --scope user --keep-data` | 0 | 2.72 | 56.34 / 58.92 / 52.54 | 55.27 / 58.66 / 52.49 |  | Pass |
| `claude plugin uninstall mcp-server-dev@doyled-it-skills --scope user --keep-data` | 0 | 3.00 | 55.27 / 58.66 / 52.49 | 56.29 / 58.81 / 52.58 |  | Pass |
| `claude plugin uninstall nonfiction-superpowers@doyled-it-skills --scope user --keep-data` | 0 | 2.26 | 55.22 / 58.55 / 52.52 | 55.22 / 58.55 / 52.52 |  | Pass |
| `claude plugin uninstall pyright-lsp@doyled-it-skills --scope user --keep-data` | 0 | 1.73 | 56.65 / 58.79 / 52.64 | 56.65 / 58.79 / 52.64 |  | Pass |
| `claude plugin uninstall roadmap@doyled-it-skills --scope user --keep-data` | 0 | 2.95 | 58.76 / 59.19 / 52.82 | 58.76 / 59.19 / 52.82 |  | Pass |
| `claude plugin uninstall skill-craft@doyled-it-skills --scope user --keep-data` | 0 | 1.75 | 63.10 / 60.09 / 53.17 | 63.10 / 60.09 / 53.17 |  | Pass |
| `claude plugin uninstall stress-test@doyled-it-skills --scope user --keep-data` | 0 | 2.41 | 67.26 / 61.00 / 53.53 | 67.26 / 61.00 / 53.53 |  | Pass |
| `claude plugin uninstall superpowers@doyled-it-skills --scope user --keep-data` | 0 | 2.31 | 68.20 / 61.30 / 53.68 | 68.20 / 61.30 / 53.68 |  | Pass |
| `claude plugin uninstall typescript-lsp@doyled-it-skills --scope user --keep-data` | 0 | 1.48 | 67.38 / 61.24 / 53.71 | 67.38 / 61.24 / 53.71 |  | Pass |
| `claude plugin uninstall workspace-skills@doyled-it-skills --scope user --keep-data` | 0 | 2.03 | 66.31 / 61.12 / 53.71 | 66.31 / 61.12 / 53.71 |  | Pass |
| `codex plugin remove claude-md-management@doyled-it-skills` | 0 | 0.09 | 66.31 / 61.12 / 53.71 | 66.31 / 61.12 / 53.71 |  | Pass |
| `codex plugin remove code-review@doyled-it-skills` | 0 | 0.28 | 64.52 / 60.84 / 53.65 | 64.52 / 60.84 / 53.65 |  | Pass |
| `codex plugin remove code-simplifier@doyled-it-skills` | 0 | 0.32 | 61.20 / 60.21 / 53.47 | 61.20 / 60.21 / 53.47 |  | Pass |
| `codex plugin remove codegraph@doyled-it-skills` | 0 | 0.16 | 61.66 / 60.32 / 53.55 | 61.66 / 60.32 / 53.55 |  | Pass |
| `codex plugin remove cross-repo-completeness@doyled-it-skills` | 0 | 0.11 | 60.65 / 60.13 / 53.52 | 60.65 / 60.13 / 53.52 |  | Pass |
| `codex plugin remove development-loop@doyled-it-skills` | 0 | 0.10 | 60.65 / 60.13 / 53.52 | 60.65 / 60.13 / 53.52 |  | Pass |
| `codex plugin remove interface-craft@doyled-it-skills` | 0 | 0.07 | 60.65 / 60.13 / 53.52 | 60.65 / 60.13 / 53.52 |  | Pass |
| `codex plugin remove mcp-server-dev@doyled-it-skills` | 0 | 0.14 | 59.79 / 59.96 / 53.50 | 59.79 / 59.96 / 53.50 |  | Pass |
| `codex plugin remove nonfiction-superpowers@doyled-it-skills` | 0 | 0.11 | 59.79 / 59.96 / 53.50 | 59.79 / 59.96 / 53.50 |  | Pass |
| `codex plugin remove pyright-lsp@doyled-it-skills` | 0 | 0.07 | 59.79 / 59.96 / 53.50 | 59.79 / 59.96 / 53.50 |  | Pass |
| `codex plugin remove roadmap@doyled-it-skills` | 0 | 0.07 | 59.01 / 59.80 / 53.48 | 59.01 / 59.80 / 53.48 |  | Pass |
| `codex plugin remove skill-craft@doyled-it-skills` | 0 | 0.10 | 59.01 / 59.80 / 53.48 | 59.01 / 59.80 / 53.48 |  | Pass |
| `codex plugin remove stress-test@doyled-it-skills` | 0 | 0.08 | 59.01 / 59.80 / 53.48 | 59.01 / 59.80 / 53.48 |  | Pass |
| `codex plugin remove superpowers@doyled-it-skills` | 0 | 0.14 | 59.01 / 59.80 / 53.48 | 59.01 / 59.80 / 53.48 |  | Pass |
| `codex plugin remove typescript-lsp@doyled-it-skills` | 0 | 0.07 | 59.01 / 59.80 / 53.48 | 59.01 / 59.80 / 53.48 |  | Pass |
| `codex plugin remove workspace-skills@doyled-it-skills` | 0 | 0.13 | 59.01 / 59.80 / 53.48 | 59.01 / 59.80 / 53.48 |  | Pass |
| `ks update -g` | 0 | 12.76 | 59.01 / 59.80 / 53.48 | 57.08 / 59.35 / 53.43 | 38 | Pass |
| `sh <repo>/proof/rehearsal.sh --hook-audit <scratch>/install/config/ks.lock` | 0 | 7.78 | 57.08 / 59.35 / 53.43 | 54.93 / 58.81 / 53.31 |  | Pass |
| `ks remove -g roadmap` | 0 | 41.01 | 54.93 / 58.81 / 53.31 | 65.84 / 61.35 / 54.54 | 80 | Pass |
| `ks lock` | 0 | 5.78 | 65.84 / 61.35 / 54.54 | 64.51 / 61.21 / 54.57 | 17 | Pass |
| `ks marketplace build` | 0 | 0.20 | 63.19 / 60.99 / 54.53 | 63.19 / 60.99 / 54.53 |  | Pass |
| `git diff --exit-code -- .claude-plugin/marketplace.json` | 0 | 0.14 | 63.19 / 60.99 / 54.53 | 63.19 / 60.99 / 54.53 |  | Pass |
| `ks check` | 0 | 0.14 | 63.19 / 60.99 / 54.53 | 63.19 / 60.99 / 54.53 |  | Pass |
