# Adopt and doctor transcript

This historical transcript records earlier prompt wording. See [the sync reference](../sync.md#executable-part-approvals) for the current trust review and picker.

<!-- diataxis: reference -->

Recorded output of the built `ks` binary driving the real Claude Code and Codex CLIs on macOS. Windows is covered by CI only. Every command ran from one `env -i HOME=<scratch>` environment, so no agent could reach the real home, and the real home's agent config was hashed before and after each command. Paths below show `<scratch>` for the scratch HOME.

## Environment

```text
ks: knacksack 0.1.0
claude: 2.1.348 (Claude Code)
codex: codex-cli 0.170.0
git: git version 2.54.0 (Apple Git-157)
machine: Darwin arm64
scratch HOME: <scratch>
```

## 1. Doctor on a healthy machine

One package, `plain`, installed by ks into both agents. Doctor checks the project, then the global scope.

```text
$ ks add plain --git https://example.test/plain.git
Installed 1 package in 2.75s
warning: restart Claude Code to load the changes
warning: restart Codex to load the changes
note: created <scratch>/work/proj/ks.toml
[exit 0]
[real-home audit: agent config identical]
$ ks doctor
Machine-wide checks
note: agent versions: Claude Code 2.1.348 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
No problems found
[exit 0]
[real-home audit: agent config identical]
$ ks doctor -g
Machine-wide checks
note: agent versions: Claude Code 2.1.348 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
No problems found
[exit 0]
[real-home audit: agent config identical]
```

## 2. Doctor with one agent installed

Only Claude Code is on the PATH. The package does not list an agent, so Codex is a default target, not a requirement. Doctor reports a note with `-v` and no problem.

```text
$ ks add plain --git https://example.test/plain.git
Installed 1 package in 2.13s
warning: restart Claude Code to load the changes
note: created <scratch>/work/solo/ks.toml
note: skipping codex: codex --version: executable not found
[exit 0]
[real-home audit: agent config identical]
$ ks doctor
Machine-wide checks
note: agent versions: Claude Code 2.1.348 (tested 2.1.345, 2.1.347)
No problems found
[exit 0]
[real-home audit: agent config identical]
$ ks doctor -v
This project
note: agents not found: codex
Machine-wide checks
note: agent versions: Claude Code 2.1.348 (tested 2.1.345, 2.1.347)
No problems found
[exit 0]
[real-home audit: agent config identical]
```

## 3. Plugins installed with the agents' own commands

The same marketplace is added to both agents and `demo` and `notes` are installed at user scope. `projy` is installed at project scope for Claude Code. `localp` comes from a marketplace that is a folder on disk.

```text
$ claude plugin marketplace add https://example.test/mk.git
Adding marketplace…Refreshing marketplace cache (timeout: 120s)…
Cloning repository (timeout: 120s): https://example.test/mk.git
Clone complete, validating marketplace…
Cleaning up old marketplace cache…
✔ Successfully added marketplace: mk-market (declared in user settings)
[real-home audit: agent config identical]
$ codex plugin marketplace add https://example.test/mk.git
Added marketplace `mk-market` from https://example.test/mk.git.
Installed marketplace root: <scratch>/.codex/.tmp/marketplaces/mk-market
[real-home audit: agent config identical]
$ claude plugin install demo@mk-market --scope user
Installing plugin "demo@mk-market"...✔ Successfully installed plugin: demo@mk-market (scope: user)
[real-home audit: agent config identical]
$ claude plugin install notes@mk-market --scope user
Installing plugin "notes@mk-market"...✔ Successfully installed plugin: notes@mk-market (scope: user)
[real-home audit: agent config identical]
$ codex plugin add demo@mk-market
Added plugin `demo` from marketplace `mk-market`.
Installed plugin root: <scratch>/.codex/plugins/cache/mk-market/demo/1.0.0
[real-home audit: agent config identical]
$ codex plugin add notes@mk-market
Added plugin `notes` from marketplace `mk-market`.
Installed plugin root: <scratch>/.codex/plugins/cache/mk-market/notes/1.0.0
[real-home audit: agent config identical]
$ claude plugin install projy@mk-market --scope project
Installing plugin "projy@mk-market"...✔ Successfully installed plugin: projy@mk-market (scope: project)
[real-home audit: agent config identical]
$ claude plugin marketplace add <scratch>/localmk
Adding marketplace…✔ Successfully added marketplace: local-market (declared in user settings)
[real-home audit: agent config identical]
$ claude plugin install localp@local-market --scope user
Installing plugin "localp@local-market"...✔ Successfully installed plugin: localp@local-market (scope: user)
[real-home audit: agent config identical]
--- claude plugin list
  demo@mk-market         user     enabled
  localp@local-market    user     enabled
  notes@mk-market        user     enabled
  projy@mk-market        project  enabled
  cc-plugin-agents-md@builtin user     enabled
  cc-plugin-plugin-authoring@builtin user     enabled
  cc-plugin-privacy@builtin user     enabled
  cc-plugin-telemetry@builtin user     enabled
  cc-plugin-verbs@builtin user     enabled
--- codex plugin list
  demo@mk-market         enabled
  notes@mk-market        enabled
  plain@ks-p-470ab9fb    enabled
```

## 4. Doctor sees them

```text
$ ks doctor -g
Machine-wide checks
note: 4 Claude Code plugins installed outside ks
  help: `ks adopt --dry-run` or `ks adopt -g --dry-run` for user installations
note: 2 Codex plugins installed outside ks
  help: `ks adopt --dry-run` or `ks adopt -g --dry-run` for user installations
note: agent versions: Claude Code 2.1.348 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
No problems found
[exit 0]
[real-home audit: agent config identical]
$ ks doctor -g -v
Machine-wide checks
note: 4 Claude Code plugins installed outside ks
  cause: demo@mk-market (user)
  cause: localp@local-market (user)
  cause: notes@mk-market (user)
  cause: projy@mk-market (project,
         <scratch>/work/proj)
  help: `ks adopt --dry-run` or `ks adopt -g --dry-run` for user installations
note: 2 Codex plugins installed outside ks
  cause: demo@mk-market (user)
  cause: notes@mk-market (user)
  help: `ks adopt --dry-run` or `ks adopt -g --dry-run` for user installations
note: agent versions: Claude Code 2.1.348 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
No problems found
[exit 0]
[real-home audit: agent config identical]
```

## 5. Adopt: dry run

The dry run changes nothing. It shows, for each plugin, where it came from, what `ks.toml` would get, and why a plugin cannot be adopted.

```text
$ ks adopt -g --dry-run
demo@mk-market   Claude Code and Codex, user scope, 1.0.0
    from    https://example.test/mk (plugins/demo)
    adds    demo = { marketplace = "mk-market", rev = "742c7db" }

localp@local-market   Claude Code, user scope, 1.0.0
    from    <scratch>/localmk
    note    not adopted: the marketplace is a local directory or file

notes@mk-market   Claude Code and Codex, user scope, 1.0.0
    from    https://example.test/mk (plugins/notes)
    adds    notes = { marketplace = "mk-market", rev = "742c7db" }

[marketplaces]
mk-market = "https://example.test/mk"

Claude Code checks settings and generated files and validates the plugin manifest. It has no
  loaded-plugin query.
[exit 0]
[real-home audit: agent config identical]
--- ks.toml after the dry run
ls: <scratch>/config: No such file or directory
```

## 6. Adopt: decline

```text
$ ks adopt -g demo   (terminal, answers: n)
demo@mk-market   Claude Code and Codex, user scope, 1.0.0
    from    https://example.test/mk (plugins/demo)
    adds    demo = { marketplace = "mk-market", rev = "742c7db" }

[marketplaces]
mk-market = "https://example.test/mk"

Claude Code checks settings and generated files and validates the plugin manifest. It has no
  loaded-plugin query.
Adopt 1 plugin? [y/N] n
Nothing changed.
[exit 0]
[real-home audit: agent config identical]
--- claude plugin list
  demo@mk-market         user     enabled
  localp@local-market    user     enabled
  notes@mk-market        user     enabled
  projy@mk-market        project  enabled
  cc-plugin-agents-md@builtin user     enabled
  cc-plugin-plugin-authoring@builtin user     enabled
  cc-plugin-privacy@builtin user     enabled
  cc-plugin-telemetry@builtin user     enabled
  cc-plugin-verbs@builtin user     enabled
--- codex plugin list
  demo@mk-market         enabled
  notes@mk-market        enabled
  plain@ks-p-470ab9fb    enabled
```

## 7. Adopt: a local-folder plugin is refused

```text
$ ks adopt -g --dry-run localp
localp@local-market   Claude Code, user scope, 1.0.0
    from    <scratch>/localmk
    note    not adopted: the marketplace is a local directory or file

Claude Code checks settings and generated files and validates the plugin manifest. It has no
  loaded-plugin query.
warning: localp@local-market
[exit 1]
[real-home audit: agent config identical]
```

## 8. Adopt: the full run, the journal and a recovery

Everything adoptable at user scope. After the answer, ks installs its copy, checks it, and only then removes the agent's own copy. Each removal is written to the journal first.

```text
$ ks adopt -g   (terminal, answers: y)
demo@mk-market   Claude Code and Codex, user scope, 1.0.0
    from    https://example.test/mk (plugins/demo)
    adds    demo = { marketplace = "mk-market", rev = "742c7db" }

localp@local-market   Claude Code, user scope, 1.0.0
    from    <scratch>/localmk
    note    not adopted: the marketplace is a local directory or file

notes@mk-market   Claude Code and Codex, user scope, 1.0.0
    from    https://example.test/mk (plugins/notes)
    adds    notes = { marketplace = "mk-market", rev = "742c7db" }

[marketplaces]
mk-market = "https://example.test/mk"

Claude Code checks settings and generated files and validates the plugin manifest. It has no
  loaded-plugin query.
Adopt 2 plugins? [y/N] y
warning: restart Claude Code to load the changes
warning: restart Codex to load the changes
note: Reinstall journal: <scratch>/state/adopt-journal.jsonl
note: Unused marketplace mk-market in Codex. To remove it, run `codex plugin marketplace remove mk-market`.
Adopted 2 packages
Removed 4 native copies
[exit 0]
[real-home audit: agent config identical]
--- ks.toml (global)
[dependencies]
demo = { marketplace = "mk-market", rev = "742c7dbc56ddb87d6d51a087f85052f93c300c99" }
notes = { marketplace = "mk-market", rev = "742c7dbc56ddb87d6d51a087f85052f93c300c99" }

[marketplaces]
mk-market = "https://example.test/mk"
--- journal
{"agent":"claude","key":"demo@mk-market","scope":"user","project":null,"version":"1.0.0","reinstall":"claude plugin install demo@mk-market --scope user"}
{"agent":"codex","key":"demo@mk-market","scope":"user","project":null,"version":"1.0.0","reinstall":"codex plugin add demo@mk-market"}
{"agent":"claude","key":"notes@mk-market","scope":"user","project":null,"version":"1.0.0","reinstall":"claude plugin install notes@mk-market --scope user"}
{"agent":"codex","key":"notes@mk-market","scope":"user","project":null,"version":"1.0.0","reinstall":"codex plugin add notes@mk-market"}
--- claude plugin list
  localp@local-market    user     enabled
  projy@mk-market        project  enabled
  cc-plugin-agents-md@builtin user     enabled
  cc-plugin-plugin-authoring@builtin user     enabled
  cc-plugin-privacy@builtin user     enabled
  cc-plugin-telemetry@builtin user     enabled
  cc-plugin-verbs@builtin user     enabled
--- codex plugin list
  demo@ks-global         enabled
  notes@ks-global        enabled
  plain@ks-p-470ab9fb    enabled
$ ks list -g
demo   1.0.0  git+https://example.test/mk?subdir=plugins/demo   claude: installed  codex: installed
notes  1.0.0  git+https://example.test/mk?subdir=plugins/notes  claude: installed  codex: installed
[exit 0]
[real-home audit: agent config identical]
$ ks doctor -g
Machine-wide checks
note: 2 Claude Code plugins installed outside ks
  help: `ks adopt --dry-run` or `ks adopt -g --dry-run` for user installations
note: agent versions: Claude Code 2.1.348 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
No problems found
[exit 0]
[real-home audit: agent config identical]
```

A removal is undone with the reinstall command in the journal. Here is that command for `demo` on Claude Code, then doctor on the result.

```text
$ claude plugin install demo@mk-market --scope user
Installing plugin "demo@mk-market"...✔ Successfully installed plugin: demo@mk-market (scope: user)
[real-home audit: agent config identical]
$ ks doctor -g
Machine-wide checks
note: 3 Claude Code plugins installed outside ks
  help: `ks adopt --dry-run` or `ks adopt -g --dry-run` for user installations
warning: in Claude Code, the same name is installed outside ks and in ks
  cause: demo@mk-market and demo@ks-global
  help: `ks adopt -g --dry-run` or `ks remove -g demo`
note: agent versions: Claude Code 2.1.348 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
[exit 0]
[real-home audit: agent config identical]
```

## 9. Adopt: a project-scope plugin

Claude Code keeps project-scope plugins in the committed `.claude/settings.json`. Removing the agent's copy edits that file, so adopt asks for each plugin and names it. The first run declines the removal; the second approves it.

```text
--- .claude/settings.json before
{
  "enabledPlugins": {
    "projy@mk-market": true
  }
}
$ ks adopt   (terminal, answers: y;n)
projy@mk-market   Claude Code, project scope, 1.0.0
    from    https://example.test/mk (plugins/projy)
    adds    projy = { marketplace = "mk-market", rev = "742c7db", agents = ["claude"] }
    note    removal needs confirmation for shared .claude/settings.json

[marketplaces]
mk-market = "https://example.test/mk"

Claude Code checks settings and generated files and validates the plugin manifest. It has no
  loaded-plugin query.
Adopt 1 plugin? [y/N] y
projy@mk-market is in the shared .claude/settings.json. Teammates will get the plugin from the committed ks.toml when they run ks sync. Remove this native copy? [y/N] n
warning: restart Claude Code to load the changes
note: Codex native plugins use user scope. Run `ks adopt -g --agent codex`.
note: projy@mk-market
  cause: projy@mk-market remains installed in Claude Code project scope
  help: To remove it later, run
        `ks adopt --remove-project-scope projy@mk-market`.
Adopted 1 package
Removed 0 native copies
[exit 0]
[real-home audit: agent config identical]
--- .claude/settings.json after the declined removal
{
  "enabledPlugins": {
    "projy@mk-market": true
  }
}
$ ks adopt   (terminal, answers: y;y)
projy@mk-market   Claude Code, project scope, 1.0.0
    from    https://example.test/mk (plugins/projy)
    note    already in ks.toml
    note    removal needs confirmation for shared .claude/settings.json

Claude Code checks settings and generated files and validates the plugin manifest. It has no
  loaded-plugin query.
Adopt 1 plugin? [y/N] y
projy@mk-market is in the shared .claude/settings.json. Teammates will get the plugin from the committed ks.toml when they run ks sync. Remove this native copy? [y/N] y
note: Codex native plugins use user scope. Run `ks adopt -g --agent codex`.
note: Reinstall journal: <scratch>/state/adopt-journal.jsonl
note: Restart Claude Code to see the change.
Adopted 0 packages, 1 already in ks.toml
Removed 1 native copy
[exit 0]
[real-home audit: agent config identical]
--- .claude/settings.json after the approved removal
{
  "enabledPlugins": {}
}
--- ks.toml
[dependencies]
plain = { git = "https://example.test/plain.git", version = "^1.0.0" }
projy = { marketplace = "mk-market", rev = "742c7dbc56ddb87d6d51a087f85052f93c300c99", agents = ["claude"] }

[marketplaces]
mk-market = "https://example.test/mk"
```

## 10. Doctor repairs a damaged install

The native copy reinstalled in section 8 is removed again, so the machine is clean. Then a generated plugin folder is deleted. Doctor says what is wrong, `--fix` rebuilds it from the lock, and a second run finds nothing.

```text
$ claude plugin uninstall demo@mk-market --scope user --keep-data
✔ Successfully uninstalled plugin: demo (scope: user)
[real-home audit: agent config identical]
deleting: state/agents/claude/p-470ab9fb/marketplace-2/plugins/plain
$ ks doctor
This project
error: Claude Code managed files or settings have changed
  cause: the generated plugin folder for plain is missing
  help: `ks doctor --fix`
Machine-wide checks
note: 1 Claude Code plugin installed outside ks
  help: `ks adopt --dry-run` or `ks adopt -g --dry-run` for user installations
note: agent versions: Claude Code 2.1.348 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
[exit 1]
[real-home audit: agent config identical]
$ ks doctor --fix
Repairing managed installations in `<scratch>/work/proj`
warning: restart Claude Code to load the changes
Rebuilt the managed installation for Claude Code from the lock
Machine-wide checks
note: 1 Claude Code plugin installed outside ks
  help: `ks adopt --dry-run` or `ks adopt -g --dry-run` for user installations
note: agent versions: Claude Code 2.1.348 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
No problems found
[exit 0]
[real-home audit: agent config identical]
$ ks doctor
Machine-wide checks
note: 1 Claude Code plugin installed outside ks
  help: `ks adopt --dry-run` or `ks adopt -g --dry-run` for user installations
note: agent versions: Claude Code 2.1.348 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
No problems found
[exit 0]
[real-home audit: agent config identical]
```

## 11. Doctor offline

```text
$ ks doctor --offline
Machine-wide checks
note: 1 Claude Code plugin installed outside ks
  help: `ks adopt --dry-run` or `ks adopt -g --dry-run` for user installations
note: agent versions: Claude Code 2.1.348 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
No problems found
[exit 0]
[real-home audit: agent config identical]
```

## 12. Doctor and the registry (test harness, not the shipped binary)

The release binary speaks HTTPS only, so this section comes from an ignored test that serves a signed sample registry over loopback HTTP and runs the real doctor command in process. The lock names `example` 1.1.0, which the registry yanked, and `risky` 1.0.0, which it took down as malware.

```text
$ ks doctor -g
Global scope
warning: the locked version of example was yanked
  help: `ks update -g example`
error: the locked version of risky was taken down for malware
  help: `ks update -g risky` or `ks remove -g risky`
[exit 1]
$ ks doctor -g --offline
Global scope
note: not checked for yanks: example, risky
No problems found
[exit 0]
```

## What read badly, and what changed

This transcript is the sixth recording. The earlier ones read badly in the places below; each item was fixed and recorded again.

- Fixed: the adopt preview was a seven column table that cut the plugin key and the source (`projy@mk-m...`, `https://example....`) and wrapped the manifest text over four lines. It is now one short block per plugin that never truncates the key, the address or the path.
- Fixed: a plugin that could not be adopted printed a raw multi-line git error inside the table, then printed the same error again as a warning whose help named the command the person had just run. The reason now prints once, in the block.
- Fixed: the same plugin on Claude Code and on Codex was two rows. It is one block that names both agents.
- Fixed: answering no at "Adopt 1 plugin?" printed a warning, a help line that said to use `--yes`, and exited 1. A decision by a person now prints `Nothing changed.` and exits 0. A run with no terminal and no `--yes` is still an error with the `--yes` help.
- Fixed: a local-folder plugin made an otherwise successful `ks adopt -g` exit 1. It is reported as not adopted and the run exits 0. Naming it (`ks adopt -g localp`) still exits 1.
- Fixed: declining the project-scope removal was a warning with exit 1. It is a note that names the copy that remains and the command to remove it later, with exit 0. The adoption itself had succeeded.
- Fixed: the reinstall journal note printed on a run that removed nothing. A second run that only removed a native copy said `Adopted 1 package` for a package already in `ks.toml`; it now says `Adopted 0 packages, 1 already in ks.toml`. The unused marketplace note named only Codex; it now names each agent that still has the marketplace.
- Fixed: doctor explained a deleted generated folder with a raw operating system error and a long path. It now says `the generated plugin folder for plain is missing`.
- Fixed: `ks doctor --fix` printed what it was about to do and nothing about the result, and a first attempt reported `Repaired 2 managed installations` after one folder was deleted. It now ends with `Rebuilt the managed installation for Claude Code from the lock`.
- Fixed: on a machine with only Claude Code installed, an independent reviewer reproduced `ks doctor` exiting 1 with `Codex was not found` for a package that does not name an agent. A missing agent is a problem only when a locked package names it. Section 2 records the fixed behaviour.
- Fixed: every `ks add` printed `warning: untested claude version` because Claude Code ships new patch releases almost daily. A newer patch of a tested version is silent, a new minor or major version warns once and is remembered, an older version still warns each time, and doctor lists the tested and installed versions in one note (sections 1 and 2).
- Fixed: the first version of that note printed once per agent and made a healthy machine read as five lines. It is one line.
- Fixed: the real-home audit reported a change in the real Codex `config.toml` that other live Codex sessions caused by adding a trust table for each new worktree. The audit now hashes that file without its `[projects."..."]` tables and ignores Codex's temp folder, and says so in `proof/lib.sh`. All 32 audits in this transcript report the agent config identical.
- Not changed: naming a rule-skipped plugin prints `warning: localp@local-market` with the reason in the block above it, not repeated. It reads terse.
- Not changed: the yank and malware warnings say `was yanked` and `was taken down for malware` without the registry's reason or the version range. The data is in `ks info`; the doctor line stays short.
- Not changed: `warning: restart Claude Code to load the changes` uses the warning label although nothing is wrong. It follows the existing convention from `ks sync`.
- Not changed: Claude Code has no query for what it loaded, so adopt checks the managed settings, the generated files and `claude plugin validate` before it removes anything. The preview says this in one line. Codex is checked through its app-server.
- Limit: the registry section is a test harness over loopback HTTP. The release binary speaks HTTPS only, so a yanked and a malware-flagged package could not be shown with the shipped binary here.
