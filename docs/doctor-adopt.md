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
