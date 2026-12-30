<!-- diataxis: reference -->

# Doctor and adopt

## `ks doctor`

Check managed installs, native inventory, and locked registry packages:

```console
$ ks doctor [--fix] [--offline] [--yes]
```

| Option | Default | Effect |
| --- | --- | --- |
| `-g`, `--global` | Containing project, or machine-wide checks only outside a project | Check global scope. |
| `--fix` | Read-only | Rebuild affected installs from the lock and offer cleanup for missing projects whose parents still exist. |
| `--offline` | Registry checks and fetching available | Skip registry checks and name unchecked packages. Repair needs all locked trees in the store. |
| `--yes` | Confirm before stale-project cleanup | Confirm stale-project cleanup with `--fix`. Required for cleanup without a terminal. |
| `-q`, `--quiet` | Standard text output | Show problems and warnings. |
| `-v`, `--verbose` | Standard detail | Expand findings, including individual native plugins and unused marketplaces. |
| `--json` | Text | Write one stdout object with [doctor results](#doctor-results). |

### Checks

- Compare agent settings and generated files with ownership records.
- Check for duplicate or stale agent state.
- Group findings under `This project` or `Global scope`, and `Machine-wide checks`, as applicable.
- **Absent agent.** Report a problem if a locked package explicitly targets it.
- Start agents for installed inventory, marketplace details, and managed package verification.
- Codex's app-server reads skills, hooks, and MCP status.
- **Codex project plugins.** Skip MCP verification because Codex does not start their servers.
- Verification has a 60-second deadline.
- List detected agent versions and exact tested versions in one note.
- Newer stable patches on a tested major and minor are covered.
- Flag other versions and report detection failures.
- Check the verified registry index for yanks and malware takedowns within 20 seconds.
- **Transport failure.** Stop registry checks.
- Skip missing or invalid package records and name unchecked packages.
- Count native duplicates per agent. JSON lists each duplicate.
- Use the suggested `ks adopt --dry-run` for a preview or `-v` for names and remove commands.
- Doctor and adopt read Codex inventory one marketplace at a time.
- Both group skips for source types other than case-insensitive `local` or `git`.
- A stale or broken registration or failed read fails the whole inventory.
- Managed verification checks its recorded marketplace only.

> [!WARNING]
> Both commands skip regular `.pyc` files directly under unshipped `__pycache__` folders.
> Python can load planted or edited bytecode there undetected.

- Use `ks doctor -v` to list skipped folders.
- Codex hook grants compare the full cache.

### Check hook path expansion

Codex 0.170.0 substitutes the installed plugin folder for both braced root variables.

| Hook expression | Behavior |
| --- | --- |
| Braced root variables within or next to quotes | Plugin folder substitution works. |
| `${PLUGIN_ROOT:-${CLAUDE_PLUGIN_ROOT}}` | Reverse fallback works. |
| Unbraced root variables inside double quotes | The shell reads them from the hook environment. |
| Other braced expressions | `ks` refuses them, including custom and nested defaults. |
| `${CLAUDE_PLUGIN_DATA}` | `ks` refuses it. This variable names a separate data directory. |

- `ks` requires the expansion to match exactly.
- Doctor groups unsupported Codex hook events and substitutions by package.
- These notes leave a healthy installation at exit 0.
- Use `ks doctor -v` or `ks doctor --json` for the refused IDs and expressions.
- In the fixture, Codex displayed `commands/` entries as skills.
- It ran hooks after trust. See the [compatibility proof](https://github.com/doyled-it/knacksack/blob/main/docs/proof/agent-assumptions.md#4-codex-plugin-parts-partial).

### Repair

- Doctor is read-only unless you pass `--fix`. The rules below apply to `--fix`.
- Print repair actions unless quiet.
- Rebuild from cached or fetched trees.
- Report results by agent, then recheck.
- Preserve enablement choices, previous generations, native installs, and unowned settings.
- **Concurrent cache clean.** Doctor prints the scoped repair command to rerun.
- Name missing generated folders by plugin.
- Report other missing files relative to state. Use `-v` for filesystem errors.
- **Approval blocks repair.** Suggest scoped sync.
- **Missing Codex grant.** Use `ks sync` or `ks sync -g`.
- **Revoked grant or unattended run.** Add `--trust` to sync.
- **Rejected hash.** Review it in Codex.
- Remove owned settings before discarding stale project records.
- **Cleanup fails.** Keep the record and list remaining settings.
- **Codex unavailable.** Keep its record and report keys for manual cleanup.

### Sandbox findings

Use scoped `ks sync` or `ks doctor --fix` to repair missing launchers and wrapper mismatches.

| JSON ID | Meaning |
| --- | --- |
| `sandbox_launcher` | Missing or dangling link (exit 1 with wrapped packages), or unexpected target (warning). Either binary name in the same install directory is accepted. |
| `sandbox_launcher_repair_failed` | Could not recreate a missing or dangling link (exit 1). |
| `sandbox_wrapper_mismatch` | Generated command differs from the wrapper expected from the locked tree. Names package and parts. Missing wrappers require enabled sandboxing and a successful launch probe. |
| `sandbox_temporary_folders` | Per-part folders under `<state_dir>/sandbox/tmp` total over 256 MiB, exceed 30 days without changes, or hit a scan limit. |
| `sandbox_missing_paths` | Linux Landlock skips declared paths missing at launch. `-v` shows up to three per package. |
| `sandbox_denials` | Proxy blocked connections. `-v` counts the last seven days. |
| `sandbox_active` | Counts hooks and MCP servers configured for sandboxing. |
| `sandbox_partial` | Platform limits affect a part. |
| `sandbox_observation` | Note for limited observed access or explicit `--no-sandbox`. A problem for otherwise unrestricted access. |
| `sandbox_off` | Scope synced with `--no-sandbox`. |
| `sandbox_probe_failed` | Launcher could not start a sandboxed command. |

- The read-only size scan avoids following symlinks where supported.
- Concurrent changes can affect size estimates.
- The scan reports a lower bound at any of these limits:
  - 100,000 entries.
  - 32 levels.
  - Two seconds.

### Doctor results

| Exit | Meaning |
| --- | --- |
| 0 | No remaining problems. Warnings and notes may remain. |
| 1 | At least one problem remains. |
| 2 | Invalid usage. |

| Finding ID | Meaning |
| --- | --- |
| `marketplace_folder_missing` | The locked folder marketplace directory is absent. |
| `marketplace_folder_unreadable` | The folder has another access failure. |
| `lock_unreadable` | Doctor could not read or parse the lock. |

| JSON field | Meaning |
| --- | --- |
| `status` | `ok` or `problems`. |
| `findings` | Array of findings. |
| `findings[].id` | Finding ID. |
| `findings[].severity` | `problem`, `warning`, or `note`. |
| `findings[].agent` | Agent, or null when unspecified. |
| `findings[].scope` | Scope, or null when unspecified. |
| `findings[].headline` | Finding summary. |
| `findings[].causes` | Array of causes. |
| `findings[].fix` | Array of fixes. |
| `findings[].package` | Package on `skipped_python_bytecode` notes. |
| `findings[].folder` | Plugin-relative folder on `skipped_python_bytecode` notes. |
| `executables` | Sandbox details and per-installed-part [status](sandbox.md#reading-json). |

## `ks adopt`

Preview or move native plugins into knacksack management:

```console
$ ks adopt [<plugin>...] [options]
```

| Option | Default | Effect |
| --- | --- | --- |
| `-g` | Claude Code project and local installs | Select user-scope installs, including Codex. |
| `--dry-run` | Apply after confirmation | Preview keys, agents, scopes, sources, dependencies, and version or revision changes. History checks may use the network. |
| `--yes` | Ask for adoption consent | Confirm adoption and version changes, including unattended runs. |
| `--trust` | Review executable parts | Approve executable parts separately from adoption. |
| `--agent claude\|codex` | Eligible agents in scope | Limit to one agent. |
| `--remove-project-scope` | Ask before shared removal | Permit removal from shared Claude Code settings. |
| `--json` | Text | Emit one outcome or command error. |

### Selection and resolution

- Filter by plugin name or `name@marketplace`.
- Inventory excludes built-in and managed copies.
- **Inventory fails.** Leave manifests, locks, and installations untouched.
- A dry run with failed inventory marks proposals unwritten and omits agent targets.
- Retry help preserves scope, agent, and names.
- **One of two user-scope inventories fails.** Retry help also offers an `--agent` command for the other.
- Use the nearest Git ancestor below home, or the current folder.
- Use `ks adopt -g` from home for user scope.
- Create `ks.toml` when adding a dependency.
- Declare the original Git or HTTPS marketplace in `[marketplaces]`.
- Block local-directory marketplaces.
- Block credentialed addresses.
- Block alias and source conflicts.
- Record the selected commit and any matching version in `ks.lock`.
- Leave new dependencies unpinned for `ks outdated` and `ks update`.
- Preserve existing pins and matching shorthand ranges and targets.
- Keep native copies outside an existing pin's targets.
- Target the source agent.
- Share a dependency across agents with the same source and subdirectory.
- Declare each adopted plugin as a direct dependency, including when another package needs it.
- Removing a parent leaves its adopted dependency installed.
- Match Codex caches against the source tip first.
- Search up to 200 revisions that changed the package directory, including for an upstream re-export.
- Tip and cache lookup share 20 seconds.
- **Tip known with no cache match.** Select the tip and show any timeout.
- Cross-agent revision comparison gets another 20 seconds.
- **Newer revision known.** Select it.
- **Comparison times out.** Display known native revisions and lock the tip.

| Case | Result |
| --- | --- |
| Agent cannot load the copy, such as agent-only definitions or hooks across multiple files | Keep the copy and exclude it from confirmation. |
| Package has no eligible copies | Omit it from proposed edits. |
| New declaration keeps only its Claude Code copy | Set `agents = ["claude"]`. |
| Named skip | Exit 1. |
| Unnamed skip | Show an informational note. |

### Preview and approval

- Preview re-exports with the upstream repository, directory, and originating marketplace.
- Show proposed marketplace entries after plugin blocks.
- Mark excluded copies `not adopted` with reasons. Count skips once.
- At a terminal, the first prompt groups enabled copies with matching executable parts.
- Press `c` to exclude packages.
- [Full-screen reviews](environment.md#variables) show counts above Decision.
- After acceptance, scrollback names selections and exclusions.
- The scrollback points to `ks adopt --dry-run -v` for names and details behind the counts.
- Verbose previews show installed sources and manifest edits.
- They show known installed and selected versions and revisions.
- Every individual review defaults to No.
- Review disabled copies separately.
- Always review native Codex hooks separately because inventory lacks trust status.
- These cases can also trigger individual review:
  - Changed parts.
  - Unknown or differing revisions with executable parts.
  - Unreadable files.
  - A timeout selecting the tip.
- Reviews show the source, target agents, and marketplace when applicable.
- Abbreviated revisions need at least seven matching hex digits.
- Include reviewable missing grants in the executable prompt.
- See `target_reviews` in `--dry-run --json` output.
- Approve all listed parts or use `--trust`.
- Per-part skipping is unavailable because it changes the managed copy.
- Run `ks sync` first for approvals or exclusions on unrelated existing dependencies.

| Decision or condition | Result |
| --- | --- |
| Decline the matching group | Cancel adoption. |
| Decline individual review | Keep the native copies. |
| Decline a Codex hook review | Print `Nothing changed.` |
| Hook still untrusted at removal | Block removal and exit 1. |

### Verification and removal

- Write the manifest, then the lock, then sync.
- Verify the managed copy is enabled before removing the native one.
- **Codex.** Check the plugin and expected parts via app-server.
- **Claude Code.** Check settings and files and validate the manifest.
- These checks cannot tell what the agent loaded.
- **Claude Code validator reports only the exact name is reserved.** Note it and permit removal.
- **Other validation errors.** Keep the native copy.
- **Concurrent cache clean.** Retry help preserves scope, agent, and names.
- **Interrupted adoption.** Rerun to finish sync before removal.
- **Managed install and eligible grants ready.** Reruns go directly to removal checks.
- Keep copies with untrusted Codex hooks. Suggest sync for reviewable missing grants.
- Approve shared Claude Code removal per plugin, or pass `--remove-project-scope` to edit `.claude/settings.json`.
- Local installs use local settings.
- Project adoption leaves user-scope copies installed.
- **Shared removal deferred.** Print the later command.
- Teammates get managed copies with committed `ks.toml` and `ks sync`.
- **Source files match.** Check local edits and ask before removing modified copies.
- Ignore Claude Code's top-level `.in_use` folder, which holds one file per active session.
- Preview counts unchecked copies. Use `-v` for reasons.

> [!WARNING]
> The reinstall journal cannot restore native cache edits.

- Record each reinstall command before removal in [state](environment.md#folders) at `adopt-journal.jsonl`.
- Print the journal path when written.
- **Claude Code.** `ks` passes `--keep-data` to keep persistent data.
- **Codex.** Codex removes its cache and has no equivalent flag.
- Keep marketplace registrations.
- Restart the named agent to stop removed plugins.
- **Removal fails.** Keep both copies, journal `"event":"removal_failed"`, and print recovery help.

### Adopt results

The result counts adopted packages, including existing declarations, and native removals separately.

| Exit | Meaning |
| --- | --- |
| 0 | Success, nothing to adopt, or declined with no named blocker. Unnamed copies with unavailable source and deferred shared removal are informational. |
| 1 | Named blocker, inventory, source, resolution, verification, or removal failure. Unattended adoption requires `--yes` unless previewing. |
| 2 | Invalid usage. |
| 4 | `--locked` prevented a lock change. |

| JSON field | Meaning |
| --- | --- |
| `status` | `ok` or `problems`. Command errors use `{"status":"error","error":{...}}`. |
| `adopted` | Adopted package names. |
| `removed` | Removed native copies as `{agent, plugin, scope}`. |
| `skipped` | Skipped copies as `{plugin, reason}`. |

- With `--json --dry-run`, preview goes to stderr.
