<!-- diataxis: reference -->

# Doctor and adopt

## `ks doctor`

```text
ks doctor [--fix] [--offline] [--yes]
```

Doctor checks managed settings and generated files against ks ownership records.
It reports differences found by the agents, duplicate plugin names, plugins
installed outside ks, unused marketplaces, and state for missing projects.
It checks the selected lock for yanked versions and malware takedowns.

Doctor starts agent processes to list installed plugins and to read marketplace
details for duplicate checks and verbose output. For
each agent with ks-owned packages in the selected scope, it also runs the
agent's verification checks. Codex verification starts its app-server to read
skills, hooks, and MCP status. Codex does not start MCP servers from
project-scope plugins, so project verification skips their MCP status.
Verification has a 60-second budget.

| Option | Effect |
| --- | --- |
| `-g`, `--global` | Check the global scope. By default the scope is the project that contains the current directory. Outside a project, only the machine-wide checks run. |
| `--fix` | Rebuild affected managed installations from the lock. Also offer to remove ks state for missing projects whose parent folders still exist. |
| `--offline` | Skip the registry check and name the packages that were skipped. Repair requires all locked trees to be present in the store. |
| `--yes` | Confirm removal of stale project state with `--fix`. Without a terminal, state removal requires this flag. |
| `-q`, `--quiet` | Show problems and warnings in terminal output. |
| `-v`, `--verbose` | Show details such as individual native plugins and unused marketplaces, plus untested agent versions. |
| `--json` | Write one object with `status` and `findings` to standard output. |

The registry check uses the verified registry index and has a 20-second overall
deadline. It stops on a transport failure. If a package record is missing or
fails verification, doctor checks the remaining records and lists the packages
it could not check.
An absent agent is a problem when a locked package explicitly targets it.

Without `--fix`, doctor leaves ks and agent state unchanged. With `--fix`, it
prints each action before it runs unless `--quiet` is set. Doctor checks managed
installations again after repair. Repair uses cached trees and can fetch
missing trees when online.
If repair requires trust approval, doctor gives the sync command that can ask
for it. Doctor preserves user enablement choices and previous marketplace
generations during repair. It leaves native installations and unowned settings
for the user to manage.

Stale-project cleanup removes the project's ks-owned settings before discarding
its ownership record. If cleanup fails, doctor keeps the record and reports the
settings that still need review.
If Codex is unavailable, doctor keeps its ownership record and lists the
settings keys for manual cleanup in a note.

| Exit code | Meaning |
| --- | --- |
| 0 | No problem remains. Warnings and notes can still be present. |
| 1 | At least one problem remains. |
| 2 | Invalid command-line usage. |

JSON `status` is `ok` or `problems`. Each finding has an `id`, `severity`
(`problem`, `warning`, or `note`), `agent`, `scope`, `headline`, `causes`,
and `fix`. `agent` and `scope` are null when the finding does not identify a
specific agent or scope. `causes` and `fix` are arrays.

## `ks adopt`

```text
ks adopt [--dry-run] [--yes] [--trust] [--agent claude|codex]
         [--remove-project-scope] [<plugin>...]
```

Adopt selects Claude Code project and local installations in the current project.
`-g` selects user-scope installations, including Codex. Supply a plugin name
or `name@marketplace` to limit the selection. Built-in and managed copies are
excluded from native inventory.

| Option | Effect |
| --- | --- |
| `--dry-run` | Show the agent, scope, native source, manifest entry, version, and blockers. Source and tag checks can use the network. |
| `--yes` | Confirm the listed adoptions and version changes, including without a terminal. |
| `--trust` | Confirm hooks and MCP servers that require approval. |
| `--agent claude\|codex` | Consider native copies on one agent. |
| `--remove-project-scope` | Allow removal from the shared Claude Code project settings. |
| `--json` | Emit one object with `status`, `adopted`, `removed`, and `skipped`. |

Adopt declares the original Git or HTTPS marketplace in `[marketplaces]` and
adds a dependency with the installed commit or an exact version requirement.
It restricts a dependency to the agent on which it found the native copy. When
both agents use the same package source and subdirectory, they share one
dependency. Local-directory marketplaces, credentialed addresses, and
conflicting aliases or package sources are reported as blockers. A missing
project `ks.toml` is created when there is a dependency to add.
Native plugins that are also dependencies of other adopted plugins become
direct dependencies. Removing the parent with `ks remove` leaves those direct
dependencies in place.

Adopt publishes `ks.toml`, writes `ks.lock`, then syncs. It checks the managed
copy before removing the native copy. Codex verification checks the installed
plugin and its expected parts through the app-server. Claude Code has no
loaded-plugin query. Its gate checks the managed settings, generated
marketplace and plugin files, and `claude plugin validate`. If adoption was
interrupted, rerun the command to finish installing or retry native removal.

Removing a Claude Code project-scope plugin edits `.claude/settings.json`.
Approve that removal for each plugin at the terminal or pass
`--remove-project-scope`. Teammates get the plugin from the committed
`ks.toml` when they run `ks sync`. Local-scope removal uses local settings.
When matching source files are available, adopt checks for local edits and
asks separately before removing a modified copy. It reports when the check
could not be made.

Before each removal, adopt records the reinstall command in
`adopt-journal.jsonl` in the [state directory](environment.md#folders).
Run that command to reinstall the native copy. Claude Code is invoked with
`--keep-data` to preserve persistent plugin data. Codex removes the agent's
cached copy and offers no `--keep-data` flag. Marketplace registrations stay
in place. If a removal fails, adopt leaves both copies and prints the command
to finish it.

| Exit code | Meaning |
| --- | --- |
| 0 | The command succeeded, including when there was nothing to adopt. |
| 1 | A requested plugin could not be adopted, a removal was blocked, or an operation failed. |
| 2 | Invalid command-line usage. |

JSON `status` is `ok` or `problems`. `adopted` contains package names,
`removed` contains objects with `agent`, `plugin`, and `scope`, and
`skipped` contains objects with `plugin` and `reason`. With `--json --dry-run`,
the preview table goes to standard error.
