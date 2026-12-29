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

## Sandbox wrappers in generated plugins

On platforms with sandbox support, sync wraps commands with declared powers
when the selected agent runs them. This includes command hooks, stdio MCP and
LSP servers, remote MCP header helpers, monitors, and command settings such
as the status line. HTTP and prompt hooks, remote MCP connections, and modules
loaded inside the agent keep their original behavior. An empty powers table
still applies the sandbox's base profile.

Claude Code substitutes `${user_config.KEY}` in simple wrapped commands. If a
command needs encoding and contains one of these placeholders, sync leaves
the part as authored and warns that it runs without the sandbox. Remove the
placeholder from the shell text or use exec form where the loader supports it.
Simple Claude Code wrappers preserve the original textual substitution in the
outer shell, where quotes, dollar signs or backticks in a plugin or project
directory name can inject shell syntax before `ks exec` starts, while encoded
wrappers substitute directory tokens inside the launcher.

Wrapped commands use `<state_dir>/bin/ks`. Sync refreshes the link and prefers
a stable install path on PATH when it resolves to the running executable and
the path passes the launcher permission checks.
A successful self-update refreshes an existing or recorded link. If the link
or its target is missing, a shell hook exits 127 and a blocking hook can let
the action proceed. Run `ks sync` to restore the link.

When sync needs to generate a copy with eligible commands, it checks that the
launcher can start the system `true` command with an empty powers table. The
probe uses the current working directory and environment and has a five-second
deadline. It uses a temporary launcher and state directory, which sync removes
after the probe. Sync updates the live launcher only after approval, when
applying changes. Audits of unchanged installations, dry runs, and runs with
`--no-sandbox` skip the probe. A successful probe applies to sync's environment.
Agents may impose additional restrictions when launching commands.

If the probe fails, sync warns and leaves newly generated commands unwrapped.
Previously wrapped packages with unchanged inputs keep their wrappers. The
warning also appears in JSON output. Run sync again from an environment that
can start the sandbox to wrap commands from the failed run.

Use `ks sync --no-sandbox` to rebuild a scope without wrappers. You can also
pass the flag to `add`, `update`, `remove`, `adopt`, and `doctor --fix` when
those commands build plugin copies. A later sync without the flag restores
wrappers when sandbox enforcement is available. The lock and cached source
tree still describe the publisher's original files and powers.

## No-op sync and the stamp

A successful full sync stores `synced.json` under
`<state>/commands/<scope-key>/`. Schema 4 records the scope key, the knacksack
version, SHA-256 hashes of both scope files, the local package directories to
rehash, each locked tree's package layout, and the packages skipped for each
agent. It also records the sandbox mode and which packages use the launcher
for each agent.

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
The **Source** section shows each package once with its locked source, any
marketplace it came through, the agents that need approval, and why approval
is needed. A source is known when this machine has confirmed executable parts
from that exact source. A folder marketplace also shows the resolved folder
and its declared path.

Under **What it can do**, hook rows group commands that run the same script.
Each row describes what the hooks can do on each agent and names the events
an agent skips. If a script or exec-form hook has any argument containing
whitespace or `:/=@%+`, the review
shows its argument list. Plain arguments, such as `-rf .` in `rm -rf .`, stay
hidden until you use `-v`. When grouped hooks use different argument lists, the
review labels each displayed list with its event. HTTP hooks show their
destinations. For unrecognized hook types, the review shows the type and the
command and arguments from the definition. The default review shows up to
2,000 characters of hook arguments, HTTP destinations and unknown hook command
text in total. Use `-v` for the full text, all event names, shells and raw hook
IDs. The IDs also appear in JSON.

The review shows how other executable parts launch, including command
arguments and server URLs. It flags unpinned package runs, installs and adds,
remote Deno scripts, Cargo registry crate launches, and Ruby gem and bundle
execution. Exact package versions and local installs stay quiet. Use `./`,
`../`, or `file:` to identify a relative local npm install. Pip also accepts
relative filesystem paths, local wheels and source archives, and local
requirements and constraint files without a warning. `npm install` and
`npm ci` without a package argument also stay quiet. For Docker and Podman,
the review flags an image without a tag or digest, or with the `:latest` tag.
Other image tags are mutable and stay quiet.

The review prints `ks cannot tell what this fetches` in three cases.

- It cannot classify the arguments to a known runner or wrapper, a shell
  command payload such as `sh -c`, `eval`, `su -c`, `ssh`, or
  `docker exec` or `podman exec`. It follows commands inside subshells,
  traps, `find -exec`, `find -execdir`, `find -ok`, `find -okdir`, and
  `parallel`. It warns when it
  encounters a shell function definition or `case` statement it cannot
  classify, or when a variable or escape makes the program name uncertain.
  An HTTP registry or index override also triggers this warning. HTTPS
  overrides do not trigger it. Pip requirements or constraints supplied by
  an HTTP or HTTPS URL also trigger this warning.
- The command uses shell command substitution with `$(...)` or backticks,
  or process substitution with `<(...)` or `>(...)`.
- A pipeline feeds a download into a shell or interpreter.

Ordinary quotes, argument variables, arithmetic expansions such as
`$((1 + 2))`, and plain redirections such as `>`, `>>` and `2>&1` stay quiet
on their own. An executable path may start with `~/` or with a variable
followed by `/`. The recognized variables are `HOME`, `PWD`, `TMPDIR`,
`XDG_DATA_HOME`, `CLAUDE_PLUGIN_DATA`, `PLUGIN_ROOT`,
`CLAUDE_PLUGIN_ROOT`, `PROJECT_DIR`, and `CLAUDE_PROJECT_DIR`. Braced forms
and the `${XDG_DATA_HOME:-...}/` fallback form also work. A bare variable
used as the program still triggers the unknown-fetch warning. The review
does not inspect inline interpreter code such as `node -e`, `python -c`,
`perl -e` or `ruby -e`, follow unlisted wrappers, or connect a download to a
separate command that runs the downloaded file. It does not resolve shell
aliases such as `alias a='npx pkg'; a`. It does not flag `node URL`,
`bun run URL`, `deno run npm:pkg` or `python -m pipx run`. It also flags remote
MCP servers and unencrypted HTTP connections for MCP servers and HTTP hooks.
Under **What the code does**, a package with no powers declarations starts
with `Not declared.` If only some parts have declarations, the review shows
those declarations beside their capability rows and lists the missing ones
under **What the code does**. An empty declaration says `declares nothing`,
as it does in `ks info` and `ks why`.
For declared powers, the review attributes each statement to the publisher.
It follows the declarations with the limits knacksack can apply for each part
on this computer. Use `-v` to list the declared entries. See
[platform restrictions](sandbox.md#what-each-platform-enforces).
The review says `ks cannot verify this code.` and shows any findings from the available package code with file and line references, then summarizes places `ks` could not follow.

When sync or add needs only local confirmation, it shows a compact review if
every agent that will run the package owns it in this scope and the approvals
match both `ks.lock` and the last successful sync. It opens with
**What the lock says**. Each row lists its strongest capabilities and counts
the weaker ones. Run the same command again with `-v`
for the full review. A first installation for an agent, a missing sync record,
or an approval added or changed since the last successful sync gets the full
review.

| Situation | Example reason |
| --- | --- |
| Definition changed | `Changed since you approved 1.0.0: the definition changed` |
| Shared code changed | `Changed since you approved 1.0.0: code shipped with this package changed` |
| Declared powers changed | `Changed since you approved 1.0.0: the declared powers changed` |
| Same tree with an older approval digest | `approved under an older digest format` |
| Local confirmation needed | `the lock approves this; confirm it on this machine` |
| Codex hook grant needed | `this hook needs a Codex trust grant` |
| Codex confirmation for a new store checksum | `content changed since you confirmed it` |

### Full-screen reviews

In a UTF-8 terminal, the review opens on a separate screen with scrollable
sections and a Decision box that stays in view. Scroll with Up and Down or
`k` and `j`, use Page Up and Page Down to move a page, and use Home or End to
jump to the start or end. Press `y` to accept or `n`, Enter, Esc or Ctrl-C to
decline.

When offered, `c` opens the part picker. Move with Up and Down or `k` and
`j`. Press Space to select or clear a row and Enter to review the resulting
choice before confirming. Esc returns with your previous selection and Ctrl-C
declines the review.

After you answer, the terminal returns to its usual scrollback and shows your
answer. An acceptance also lists what you approved, what you left out, and the
`ks info <package> --local` command for reviewing the package again. Set
`KNACKSACK_NO_FULLSCREEN=1` for the plain layout. See
[environment variables](environment.md#variables) for the other conditions
that select it.

### Plain reviews

At `Let <package> run this code?`, press `y` to accept, or press Enter or `n`
to decline. When `c` is offered, press it to choose parts to leave out. On a
terminal with a UTF-8 locale the question takes one keypress, shows nothing you
typed, and is replaced by one answered line. With `TERM=dumb`, a non-UTF-8
locale or no raw mode, type the letter and press Enter. In the checkbox picker,
move with Up and Down or `k` and `j`. Each row leads with what the part can do,
as the review above it does, followed by the hook event and script in dimmed
text. One row stands for one event, because leaving out `hook:<event>` removes
that event from every script. Press Space to select or clear the current group.
The text below that group shows what clearing it removes. Press Enter to
continue, or Esc or Ctrl-C to return to the confirmation with your previous
choices. Enter with every box cleared declines the installation. Review the
`Left out` list and answer `y` to install the rest, or `c` to change your
choices.

The checkbox picker needs terminals on both standard input and standard error
and a nonempty `TERM` other than `dumb`. Set `TERM=dumb` for a line-by-line
picker when using a screen reader. The line picker also opens when `TERM`
is unset, the frame cannot fit on screen, or raw mode is unavailable.
Answer `y` at each `Leave out? [y/N]` prompt for a group you want to exclude.
`NO_COLOR` works with the checkbox picker. JSON and unattended runs do not open
either picker.

On Unix, SIGINT, SIGTERM or SIGHUP during a raw prompt or the full-screen review
restores the terminal and counts as a decline. `ks` then ends by that signal.
After terminal restoration, a second signal ends the process at once. SIGKILL
cannot be handled and can leave the terminal in raw mode.
A `ks` started with these signals ignored (for example under `nohup`) loses that
setting once it has shown one of these prompts.

The compact lock prompt asks for local confirmation and offers no picker. Declining it names the other ways to leave a part out: `ks add <package> --without <part>`, or `without = [...]` in the entry in `ks.toml`.

When the prompt covers only hooks that are already installed and lack a Codex
trust grant, it asks `Trust the installed hooks of <package>?`, with `no, leave
them untrusted` as the default.

Only direct dependencies in the root `ks.toml` can be skipped at the prompt.
To exclude part of a transitive dependency, add it directly with
`ks add <pkg> --without <entry>`. An exclusion applies to every agent. Leaving
out a loader hook event excludes that event from every script, including any
hooks that already have approval. Leaving out a frontmatter hook excludes its
skill, command or agent definition, including other hooks in the same
container. The picker lists those effects before you confirm.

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
| `sandbox` | Platform and launcher status for the executable part. See [sandbox JSON](sandbox.md#reading-json). |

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

One `Next` line lists the agents to restart to load package changes. When an
installed hook or MCP server in a retained package changed or was removed,
the cause is `the previous version of a hook or MCP server may run once
more`. When another kind of executable part in a retained package changed
or was removed, the cause is `the previous version of code this package runs
may run once more`. These details appear on `help:` lines under the restart
instruction. Sync compares part digests in the two locks. Changes to
skills, text or a publisher's declaration alone give no cause.

When sync removes plugins, a separate `Next` line lists the agents to restart
to stop them. A sync that also installs or updates packages prints both
instructions.

Incomplete checks and other warnings appear as `Problem` entries. Short notes
about agent definitions and hook events that Codex cannot use appear as one
count. Use `-v` to see the notes in full.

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
