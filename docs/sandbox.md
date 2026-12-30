# How knacksack sandboxes plugin commands

<!-- diataxis: explanation -->

During sync, `ks` builds wrappers from publisher-declared powers and the system profile. The review shows the declaration, enforced limits and code observations.

| Launch | Enforcement |
| --- | --- |
| Command hooks, stdio MCP, LSP, monitors, command settings, remote MCP header helpers | Wrapped with a powers table. Empty tables use system and plugin runtime grants. Absent tables leave commands as authored. |
| HTTP and prompt hooks, remote MCP requests, in-process modules | Agent-run. For remote MCP, only the header helper can be wrapped. |
| Claude Code configuration substitutions inside encoded shell text | Run as authored. |

Claude Code can run inline shell commands and shell blocks marked with `!`
when it loads a skill or command. The count follows Claude Code's matching
rules across the whole Markdown body, so it can include examples inside
ordinary code fences. A line that matches both forms counts once, as fenced.
The trust review shows the advisory when it reviews the package. `ks sync`
and `ks add` also show it when installing or changing a package that has no
approval entry in the review. With `--trust`, which shows no review, they show
it for every package they install or change. A dry run with approvals to review
still shows the advisory in the review. This standalone note goes to stderr in text mode
and is hidden by `--quiet` and `--json`. Add `-v` to see the counts for each file.
The advisory applies to Claude Code targets. `ks` does not review or sandbox
these commands, and changes to them do not require a new executable approval.

## What each platform enforces

![How a plugin command runs in the sandbox](diagrams/sandbox-launch.svg)

1. The agent calls `ks exec`, which works out the allowed access. It filters the environment and sets a private temp folder.
2. **macOS.** Seatbelt limits file access and program launches. With no hosts declared, it blocks outbound connections.
3. **macOS with declared hosts.** Clients that honor proxy settings can reach allowed hosts through a local HTTP proxy. The proxy logs denials.
4. **Linux.** Landlock limits file access and direct program launches. From Linux 6.7, declaring no hosts blocks TCP connections and binds.
5. **Linux with declared hosts.** TCP is unrestricted. UDP remains available in either case.
6. **Windows.** Commands run without the knacksack sandbox.

On macOS and Linux, `fs.read` and `fs.write` grant file access, `env` adds inherited names, and `exec` grants direct starts.

### macOS

Seatbelt limits files, execution and outbound connections. It allows direct launches only at granted paths, including resolved declared programs. The launcher filters the environment. An empty `net` denies outbound connections. With declared hosts, clients must use the local HTTP proxy, which checks destinations.

### Linux

Landlock filters access. The launcher filters environment variables.

| ABI | Limits |
| --- | --- |
| 1 (Linux 5.13 with Landlock) | Files and direct execution. |
| 3 (Linux 6.2 or backport) | Adds truncation limits. |
| 4 (Linux 6.7) | Empty `net` blocks TCP connect and bind. Specifying hosts leaves TCP unrestricted. |
| 6 | Scopes abstract Unix sockets and signals. |

UDP, raw and pathname Unix sockets remain available. Children inherit the sandbox. Allowed interpreters can execute readable code from files or memory under the same rules.

- Grant only paths present at launch. To create entries, declare an existing writable parent, which covers descendants.
- Without Landlock, new or rebuilt commands run as authored. An existing wrapper stops if it cannot apply the rules.

### Windows

Displays declarations and runs commands as authored.

## Generated launcher contract

The generated command starts with the absolute launcher link under the
knacksack state directory:

```text
<state_dir>/bin/ks exec --powers <base64url-table> --part <part-id> -- <program> <args>
```

`--powers` carries the canonical powers table as unpadded base64url JSON. `--part` identifies the definition in diagnostics. Optional agent/plugin context and `--command-b64` carry launch context and shell text. Regenerate this internal contract with `ks sync`.

- Resolves symlinks, `~` (agent home) and `./` (working directory) at launch. Missing programs and Windows-style `exec` entries grant nothing on macOS/Linux. The requested program must exist.
- Uses a filtered environment and persistent per-part `TMPDIR`. Doctor reports age and size above thresholds. zsh's `TMPPREFIX` points there on macOS and Linux.
- Before launch, failures exit 126 or 2 with `--blocking`. After launch, the program or OS launcher supplies status.
- Simple Claude Code hooks expand agent placeholders in the outer shell. Encoded commands substitute supported paths in the launcher.

## Limits to account for

- **Network.** Wildcards include all subdomains, including other tenants. macOS proxy DNS has no deadline. The proxy reports denials to clients and logs them locally. File and program denials surface as process errors. For custom CAs, provide a readable bundle. System-keychain-only HTTPS trust may fail. The runtime proof did not verify it.
- **Files.** On macOS, a program outside `bin` can grant reads to its resolved parent, excluding root, home and its ancestors. Working directory grants expose immediate names only. Contents and metadata need separate grants.
- **Environment.** Keeps base and allowlisted agent variables. Declare each `CLAUDE_PLUGIN_OPTION_<KEY>` the part uses. Open descriptors retain access across exec.
- **Processes.** SIGKILL to the macOS proxy supervisor can leave the child running. Linux sets a parent-death signal for the part, which its children do not inherit.

> [!WARNING]
> macOS Bash 3.2 here-docs use shared `/tmp/sh-thd-<digits>` names. Other processes can read or overwrite contents or occupy a name first. Symlinks under those names grant no target access. Bash can check `/tmp` writability. Listing it or changing other entries requires separate grants.

> [!IMPORTANT]
> If the launcher link or target disappears, shell hooks exit 127 and blocking hooks fail open until sync repairs the link.

## When a command fails

| Symptom | Action |
| --- | --- |
| Missing launcher, Linux limits or proxy failures | Run scoped [`ks doctor`](doctor-adopt.md#ks-doctor). Use `-v` for recent proxy denials. Ask the publisher to declare missing destinations. |
| Agent sandbox blocks launch probe | Sync keeps unchanged wrappers and leaves new or changed commands unwrapped. Run `ks sync` where the sandbox can start. |
| Disable or restore wrappers | Use `ks sync --no-sandbox` or plain sync on a supported system. Changing managed Codex trust needs consent. Unattended review-only runs warn and keep the current generation. Repeat with `--trust`, then restart affected agents. |
| Stale Claude Code hooks or MCP commands | Doctor reports stale copies. Sync refreshes registrations through Claude Code's CLI before reporting a generation switch. Generated manifests use a file fingerprint in the version. The lock and `ks list` keep the source version. |

## Reading JSON

`sandbox` contains `mode`, `not_enforced` and `reason`. If agents differ, `sandbox` is null and `sandbox_by_agent` maps agents to the same object.

- **Mode:** `enforced`, `partial`, `helper_only`, `none`, `off`, `unsandboxed`, `declared_only`. In `helper_only`, the agent connects without the `net` limit. Registry-only info may lack a local command.
- **Limits:** `fs` (files), `exec` (direct starts), `env` (inherited environment), `net` (network), `udp`, `unix_sockets` (pathname), `truncate`, and `exec_ceiling` (indirect execution on Linux, where Landlock limits direct starts).
- **Reason:** null if no explanation is needed, or `disabled`, `probe_failed`, `no_landlock`, `wrapped_without_landlock`, `no_seatbelt`, `wrapped_without_seatbelt`, `unsupported_platform`, `no_table`, `agent_launch`, `agent_does_not_run`, `user_config_in_encoded_command`, `command_form_unavailable`, `installed_unwrapped`, `linux_host_allowlist`, `linux_tcp_unavailable`.

See [authoring powers](authoring.md#check-your-work) and [sync](commands.md#ks-sync).
