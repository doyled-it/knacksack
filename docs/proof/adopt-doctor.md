# Adopt and doctor transcript

<!-- diataxis: reference -->

Recorded output of the built `ks` binary driving the real Claude Code and Codex CLIs on macOS. Windows is covered by CI only. Every command ran from one `env -i HOME=<scratch>` environment, so no agent could reach the real home, and the real home's agent config was hashed before and after each command. Paths below show `<scratch>` for the scratch HOME.

## Environment

```text
ks: knacksack 0.1.0
claude: 2.1.353 (Claude Code)
codex: codex-cli 0.170.0
git: git version 2.54.0 (Apple Git-157)
machine: Darwin arm64
scratch HOME: <scratch>
```

## 1. Doctor on a healthy machine

One package, `plain`, installed by ks into both agents. Doctor checks the project, then the global scope.

```text
$ ks add plain --git https://example.test/plain.git
Resolved 1 package in 1.06s
Installed 1 package in 1.94s
 + plain 1.0.0 (Claude Code, Codex)

Next  restart Claude Code and Codex to load the changes
note: created <scratch>/work/proj/ks.toml
[exit 0]
[real-home audit: agent config identical]
$ ks doctor
Machine-wide checks
note: agent versions: Claude Code 2.1.353 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
No problems found
[exit 0]
[real-home audit: agent config identical]
$ ks doctor -g
Machine-wide checks
note: agent versions: Claude Code 2.1.353 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
No problems found
[exit 0]
[real-home audit: agent config identical]
```

## 2. Doctor with one agent installed

Only Claude Code is on the PATH. The package does not list an agent, so Codex is a default target, not a requirement. Doctor reports a note with `-v` and no problem.

```text
$ ks add plain --git https://example.test/plain.git
Resolved 1 package in 544ms
Installed 1 package in 1.06s
 + plain 1.0.0 (Claude Code)

Next  restart Claude Code to load the changes

Problem  skipping codex: codex --version: executable not found
note: created <scratch>/work/solo/ks.toml
[exit 0]
[real-home audit: agent config identical]
$ ks doctor
Machine-wide checks
note: agent versions: Claude Code 2.1.353 (tested 2.1.345, 2.1.347)
No problems found
[exit 0]
[real-home audit: agent config identical]
$ ks doctor -v
This project
note: agents not found: codex
Machine-wide checks
note: agent versions: Claude Code 2.1.353 (tested 2.1.345, 2.1.347)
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
  cc-plugin-flag-gate@builtin user     enabled
  cc-plugin-flag@builtin user     enabled
  cc-plugin-plugin-authoring@builtin user     enabled
  cc-plugin-privacy@builtin user     enabled
  cc-plugin-telemetry@builtin user     enabled
  cc-plugin-verbs@builtin user     enabled
--- codex plugin list
  demo@mk-market         enabled
  notes@mk-market        enabled
  plain@ks-p-adac00dd    enabled
```

## 4. Doctor sees them

```text
$ ks doctor -g
Machine-wide checks
note: 4 Claude Code plugins installed outside ks
  help: `ks adopt --dry-run` or `ks adopt -g --dry-run` for user installations
note: 2 Codex plugins installed outside ks
  help: `ks adopt --dry-run` or `ks adopt -g --dry-run` for user installations
note: agent versions: Claude Code 2.1.353 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
No problems found
[exit 0]
[real-home audit: agent config identical]
$ ks doctor -g -v
Machine-wide checks
note: 4 Claude Code plugins installed outside ks
  cause: demo@mk-market (user scope), installed from marketplace mk-market,
         installed version 1.0.0 (revision 2ea11b0)
  cause: localp@local-market (user scope), installed from the local folder
         <scratch>/localmk/plugins/localp,
         installed version 1.0.0
  cause: notes@mk-market (user scope), installed from marketplace mk-market,
         installed version 1.0.0 (revision 2ea11b0)
  cause: projy@mk-market (project scope,
         <scratch>/work/proj),
         installed from marketplace mk-market, installed version 1.0.0 (revision
         2ea11b0)
  help: `ks adopt --dry-run` or `ks adopt -g --dry-run` for user installations
note: 2 Codex plugins installed outside ks
  cause: demo@mk-market (user scope), installed from Git
         https://example.test/mk, installed version 1.0.0
  cause: notes@mk-market (user scope), installed from Git
         https://example.test/mk, installed version 1.0.0
  help: `ks adopt --dry-run` or `ks adopt -g --dry-run` for user installations
note: agent versions: Claude Code 2.1.353 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
No problems found
[exit 0]
[real-home audit: agent config identical]
```

## 5. Adopt: dry run

The dry run changes nothing. It shows, for each plugin, where it came from, what `ks.toml` would get, and why a plugin cannot be adopted.

```text
$ ks adopt -g --dry-run
demo@mk-market   Claude Code and Codex, user scope, installed version 1.0.0 (revision 2ea11b0)
    source  installed from Git https://example.test/mk (plugins/demo)
    adds    demo = { marketplace = "mk-market" }

localp@local-market   Claude Code, user scope, installed version 1.0.0
    source  installed from the local folder
            <scratch>/localmk
    note    not adopted: the marketplace is a local directory or file

notes@mk-market   Claude Code and Codex, user scope, installed version 1.0.0 (revision 2ea11b0)
    source  installed from Git https://example.test/mk (plugins/notes)
    adds    notes = { marketplace = "mk-market" }

[marketplaces]
mk-market = "https://example.test/mk"

ks checks the files and settings and validates the manifest. It cannot confirm what Claude Code
  actually loads.
note: 1 plugin copy not adopted (reasons above)
[exit 0]
[real-home audit: agent config identical]
--- ks.toml after the dry run
ls: <scratch>/config: No such file or directory
```

## 6. Adopt: decline

```text
$ ks adopt -g demo   (terminal, answers: n)
  Finding native plugins  0s
  Waiting for scope  0s
  Finding native plugins  0s
  Probing plugins  0 of 2  0s
  Planning adoptions  0 of 1  1s
  Checking the lock  1s
  Resolving dependencies  0 of 1  1s
  Solving dependency constraints  1s
  Fetching packages  0 of 1  1s
Adopt into ks  Claude Code and Codex, user scope

  adopt  1  match what is installed now
  leave  0  not adoptable, left as they are

  Names of all 1: ks adopt -g --dry-run -v

? Adopt this package: demo, whose code matches what runs now?
  y  yes, adopt them
  n  no, adopt nothing (default, same as Enter)
  c  choose plugins to leave out
Adopt this package: demo, whose code matches what runs now? no, adopt nothing
Nothing changed.
[exit 0]
[real-home audit: agent config identical]
--- claude plugin list
  demo@mk-market         user     enabled
  localp@local-market    user     enabled
  notes@mk-market        user     enabled
  projy@mk-market        project  enabled
  cc-plugin-agents-md@builtin user     enabled
  cc-plugin-flag-gate@builtin user     enabled
  cc-plugin-flag@builtin user     enabled
  cc-plugin-plugin-authoring@builtin user     enabled
  cc-plugin-privacy@builtin user     enabled
  cc-plugin-telemetry@builtin user     enabled
  cc-plugin-verbs@builtin user     enabled
--- codex plugin list
  demo@mk-market         enabled
  notes@mk-market        enabled
  plain@ks-p-adac00dd    enabled
```

## 7. Adopt: a local-folder plugin is refused

```text
$ ks adopt -g --dry-run localp
localp@local-market   Claude Code, user scope, installed version 1.0.0
    source  installed from the local folder
            <scratch>/localmk
    note    not adopted: the marketplace is a local directory or file

ks checks the files and settings and validates the manifest. It cannot confirm what Claude Code
  actually loads.
note: 1 plugin copy not adopted (reasons above)
[exit 1]
[real-home audit: agent config identical]
```

## 8. Adopt: the full run, the journal and a recovery

Everything adoptable at user scope. After the answer, ks installs its copy, checks it, and only then removes the agent's own copy. Each removal is written to the journal first.

```text
$ ks adopt -g   (terminal, answers: y)
  Finding native plugins  0s
  Waiting for scope  0s
  Finding native plugins  0s
  Probing plugins  0 of 4  0s
  Planning adoptions  0 of 2  2s
  Checking the lock  2s
  Resolving dependencies  0 of 2  2s
  Solving dependency constraints  2s
  Fetching packages  0 of 2  2s
Adopt into ks  Claude Code and Codex, user scope

  adopt  2  match what is installed now
  leave  1  not adoptable, left as they are

  Names of all 3: ks adopt -g --dry-run -v

? Adopt these 2 packages: demo, notes, whose code matches what runs now?
  y  yes, adopt them
  n  no, adopt nothing (default, same as Enter)
  c  choose plugins to leave out
Adopt these 2 packages? yes, adopt them
  Checking agents  3s
  Checking the lock  3s
  Resolving dependencies  0 of 2  3s
  Solving dependency constraints  3s
  Fetching packages  0 of 2  3s
  Preparing packages  0 of 2  3s
  Applying  0 of 2  3s
  Removing native copies  0 of 4  4s
  Removing native copies  4 of 4  notes  claude plugin marketplace  9s
warning: restart Claude Code to stop the removed plugins
warning: restart Codex to stop the removed plugins
note: Reinstall journal: <scratch>/state/adopt-journal.jsonl
note: Unused marketplace mk-market in Codex. To remove it, run `codex plugin marketplace remove mk-market`.
note: 1 plugin copy not adopted (reasons above)
Adopted 2 packages
Removed 4 native copies
[exit 0]
[real-home audit: agent config identical]
--- ks.toml (global)
[dependencies]
demo = { marketplace = "mk-market" }
notes = { marketplace = "mk-market" }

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
  cc-plugin-flag-gate@builtin user     enabled
  cc-plugin-flag@builtin user     enabled
  cc-plugin-plugin-authoring@builtin user     enabled
  cc-plugin-privacy@builtin user     enabled
  cc-plugin-telemetry@builtin user     enabled
  cc-plugin-verbs@builtin user     enabled
--- codex plugin list
  demo@ks-global         enabled
  notes@ks-global        enabled
  plain@ks-p-adac00dd    enabled
$ ks list -g
demo   1.0.0  git+https://example.test/mk?subdir=plugins/demo   claude: installed  codex: installed
notes  1.0.0  git+https://example.test/mk?subdir=plugins/notes  claude: installed  codex: installed
[exit 0]
[real-home audit: agent config identical]
$ ks doctor -g
Machine-wide checks
note: 2 Claude Code plugins installed outside ks
  help: `ks adopt --dry-run` or `ks adopt -g --dry-run` for user installations
note: agent versions: Claude Code 2.1.353 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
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
warning: in Claude Code, 1 plugin is installed both outside ks and by ks
  help: `ks adopt -g --dry-run`
  help: or `ks remove <name>` for the copy ks installed. Run with -v for names.
note: agent versions: Claude Code 2.1.353 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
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
  Finding native plugins  0s
  Waiting for scope  0s
  Finding native plugins  0s
  Probing plugins  0 of 1  0s
  Planning adoptions  0 of 1  1s
  Checking the lock  1s
  Resolving dependencies  0 of 2  1s
  Solving dependency constraints  1s
  Fetching packages  0 of 2  1s
Adopt into ks  Claude Code, project scope

  adopt  1  match what is installed now
  leave  0  not adoptable, left as they are

  Names of all 1: ks adopt --dry-run -v

? Adopt this package: projy, whose code matches what runs now?
  y  yes, adopt them
  n  no, adopt nothing (default, same as Enter)
  c  choose plugins to leave out
Adopt this package: projy, whose code matches what runs now? yes, adopt them
  Checking agents  2s
  Checking the lock  2s
  Resolving dependencies  0 of 2  2s
  Solving dependency constraints  2s
  Fetching packages  0 of 2  2s
  Preparing packages  0 of 2  2s
  Applying  0 of 2  2s
  Removing native copies  0 of 1  3s
? projy@mk-market is in the shared .claude/settings.json. Teammates will get the
  plugin from the committed ks.toml when they run ks sync. Remove this native
  copy?
  y  yes, continue
  n  no, change nothing (default, same as Enter)
projy@mk-market is in the shared .claude/settings.json. Teammates will get the plugin from the committed ks.toml when they run ks sync. Remove this native copy? no
warning: restart Claude Code to load the changes
note: Codex native plugins use user scope. Run `ks adopt -g --agent codex`.
note: projy@mk-market
  cause: projy@mk-market remains installed in Claude Code project scope
  help: To remove it later, run
        `ks adopt --remove-project-scope projy@mk-market`.
note: 1 plugin copy not adopted (reasons above)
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
  Finding native plugins  0s
  Waiting for scope  0s
  Finding native plugins  0s
  Probing plugins  0 of 1  0s
  Planning adoptions  0 of 1  0s
Adopt into ks  Claude Code, project scope

  adopt  1  match what is installed now
  leave  0  not adoptable, left as they are

  Names of all 1: ks adopt --dry-run -v

? Adopt this package: projy, whose code matches what runs now?
  y  yes, adopt them
  n  no, adopt nothing (default, same as Enter)
  c  choose plugins to leave out
Adopt this package: projy, whose code matches what runs now? yes, adopt them
  Removing native copies  0 of 1  1s
? projy@mk-market is in the shared .claude/settings.json. Teammates will get the
  plugin from the committed ks.toml when they run ks sync. Remove this native
  copy?
  y  yes, continue
  n  no, change nothing (default, same as Enter)
projy@mk-market is in the shared .claude/settings.json. Teammates will get the plugin from the committed ks.toml when they run ks sync. Remove this native copy? yes
warning: restart Claude Code to stop the removed plugins
note: Codex native plugins use user scope. Run `ks adopt -g --agent codex`.
note: Reinstall journal: <scratch>/state/adopt-journal.jsonl
Adopted 1 package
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
projy = { marketplace = "mk-market", agents = ["claude"] }

[marketplaces]
mk-market = "https://example.test/mk"
```

## 10. Doctor repairs a damaged install

The native copy reinstalled in section 8 is removed again, so the machine is clean. Then a generated plugin folder is deleted. Doctor says what is wrong, `--fix` rebuilds it from the lock, and a second run finds nothing.

```text
$ claude plugin uninstall demo@mk-market --scope user --keep-data
✔ Successfully uninstalled plugin: demo (scope: user)
[real-home audit: agent config identical]
deleting: state/agents/claude/p-adac00dd/marketplace-2/plugins/plain
$ ks doctor
This project
error: Claude Code managed files or settings have changed
  cause: the generated plugin folder for plain is missing
  help: `ks doctor --fix`
Machine-wide checks
note: 1 Claude Code plugin installed outside ks
  help: `ks adopt --dry-run` or `ks adopt -g --dry-run` for user installations
note: agent versions: Claude Code 2.1.353 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
[exit 1]
[real-home audit: agent config identical]
$ ks doctor --fix
Repairing managed installations in `<scratch>/work/proj`
warning: restart Claude Code to load the changes
Rebuilt the managed installation for Claude Code from the lock
Machine-wide checks
note: 1 Claude Code plugin installed outside ks
  help: `ks adopt --dry-run` or `ks adopt -g --dry-run` for user installations
note: agent versions: Claude Code 2.1.353 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
No problems found
[exit 0]
[real-home audit: agent config identical]
$ ks doctor
Machine-wide checks
note: 1 Claude Code plugin installed outside ks
  help: `ks adopt --dry-run` or `ks adopt -g --dry-run` for user installations
note: agent versions: Claude Code 2.1.353 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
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
note: agent versions: Claude Code 2.1.353 (tested 2.1.345, 2.1.347), Codex 0.170.0 (tested 0.170.0)
No problems found
[exit 0]
[real-home audit: agent config identical]
```

## 12. Doctor and the registry (test harness, not the shipped binary)

The release binary speaks HTTPS only, so this section comes from an ignored test that serves a signed sample registry over loopback HTTP and runs the real doctor command in process. The lock names `example` 1.1.0, which the registry yanked, and `risky` 1.0.0, which it took down as malware.

```text
HOME=<scratch>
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
