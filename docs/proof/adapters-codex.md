# Codex adapter probe

<!-- diataxis: reference -->

The probe ran on macOS 26.7.1 (arm64) with the official 0.170.0 release binary
extracted outside the live Codex home. Each invocation printed its scratch home,
touched a stamp, and ran with `env -i HOME=<scratch> CODEX_HOME=<scratch>/.codex
PATH=/usr/bin:/bin:/opt/homebrew/bin`. The bounded real-home mtime walk after
each invocation reported no hits in the paths it reached. It pruned the live
agent homes and Library caches and stopped at two seconds or ten hits. No login
or model call was needed. The first command printed `codex-cli 0.170.0`.

## Installed tree

The source was `proof/fixture/marketplace/plugins/proofkit` with version
`1.0.0` substituted. The probe copied it through `agents::build::build_plugin`
with the identity command rewrite and its existing Codex manifest and MCP
file. It then ran:

```text
$ codex plugin marketplace add <scratch>/marketplace-1
Added marketplace `ks-proof` from <scratch>/marketplace-1.
Installed marketplace root: <scratch>/marketplace-1
$ codex plugin add proofkit@ks-proof --json
{"pluginId":"proofkit@ks-proof","version":"1.0.0","installedPath":"<cache>"}
```

`<cache>` is `<scratch>/.codex/plugins/cache/ks-proof/proofkit/1.0.0`.
The probe used `knacksack_index::checksum::entries_from_dir` and the tree
checksum for both directories. The reader records links without following them.

| Tree | SHA-256 in the tree domain |
| --- | --- |
| Built | `6818087357324e490cfe1b66f945bf1715b3ff006f7cafb0b31d6490ec8d0eb6` |
| Installed | `fc1eae7e63f3d15eab5bce6998ea4ffdee1413c1b34ba802f519bafe357de2a9` |
| Installed after excluding the one added file | `6818087357324e490cfe1b66f945bf1715b3ff006f7cafb0b31d6490ec8d0eb6` |

Codex added the regular file
`.codex-plugin/migrated-command-skills/source-command-proof-cmd/SKILL.md`
for `commands/proof-cmd.md`. The two directory entries above the added file
did not enter the checksum. The probe found zero missing files, changes to
existing files or executable flags, or symlinks. The proposed comparison
checks every built entry and excludes only an added regular `SKILL.md` at the
observed migration path for a corresponding built command. Any symlink in the
installed tree is a refusal, including inside the migration directory.

## Hook RPC and trust

The top-level and plugin help list no hook-query subcommand. `codex hooks list`
exited 2 with `error: unexpected argument 'list' found`. This probe found the
hook key, hashes and trust status in `codex app-server --stdio`. Requests are
newline-delimited JSON. The client sent `initialized` after receiving the
response to request 1.

```json
{"id":1,"method":"initialize","params":{"clientInfo":{"name":"knacksack-proof","version":"0"},"capabilities":{"experimentalApi":true}}}
{"method":"initialized"}
{"id":2,"method":"hooks/list","params":{"cwds":["<scratch>/work"]}}
```

The response to request 2 contained `result.data[]`, with `cwd`, `hooks`,
`warnings` and `errors` on each entry. The session-start hook included these
fields, with its path shortened.

```json
{
  "key": "proofkit@ks-proof:hooks/hooks.json:session_start:0:0",
  "source": "plugin",
  "sourcePath": "<cache>/hooks/hooks.json",
  "pluginId": "proofkit@ks-proof",
  "handlerType": "command",
  "command": "\"${CLAUDE_PLUGIN_ROOT:-<cache>}/bin/proof-hook.sh\" SessionStart",
  "currentHash": "sha256:5b10d3a3d65481ad63115d3e24eb94945eb17f4c99b713e095104195f8cc86b6/sha256:bf19a2fb74aff1ee8eb0833594b5e2beed89d6f057a84203d5296684845d1494",
  "trustStatus": "untrusted"
}
```

The key has five colon-separated fields. They are plugin key, relative hook
file path, snake-case event, group index and hook index. The pre-tool-use hook
used `proofkit@ks-proof:hooks/hooks.json:pre_tool_use:0:0`. In the RPC command
field Codex had already substituted the installed path for `${PLUGIN_ROOT}`.
The same field in the built file retained the literal placeholder.

The probe split `currentHash` at the slash and wrote the following entry, plus
the corresponding entry for the pre-tool-use hook, to the scratch user config.

```toml
[hooks.state."proofkit@ks-proof:hooks/hooks.json:session_start:0:0"]
trusted_hash = "sha256:5b10d3a3d65481ad63115d3e24eb94945eb17f4c99b713e095104195f8cc86b6"
trusted_content_hash = "sha256:bf19a2fb74aff1ee8eb0833594b5e2beed89d6f057a84203d5296684845d1494"
```

| Change | `trustStatus` for both hooks |
| --- | --- |
| Install | `untrusted` |
| Write hashes by hand | `trusted` in the same server process |
| Edit skill text in the marketplace and reinstall the same version | `modified` in both the same process and a fresh process |
| Replace both hashes from a new listing | `trusted` in the same process |

The server exited 0 on stdin EOF after the response. With the whole request
batch piped in and stdin closed immediately, it also exited 0, but stdout had
only the initialization response and a notification. There was no
`hooks/list` response. The runner must keep stdin open while awaiting the RPC
response or exchange the requests interactively.

## Hook event spelling

Codex 0.170.0 installed a local fixture plugin with one inert command per
event key in `hooks/hooks.json`. The command argument identified the exact
input key. The probe queried `hooks/list` through `proof/codex_rpc.py` under
the scratch-home guard in `proof/lib.sh`. It made no turns and ran no hooks.

The plugin loader listed exactly these 14 keys:

```text
PreModelRequest PostModelRequest PreToolUse PermissionRequest PostToolUse
PreCompact PostCompact SessionStart SessionEnd UserPromptSubmit
SubagentStart SubagentStop Stop Interrupt
```

It returned no rows, loader warnings, or errors for these 18 inputs. Quoted
keys show intentional leading or trailing spaces.

```text
PostToolUseFailure UserPromptExpansion Notification SubagentStop2
postToolUse preToolUse posttooluse POSTTOOLUSE post_tool_use Pre_Tool_Use
Post_Tool_Use post-tool-use " PostToolUse" "PostToolUse " PostTооlUse
stop STOP PreToolUSE
```

Both `о` characters in `PostTооlUse` are Cyrillic U+043E. The 14 accepted
spellings agree with the app-server schema after converting its camelCase
names to the loader's PascalCase keys. The real-home config hashes and
plugin directory counts matched after the run.

## Project scope and MCP

`codex plugin add proofkit@ks-proof --json` created
`[plugins."proofkit@ks-proof"] enabled = true` in the user config. Re-add
refreshed the cache at the same version, left existing hook trust entries
in the file, and reset a user-level `enabled = false` to `true`.

With the user entry set to false and the project entry set to true, app-server
`plugin/list` and `skills/list` reported these results.

| Working directory | Plugin | Plugin skills |
| --- | --- | --- |
| Explicitly untrusted project | Installed, disabled | None |
| Trusted project | Installed, enabled | Fixture skill and migrated command skill |
| Unrelated directory | Installed, disabled | None |

With the plugin installed and enabled, `mcpServerStatus/list` reported
`proof-mcp` and its `ping` tool. The generated manifest points
`"mcpServers": "./.codex-mcp.json"` at this file.

```json
{"mcpServers":{"proof-mcp":{"command":"python3","cwd":".","args":["./bin/proof-mcp.py"]}}}
```

The relative script starts successfully with `cwd: "."` from the unrelated
`<scratch>/work` directory, consistent with the plugin root as its working
directory. See the earlier [fixture evidence](agent-assumptions.md) for the
argument expansion probe.

## Marketplace and plugin commands

In a follow-up test with codex-cli 0.170.0, `plugin marketplace list --json`
and `plugin list --json -m <marketplace>` both returned promptly with the
network blocked. The scoped list returned the same installed fields.

| Command | Observed result |
| --- | --- |
| `codex plugin marketplace add <scratch>/marketplace-1` | Exit 0. Writes `[marketplaces.ks-proof]` with `source_type = "local"` and `source = "<scratch>/marketplace-1"`. |
| `codex plugin marketplace add <scratch>/marketplace-2` while generation 1 is registered | Exit 1. The same marketplace name is already added from a different source. Codex asks for removal before adding the new source. |
| `codex plugin add proofkit@ks-proof --json` | Exit 0 on initial install and same-version refresh. Returns `pluginId`, `name`, `marketplaceName`, `version`, `installedPath` and `authPolicy`. |
| `codex plugin list --json` | Exit 0 in 38, 41 and 34 ms. Returns `installed` and `available` arrays. Installed records include `pluginId`, `installed`, `enabled`, `version`, `source` and `marketplaceSource`. |
| `codex plugin remove proofkit@ks-proof --json` | Exit 0 on both calls. Returns `pluginId`, `name` and `marketplaceName`. |
| `codex plugin marketplace remove ks-proof` | Exit 0 on first removal, with ``Removed marketplace `ks-proof`.``. Exit 1 on the second, saying the marketplace is not configured or installed. |

Use the source from the user config to distinguish an existing registration
from an absent or conflicting one before trying the marketplace CLI.

A follow-up sent the same three RPC messages as one batch and kept stdin open.
It received response IDs 1 and 2, with a notification between them. Closing
stdin after response 2 gave exit 0.

Repeating marketplace add with the same path exited 0 and reported the
marketplace already added. Removing the marketplace while its plugin was
installed preserved the plugin table and the cache. Adding generation 2 then
succeeded, and the list still reported the plugin installed with the new
marketplace source.
Removing the plugin and then the marketplace restored the test user config to
its starting bytes, including the existing comment and model setting.

## Adapter verification

The adapter derives the cache location from the Codex home and the owned plugin
key. It checks that the cache path consists of real directories, rejects
symlinks anywhere in the installed tree, and compares all regular file bytes
and executable flags with the generated plugin. It excludes only additional
regular skill files at paths derived from its command files. The
[0.170.0 command migration source](https://github.com/openai/codex/blob/rust-v0.170.0/codex-rs/core-plugins/src/command_migration.rs)
defines the command-derived skill names and the 4,000-byte limit.

For command comparison the adapter substitutes the verified cache directory
for every literal `${PLUGIN_ROOT}` and `${CLAUDE_PLUGIN_ROOT}` token, then
compares the result byte for byte with the RPC command. The adapter accepts
the two root-to-root fallbacks, where the inner token resolves to the exact
cache path. Other braced expressions cause refusal. The unbraced root names
stay unchanged in the listing and resolve through the hook environment. See
the [hook command forms probe](codex-hook-forms.md) for the recorded listing
and runtime values from 0.170.0.

The adapter re-reads the two agent-generated hashes immediately before
writing trust, then re-reads the settings file to check that the keys survived
the write. A concurrent Codex process can still write after this check.
During a project refresh, Codex briefly writes `enabled = true` at user
scope. The adapter restores the user setting to false after each add.

The ignored lifecycle test passed with Codex 0.170.0. It installed a skill
plugin and hook plugin, confirmed the hook's `trusted` status, changed a
non-executable file, rejected the previous grant and confirmed that a fresh
approval restored trust. On uninstall the original user config bytes matched
exactly. The post-run real-home mtime listing showed one hit,
`<home>/.claude.json`. The listing establishes a timestamp change only. The
test invoked just Codex with a scratch `HOME` and `CODEX_HOME`.

A follow-up registered an inline Claude hook source by pointing the Codex
manifest at `.claude-plugin/plugin.json`. Codex rejected the original plugin
metadata in that file because its standalone hook parser accepts only
`description` and `hooks`. With only the hook configuration present, Codex
reported both hooks with `.claude-plugin/plugin.json` as the source in their
keys. The adapter converts the generated copy in place and keeps the lock's
hook IDs. A plugin with hooks from multiple files requires consolidation into
one hook source under the shared manifest format. In the probe, selecting the
inline source while leaving a default hook file present loaded only the
selected source.

If Codex reports an error while installing an upgrade, the adapter removes the
previous install before recording the failed request.

The repeat lifecycle run also passed and its real-home mtime listing had no
hits. Verification queries skills in the target scope and requests MCP status
by server name for owned plugins. It checks the plugin cache before requesting
MCP tool status.

## Review follow-up

The adapter reads `result.data[].skills[]` from `skills/list`. Each skill's
`pluginId` identifies its owner, and `path` identifies its installed
`SKILL.md`. It sends `serverName` and `detail: "toolsAndAuthOnly"` to
`mcpServerStatus/list` and reads `result.data[]`. Each server's `pluginId`
and `name` identify the expected entry, and a non-null `toolsError` signals
a failed tool listing. Other fields are omitted in these examples.

```json
{"id":2,"result":{"data":[{"skills":[{"pluginId":"proofkit@ks-proof","path":"<cache>/skills/proof-skill/SKILL.md"}]}]}}
```

```json
{"id":2,"result":{"data":[{"pluginId":"proofkit@ks-proof","name":"proof-mcp","toolsError":null}]}}
```

The review rerun passed the scratch-home lifecycle. It hashed
`<home>/.claude.json` without printing its contents.

| Sample | SHA-256 |
| --- | --- |
| Immediately before the scratch run | `db3c2cf13b0f41c30cb676332caa43ae1d338f00b72da9c01c31563b7e3ef84e` |
| Immediately after the scratch run | `1457cbc2474389c5c3e2926357f5fc9133303e00a60193a435ef63d67978df57` |
| Start and end of a separate eight-second no-agent control | `3480237e48d6f39f990d423bd89ee37a959b7e5fbf631827d3dd9fc40843fa63` |

The file's bytes changed during the scratch run and again between the scratch
run and the later control. This probe issued no agent command between the run
and the control. The hashes do not identify the writer or explain the earlier
mtime change.

The final build passed the lifecycle again. Its before and after hashes were
both `755f1774220c2158e30e96d4e5e58e696dd65445f2ed1df1164e4759c4f03076`,
and its mtime listing was empty. The repeated run left the real-home file
byte-identical across the measured interval.
