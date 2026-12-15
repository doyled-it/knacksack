<!-- diataxis: reference -->

# Sync commands

These commands use the project containing the current directory. Pass `-g`
or `--global` to use the global manifest, lock, and installation markers.

| Command | Result |
| --- | --- |
| `ks sync` | Resolve the manifest when needed and reconcile the selected agents with `ks.lock`. |
| `ks sync --locked` | Reconcile agents using the existing lock. Exit 4 if the manifest requires a new or changed lock. |
| `ks sync --agent claude,codex` | Restrict this run to the listed agents. The lock retains each package's requested targets. |
| `ks sync --dry-run` | Resolve in memory and show planned steps by agent and scope. |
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

The first sync after this upgrade rebuilds Claude and Codex plugins for the
new generator version.

Regular sync holds an exclusive command lock for the selected scope. If
another command holds that lock, sync waits up to 10 seconds.

An agent is present when its executable is on PATH, its config directory
exists, or the selected scope has an ownership marker for it. A slow sync
reports absent agents unless `--quiet` is set. If an explicitly selected
agent is unavailable, the command fails.

## Fetches and apply failures

Fetch failures abort sync before any manifest, lock, or installation change.
When fetching missing trees from the lock, sync lists each failed package in
one diagnostic. During adapter apply,
packages can succeed independently. After a partially failed apply, rerun
`ks sync` to reconcile the saved lock.

A dry run may use the network. It clones into a private scratch directory
and leaves the real package cache, manifest, lock, and agent installations
unchanged. It takes no command lock and lists the executable parts that
would need confirmation.

## Hook and MCP approvals

Sync asks once before installing hooks or MCP servers that need confirmation.
The prompt shows each part's command or URL, including MCP arguments and
environment variable names, and labels it `new`,
`the lock approves this; confirm it on this machine`,
`this hook has not been confirmed for Codex on this machine`, or
`content changed since you confirmed it`. Enter `y` at
`Install these? [y/N]` to proceed. Declining leaves the manifest, lock,
approval records, and agent settings unchanged.

Use `ks sync --trust` to accept all listed parts in an unattended run.
With `--locked`, sync exits 4 if it would add a lock approval. Use
`ks sync --locked --trust` when the lock already approves the parts and
this machine still needs to confirm them.

Before granting a confirmed hook in Codex, sync writes
`pending-hook-grants.json` in the scope's command state directory. Each
entry binds the scope, plugin, hook ID, and store checksum. A later sync
resumes an unfinished grant for the same contents and clears the entry
once the Codex marker records the grant. A changed checksum requires new
confirmation. A revoked hook without an unfinished grant stays untrusted.
Once sync records that revocation, later no-op runs leave the hook alone.

See the [lock format](lock.md) and [dependency resolution](resolution.md).
