<!-- diataxis: reference -->

# Sync commands

These commands use the project containing the current directory. Pass `-g`
or `--global` to use the global manifest, lock, and installation markers.

| Command | Result |
| --- | --- |
| `ks sync` | Resolve the manifest when needed and reconcile the selected agents with `ks.lock`. |
| `ks sync --locked` | Reconcile agents using the existing lock. Exit 4 if the manifest requires a new or changed lock. |
| `ks sync --agent claude,codex` | Restrict this run to the listed agents. The lock retains each package's requested targets. |
| `ks sync --dry-run` | Resolve in memory and show the steps grouped by agent and scope. Leave scope files and agent installations unchanged. |
| `ks list` | Show the locked packages and each present agent's recorded status. Prints `No packages` when there is no lock. |
| `ks tree` | Show the locked dependency tree from the manifest's direct dependencies. Repeated packages are marked `(*)`. |
| `ks why <package>` | Show every dependency chain to a locked package. Use a full source to distinguish packages with the same name. |

`list`, `tree`, and `why` work offline and start no agent process. In
`list`, agent status is `installed`, `missing`, `failed`, or `-` for a
package that does not target the agent. Status comes from the ownership marker.
Use `--json` on any command for a single structured result on stdout.

## No-op sync and the stamp

A successful full sync stores `synced.json` under
`<state>/commands/<scope-key>/`. The stamp records its schema version, the
scope key, the knacksack version, SHA-256 hashes of both scope files, the local
package directories to rehash, and each locked tree's package layout.

When the stamp matches and the agents' owned installations are current,
`ks sync` reports `Audited` without starting an agent or opening a network
connection. Removing cached trees leaves installed plugins available and
preserves this fast path. A changed input file, changed path package, or
unusable stamp causes a full check.

An agent is present when its executable is on PATH, its config directory
exists, or the selected scope has an ownership marker for it. When no
supported agent is present, sync reports a note. If an explicitly selected
agent is unavailable, the command fails. After a partially failed apply,
rerun `ks sync` to reconcile the saved lock.

See the [lock format](lock.md) and [dependency resolution](resolution.md).
