# How knacksack sandboxes plugin commands

<!-- diataxis: explanation -->

A powers table records what a publisher says an executable part needs. During
sync, knacksack uses the table to wrap command hooks, stdio MCP servers, LSP
server commands, monitor commands, command settings, and remote MCP header
helpers. An empty table applies the system and plugin runtime grants with no
extra permissions. A command with no table runs as authored.

The agent handles HTTP hooks, prompt hooks, remote MCP requests and in-process
modules itself. For a remote MCP server with a header helper, the sandbox
applies only to the helper. Claude Code shell commands that need user
configuration substitutions inside encoded shell text also run as authored.

The review separates declared powers, the limits this computer can apply, and
what knacksack found in the code. Findings are observations from the files it
read. The launcher gets its rules from the publisher's table and the system
profile.

Claude Code can run inline shell commands and shell blocks marked with `!`
when it loads a skill or command. The count follows Claude Code's matching
rules across the whole Markdown body, so it can include examples inside
ordinary code fences. A line that matches both forms counts once, as fenced.
The trust review shows the advisory when it reviews the package. `ks sync`
and `ks add` also show it when installing or changing a package that has no
approval entry in the review. This standalone note goes to stderr in text mode
and is hidden by `--quiet` and `--json`. Add `-v` to see the counts for each file.
The advisory applies to Claude Code targets. `ks` does not review or sandbox
these commands, and changes to them do not require a new executable approval.

## What each platform enforces

### macOS

Seatbelt applies limits to files, direct program execution and outbound
connections. It restricts executable launches to individually allowed paths,
including the resolved paths of declared programs. With an empty network
declaration it denies outbound connections.
With declared hosts it allows the command to reach a local HTTP proxy that
checks the destination. A client must honor the proxy settings to reach those
hosts. The launcher filters the environment before starting the command.

### Linux

Landlock applies filesystem and direct execution limits from ABI 1
(kernel 5.13 with Landlock enabled) and limits truncation from ABI 3
(kernel 6.2, or a backport). An empty network list blocks TCP connections
and binds from ABI 4 (kernel 6.7). Declaring any hosts leaves TCP unrestricted.
UDP, raw sockets and pathname Unix sockets remain available. ABI 6 scopes
abstract Unix sockets and signals. A program started by code within the part
inherits the sandbox. The launcher filters the environment before execution.

Landlock restricts direct starts to allowed executable paths. An allowed
interpreter can execute code it can read, including code loaded from a file or
memory. The same filesystem and network rules continue to apply.

Linux adds rules only for declared filesystem paths that exist at launch.
Declare an existing writable parent to create new entries. Rules add grants,
so a granted parent covers its descendants. A missing Landlock backend leaves
new or rebuilt commands in their original form. An existing wrapper that
cannot apply its Landlock rules stops before it starts the command.

### Windows

Knacksack shows declared powers and leaves commands in their original form.

## Generated launcher contract

The generated command starts with the absolute launcher link under the
knacksack state directory:

```text
<state_dir>/bin/ks exec --powers <base64url-table> --part <part-id> -- <program> <args>
```

`--powers` contains the canonical powers table as unpadded base64url JSON.
`--part` identifies the definition in diagnostics. The actual launcher can
include agent or plugin context flags and supply encoded shell text with
`--command-b64`. These arguments form an internal contract with generated plugins.
Run `ks sync` to regenerate them.

The launcher resolves declared paths and executable names at launch. A leading
`~` uses the agent's home and `./` uses the working directory. Symlinks resolve
to their targets. On macOS and Linux, missing programs and Windows-style paths
in the declared `exec` list grant no access. The requested program must exist.
Programs run with the filtered environment and a private
per-part `TMPDIR`. Before starting the requested program, launch failures
normally return 126, or 2 when the wrapper passes `--blocking`. After execution
the status comes from the program or the system sandbox launcher.

## Limits to account for

- A wildcard hostname grants access to every matching subdomain, including
  other tenants under a shared domain. System DNS lookups in the macOS proxy
  have no deadline. A proxy denial is reported to the client and recorded in a
  local log. The log counts proxy denials only. File and program denials show
  up as errors from the process.
- On macOS a declared program outside a `bin` folder can also grant read access
  to its entire resolved parent folder. The grant excludes the filesystem root,
  the home directory and its ancestors. The working directory grant lets the
  part list its immediate entry names.
  Each entry needs separate grants for contents and metadata.
- Sandboxed HTTPS clients on macOS can fail to verify certificates that only
  the system keychain trusts. The runtime proof did not verify this.
  Use a CA bundle the part can read when it needs a custom CA.
- The launcher keeps the base environment and allowlisted agent variables.
  Declare each `CLAUDE_PLUGIN_OPTION_<KEY>` the part reads. Existing open file
  descriptors stay open across execution. The part can keep using the access
  those descriptors already provide.
- In the simple Claude Code hook form, the outer shell expands agent
  placeholders before the launcher starts. Encoded shell commands perform
  supported agent path substitutions inside the launcher.
- A SIGKILL to the macOS proxy supervisor can leave the child running. On
  Linux, the launcher sets the parent-death signal for the part's process.
  Children it starts do not inherit that setting.
- The private temporary directories persist across launches. Doctor reports
  their size and age when they cross its thresholds.
- On macOS, sandboxed parts can read and write files named `sh-thd-<digits>`
  in `/tmp` for Bash 3.2 here-documents. These names are shared by every
  sandboxed part and every other local process: a part can read or overwrite
  another part's here-document contents while they exist, and can create such
  names first so another shell's here-document fails. A link created under
  such a name does not open its target. Bash can check whether `/tmp` is
  writable. Listing the directory and modifying other entries still require
  separate grants. The launcher points zsh's `TMPPREFIX` into the part's
  private temporary directory on macOS and Linux.
- If the launcher link or its target disappears, shell hooks exit 127 and a
  blocking hook fails open until sync restores the link.

## When a command fails

Run `ks doctor` in the same scope to check for a missing launcher and Linux
enforcement limits. Use `ks doctor -v` for the recent proxy denial count. It
helps distinguish blocked proxy traffic from other launch or network failures. Ask the publisher
to update the declaration when a required destination is absent.

An agent that already runs inside a sandbox can prevent the sync launch probe
from starting. When the probe fails, sync keeps unchanged wrappers and leaves
new or changed commands unwrapped for that run. Run `ks sync` from an
environment that can start the sandbox to rebuild those commands.

`ks sync --no-sandbox` builds without wrappers for the scope. Run plain
`ks sync` to restore them on a supported system. When either change replaces
hook trust managed by ks for Codex, sync asks for fresh confirmation before
switching the installation. An unattended run keeps the current generation
and warns when only that review is pending. Repeat the same command with
`--trust` to accept the grants without a prompt. Restart the affected agents
after sync switches the generation.

Claude Code uses the version in the generated plugin and marketplace manifests.
Its generated version includes a fingerprint of the generated files, while
the lock and `ks list` retain the source version. Sync refreshes an existing
marketplace registration through Claude Code's CLI before it reports the
switch. Doctor reports recorded Claude Code copies with stale hook or MCP
commands.

## Reading JSON

The `sandbox` field contains `mode`, `not_enforced` and `reason`.
`sandbox_by_agent` appears when the requested agents differ, with the same
state object under each agent name and `sandbox` set to null. The mode is
`enforced`, `partial`, `helper_only`, `none`, `off`, `unsandboxed`, or
`declared_only`. With `helper_only`, the agent reaches the server itself.
The `net` limit is unenforced for that connection.

The limit tokens are `fs`, `exec`, `env`, `net`, `udp`, `unix_sockets`,
`truncate` and `exec_ceiling`. These refer to file access, direct program
starts, inherited environment, network access, UDP, pathname Unix sockets,
file truncation, and indirect program execution, respectively. The
`exec_ceiling` token appears only on Linux, where Landlock restricts direct
program starts. A null reason means the state needs no extra explanation.
Other reason tokens are `disabled`, `probe_failed`, `no_landlock`,
`wrapped_without_landlock`, `no_seatbelt`, `wrapped_without_seatbelt`,
`unsupported_platform`, `no_table`, `agent_launch`, `agent_does_not_run`,
`user_config_in_encoded_command`, `command_form_unavailable`,
`installed_unwrapped`, `linux_host_allowlist` and `linux_tcp_unavailable`.
Registry-only info can show a declaration without a local command definition.

See [authoring powers](authoring.md#check-your-work), [sync](commands.md#ks-sync) and
[doctor](doctor-adopt.md#ks-doctor).
