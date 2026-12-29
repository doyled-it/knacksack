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
Terminal output groups findings under `This project` or `Global scope` and
`Machine-wide checks` when those groups have findings.

Doctor and adopt skip only regular `.pyc` files directly inside a
`__pycache__` folder the package does not ship. Python can load a planted or
edited bytecode file in such a folder without doctor or adopt detecting it.
Run `ks doctor -v` to list the skipped folders.
Codex hook trust grants still compare the full cache contents.

Doctor starts agent processes to list installed plugins and to read marketplace
details for duplicate checks and verbose output. For
each agent with ks-owned packages in the selected scope, it also runs the
agent's verification checks. Codex verification starts its app-server to read
skills, hooks, and MCP status. Codex does not start MCP servers from
project-scope plugins, so project verification skips their MCP status.
Verification has a 60-second budget. One note lists each detected agent's
installed version and exact tested versions. The note marks versions outside
coverage. Coverage includes newer stable patches on a tested major and minor
version. If detection fails, doctor reports the command failure.

Doctor and adopt read the Codex inventory one marketplace at a time. They skip
registrations that report a source type other than `local` or `git`, ignoring
case, and name the skipped catalogs in one note. Verification checks only the
marketplace recorded for the managed scope.
A stale or broken registration or a failed marketplace read makes the entire
Codex inventory fail in both commands.

| Option | Effect |
| --- | --- |
| `-g`, `--global` | Check the global scope. By default the scope is the project that contains the current directory. Outside a project, only the machine-wide checks run. |
| `--fix` | Rebuild affected managed installations from the lock. Also offer to remove ks state for missing projects whose parent folders still exist. |
| `--offline` | Skip the registry check and name the packages that were skipped. Repair requires all locked trees to be present in the store. |
| `--yes` | Confirm removal of stale project state with `--fix`. Without a terminal, state removal requires this flag. |
| `-q`, `--quiet` | Show problems and warnings in terminal output. |
| `-v`, `--verbose` | Show details such as individual native plugins and unused marketplaces. |
| `--json` | Write one object with `status` and `findings` to standard output. |

The registry check uses the verified registry index and has a 20-second overall
deadline. It stops on a transport failure. If a package record is missing or
fails verification, doctor checks the remaining records and lists the packages
it could not check.
An absent agent is a problem when a locked package explicitly targets it.
When plugins are installed both outside ks and by ks, doctor counts them for
each agent. Use `-v` for the package names. Run the `ks adopt --dry-run`
command shown in the warning to review how to bring the native copies under
ks management. For removal, use the individual remove commands shown with
`-v`. JSON includes each duplicate finding.

Without `--fix`, doctor leaves ks and agent state unchanged. With `--fix`, it
prints each action before it runs unless `--quiet` is set. After a managed
repair, it reports whether it rebuilt each agent's managed installation from
the lock and checks again for remaining problems. Doctor names a missing generated plugin
folder by plugin and shows other missing generated files relative to the state
directory. Use `-v` to see the underlying filesystem error. Repair uses cached
trees and can fetch missing trees when online.
If another command clears the Git cache during repair, doctor shows the
scoped repair command to rerun.
If repair requires trust approval, doctor gives the sync command that can ask
for it. For a missing Codex hook grant, doctor suggests `ks sync` for a
project install or `ks sync -g` for a global install. It includes `--trust`
for revoked grants and unattended sessions. When Codex rejects a hash in
settings, doctor directs you to review the hook in Codex.

Doctor preserves user enablement choices and previous marketplace generations
during repair. It leaves native installations and unowned settings for the
user to manage.

Doctor checks that a recorded sandbox launcher link exists and resolves to the
running binary. It accepts either executable name, `ks` or `knacksack`, from
the same installation directory. With wrapped packages present, missing or
dangling launcher links cause doctor to exit 1. Use `ks sync` to restore the
link or `ks doctor --fix` to repair it. If that repair fails, doctor exits 1.
A link to a different binary produces a warning. Doctor also compares
generated commands with the wrappers derived
from the locked source tree and names the affected package and parts. Before
reporting a missing wrapper, doctor checks that sandboxing is enabled for the
scope and that the launcher can start a sandbox in the current environment.
Use scoped `ks sync` or `ks doctor --fix` to repair these findings.

Doctor warns when per-part folders under `<state_dir>/sandbox/tmp` total over
256 MiB or have had no changes for over 30 days. It reports a lower bound on
size if the scan reaches 100,000 entries, 32 levels, or two seconds. Directory
opens avoid symlinks where supported. Concurrent changes can affect the
read-only size estimates. On Linux, it notes locked packages with declared
filesystem paths missing in the current environment. Landlock skips these
paths at launch. Use `-v` for up to three paths per package and the count of
connections the sandbox proxy logged in the last seven days. JSON includes
these details and reports each installed part's
[sandbox status](sandbox.md#reading-json) in `executables`.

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
The ID `marketplace_folder_missing` identifies a locked folder marketplace
whose directory is absent. `marketplace_folder_unreadable` identifies other
folder access failures. `lock_unreadable` identifies a lock that doctor could
not read or parse.

Notes with the ID `skipped_python_bytecode` also include `package` (the package
name) and `folder` (the cache folder path relative to the plugin root).

| Sandbox finding ID | Meaning |
| --- | --- |
| `sandbox_launcher` | The recorded link is missing, dangling, or points to an unexpected target. |
| `sandbox_launcher_repair_failed` | Doctor could not recreate a missing or dangling launcher. |
| `sandbox_wrapper_mismatch` | A generated command differs from the sandbox command expected for the locked package. |
| `sandbox_temporary_folders` | Temporary storage exceeds an age or size threshold, or the scan reached a limit. |
| `sandbox_missing_paths` | On Linux, a package declares filesystem paths unavailable in the current scope. |
| `sandbox_denials` | The sandbox proxy log records recent blocked connections. |
| `sandbox_active` | Counts hooks and MCP servers configured to start inside the sandbox. |
| `sandbox_partial` | Shows a part affected by platform limits. |
| `sandbox_observation` | A note when the sandbox limits the observed access or you turned it off with `--no-sandbox`. A problem when the access is unrestricted for another reason. |
| `sandbox_off` | The scope was synced with `--no-sandbox`. |
| `sandbox_probe_failed` | The launcher could not start a sandboxed command during the probe. |

## `ks adopt`

```text
ks adopt [--dry-run] [--yes] [--trust] [--agent claude|codex]
         [--remove-project-scope] [<plugin>...]
```

Adopt selects Claude Code project and local installations in the current project.
`-g` selects user-scope installations, including Codex. Supply a plugin name
or `name@marketplace` to limit the selection. Built-in and managed copies are
excluded from native inventory.

If `ks adopt` cannot read a selected agent's native plugin list, it stops
before changing `ks.toml`, `ks.lock`, or any installations. A dry run marks
proposed entries as unwritten and leaves out their agent targets. The retry
command keeps your scope, agent selection, and plugin names. If only one list
fails while checking both installed agents in user scope, the error also gives
the `--agent` command to adopt from the other agent alone.

| Option | Effect |
| --- | --- |
| `--dry-run` | Show the plugin keys, agents, scopes, source, proposed dependency, and any version or revision changes. Source history checks can use the network. |
| `--yes` | Confirm the listed adoptions and version changes, including without a terminal. |
| `--trust` | Accept the executable parts that require approval. |
| `--agent claude\|codex` | Consider native copies on one agent. |
| `--remove-project-scope` | Allow removal from the shared Claude Code project settings. |
| `--json` | Emit one JSON object for the outcome or command error. |

Adopt declares the original Git or HTTPS marketplace in `[marketplaces]` and
records the selected commit and any matching version in `ks.lock`. New
dependencies in `ks.toml` use the marketplace without a version or commit pin,
so `ks outdated` can find later releases and `ks update` can select them.
Existing version and commit pins stay in place.
It restricts a dependency to the agent on which it found the native copy. When
both agents use the same package source and subdirectory, they share one
dependency. Local-directory marketplaces, credentialed addresses, and
conflicting aliases or package sources are reported as blockers. A missing
project `ks.toml` is created when there is a dependency to add. Adopt uses
the nearest Git ancestor below your home folder. If there is none, it uses
the current directory. Use `ks adopt -g` from your home folder for user-scope
plugins. If an existing shorthand dependency resolves to the same source,
adopt keeps its version range and agent targets. If an existing pin restricts
the agents, adopt leaves copies on other agents in place.
Native plugins that are also dependencies of other adopted plugins become
direct dependencies. Removing the parent with `ks remove` leaves those direct
dependencies in place.

Codex copies are matched by their cache contents against the plugin's source
repository, including a re-exported plugin's upstream repository and package
directory. Adopt checks the source tip first, then up to 200 earlier revisions
that changed the package directory. Adopt gives tip lookup and cache comparison
20 seconds in total. If it finds the tip but cannot find a cache match, it
selects the source tip. The preview shows when the comparison timed out.
When the agents have different revisions of the same source, adopt gives
the revision comparison a separate 20-second budget. It selects the newer
revision for both when it can finish the comparison. If it times out, the
preview shows the known native revisions and adoption locks the source tip.

The dry-run preview lists proposed `[marketplaces]` entries after the plugin blocks.
For a re-export, the plugin block shows the upstream repository and package
directory, followed by the marketplace it came through.
A plugin excluded by a rule has a `not adopted` note with the reason. The
result gives one count of skipped copies. Use `--dry-run -v` for the names and
details behind the interactive counts, including the installed and selected
versions and revisions when known. The result counts adopted packages,
including entries already in `ks.toml`, and reports native removals separately.

In an interactive run, the first question names the packages whose executable
parts match the enabled native copies. Press `c` to choose packages to leave
out. In a terminal that supports [full-screen reviews](environment.md#variables),
the adoption counts appear above the Decision box. After acceptance, scrollback
shows the selected and excluded names and a `ks adopt --dry-run -v` command
for the detailed preview. A disabled native copy gets a separate review and
a question that defaults to No. Codex's native inventory omits hook trust status, so adoption also
reviews each Codex plugin with native hooks separately, even if the files
match.

Each review shows the selected source, its marketplace when applicable, and
the target agents. Changed parts, an unknown or different revision for a
plugin with executable parts, unreadable native files, and a timeout that
selects the source tip can also trigger a separate review. An abbreviated
revision needs at least seven hexadecimal digits to match the start of the
selected revision.

Adopt skips copies on an agent that cannot load the package because it contains
only agent definitions or uses hooks in more than one file. These copies stay
installed and are left out of the confirmation count. If no eligible copies
remain for a package, adopt leaves it out of the proposed manifest and lock
edits. When a new declaration loses its Codex copy and keeps its Claude Code
copy, adopt writes `agents = ["claude"]`. The skip is informational in an
unnamed scan. A named request for the skipped copy exits 1.

Adopt lists parts that need approval in the executable review. This includes
installed hooks that sync can review for a missing grant. Use
`--dry-run --json` to get them in the `target_reviews` field.
`--yes` confirms adoption and does not
approve executable parts. Approve the parts at the separate trust prompt or
pass `--trust` to accept them in an unattended run.

Adopt requires approval for every executable part in its trust prompt.
Declining a plugin's individual review leaves its native copies in place.
Declining the matching group cancels adoption. A Codex native copy with hooks
always gets its own review, because the native inventory cannot show whether
its hooks are trusted. Declining that review prints `Nothing changed.` and
leaves the copy in place. If a hook still has no recorded trust when removal is
checked, the native copy stays installed and adoption exits 1. Per-part
skipping is unavailable during adoption because it changes the managed copy.
If the prompt includes an unrelated dependency already in `ks.toml`, run
`ks sync` first to review or skip its parts.

Adopt publishes `ks.toml`, writes `ks.lock`, then syncs. It checks the managed
copy before removing the native copy. Codex verification checks the installed
plugin and its expected parts through the app-server. For Claude Code, ks
checks the managed settings and files and validates the plugin manifest.
The managed plugin must be enabled. These checks cannot confirm what the
agent actually loaded. When the validator reports only that the plugin's
exact name is reserved, adopt records a note and can remove the native copy.
Other validation errors are reported and the native copy stays installed.
If another command clears the Git cache during adoption, the retry help
includes the selected scope, agent, and plugin names.
If adoption was interrupted after writing the manifest, rerun the command to
finish sync before the removal checks. Once the managed copy is installed and
eligible missing hook grants are resolved, the rerun goes directly to those
checks. If Codex reports an untrusted hook there, adopt keeps the native copy.
It suggests sync when a missing grant can be reviewed through sync.

Removing a Claude Code project-scope plugin edits `.claude/settings.json`.
Approve that removal for each plugin at the terminal or pass
`--remove-project-scope`. Teammates get the plugin from the committed
`ks.toml` when they run `ks sync`. Local-scope removal uses local settings.
A user-scope copy of the same plugin stays installed alongside the project copy.
If you leave the project-scope copy in place, adopt gives the command to
remove it later.
When matching source files are available, adopt checks for local edits and
asks separately before removing a modified copy. In native Claude Code installs,
this check ignores the top-level `.in_use` folder that holds one small file per
running session.
The preview counts copies whose local edits could not be checked. Use `-v` for
the reason for each copy.
The reinstall journal cannot restore edits made to the native cached files.

Before each removal, adopt records the reinstall command in
`adopt-journal.jsonl` in the [state directory](environment.md#folders).
Adopt prints the journal path when it adds a record. Run the recorded command
to reinstall the native copy. Claude Code is invoked with
`--keep-data` to preserve persistent plugin data. Codex removes the agent's
cached copy and offers no `--keep-data` flag. Marketplace registrations stay
in place. After removal, restart the agent named in the warning to stop the
removed plugins. If a removal fails, adopt leaves both copies, records
`"event":"removal_failed"` in the journal, and prints how to finish.

| Exit code | Meaning |
| --- | --- |
| 0 | Adoption succeeded, there was nothing to adopt, or you declined adoption with no named plugin blocked. In an unnamed scan, copies with unavailable native source information are informational. Deferring shared-settings removal is also informational. |
| 1 | A named plugin was blocked, inventory could not be read, a source was unreachable, resolution failed, or a removal or verification failed. Without a terminal, adoption requires `--yes` unless you use `--dry-run`. |
| 2 | Invalid command-line usage. |
| 4 | `--locked` prevented a change to the lockfile. |

JSON `status` is `ok` or `problems`. `adopted` contains package names,
`removed` contains objects with `agent`, `plugin`, and `scope`, and
`skipped` contains objects with `plugin` and `reason`. With `--json --dry-run`,
the preview goes to standard error. A command error such as a refused
lockfile change uses `{"status":"error","error":{...}}`.
