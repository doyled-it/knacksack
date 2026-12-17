# Agent assumptions: evidence

This is the evidence for section 10 of the knacksack design, gathered on 2026-12-11. Every agent command, including `--version`, ran under a scratch HOME with no login and no real model call. Scripts are in `proof/`; run them all with `proof/run-all.sh`.

Versions: Claude Code 2.1.345, Codex CLI 0.170.0, macOS 26.7.1 (arm64), Python 3.15.

| # | Assumption | Verdict |
|---|---|---|
| 1 | Claude loads a local directory marketplace through `extraKnownMarketplaces` and `enabledPlugins`, user and project scope, no prompts | PARTIAL (user scope PASS; project scope needs the marketplace registered another way) |
| 2 | Codex has a project-scope equivalent | PARTIAL |
| 3 | Both agents load a plugin from a managed folder replaced in place | PASS (Codex needs one `plugin add` after a swap) |
| 4 | Hooks, agents, commands and MCP servers work on Codex from a generated marketplace | PARTIAL (agents are not loaded). See the [hook event spelling probe](adapters-codex.md#hook-event-spelling). |
| 5 | Hooks and stdio MCP servers work through `knacksack exec` in a sandbox, acceptable latency | PARTIAL (works; latency target not shown) |

Michael decided on 2026-12-11 to record assumption 4 as PARTIAL and keep the design as is: knacksack installs the plugin on Codex and warns once that agents are ignored (design 8.7). No agent conversion and no agent roles written to `config.toml`.

## How the proof runs

`proof/lib.sh` starts every agent command from one `env -i HOME=<scratch> PATH=... sh -c` that refuses to run unless HOME is the scratch directory, and prints `HOME=` first. Each script takes a stamp file before the first agent command and, at the end, lists every file under the real home newer than the stamp and compares hashes of the agent config files in the real home before and after. In every run the config hashes were identical. The listing is pruned of other applications and of live sessions on this machine (the pruned roots are printed with each result). What remained in the listings differed from run to run and belonged to other tools or live sessions, for example `~/.config/claude-handoff/state.json`, `~/.claude/.last-cleanup` and `~/.codex/*.sqlite-shm`; `login.keychain-db` is touched by the OS all day. The listing also skips folders no agent writes to (Documents, Downloads, Library except Keychains, language toolchains), because a full walk of this home took up to 30 minutes. No sign-in command was ever run.

The fixture is one plugin, `proofkit`, in a marketplace named `ks-proof` (`proof/fixture/marketplace`). It has a skill, a command, an agent, a SessionStart and a PreToolUse hook, and a stdio MCP server (a 40 line Python script with one tool, `ping`). Both agents' manifests sit side by side: `.claude-plugin/` and `.codex-plugin/`, and `.agents/plugins/marketplace.json` beside `.claude-plugin/marketplace.json`.

Two stand-ins replace what a login would give. Claude needs none: `claude -p` starts, loads plugins, runs SessionStart hooks and reports everything in its `init` event before it fails at the first model call ("Not logged in"). For Codex, `proof/codex_rpc.py` talks to `codex app-server` (plugin, hook, skill and MCP calls need no model), and `proof/fake_model.py` is a local server that answers Codex's model API with a canned reply or one tool call, so `codex exec` can run a full turn.

## 1. Claude Code, local marketplace: PARTIAL

User scope works as designed. Project scope does not work from `<project>/.claude/settings.json` alone in a fresh HOME.

User scope: settings in `<scratch>/.claude/settings.json`:

```json
{ "extraKnownMarketplaces": { "ks-proof": { "source": { "source": "directory", "path": "<managed dir>" } } },
  "enabledPlugins": { "proofkit@ks-proof": true } }
```

Command: `claude -p hello --output-format stream-json --verbose --include-hook-events < /dev/null` from the scratch directory. No `claude plugin install` or `marketplace add` was run. Observed:

```
plugins: [('proofkit@ks-proof', '1.0.0')]
skills: ['proofkit:proof-skill']
commands: ['proofkit:proof-cmd', 'proofkit:proof-skill']
agents: ['proofkit:proof-agent']
mcp servers: [('plugin:proofkit:proof-mcp', 'connected')]
mcp tools: ['mcp__plugin_proofkit_proof-mcp__ping']
hook events: ['SessionStart -> success (exit 0)']
hook log: hook=SessionStart version=1.0.0 stdin_bytes=412
```

The plugin loads from the directory marketplace path itself, with no copy into a cache. Because `claude -p` has no dialogs, this shows the setup needs no prompt in non-interactive use. It does not show what an interactive session does.

Project scope, three variants, each in its own fresh scratch HOME (`proof/a1-claude-local-marketplace.sh`):

- A. `<project>/.claude/settings.json` declares both the marketplace and `enabledPlugins`. Result: `plugins: []`. Nothing loads and nothing is reported. Claude does not register a marketplace that only project settings declare, at least without the interactive trust flow, which this proof could not drive.
- B. A, then one `claude plugin marketplace add <dir> --scope project` (it prints `Successfully added marketplace: ks-proof (declared in project settings)`). Result: skill, command, agent, SessionStart hook and MCP server all load in the project.
- C. The marketplace is declared in user settings and the project settings only hold `enabledPlugins`. Result: everything loads in the project, and a session in an unrelated directory loads nothing. This needs no agent command.

An earlier version of this proof ran the project check in the same scratch HOME as the user-scope check and reported a pass for A. The user-scope run had left the marketplace registered. An independent review caught this, and the project checks now start from a fresh HOME each.

Recommended handling (accepted by the program lead, to be confirmed at the U gate): the Claude adapter registers each generated marketplace in the user's own Claude settings (variant C), owned and removable under design 8.8, and project scope is `enabledPlugins` in `<project>/.claude/settings.json`. Variant B is the fallback if C proves wrong in the adapter.

Consequence for the design: for Claude project scope, knacksack must register the generated marketplace in user settings (variant C, then project `enabledPlugins`) or run `claude plugin marketplace add --scope project` once per generated marketplace (variant B). Writing only `.claude/settings.json` in the project is not enough for an unattended run.

Not driven: the interactive workspace-trust dialog and any new-marketplace dialog. `claude mcp list` prints `Not checked (folder not trusted; run claude here)` for the plugin's MCP server in an untrusted folder, so an interactive session in a new folder has a trust gate. Whether accepting it makes variant A work is untested.

## 2. Codex project scope: PARTIAL

Codex has project-level enablement but not project-level installation.

- Install and marketplace registration are user scope. `codex plugin marketplace add <path>` and `codex plugin add proofkit@ks-proof` write `[marketplaces.ks-proof]` and `[plugins."proofkit@ks-proof"] enabled = true` to `~/.codex/config.toml` and copy the plugin to `~/.codex/plugins/cache/<marketplace>/<plugin>/<version>/`.
- A project's `<project>/.codex/config.toml` with `[plugins."proofkit@ks-proof"] enabled = false` turns an installed plugin off in that project only. The reverse works too: user config disabled and project config `enabled = true` loads the plugin skills in that project and nowhere else. The project must be marked `[projects."<realpath>"] trust_level = "trusted"` in the user config; the proof did not test an untrusted project's override.
- A repo-local marketplace at `<project>/.agents/plugins/marketplace.json` is discovered only for sessions in that project and lists the plugin as `available`. A project `.codex/config.toml` that names `[marketplaces.x]` also registers it (listed `available`, `enabled`). Neither installs anything.

Observed (`proof/a2-codex-project-scope.sh`):

```
project config disables, user config enables:   project: installed/disabled, skills []; elsewhere: installed/enabled
user config disables, project config enables:   project: installed/enabled, skills [proof-skill, ...]; elsewhere: installed/disabled
```

Codex project packages therefore install at user scope, as the design's fallback says. knacksack can scope them with project `enabled` entries and still record which projects asked in its lock.

## 3. Replace in place: PASS, with a Codex step

Claude Code: swapping the managed marketplace folder for a 1.1.0 build (build beside, `mv` over) and running only a new `claude -p` session gave `plugins: [('proofkit@ks-proof', '1.1.0')]` and a hook log line `version=1.1.0`. Nothing else was run.

Codex: loads its own cache copy. After the swap, `plugin/read` reported 1.1.0 (it reads the marketplace source) but `skills/list` still returned `.../cache/ks-proof/proofkit/1.0.0/skills/...`. `codex plugin add proofkit@ks-proof` then installed `.../1.1.0`, removed the 1.0.0 folder, and skills came from 1.1.0. Re-running `plugin add` with the version unchanged and a changed skill body also refreshed the cache. So the Codex adapter calls `codex plugin add` whenever generated content changes, version bump or not.

## 4. Codex plugin parts: PARTIAL

From a generated marketplace installed with `codex plugin add`:

- Skills: PASS. `proofkit:proof-skill` appears in `skills/list` and in the model request.
- Commands: PASS as skills. Codex copies a Claude `commands/proof-cmd.md` into `.codex-plugin/migrated-command-skills/source-command-proof-cmd/SKILL.md` and lists it as the skill `proofkit:source-command-proof-cmd`. It is not a slash command.
- Stdio MCP server: PASS. `mcpServerStatus/list` shows `proof-mcp` with tool `ping`; `mcpServer/tool/call` returned `PONG-1.0.0`.
- Hooks: PASS after trust. SessionStart and PreToolUse both ran in a `codex exec` turn against `fake_model.py` (output `hook: SessionStart Completed`, `hook: PreToolUse Completed`; hook log `hook=SessionStart ... stdin_bytes=431`, `hook=PreToolUse ... stdin_bytes=552`).
- Agents: FAIL. `agents/proof-agent.md` is copied into the cache but nothing loads it. `plugin/read` has only skills, hooks, mcpServers, apps, appTemplates, scheduledTasks; the name `proof-agent` does not appear in the model request that carried the plugin skills (step 4e counts zero mentions). A Codex plugin has no agents component.

Three things the Codex adapter must handle:

1. A second manifest. Codex reads `.codex-plugin/plugin.json` (`"skills": "./skills/"`, `"hooks": "./hooks/hooks.json"`, `"mcpServers": "./.codex-mcp.json"`). Codex does not expand `${CLAUDE_PLUGIN_ROOT}` or `${PLUGIN_ROOT}` in MCP `args` and sets neither variable (step 4d' records the literal text a probe server received), and runs a plugin MCP server with cwd `~/.codex` unless told otherwise. The working Codex MCP file is `{"command": "python3", "cwd": ".", "args": ["./bin/proof-mcp.py"]}`: `cwd: "."` means the plugin root./` path. Hook commands do get `${PLUGIN_ROOT}` substituted as text, so the shared `hooks.json` form `"${CLAUDE_PLUGIN_ROOT:-${PLUGIN_ROOT}}/bin/x"` works on both.
2. `codex plugin add` after any change (section 3).
3. Hook trust, next.

### Codex hook trust: keys and hashes

A hook from an installed plugin starts with `trustStatus: "untrusted"` and does not run. `hooks/list` (app-server) returns for each hook a `key`, a `currentHash` and the status. Status becomes `trusted` once the user config holds, for that key:

```toml
[hooks.state."proofkit@ks-proof:hooks/hooks.json:session_start:0:0"]
trusted_hash = "sha256:5b10d3a3d65481ad63115d3e24eb94945eb17f4c99b713e095104195f8cc86b6"
trusted_content_hash = "sha256:bf19a2fb74aff1ee8eb0833594b5e2beed89d6f057a84203d5296684845d1494"
```

- Key: `<plugin>@<marketplace>:<hooks file path in the plugin>:<event in snake_case>:<group index>:<hook index>`.
- `currentHash` is two values joined by `/`: `sha256:A/sha256:B`. Write A as `trusted_hash` and B as `trusted_content_hash`. Writing the whole joined string as `trusted_hash` alone left the status at `modified` (seen once during exploration, not scripted).
- A differed per hook (two hooks, two values). B was the same for both hooks and was identical across scratch HOMEs for the same fixture, so it follows the plugin content, not the install path. Changing any cached file of the plugin turned both hooks to `modified` (step 4e). The entry must then be rewritten. The example values are from the proof fixture. Hash values were read from `hooks/list`, never computed by us.
- We did not derive the hash. The adapter should read `currentHash` from `hooks/list` after `plugin add` and write it only after the user approves that hook in ks, keyed to the checksum of the executable parts. Remove the `hooks.state` entries on uninstall. `codex --dangerously-bypass-hook-trust` exists and is not suitable.
- Why `hooks/list` and not a file edit alone: the hash depends on the installed cache copy, so it is only known after `plugin add`.

## 5. Sandboxed commands: PARTIAL

`proof/ks-exec-standin.sh` runs a command under macOS Seatbelt (`sandbox-exec -p`): reads allowed, writes only under `--write` paths, network denied, exec with stdin, stdout and exit status unchanged. `proof/wrap_marketplace.py` rewrites every hook and MCP command in the plugin to go through it, as the generated copy would.

Contract check: 8 bytes in on stdin, 8 counted; exit status 7 returned; write to the declared dir allowed; write elsewhere `Operation not permitted`; `curl` could not resolve a host.

- Claude Code: the wrapped SessionStart hook ran (`hook events: ['SessionStart -> success (exit 0)']`, `stdin_bytes=412`) and its attempted write outside the declared directory was denied (`forbidden_write=denied`). The wrapped MCP server connected (`('plugin:proofkit:proof-mcp', 'connected')`). Claude's PreToolUse hook was not run: it needs a model reply, and no stand-in for the Claude API was built. It uses the same wrapper form.
- Codex: wrapped MCP server answered `PONG-1.0.0`; wrapped SessionStart and PreToolUse hooks ran in a `codex exec` turn, each saw its stdin, and each undeclared write was denied. Codex's `./bin/ks-exec` relative command form was accepted.

Latency (`proof/a5-sandboxed-commands.sh`, 30 runs, median, this laptop under normal load):

| | direct | wrapped | added |
|---|---|---|---|
| hook script, through the shell stand-in | 23 ms | 68 ms | 44 ms |
| `/usr/bin/true`, through the shell stand-in | 6 ms | 51 ms | 45 ms |
| `/usr/bin/true`, native in-process `sandbox_init` then exec (`proof/sandbox_init_probe.c`) | 6 ms | 17 ms | 11 ms |

Other runs gave 39 to 92 ms for the stand-in and 11 to 44 ms for the native probe, so the numbers move with load. The stand-in misses the 20 ms target in every run. A native `knacksack exec` that calls `sandbox_init` itself was not shown to meet it: it was under 20 ms in some runs and over in others, and the declared-paths profile and the network proxy will cost more. So: works on both agents; the latency target is unproven. If it matters, options are a compiled profile cache or a longer-lived helper; if not met, the design's fallback (declared and cross-checked only) stays available per agent.

Not covered: routing network through a local proxy that allows declared hosts (the stand-in only denies all network), Linux, and the real Rust binary. Linux would need bubblewrap (`--ro-bind / /`, `--bind` per declared write path, `--unshare-net`) or Landlock; neither was run.

## Plugin list timing: the no-op sync cost

Under the scratch HOME, 20 runs after one cold run (`proof/timing.sh`):

| command | cold | median | p90 | max |
|---|---|---|---|---|
| `claude plugin list --json`, empty | 1153 ms | 1125 ms | 1808 ms | 2397 ms |
| `codex plugin list --json`, empty | 59 ms | 45 ms | 65 ms | 75 ms |
| `claude plugin list --json`, after one session loaded the plugin from settings | 575 ms | 555 ms | 930 ms | 1109 ms |
| `codex plugin list --json`, plugin installed | 21 ms | 21 ms | 22 ms | 23 ms |
| `claude plugin list --json --available` | 1815 ms | 791 ms | 1344 ms | 1681 ms |
| `codex plugin list --json --available` | 29 ms | 31 ms | 52 ms | 61 ms |

Other runs on the same machine gave a Claude median of 0.55 to 1.4 s and a Codex median of 21 to 120 ms. A no-op sync that asks both agents costs about 0.6 to 1.4 s, nearly all Claude. Codex's list call never hung in these runs, so the design's concern about Codex hanging was not reproduced in a scratch HOME with a plugin installed.

## Caveats

One machine, one version of each agent, scratch HOMEs only. Nothing was signed in, so behaviour that depends on an account (organisation-managed plugin policy, remote marketplaces) is untested. The fake model server proves hooks and tool calls run; it does not prove a real model chooses to call a plugin's tools or skills.
