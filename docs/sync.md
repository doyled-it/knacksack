<!-- diataxis: reference -->

# Sync commands

These commands use the project containing the current directory. Pass `-g`
or `--global` to use the global manifest, lock, and installation markers.

| Command | Result |
| --- | --- |
| `ks add <spec>...` | Add or edit direct dependencies and install the result. |
| `ks remove <package>...` | Remove direct dependencies and uninstall packages that no remaining root needs. |
| `ks update [<package>]` | Refresh eligible versions, show the lock diff, and reconcile the agents. |
| `ks outdated` | Check online for compatible and latest versions of direct dependencies. |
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

## Add

Each spec is a package name or `name@<semver requirement>`. A bare name
looks up the registry and records the selected `owner/name` in `ks.toml`.
Pass an explicit source if the name is ambiguous. To add a package listed
only in a marketplace, use `ks add <name> --marketplace <marketplace>`.

| Option | Effect |
| --- | --- |
| `--git <url>`, `--subdir <directory>` | Read from a Git repository, optionally from a subdirectory. |
| `--marketplace <marketplace>` | Read from the named marketplace. |
| `--registry <owner/name>` | Select an exact registry package. |
| `--path <directory>` | Read from a directory relative to the manifest. |
| `--rev <commit>`, `--branch <branch>`, `--tag <tag>` | Select a Git commit, branch, or tag. |
| `--without <part>` | Exclude a part. Repeat to exclude several parts. |
| `--agent <agent>[,<agent>]` | Record the dependency's agent targets. |
| `--trust` | Accept the executable parts listed for confirmation. |

Source and pin options require one spec. Adding an existing name updates
its entry and preserves options you omit. Repeated `--without` and `--agent`
options add to the existing exclusions and agent targets. For an unpinned tagged package,
add records a caret requirement such as `^2.1.0` when the existing requirement
is missing or `*` and you omit the requirement. Pinned Git entries keep their
pin, and explicit requirements are preserved. A new untagged package uses `*`
when you omit the requirement.

If there is no manifest, add creates one at the selected scope and reports
the path. Project discovery stops at the nearest Git or home boundary
and checks only the current directory if neither boundary is present.
A project manifest can be created in the current directory except the
home directory itself and locations inside the global config directory. A package folder with
`[package]` and no `[dependencies]` is an authoring folder. Run add from
the project that uses the package.

Add resolves and confirms changes before saving. It writes `ks.toml`,
then `ks.lock`, then reconciles the agents. If agent apply fails, both
files retain the requested dependencies. Run `ks sync` to retry.

## Remove

Pass one or more direct dependency names. Remove reports the direct
dependencies for an unknown name and the requirers for a transitive
name. It prunes the lock using the remaining roots. A dependency that
another root needs stays in the lock. Use `--trust` to accept the listed
executable parts for remaining packages without a prompt. Removing the
final dependency writes an empty lock and removes the scope's owned installations.

Lock pruning works offline. Applying the result may fetch uncached
surviving packages. If those fetches fail, the pruned manifest and lock
are saved and remove exits 1. Once the sources are reachable, run
`ks sync` to finish reconciliation.

## Update

With no package name, update refreshes all eligible versions. A package
name limits the version upgrade to that package. Update also revalidates
each declared HTTPS marketplace with a conditional request when its cache
has a verified ETag.

The diff shows package versions or short commits, package additions and
removals, marketplace changes, and approval changes. When the package tree
changes, a part present in both locks gets one line. It can report a definition
edit, a change to code shipped with the package, or both edits. An unchanged
approval is listed only with `-v`, or beside a part that asks.
The line also reports changes to declared powers. If the part digest changed
and the earlier tree is unavailable, the line reports a change without naming
its cause. `is new` applies to a part the old lock lacked and `is removed` to a
part a surviving package dropped. Parts excluded by `without` are omitted.
Use `--trust` to accept the listed parts. Use `--dry-run` to show the diff and
required confirmations without writing files or running agents. Resolution and
fetch failures leave the existing lock in place.

On remove, update, and sync, `--agent` restricts the current run.

## Outdated

Outdated checks direct dependency sources online. The result shows the
locked version, the newest version compatible with the manifest requirement,
and the latest available version. For untagged Git packages it shows the
short locked commit and the current tip when the tracked ref changed.
Transitive packages show `held by <parent>`. For a newer compatible registry release, notes name added or changed executable records and any kinds with undeclared parts.

An unreachable source is reported on its package row. Other packages are
still checked and the command exits 0. Outdated leaves the lock and agent
installations alone. `--json` returns the same rows as structured data.

## No-op sync and the stamp

A successful full sync stores `synced.json` under
`<state>/commands/<scope-key>/`. Schema 4 records the scope key, the knacksack
version, SHA-256 hashes of both scope files, the local package directories to
rehash, each locked tree's package layout, and the packages skipped for each
agent.

When the stamp matches and the agents' owned installations are current,
`ks sync` reports `Audited` without starting an agent or opening a network
connection. The audit uses the recorded package layouts and skips. Removing
cached trees leaves installed plugins available and preserves this fast path.
A changed input file, changed path package, or unusable stamp causes a full
check. Schema 4 rejects older stamps independently of the knacksack version.
A successful full check replaces the old stamp. The audit skips agent version
checks and version warning history. It checks the installed hook IDs of enabled
Codex plugins against the user settings and sends missing grants to the
executable review.

A full sync checks installed agent versions. Coverage includes the exact
versions tested by ks and newer stable patches on the same major and minor
version. For a version outside coverage, ks warns once per agent and version
series and lists the exact tested versions. This also covers a prerelease of
a newer patch. The history
lives in the [state directory](environment.md#folders) and is shared across
scopes. An unreadable history does not suppress warnings. A version older than
all tested versions warns on every full sync.
Dry runs can show an unseen warning and leave the history unchanged.
Use `ks doctor` to check the installed version and its coverage at any time.

Per-marketplace inventory was tested with codex-cli 0.170.0 using
`plugin marketplace list --json` and `plugin list --json --marketplace=<name>`.

Codex skips plugins that contain only agent definitions and accompanying
manifest or documentation files. It also skips plugins whose hooks use more
than one file. A full sync reports each skip for Codex.
Claude Code can still install the plugin, and its dependencies are eligible
for installation as usual. The lock keeps the requested agent targets.
`ks list` reports an install or failure from the ownership marker first.
For a package absent from the marker, a valid stamp can supply `skipped`.
Without a valid stamp, an uninstalled package appears as `missing`.

Regular sync, add, remove, and update hold an exclusive command lock for
the selected scope. Lock uses that guard when the agent state directory
is usable. The wait for another command to release the guard is up to
10 seconds. A verified no-op sync can audit a scope with read-only state.

An agent is present when its executable is on PATH, its config directory
exists, or the selected scope has an ownership marker for it. A slow sync
reports absent agents unless `--quiet` is set. If an explicitly selected
agent is unavailable, the command fails. With no agent available, add and
remove report which files they wrote and show the sync command to run later.

## Fetches and apply failures

A fetch failure during `sync`, `add`, `update`, or `lock` leaves the
manifest, lock, and installations unchanged. A fetch failure for a surviving
package in a pruned lock saves the removal and leaves installations
unchanged. When fetching missing trees from a lock, knacksack lists the
failed packages in one diagnostic. During adapter apply, packages can
succeed independently. After a partially failed apply, rerun `ks sync`
to reconcile the saved lock.

A dry run may use the network. It clones into a private scratch directory
and leaves the real package cache, manifest, lock, and agent installations
unchanged. It takes no command lock and lists the executable parts that
would need confirmation.

## Online registry recheck

A sync that fetches or installs a registry package checks its version against
a fresh verified registry record before fetching and again before applying
changes. For a cached tree that needs installation, the check runs before
the approval prompt and before apply. Requests use conditional transfers
and a 10-second deadline per request. Packages already current on every
targeted agent and no-op syncs make no install-time registry requests.

- A plain yank emits a warning and permits installation of the locked version.
- A malware flag blocks installation. When a clean, compatible release is
  available, `ks update <name>` replaces the flagged locked version.
  `ks update` without a name considers all packages for replacement.
- A verified record whose source, commit, or checksum differs from the lock
  blocks installation and update.
- An unavailable registry blocks installation by default. Reconnect, or use
  `ks sync --skip-registry-check` to install from the lock.

`sync`, `add`, `remove`, `update`, and `lock` accept
`--skip-registry-check`. This skips the install-time registry requests,
checks tree checksums, and emits one warning listing the unchecked
packages. Git fetches and registry lookups needed for dependency resolution
still run. Only packages locked through the registry receive these checks.
Entries locked through Git, a marketplace, or a transitive edge to a
non-registry source use their recorded transport.

`ks outdated` shows `yanked` or `malware` in the registry column and
in `--json` for the locked registry version, even when it is ineligible
as a candidate. The column says `not configured` when no registry is set
up and `unreachable` when the registry cannot be read. An unreachable
source is reported on its package row. `ks list` aligns its columns across
all rows.

## Executable part approvals

Sync asks once before installing executable parts that need confirmation.
Installing a package for an agent that does not own it in this scope requires
review of the parts the agent runs, even when the lock and machine already
approve them. This includes installing from a lock written before sync.
The prompt groups parts by package and agent and shows what each part runs or loads, what its
publisher says it needs, and why it needs confirmation. For a package from a folder
marketplace, one line beneath the package header shows the resolved folder and
the path declared in the manifest. Each powers statement starts with
`The publisher says` and ends with `Nothing enforces this yet.` The entries
themselves come with `-v`. Each selectable number covers a loader hook event, a
skill or command containing a frontmatter hook, or one MCP server, language
server, monitor, module or command setting. A part with no powers table says `does not say what it
may do` and tells you to assume unrestricted reads, writes and network access.

| Situation | Example reason |
| --- | --- |
| New part | `new` |
| Definition changed | `the definition changed since you approved 1.0.0` |
| Shared code changed | `code shipped with this package changed since you approved 1.0.0` |
| Definition and shared code changed | `code shipped with this package and the part's definition changed since you approved 1.0.0` |
| Declared powers changed | `the declared powers changed since you approved 1.0.0` |
| Earlier executable content unavailable | `changed since you approved 1.0.0` |
| Same tree with an older approval digest | `approved under an older digest format` |
| Local confirmation needed | `the lock approves this; confirm it on this machine` |
| Codex hook grant needed | `this hook needs a Codex trust grant` |
| Codex confirmation for a new store checksum | `content changed since you confirmed it` |

When content and powers both changed, the reason mentions both. Raw hook IDs
appear only with `-v` and in `--json`. Enter `y` to accept the listed parts.
When the prompt offers `s`, enter it and then the numbers to skip, such as
`1,3`. Sync asks again for an invalid list and declines after three invalid
attempts. A valid list accepts the remaining parts in the same review.

Only direct dependencies in the root `ks.toml` can be skipped at the prompt.
To exclude part of a transitive dependency, add it directly with
`ks add <pkg> --without <entry>`. A skip applies to every agent, even if you already approved the part for one agent.
Skipping a frontmatter hook leaves out its container, including hooks in other
files in the same skill folder. These are the group and hook lines from a
sample prompt.

```text
  1. skill s1 (3 hooks)
    skipping this leaves out the whole skill s1, including hooks in other files in its folder
    hook: pre_tool_use in skill s1 (skills/s1/SKILL.md) runs `first-hook`
    hook: pre_tool_use in skill s1 (skills/s1/SKILL.md) runs `second-hook`
    hook: pre_tool_use in skill s1 (skills/s1/reference.md) runs `reference-hook` (cannot be skipped on its own; skipping skill s1 also leaves it out)
```

Sync records skips as `without` entries in the manifest, writes the lock, then
applies the installation. Declining leaves the manifest, lock, approval records,
and agent settings unchanged. When new or changed executable parts need
approval, declining or running unattended without `--trust` exits 1. The
unattended error names the parts that need approval.

In `--json` output, each `needed` entry includes `history`. The string `"new"`
means the earlier lock had no approval for that part. An `unchanged` object
includes the previously approved revision in `approved`. A `changed` object
includes `approved` and these fields.

| Field | Meaning |
| --- | --- |
| `history.changed.reason` | `changed`, `definition_changed`, `code_changed`, `code_and_definition_changed`, `powers_changed`, or `older_digest_format`. |
| `history.changed.powers_changed` | Boolean that reports a change to declared powers, including alongside an executable change. |

Use `ks sync --trust` to accept all listed parts in an unattended run.
`--trust` never skips parts.
With `--locked`, the prompt offers acceptance or decline, and sync exits 4
if it would add a lock approval. Use
`ks sync --locked --trust` when the lock already approves the parts and
this machine still needs to confirm them.

For a package from the same source, sync reuses an approval when that part's
digest and powers still match. Editing only a skill's Markdown body normally
keeps existing approvals. A definition-only edit affects that part's approval.
A change to shared code requires approval for every executable part in the
package. A part excluded by `without` loses its carried approval during
resolution. Codex still requires confirmation for a hook when the package's
store checksum changes. A machine-wide hook confirmation alone cannot grant
trust to a new installation. Sync needs matching pending grant evidence or
fresh consent for that scope.
If an install fails before the agent records ownership, a retry reviews its
executable parts again unless matching pending hook grant evidence covers them.

Before granting a confirmed hook in Codex, sync writes
`pending-hook-grants.json` in the scope's command state directory. Each
entry binds the scope, plugin, hook ID, and store checksum. A later sync
resumes an unfinished grant for the same contents and clears the entry
once the Codex marker records the grant. A changed checksum requires new
confirmation. If an installed hook has no trust entry, no recorded revocation,
and no unfinished grant, sync includes it in the same prompt as other parts
that need approval. When the hooks already installed are the only parts that
need approval and sync has no other changes to apply, declining or running
unattended exits 0 with a warning and leaves the scope unchanged. The status
line says hook trust is pending. The warning names the package and hooks,
appears with `--quiet`, and is included in the `--json` warnings array.
In a successful JSON report, `hook_trust_pending` is true when sync deferred
this review, and `needed` lists the hooks. Run `ks sync` (`ks sync -g` for
global installs) in a terminal to review the hooks. Add `--trust` to approve
in an unattended run.

A revoked hook without an unfinished grant stays untrusted. Once sync records
that revocation, later no-op runs leave the hook alone. Use `ks sync --trust`
(`ks sync -g --trust` for global installs) to restore a revoked grant.

See the [lock format](lock.md), [dependency resolution](resolution.md), and
[recorded powers scenarios](proof/powers.md).

### Exclusion selectors

Use these entries in a dependency's `without` list or with `ks add --without`.

| Selector | Removes |
| --- | --- |
| `hooks` | Plugin hook loaders and their modules |
| `hook:<event>` | Every plugin loader hook for a snake_case event such as `hook:session_start` |
| `mcp:<name>` | One MCP server |
| `lsp:<name>` | One language server |
| `monitor:<name>` | One monitor |
| `module:<path>` | One module registration, by its package-relative path |
| `setting:<name>` | One command setting, by its key in `settings.json` |
| `skills/<name>` | One skill |
| `commands/<name>` | One command |
| `commands` | All commands supplied by the plugin |
| `agents/<name>` | One agent definition |
| `agents` | All agent definitions supplied by the plugin |

Exclude a frontmatter hook by excluding the skill, command, or agent file
that contains it. An event selector applies to plugin hook loaders.
Sync validates the original executable loaders before applying exclusions, so
a malformed hook loader stops sync even when `without` contains `hooks`.

## Warnings after a change

### Known re-ask or restart causes

The hook event compatibility update bumps the marketplace generator from 4 to 5.
The first sync for each affected scope and agent reapplies every managed
package there and asks you to restart the agent. Existing lock approvals
keep their digests.

Sync asks you to restart each agent to load package changes. When an
installed hook or MCP server in a retained package changed or was removed,
the cause is `the previous version of a hook or MCP server may run once
more`. When another kind of executable part in a retained package changed
or was removed, the cause is `the previous version of code this package runs
may run once more`. Sync compares part digests in the two locks. Changes to
skills, text or a publisher's declaration alone give no cause.

When sync removes plugins, it asks you to restart the affected agent to stop
them. A sync that also installs or updates packages prints both warnings for
that agent.

Sync groups new hooks from plugin hook loaders into one count per package.
Only hooks available to a selected agent count. Frontmatter hook notices
identify the skill or command that contains the hook. Use `-v` to see
individual hook IDs and names of agent definitions.

The Codex approval review uses the exact event keys accepted by the tested
version. Codex 0.170.0 skips PostToolUseFailure and UserPromptExpansion, as
well as aliases such as `postToolUse`. Sync and doctor give one note per
affected package with counts by event. Use `-v` for hook IDs. These notes do
not affect the exit status. Hooks still go through normal review for any
other target that runs them. If doctor reports an event outside the tested
list, update ks. See the [loader probe](proof/adapters-codex.md#hook-event-spelling).

Codex starts MCP servers only from plugins enabled in the user config, and a
project install enables the plugin in the project. When a project-scope
install or update includes an MCP server for Codex, sync warns once that
Codex does not start MCP servers from project plugins, and names the
`ks add -g <package> --agent codex` command that gives the server to Codex.
A later command that does not touch the package does not repeat it.
A verification finding reads `<agent> does not match what ks installed`.

`--skip-registry-check` prints one warning with the cause `not checked for
yanks: <packages>`.
