<!-- diataxis: reference -->

# Doctor and adopt

## `ks doctor`

Check managed installs, native inventory and locked registry packages.

```console
$ ks doctor [--fix] [--offline] [--yes]
```

| Option | Effect |
| --- | --- |
| `-g`, `--global` | Check global scope. Default: containing project, or machine-wide checks only outside a project. |
| `--fix` | Rebuild affected installs from the lock and offer cleanup for missing projects whose parents still exist. |
| `--offline` | Skip registry checks and name unchecked packages. Repair needs all locked trees in the store. |
| `--yes` | Confirm stale-project cleanup with `--fix`. Required for cleanup without a terminal. |
| `-q`, `--quiet` | Show problems and warnings. |
| `-v`, `--verbose` | Expand findings, including individual native plugins and unused marketplaces. |
| `--json` | Write one stdout object with `status` and `findings`. |

### Checks

- Compare settings and generated files with ownership records. Group findings under `This project` or `Global scope`, and `Machine-wide checks`, as applicable. An absent agent is a problem if a locked package explicitly targets it.
- Start agents for installed inventory, marketplace details and verification of managed packages. Codex's app-server reads skills, hooks and MCP status. Project plugins skip MCP verification because Codex does not start their servers. Verification has 60 seconds.
- List detected agent versions and exact tested versions in one note. Newer stable patches on a tested major and minor are covered. Flag other versions and report detection failures.
- Check the verified registry index for yanks and malware takedowns within 20 seconds. Stop on transport failure. Skip missing or invalid package records and name unchecked packages.
- Count native duplicates per agent. Use the suggested `ks adopt --dry-run` to preview adoption, or `-v` for names and remove commands. JSON lists each duplicate.
- Both commands read Codex inventory one marketplace at a time. They group skips for source types other than `local` or `git` (case-insensitive). A stale or broken registration or failed read fails the whole inventory. Managed verification checks its recorded marketplace only.

> [!WARNING]
> Both commands skip regular `.pyc` files directly under unshipped `__pycache__` folders. Python can load planted or edited bytecode there undetected. Use `ks doctor -v` to list skipped folders. Codex hook grants compare the full cache.

### Check hook path expansion

Codex 0.170.0 substitutes the installed plugin folder for both braced root variables.

- Substitution works within and next to quotes.
- Reverse fallback `${PLUGIN_ROOT:-${CLAUDE_PLUGIN_ROOT}}` works.
- In double quotes, the shell reads unbraced root variables from the hook environment.
- `ks` requires the expansion to match exactly.
- `ks` refuses every other braced expression.
- `ks` refuses custom defaults and nested defaults.
- `ks` refuses `${CLAUDE_PLUGIN_DATA}`, which names a separate data directory.
- Use `ks doctor -v` or `ks doctor --json` to see refused IDs and expressions.
- In the fixture, Codex displayed `commands/` entries as skills and ran hooks after trust. See the [compatibility proof](https://github.com/doyled-it/knacksack/blob/main/docs/proof/agent-assumptions.md#4-codex-plugin-parts-partial).

### Repair

- Default: read-only. With `--fix`, print actions unless quiet, rebuild from cached or fetched trees, report results by agent, then recheck. Preserve enablement choices, previous generations, native installs and unowned settings.
- If another command clears the Git cache during repair, doctor prints the scoped repair command to rerun.
- Name missing generated plugin folders by plugin and other missing files relative to state. Use `-v` for filesystem errors.
- If approval blocks repair, suggest scoped sync. For missing Codex grants, use `ks sync` or `ks sync -g` and add `--trust` for revoked grants or unattended runs. Review rejected hashes in Codex.
- Remove owned settings before discarding stale project records. A cleanup failure keeps the record and lists remaining settings. If Codex is unavailable, keep its record and report keys for manual cleanup.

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

The read-only size scan reports a lower bound at 100,000 entries, 32 levels or two seconds. It avoids following symlinks where supported. Concurrent changes can affect estimates.

### Doctor results

- Exit 0: no remaining problems. Warnings and notes may remain.
- Exit 1: at least one problem remains. Exit 2: invalid usage.
- JSON `status` is `ok` or `problems`. Findings contain `id`, `severity` (`problem`, `warning`, `note`), `agent`, `scope`, `headline`, and arrays `causes` and `fix`. Unspecified agent and scope are null.
- `skipped_python_bytecode` notes add `package` and plugin-relative `folder`. JSON includes sandbox details and per-installed-part [status](sandbox.md#reading-json) in `executables`.

| Finding ID | Meaning |
| --- | --- |
| `marketplace_folder_missing` | The locked folder marketplace directory is absent. |
| `marketplace_folder_unreadable` | The folder has another access failure. |
| `lock_unreadable` | Doctor could not read or parse the lock. |

## `ks adopt`

Preview or move native plugins into knacksack management.

```console
$ ks adopt [<plugin>...] [options]
```

| Option | Effect |
| --- | --- |
| `-g` | Select user-scope installs, including Codex. Default: Claude Code project and local installs. |
| `--dry-run` | Preview keys, agents, scopes, sources, dependencies and version or revision changes. History checks may use the network. |
| `--yes` | Confirm adoption and version changes, including unattended runs. |
| `--trust` | Approve executable parts separately from adoption. |
| `--agent claude\|codex` | Limit to one agent. |
| `--remove-project-scope` | Permit removal from shared Claude Code settings. |
| `--json` | Emit one outcome or command error. |

### Selection and resolution

- Filter by plugin name or `name@marketplace`. Inventory excludes built-in and managed copies. If inventory fails, write nothing to manifests, locks or installations. A dry run marks proposals unwritten and omits agent targets. Retry help preserves scope, agent and names. A failed user-scope inventory for only one of two agents also offers an `--agent` command for the other.
- Use the nearest Git ancestor below home, or the current folder. Run `ks adopt -g` from home for user scope. Create `ks.toml` when adding a dependency.
- Declare the original Git or HTTPS marketplace in `[marketplaces]`. Block local-directory marketplaces, credentialed addresses and alias or source conflicts.
- Record the selected commit and any matching version in `ks.lock`. New dependencies are unpinned so `ks outdated` and `ks update` can find releases. Preserve existing pins and matching shorthand ranges and targets. Keep native copies outside an existing pin's targets.
- Target the source agent. Share a dependency across agents with the same source and subdirectory. An adopted plugin becomes a direct dependency even if another adopted plugin needs it, so removing the parent leaves it installed.
- Match Codex caches to the source tip, then up to 200 revisions that changed the package directory, including an upstream re-export. Tip and cache lookup share 20 seconds. If the tip is known but no cache matches, select the tip and show any timeout.
- Give cross-agent revision comparison another 20 seconds. Select the newer revision if known. On timeout, display known native revisions and lock the tip.
- Keep copies agents cannot load because of agent-only definitions or hooks across multiple files. Exclude them from confirmation and omit packages with no eligible copies from proposed edits. A new declaration retaining only its Claude Code copy gets `agents = ["claude"]`. Named skips exit 1. Unnamed skips are informational.

### Preview and approval

- Preview re-exports with upstream repository, directory and originating marketplace. Show proposed marketplace entries after plugin blocks. Mark excluded copies `not adopted` with reasons and count skips once.
- The first prompt groups enabled copies with matching executable parts. Press `c` to exclude packages. [Full-screen reviews](environment.md#variables) show counts above Decision. After acceptance, scrollback names selections and exclusions and shows `ks adopt --dry-run -v` for names and details behind the counts, including known installed and selected versions and revisions.
- Review disabled copies separately, default No. Always review native Codex hooks separately because inventory lacks trust status. Changed parts, unknown or differing revisions with executable parts, unreadable files or a timeout selecting the tip can also trigger reviews.
- Reviews show the source, marketplace when applicable and target agents. Abbreviated revisions need seven or more matching hex digits.
- The executable prompt includes reviewable missing grants. See `target_reviews` with `--dry-run --json`. Approve all listed parts or use `--trust`. Per-part skipping is unavailable because it changes the managed copy. Run `ks sync` first to handle approvals or exclusions for unrelated existing dependencies.
- Declining the matching group cancels adoption. Declining individual review keeps native copies. Declining a Codex hook review prints `Nothing changed.` A hook still untrusted at removal blocks it and exits 1.

### Verification and removal

- Write manifest, lock and sync in order. Verify the managed copy is enabled before removing the native one. Codex checks the plugin and expected parts via app-server. Claude Code checks settings, files and manifest validation. These checks cannot tell what the agent loaded.
- If the Claude Code validator reports only that the exact name is reserved, note it and permit removal. Other validation errors keep the native copy.
- If another command clears the Git cache during adoption, retry help keeps the selected scope, agent and plugin names.
- Rerun interrupted adoption to finish sync before removal. With the managed install and eligible grants ready, reruns go directly to removal checks. Keep copies with untrusted Codex hooks and suggest sync for reviewable missing grants.
- Approve shared Claude Code project removal per plugin or pass `--remove-project-scope` to edit `.claude/settings.json`. Local installs use local settings. Leave user-scope copies installed. Deferring shared removal prints the later command. Teammates get managed copies with committed `ks.toml` and `ks sync`.
- With matching source files, check local edits and ask before removing modified copies. Ignore Claude Code's top-level `.in_use` folder, which holds one file per active session. Preview counts unchecked copies. Use `-v` for reasons.

> [!WARNING]
> The reinstall journal cannot restore native cache edits.

Record the reinstall command before each removal in [state](environment.md#folders) at `adopt-journal.jsonl` and print its path when written. Claude Code uses `--keep-data` for persistent data. Codex removes its cache and has no equivalent flag. Marketplace registrations stay. Restart the named agent to stop removed plugins. A failed removal keeps both copies, journals `"event":"removal_failed"` and prints recovery help.

### Adopt results

The result counts adopted packages, including existing declarations, and native removals separately.

| Exit | Meaning |
| --- | --- |
| 0 | Success, nothing to adopt, or declined with no named blocker. Unnamed copies with unavailable source and deferred shared removal are informational. |
| 1 | Named blocker, inventory, source, resolution, verification or removal failure. Unattended adoption requires `--yes` unless previewing. |
| 2 | Invalid usage. |
| 4 | `--locked` prevented a lock change. |

JSON `status` is `ok` or `problems`. `adopted` lists package names, `removed` lists `{agent, plugin, scope}`, and `skipped` lists `{plugin, reason}`. With `--json --dry-run`, preview goes to stderr. Command errors use `{"status":"error","error":{...}}`.
