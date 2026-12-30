<!-- diataxis: explanation -->

# How knacksack sandboxes plugin commands

During sync, `ks` builds wrappers from the publisher’s declared powers and the system profile. The review shows the declaration, enforced limits, and code observations.

| Launch | Enforcement |
| --- | --- |
| Command hooks, stdio MCP servers, LSP servers, monitors, command settings, and remote MCP header helpers | A powers table enables wrapping. An empty table uses system and plugin runtime grants. Without a table, the command runs as authored. |
| HTTP and prompt hooks, remote MCP requests, and in-process modules | The agent runs these. For remote MCP, only the header helper can be wrapped. |
| Encoded shell text containing Claude Code configuration substitutions | Runs as authored. |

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

On macOS and Linux, declared powers add to the runtime grants.

| Field | Effect |
| --- | --- |
| `fs.read` | Adds read grants. Defaults to no extra paths. |
| `fs.write` | Adds write grants. Defaults to no extra paths. |
| `env` | Adds inherited variables by name. Defaults to no extra names. |
| `exec` | Grants direct program launches. Defaults to no extra programs. |
| `net` | Lists hosts. Defaults to an empty list, with the effects described above. |

### macOS

- Seatbelt permits direct launches only at granted paths, including resolved declared programs.
- Clients must use the local HTTP proxy, which checks destinations against the declared hosts. Direct outbound connections are blocked.

### Linux

| Landlock ABI | Limits |
| --- | --- |
| 1 (Linux 5.13 with Landlock) | Limits file access and direct execution. |
| 3 (Linux 6.2 or backport) | Adds truncation limits. |
| 4 (Linux 6.7) | Blocks TCP connect and bind when no hosts are declared. Declared hosts leave TCP unrestricted. |
| 6 | Scopes abstract Unix sockets and signals. |

- UDP, raw sockets, and pathname Unix sockets remain available.
- Children inherit the sandbox.
- Allowed interpreters can execute readable code from files or memory under the same rules.
- A declared path that is missing at launch receives no grant.
- To create new entries, declare an existing writable parent. The grant covers its descendants.
- **Landlock unavailable at sync.** New or rebuilt commands run as authored.
- **An existing wrapper cannot apply the rules.** It stops before launching the command.

### Windows

The review still displays declarations.

## Generated launcher contract

A generated command starts with the absolute launcher link in the knacksack state directory:

```text
<state_dir>/bin/ks exec --powers <base64url-table> \
  --part <part-id> -- <program> <args>
```

| Option or argument | Purpose |
| --- | --- |
| `--powers` | Required. Canonical powers table as unpadded base64url JSON. |
| `--part` | Required. Identifies the definition in diagnostics. |
| Agent or plugin context | Optional. Supplies launch context, including the plugin directory when needed. |
| `--command-b64` | Optional. Supplies encoded shell text in place of the program and arguments. |
| `--blocking` | Off by default. Changes the [pre-launch failure status](#when-a-command-fails). |

- Sync regenerates this internal command when it rebuilds the plugin.
- The launcher resolves symlinks at launch.
- It expands `~` to the agent’s home and `./` to the working directory.
- Missing programs and Windows-style `exec` entries grant nothing on macOS or Linux.
- The program the launcher starts must exist.
- Each part gets a private `TMPDIR` that persists across launches.
- Doctor reports temporary folders that exceed its age or size thresholds.
- On macOS and Linux, zsh uses a `TMPPREFIX` inside that directory.
- **Simple Claude Code hook.** The outer shell expands agent placeholders.
- **Encoded command.** The launcher substitutes supported paths.

## Limits to account for

### Network

- Wildcards include every subdomain, including those of other tenants.
- macOS proxy DNS has no deadline.
- The proxy tells clients when it denies a request and logs the denial locally.
- Provide a readable bundle for custom certificate authorities.
- HTTPS trust based solely on the system keychain may fail. The runtime proof did not verify it.

### Files

- On macOS and Linux, a resolved executable can grant reads to its parent directory.
- **Parent named `bin`.** The grant usually covers the directory above `bin`.
- **The directory above `bin` is directly inside your home directory.** The grant covers only `bin`.
- **The directory above `bin` is `/opt`, `/usr/local`, or `/opt/homebrew`.** The grant covers only `bin`.
- No grant is added if the folder it would cover is `/`, your home directory, or a folder containing it.
- Working directory grants expose immediate entry names only.
- File contents and metadata need separate grants.

> [!WARNING]
> macOS Bash 3.2 here-docs use shared pathnames of the form `/tmp/sh-thd-<digits>`.
>
> - Other processes can read or overwrite contents or claim a name first.
> - Symlinks with those names grant no access to their targets.
> - Bash can check whether `/tmp` is writable.
> - Listing `/tmp` or changing other entries needs separate grants.

### Environment and processes

- The launcher keeps base and allowlisted agent variables.
- Declare each `CLAUDE_PLUGIN_OPTION_<KEY>` variable the part uses.
- Open file descriptors retain access across exec.
- SIGKILL to the macOS proxy supervisor can leave its child running.
- On Linux, the launched part gets a parent-death signal. Its children do not inherit this setting.

## When a command fails

### Exit status

| Condition | Result |
| --- | --- |
| Launcher fails before starting the command | Exit 126 by default or 2 with `--blocking`. |
| Launcher link or target is missing | Shell hooks exit 127. Blocking hooks fail open until sync repairs the link. |
| Launcher starts the command | The program or OS launcher supplies the exit status. |
| Filesystem or program access is denied | The process sees an error. |

> [!IMPORTANT]
> If the launcher link or target disappears, blocking hooks fail open until sync repairs the link.

### Diagnose or rebuild wrappers

| Symptom or goal | Action |
| --- | --- |
| Missing launcher, Linux limits, or proxy failures | Run scoped [`ks doctor`](doctor-adopt.md#ks-doctor). Use `-v` for the recent proxy denial count. Ask the publisher to declare missing destinations. |
| Agent sandbox blocks the launch probe | Sync keeps unchanged wrappers. New or changed commands run unwrapped. Run sync where the sandbox can start. |
| Disable or restore wrappers | Use `ks sync --no-sandbox` to disable wrappers. Run plain sync on a supported system to restore them. |
| Restore or disable wrappers when managed Codex trust would change | Consent is required. An unattended review-only run warns and keeps the current generation. Repeat with `--trust` after review, then restart affected agents. |
| Stale Claude Code hooks or MCP commands | Doctor reports stale copies. Sync refreshes registrations through Claude Code’s CLI before reporting a generation switch. |

- Generated Claude Code manifests include a file fingerprint in their version.
- The lock and `ks list` keep the source version.

## Reading JSON

The sandbox status describes each executable part.

| Field | Meaning |
| --- | --- |
| `sandbox` | Common status object. Null if agents differ or no targeted agent runs the part. |
| `sandbox_by_agent` | Maps agents to their status objects when those objects differ. Otherwise omitted. |

### Fields in a status object

| Status field | Meaning |
| --- | --- |
| `mode` | Enforcement category. |
| `not_enforced` | Limits the sandbox does not enforce. |
| `reason` | Explanation code. Null if no explanation is needed. |

### Enforcement modes

| Mode | Meaning |
| --- | --- |
| `enforced` | The wrapper enforces every limit. |
| `partial` | The wrapper leaves some limits unenforced. |
| `helper_only` | The wrapper covers a remote MCP header helper. The agent makes the server connection without the `net` limit. |
| `none` | The platform cannot apply the sandbox. |
| `off` | Wrapping was disabled or the launch probe failed. |
| `unsandboxed` | The publisher provided no powers table. |
| `declared_only` | No wrapper limits apply, for example to an agent-run part or an unwrapped command. See `reason`. |

### Unenforced limits

| Limit | Meaning |
| --- | --- |
| `fs` | File access. |
| `exec` | Direct program launches. |
| `env` | Inherited environment. |
| `net` | Network access. |
| `udp` | UDP sockets. |
| `unix_sockets` | Pathname Unix sockets. |
| `truncate` | File truncation. |
| `exec_ceiling` | Indirect execution on Linux, where Landlock limits direct starts. |

### Reason codes

Registry-only info may lack a local command.

| Reason | Meaning |
| --- | --- |
| `disabled` | The run disabled wrappers. |
| `probe_failed` | The launcher failed its probe. |
| `no_landlock` | Landlock is unavailable. |
| `wrapped_without_landlock` | The installed wrapper requires Landlock, which is unavailable. |
| `no_seatbelt` | Seatbelt is unavailable. |
| `wrapped_without_seatbelt` | The installed wrapper requires Seatbelt, which is unavailable. |
| `unsupported_platform` | The platform does not support the sandbox. |
| `no_table` | The publisher provided no powers table. |
| `agent_launch` | The agent runs the part directly. |
| `agent_does_not_run` | This agent does not run the part. |
| `user_config_in_encoded_command` | Encoded shell text uses agent configuration substitutions. |
| `command_form_unavailable` | The status has no local command form to check. |
| `installed_unwrapped` | The installed command has no wrapper. |
| `linux_host_allowlist` | Linux accepts a host declaration without restricting TCP to those hosts. |
| `linux_tcp_unavailable` | The Landlock ABI lacks TCP controls. |

See [authoring powers](authoring.md#check-your-work) and [sync](commands.md#ks-sync).
