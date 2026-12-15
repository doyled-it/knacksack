# Claude Code adapter probe

<!-- diataxis: reference -->

Tested Claude Code 2.1.347 on macOS on December 14, 2026. This probe tests the command-line inventory and what a new session loads from the same settings. An earlier session probe used version 2.1.345. [Earlier agent proof](agent-assumptions.md)

## Commands and fixtures

Each command ran with an empty environment, a scratch home, and a minimal PATH. The version check ran first. Each settings-only case used a separate home, with no earlier registration or installation.

```sh
env -i HOME=<scratch> PATH=<claude-bin-dir>:/usr/bin:/bin claude --version
env -i HOME=<scratch> PATH=<claude-bin-dir>:/usr/bin:/bin claude plugin list --json
```

A directory marketplace named `ks-proof` contained `proofkit`, a one-skill plugin, and `broken`, an entry whose source directory was absent. The two marketplace generations contained proofkit 1.0.0 and 1.1.0. The settings enabled both entries. For registration they used this object, where `<marketplace>` stood for the absolute generation path.

```json
{
  "extraKnownMarketplaces": {
    "ks-proof": { "source": { "source": "directory", "path": "<marketplace>" } }
  },
  "enabledPlugins": { "proofkit@ks-proof": true, "broken@ks-proof": true }
}
```

## Settings-only inventory

`claude --version` printed `2.1.347 (Claude Code)` in 0.08 s. Each list command exited 0. The CLI returned a JSON array with the same five built-ins in every row, including the valid user-scope control.

| User settings | Project settings | List directory | Wall time | Entries from `ks-proof` |
| --- | --- | --- | ---: | ---: |
| Both keys | None | Project | 1.15 s | 0 |
| None | Both keys in `settings.local.json` | Project | 1.32 s | 0 |
| Marketplace | Plugin flags in `settings.local.json` | Project | 0.86 s | 0 |
| Marketplace | Plugin flags in `settings.local.json` | Unrelated directory | 1.27 s | 0 |
| Marketplace | Plugin flags in `settings.json` | Project | 1.36 s | 0 |
| Both keys, with comment, trailing comma, and an unrelated `env` key | None | Project | 1.95 s | 0 |
| Malformed JSON | None | Project | 1.74 s | 0 |
| Both keys, repointed from generation 1 to 2 | None | Project | 1.59 s | 0 |

The raw IDs were `cc-plugin-agents-md@builtin`, `cc-plugin-plugin-authoring@builtin`, `cc-plugin-privacy@builtin`, `cc-plugin-telemetry@builtin`, and `cc-plugin-verbs@builtin`. The settings-only command produced no error entry for `broken`. The valid user-scope control yielded the same inventory as the project cases, so the fresh-home inventory cannot determine which project settings load plugins during a session.

## Explicit installation control

In a separate home, with only the marketplace declared in user settings, `claude plugin marketplace list --json` returned `[]` in 1.17 s. Each of these control commands used the same scratch environment as above.

```sh
claude plugin marketplace add <marketplace-1> --scope user
claude plugin install proofkit@ks-proof --scope user
claude plugin install broken@ks-proof --scope user
claude plugin list --json
```

The registration and the proofkit installation succeeded. The broken install exited 1 and printed `Source path does not exist: <marketplace-1>/plugins/broken`. The subsequent inventory took 1.06 s. It contained the five built-ins and this proofkit row, with paths replaced.

```json
{
  "id": "proofkit@ks-proof",
  "version": "1.0.0",
  "scope": "user",
  "enabled": true,
  "installPath": "<scratch>/.claude/plugins/cache/ks-proof/proofkit/1.0.0",
  "readFromFolder": "<marketplace-1>/plugins/proofkit",
  "folderVersion": "1.0.0",
  "installedAt": "2026-12-14T18:33:38.719Z",
  "lastUpdated": "2026-12-14T18:33:38.719Z",
  "projectEnabled": false
}
```

After repointing only the registered path in user settings to generation 2, the next inventory still reported 1.0.0 and generation 1 in `readFromFolder` (0.94 s).

## Settings with the plugin in the inventory

With the installed plugin explicitly disabled in user settings, a project `enabledPlugins` entry affected the reported `enabled` flag. `projectEnabled` was true only for the committed project settings file.

| Project enablement file | List directory | `enabled` | `projectEnabled` | Wall time |
| --- | --- | --- | --- | ---: |
| `settings.local.json` | Project | true | false | 1.29 s |
| `settings.local.json` | Unrelated directory | false | false | 1.82 s |
| `settings.json` | Project | true | true | 2.44 s |

In a directory with no project settings, strict JSON with an unrelated `env` entry enabled the installed plugin. Adding a comment or adding a trailing comma caused the CLI to report the plugin disabled. The commands all exited 0.

| User settings with enablement set to true | `enabled` | Wall time |
| --- | --- | ---: |
| Strict JSON with unrelated `env` key | true | 0.62 s |
| The same document with a line comment | false | 0.56 s |
| The same document with a trailing comma | false | 1.10 s |
| A document with a comment and trailing commas | false | 0.61 s |
| A document with an invalid token | false | 1.43 s |

## Session startup

Each settings variant started in a fresh home with the original proof fixture, which includes a skill, SessionStart hook, and local stdio MCP server. The project and unrelated-directory starts reused the local variant's home. The generation swap reused its own home. These commands ran without signing in.

```sh
env -i HOME=<scratch> PATH=<claude-bin-dir>:<python-bin-dir>:/usr/bin:/bin \
  claude -p hello --output-format stream-json --verbose --include-hook-events </dev/null
```

All sessions emitted an init event before returning exit 1 with `Not logged in`. The skill column is the exact ID `proofkit:proof-skill`. A connected MCP row reported `plugin:proofkit:proof-mcp` with tool `mcp__plugin_proofkit_proof-mcp__ping`. The hook version comes from the fixture's log, separately from the init event.

| Settings and working directory | Init plugin `proofkit@ks-proof` | Skill | Hook event and reported script version | MCP | Wall time |
| --- | --- | --- | --- | --- | ---: |
| User marketplace and project `settings.local.json`, inside project | 1.0.0 | Present | SessionStart success, 1.0.0 | Connected | 2.97 s |
| Same settings, unrelated directory | Absent | Absent | None | Absent | 1.14 s |
| User marketplace and project `settings.json`, inside project | 1.0.0 | Present | SessionStart success, 1.0.0 | Connected | 4.04 s |
| Both keys in user settings | 1.0.0 | Present | SessionStart success, 1.0.0 | Connected | 2.81 s |
| Generation 1 before swap | 1.0.0 | Present | SessionStart success, 1.0.0 | Connected | 2.23 s |
| Generation 2 after a settings-only swap | 1.1.0 | Present | SessionStart success, 1.0.0 | Connected | 3.00 s |
| Generation 2, next session | 1.1.0 | Present | SessionStart success, 1.1.0 | Connected | 2.48 s |
| Generation 2, with generation 1 moved aside | 1.1.0 | Present | SessionStart success, 1.1.0 | Connected | 1.69 s |
| Generation 2 in a fresh home | 1.1.0 | Present | SessionStart success, 1.1.0 | Connected | 1.52 s |
| Both keys in user settings with a line comment and a trailing comma | Absent | Absent | None | Absent | 1.58 s |

Immediately after the swap, the init event's proofkit path and the marketplace registry referred to generation 2. The installed-plugin inventory still recorded version 1.0.0, and the SessionStart hook log reported 1.0.0 for that first session. The following session ran the 1.1.0 hook. The session-start probe runs installed hooks, so it is only used for ignored integration tests under a scratch home.

In a second swap with both manifests set to 1.0.0, the fixture's hook logged `generation=first` before the swap and in the first startup after it. The next startup logged `generation=second`. The three startups took 1.23 s, 0.92 s, and 3.20 s. All three reported the skill and connected MCP server.

## Adapter integration test

```sh
KS_TEST_CLAUDE="$(command -v claude)" \
  cargo test -p knacksack --lib --locked installs_skill_and_hook_in_a_real_scratch_home -- --ignored --nocapture
```

On 2.1.347, the ignored test recorded local confirmation for the fixture's hook approval and then observed the global skill and the project hook plugin in the session's init event. The hook wrote its expected scratch-only marker, the inventory check finished, and uninstall restored both settings files byte for byte. The test stops startup when it captures the init event.

## Isolation

The scratch home is printed and a new stamp created before every invocation. The original standalone scans excluded `~/Library/Caches`, `~/.claude`, and `~/.codex` and had a three- or four-second scan budget. The current integration test scans metadata two levels deep, including immediate children of `~/.claude` and `~/.codex`, and prunes only its own scratch directory. It does not inspect file contents or deeper changes. Runs reported modification times on `~/Library/Preferences`, `~/.codex/logs_2.sqlite`, `~/.codex/logs_2.sqlite-wal`, and `~/.codex/models_cache.json`. The scan cannot attribute these changes to a process. No sign-in command ran, and no model response was obtained.

## Limits of the probe

No interactive session ran. The probe leaves two cases unverified: whether interactive startup in a project that is not yet trusted honors `.claude/settings.local.json` enablement, and whether startup in a project subdirectory loads that setting. Uninstall removes all generated marketplace generations for the scope. Whether an already-running session still holds a removed generation is unverified.

The local approval rule uses the hook and MCP server IDs collected by `parts.rs`. It does not cover skill frontmatter hooks, `bin/` commands, `lspServers`, or monitors as separate command-running surfaces.
