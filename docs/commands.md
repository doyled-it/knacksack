<!-- diataxis: reference -->

# Commands

Every command is available as `ks` and as `knacksack`. Work that is planned and not built yet is on the [planned work](planned.md) page.

Run `ks <command> --help` for the options your installed version accepts. Use the [environment page](environment.md) for variables and exit codes.

## Global options

These options are available across the command tree. The table lists the commands that apply `--no-sandbox`.

| Option | Effect |
| --- | --- |
| `-g`, `--global` | Use the global manifest, lock and installation instead of the project's. |
| `-q`, `--quiet` | Hide status messages. Warnings, notes and errors are still shown. Cannot be combined with `--verbose`. |
| `-v`, `--verbose` | Show more detail. Repeat the flag for more. |
| `--json` | Print one JSON document on stdout and no status lines. A failure prints `{"status":"error","error":{...}}` on stdout and the readable message on stderr. |
| `--locked` | Fail with exit code 4 if the command would change `ks.lock`. |
| `--no-sandbox` | Build without wrappers on `add`, `adopt`, `remove`, `sync`, `update`, or `doctor --fix`. |
| `--color <auto\|always\|never>` | Choose when to use colour. The default is `auto`. |
| `-h`, `--help` | Print help. |
| `-V`, `--version` | Print the version. |

See [sandbox enforcement and troubleshooting](sandbox.md) for the effects of
`--no-sandbox` and how to restore wrapping.

A project is a folder whose `ks.toml` has a `[dependencies]` table, or that has a `ks.lock` beside the manifest. `ks` looks in the current folder and its parents, and stops at the first Git repository root or at your home folder. If neither is an ancestor, only the current folder is checked. A folder whose `ks.toml` describes a package you author (a `[package]` table and no dependencies) is not a project: `ks add` refuses to run there. The global scope keeps its files in the knacksack config folder ([`KNACKSACK_CONFIG_DIR`](environment.md) overrides it).

Data goes to stdout and messages to stderr.

### Progress

While `ks lock`, `ks update`, `ks remove`, `ks add` or `ks sync` runs, the terminal shows one progress line with the phase, current agent or package, count and elapsed time as available. For example, `Applying claude (1 of 2)  1.1s` shows the first of two agents. Use `-v` for subprocess details. The line fits the terminal and clears before a prompt or command output. Ctrl-C leaves the last progress line on screen. If the terminal cannot rewrite the line or colour is disabled, the command prints a line at each phase change and every five seconds while work continues.

Progress appears only on terminal stderr. Use `--quiet` or `--json` to turn it off. Redirecting stderr to a file or pipe also turns it off.

The progress counter and final status duration both exclude time spent waiting for an answer at a prompt.

The final summary shows the resolution and command result, then lists packages that changed. A `+` marks an addition, `~` an update and `-` a removal. Installation rows name the affected agents. The same summary is available on redirected stderr. See [warnings after a change](https://github.com/doyled-it/knacksack/blob/main/docs/sync.md#warnings-after-a-change) for restart instructions and incomplete checks.

## ks init

Create an empty `ks.toml`.

```sh
ks init
ks init -g
```

`ks init` writes a manifest with an empty `[dependencies]` table in the current folder. It does not resolve, lock or install anything, and it writes no `ks.lock`. Use it to commit a manifest first, or to write dependencies by hand and then run [`ks lock`](#ks-lock). With `-g` it writes the global manifest in the knacksack config folder and creates the folder when it is missing.

```toml
# Packages this project installs. Add one with `ks add <name>`.
[dependencies]
```

[`ks add`](#ks-add) also creates a `ks.toml` when a project has none, but only as part of adding a package. [`ks new`](#ks-new) creates a manifest for a skill, plugin or marketplace you publish, with a `[package]` table. `ks init` never writes `[package]`.

`ks init` never changes an existing file. It stops with exit code 1 when any of these is true:

- `ks.toml` already exists, whatever it holds. This includes an empty file, a broken file, a directory and a symbolic link. A manifest that describes a package you author gets a message that says so.
- The folder is inside a project whose `ks.toml` is in a parent folder, within the same Git repository or home folder boundary that `ks add` uses. A second manifest would hide the parent one for every command run there.
- A `ks.lock` sits beside the missing manifest. Restore `ks.toml`, or delete the lock to start again.
- The folder is your home folder, or the global config folder or a folder inside it, without `-g`.

The file appears whole or not at all, and two runs at the same moment cannot both succeed.

```text
$ ks init
Created ks.toml in /home/example/project
  next: run `ks add <package>` to install one
```

With `--json` the document has `path`, `scope` (`project` or `global`) and `created`.

## ks add

Add packages to the manifest, resolve them, write the lock and install them for your agents.

```sh
ks add <spec>... [options]
```

Each `<spec>` is a package name, or `name@<requirement>` with a [SemVer](https://semver.org/) requirement. A bare name looks up the registry and records the selected `owner/name`. If the name is ambiguous, give a source.

| Option | Effect |
| --- | --- |
| `--git <url>` | Read the package from this Git repository. |
| `--subdir <directory>` | Read it from this folder inside the repository. |
| `--marketplace <alias>[=<url>]` | Use a declared or built-in marketplace for every package. With `alias=url`, declare its Git repository and add the dependencies in the same manifest edit. |
| `--registry <owner/name>` | Select an exact registry package. |
| `--path <directory>` | Read it from a folder inside the project. The path is relative, uses `/`, and has no `..` parts. |
| `--rev <commit>`, `--branch <branch>`, `--tag <tag>` | Pin a Git source. |
| `--without <part>` | Leave out part of a package. Repeat the option to exclude several parts. |
| `--agent <agent>[,<agent>]` | Install for these agents only: `claude`, `codex`. |
| `--trust` | Accept the executable parts listed for confirmation, without a prompt. |
| `--skip-registry-check` | Skip the online registry check and print one warning naming the unchecked packages. |

With `--marketplace`, you can add several packages from the same marketplace in one command. The `--without` and `--agent` options apply to every package. If any package fails to resolve, `ks.toml` and `ks.lock` stay as they were.

Every other source or pin option requires exactly one package, including when used with `--marketplace`. If you supply several packages with one of those options, the error shows how to run the command for the first package with your options. Adding a name that is already in the manifest updates its entry and keeps the options you leave out. Repeated `--without` and `--agent` options add to the existing lists.

For example, `ks add --marketplace team-skills=https://example.org/team/skills roadmap helper` declares `team-skills` in `[marketplaces]` and uses it for both packages. The repository URL must use HTTPS or SSH. To use an unpublished branch, push it first and use the repository's HTTPS URL.

Pass `--without` with `hook:<event>`, `mcp:<name>`, `lsp:<name>`, `monitor:<name>`,
`module:<path>`, or `setting:<name>` to exclude an executable part. Use the
resolved plugin-root-relative path for a module, such as
`module:hooks/live/register.js`. Write hook events in snake_case,
such as `hook:session_start`. The event selector removes hooks only from plugin
hook files and manifests. To exclude a frontmatter hook, use `skills/<name>`,
`commands/<name>`, or `agents/<name>` to remove its container. The bulk selectors
are `hooks`, `commands`, and `agents`.

If there is no `ks.toml`, `ks add` creates one in the current folder and reports the path. It never creates one in your home folder.

`ks add` writes `ks.toml`, then `ks.lock`, then installs. If the install step fails, both files keep the new dependency. Run [`ks sync`](#ks-sync) to retry. If no agent is available, the command reports whether it wrote the manifest or lock. Run `ks sync` once an agent is available, or `ks sync -g` for the global scope.

## ks remove

Remove direct dependencies, then lock and uninstall what nothing else needs.

```sh
ks remove <package>... [options]
```

| Option | Effect |
| --- | --- |
| `--agent <agent>[,<agent>]` | Limit this run to these agents. |
| `--trust` | Accept the listed executable parts of the packages that remain, without a prompt. |
| `--skip-registry-check` | Skip the online registry check. |

A name that is not a direct dependency is reported together with the packages that need it. A package that another dependency still needs stays installed. Removing the last dependency writes an empty lock and removes the installations knacksack made in that scope. If no agent is available, the command reports the files it wrote and how to sync later.

If a package that stays cannot be fetched, the pruned manifest and lock are saved, the command exits 1, and `ks sync` finishes the job once the source is reachable.

## ks sync

Make the installed set match the lock.

```sh
ks sync [options]
```

| Option | Effect |
| --- | --- |
| `--agent <agent>[,<agent>]` | Limit this run to these agents. The lock keeps each package's requested targets. |
| `--dry-run` | Resolve in memory and show the planned steps by agent and scope. It may use the network and changes nothing. |
| `--trust` | Accept the listed executable parts without a prompt. |
| `--skip-registry-check` | Skip the online registry check and print one warning naming the unchecked packages. |

`ks sync` resolves the manifest first if the lock is missing or out of date. With `--locked` it fails with exit code 4 instead of writing the lock, so it is the command to run in CI. When nothing has changed it prints `Audited <n> packages` and neither starts an agent nor opens a network connection.

An agent counts as present when its program is on `PATH`, its config folder exists, or knacksack already installed something for it in this scope. Naming an agent that is not present with `--agent` is an error.

Before installing executable parts that need confirmation, `ks sync` shows the source, what can run on each agent, and the powers the publisher declares. Press `y` to install, or `n` or Enter to decline. When the review offers `c`, use the arrow keys or `j` and `k` to move, Space to select or clear a group, and Enter to return to confirmation. Esc or Ctrl-C returns to confirmation with your previous choices. Set `TERM=dumb` to answer one line per group instead. See [the sync reference](https://github.com/doyled-it/knacksack/blob/main/docs/sync.md#executable-part-approvals).

With `--json`, each object in `packages` includes `approvals`, an array of
objects with `kind`, `id`, `digest` and `powers` from the lock.
The `executables` array reports the [sandbox status](sandbox.md#reading-json)
per package, agent and part.
Each entry in `needed` has a `command` for review. It contains the command
or URL where supplied by the part, or describes what loads for a module or
why a command cannot be shown. The default review leaves out the plain "loads ... into Claude Code"
line for a module, because its capability line already says it runs inside
the agent; `-v` shows it.

For an unknown hook type, the review and local queries display the hook type
and any command and arguments supplied by the definition.

## ks lock

Resolve the dependencies in `ks.toml` and write `ks.lock`.

```sh
ks lock [options]
```

| Option | Effect |
| --- | --- |
| `--restore-cache` | Refetch missing remote package trees from the existing lock. |
| `--skip-registry-check` | Skip the online registry check and print one warning naming the unchecked packages. |

An existing lock that already satisfies the manifest is kept, and `ks lock` only replaces the file when the result changes. With `--locked` it reports a stale lock with exit code 4 and leaves the file alone. See [dependency resolution](resolution.md).

If the package cache changes while the lock is being resolved, wait for the other command to finish and run `ks lock` again.

Use `ks lock --restore-cache` to download missing remote package trees
at the commits and checksums in the current lock. This leaves the manifest,
lockfile and agent installations untouched. Use `-g` for the global scope.

## ks update

Refresh package versions in the lock and install the result.

```sh
ks update [<package>] [options]
```

| Option | Effect |
| --- | --- |
| `--dry-run` | Show the changes and the confirmations they need, without writing files or starting agents. |
| `--trust` | Accept the listed executable parts without a prompt. |
| `--agent <agent>[,<agent>]` | Limit this run to these agents. |
| `--skip-registry-check` | Skip the online registry check. |

With no name, every package that can move does. With a name, only that package's version changes. The command prints what changed: versions or short commits, packages added or removed, marketplace changes and executable part changes. A part whose definition or shared code changed needs a new confirmation.

If resolution or a fetch fails, the existing lock stays in place.

## ks outdated

Show newer versions of your direct dependencies.

```sh
ks outdated
```

For each direct dependency the table shows the locked version, the newest version your requirement allows, the latest version, and the registry status. A package held back by another package shows `held by <package>`. A source that cannot be reached is reported on its row, the other rows are still checked and the command exits 0. For a newer compatible registry release, notes name added or changed executable records and flag kinds with undeclared parts. `--json` returns the rows and notes. The command changes nothing.

If another command clears the Git cache during the check, wait for it to
finish and rerun `ks outdated` in the same scope.

## ks tree

Show the locked dependency tree, starting from the direct dependencies in `ks.toml`. A package that appears more than once is marked `(*)` after its first appearance. It works offline.

```sh
ks tree
```

## ks why

Show every dependency chain that leads to a locked package. If two packages share a name, give the full source to pick one. It works offline.

When the package tree verifies, `ks why` shows findings below the executable
parts and their declared powers. Parts with matching findings share a block.
Use `-v` to see every finding and each location the reader could not follow.
With `--json`, `executables` lists `{kind, id, path, code}` entries for the
parts a targeted agent loads in the queried package. `code` uses the
[local info format](#ks-info). JSON omits `executables` when only the lock
is available or a loader cannot be read. Text output warns when a loader
cannot be read.

For the queried package, the text view also counts shell command lines in
skills and commands that target Claude Code. `-v` shows the counts by file.
JSON uses `markdown_shell` with the same file entries as local info.

For a missing cached remote tree, run `ks lock --restore-cache` in the
same scope, then repeat the query shown by `ks why`.

For a folder marketplace outside the project, the `marketplace folder:` line shows the declared path and its resolved absolute path. With `--json`, the `marketplace_folder` object contains `declared` and `resolved`.

```sh
ks why <package>
```

## ks list

List the locked packages and the status for each agent that is present: `installed`, `missing`, `failed`, or `-` for an agent the package does not target. The status comes from what knacksack recorded, so `ks list` starts no agent and works offline. It prints `No packages` when there is no lock.

```sh
ks list
```

`ks list -v` adds indented part labels below each package row, including
the raw hook IDs. If the tree is unavailable, it lists the lock approvals.

## ks doctor

Check managed installations, find duplicate or stale agent state, and check locked registry packages for yanks and malware takedowns. Doctor starts agent processes for inventory and verification.

Doctor groups unsupported Codex hook events and unsupported hook substitutions into notes by package. These notes leave the exit status at zero when the installation is healthy. Use `-v` or `--json` to see the hook IDs and any unsupported expressions.

```sh
ks doctor [options]
```

| Option | Effect |
| --- | --- |
| `--fix` | Repair managed installations and offer to remove state for missing projects. |
| `--offline` | Skip registry checks and use only cached trees for repairs. |
| `--yes` | Confirm stale project cleanup with `--fix`, including without a terminal. |

See [doctor and adopt](doctor-adopt.md) for scope, repair behavior, and JSON output.

## ks adopt

Bring native agent plugins under knacksack management. At a terminal, adopt names the packages that match enabled native copies and lets you press `c` to leave packages out. Disabled native copies, Codex native copies with hooks, and packages with changed or uncertain code get individual reviews that default to No. Use `ks adopt --dry-run -v` to inspect installed sources, manifest edits, and version or revision changes. After confirmation, adopt syncs and verifies the managed copy before attempting to remove the native copy. New declarations allow updates, and `ks.lock` records the selected revision.

Adopt keeps native copies that the agent cannot load and leaves them out of the confirmation count. If a package has no eligible copies, adopt adds no declaration or lock entry for that adoption. When a new declaration loses its Codex copy and keeps its Claude Code copy, adopt writes `agents = ["claude"]`. An unnamed scan reports the skipped copy as a note. A named request for it exits 1.

```sh
ks adopt [options] [<plugin>...]
```

| Option | Effect |
| --- | --- |
| `--dry-run` | Preview candidates, manifest entries, and blockers. |
| `--yes` | Confirm adoption and the displayed version changes. |
| `--trust` | Confirm executable parts that need approval. |
| `--agent claude\|codex` | Select one agent. |
| `--remove-project-scope` | Allow removal from shared Claude Code project settings. |

Use `-g` for user-scope plugins, including all Codex native installs. See [doctor and adopt](doctor-adopt.md#ks-adopt) for verification, recovery, and exit codes.

## ks search

Search the registry by package name.

```sh
ks search <query>
```

The search reads the signed registry snapshot and fetches at most 20 matching package files. It filters out delisted packages after fetching, so it can show fewer than 20 results even when more names match. The result marks executable parts with `[hook]`, `[mcp]`, `[lsp]`, `[monitor]`, `[module]` or `[setting]` when a resolvable version has a declared record or an undeclared flag for that kind. The command needs a configured registry (see [the environment page](environment.md#registry-settings)). Without one it exits 1 with `no registry is configured`.

With `--json`, each result has the boolean keys `hooks`, `mcp`, `lsp`, `monitor`, `module` and `setting`. Each key is true when the corresponding mark would appear in the text result.

## ks info

Show verified registry package details or read a locked package locally.

```sh
ks info <package>
ks info --local <package>
```

Use a short name or the full `owner/name` for a registry lookup. Registry
output shows the commit as seven characters and describes registered executable
parts with the powers their publisher declared. By default, flags for
undeclared powers name the kind of part. `-v` and `--json` add the full commit,
numeric IDs, raw part IDs and digests, including the IDs in undeclared flags.
Look up a delisted package by its full `owner/name` to see the `[delisted]` marker.
Registry lookups need a configured registry, like `ks search`.

| Option | Effect |
| --- | --- |
| `--local` | Look up the package in the current lock and read its verified tree. |

With `--local`, the **Source** section identifies the package and says it
matches `ks.lock`. **What it can do** describes the capabilities of the
parts the targeted agents load. **What the code does** explains what the
publisher declared and shows what `ks` found in the code of those parts.
Add `-v` for every finding and every location the reader could not follow,
along with expanded capabilities, raw part IDs, commands and arguments,
part digests, and powers digests. The local lookup works offline and leaves
the package and cache untouched.

The review prints to standard output without prompting. Parts ignored by
all targeted agents are listed below it with the reason. For a bare skill,
the review follows the generated skill wrapper and includes its frontmatter
hooks. A loose hook is marked as unable to be skipped on its own.

If the command cannot verify the tree, it lists any recorded approvals and
suggests running `ks sync` to refresh the tree. If there are no recorded
approvals to show, the note says that no executable parts can be listed.

`ks info --local --json` returns `package.executables`, with these fields
for each part.

| Field | Meaning |
| --- | --- |
| `kind`, `id` | Part kind and raw ID. |
| `digest` | Part digest. |
| `powers`, `declared` | The digest of the publisher's declaration and the declaration itself. The digest is null if no targeted agent runs the part. The declaration is null when unavailable. |
| `sandbox` | The per-part [sandbox status](sandbox.md#reading-json) when the command definition is available. |
| `path` | Definition file path, or null when only the lock is available. |
| `agents` | Names of the targeted agents that can run the part. |
| `ignored_reason` | Reason the targeted agents do not run the part, or null. |
| `code` | Full code findings for a runnable part. Null for a lock-only entry or when no targeted agent loads the part, including a hook event that Codex does not load when Codex is the only target. |

The `code` object has `hosts`, `programs`, `writes`, `env`, and `reads`
lists of `{name, file, line}` observations, and `unfollowed` entries of
`{reason, file, line}`. `download` gives `{spec, source, exact, every_start}`
for a recognized package download, or null. `every_start` indicates whether
the launch command requests a download on every start. `files` gives `read` paths,
`skipped` pairs of `[path, reason]`, and `package_limit_reached`.
`reader_version` identifies the reader's findings format. JSON lists
include every observation regardless of `-v`.

For Claude Code targets, both views report shell command lines in skill and
command Markdown. `-v` shows the file paths and counts. When there are
matches, JSON includes `package.markdown_shell`, an array of entries with
`path`, `inline_lines`, and `fenced_lines`.

Lock-only labels can name the definition file only when the part ID carries
the path. For example, a language server approval records `pyright-lsp`
without the path to its loader. This also applies to approval comparisons
in `ks check --against` and to lock-only labels in `ks why` and `ks list`.

## ks new

Create a skill, plugin or marketplace folder.

```sh
ks new --skill <name>
ks new --plugin <name>
ks new --marketplace <name>
```

| Option | Effect |
| --- | --- |
| `--skill` | Create a skill. |
| `--plugin` | Create a plugin with a starter skill. |
| `--marketplace` | Create a marketplace. |
| `--standalone` | With `--skill`, create a separate skill package even when run inside a plugin or marketplace. |

Leave the name out to scaffold in the current folder, which must be empty. The command refuses to overwrite files. See [author a skill, plugin or marketplace](authoring.md).

## ks check

Validate the skill, plugin or marketplace in the current folder. The check warns about executable parts with undeclared powers and fails on powers tables that name missing or ignored parts.

```sh
ks check [options]
```

| Option | Effect |
| --- | --- |
| `--remote` | Also contact each Git repository a marketplace lists, to check that it advertises the tags it names. A pinned commit that Git does not advertise, or a tag that points at a different commit than the pin, gives a warning. Each probe stops after 30 seconds. |
| `--against <ref>` | Also compare `ks.lock` with the one at a Git ref and warn once for each executable approval that was added or changed. Run it from the folder that holds `ks.lock`. It names the parts and says whether their code or definition, their declared powers, or both changed. Use it on a pull request to see what trust the change adds. |

Errors give exit code 1. Warnings alone give exit code 0. A marketplace check warns when a local plugin's catalog entry and `plugin.json` declare different dependencies. It also warns when a catalog uses the folder-only `git` source kind. Use `url` for a Git repository in a published catalog.

A project check warns about absolute marketplace paths because they are machine specific. An authoring check warns about dependencies that would block release, including dependencies that use a local marketplace alias or a path outside the package. See [author a skill, plugin or marketplace](authoring.md#check-your-work) for what is checked.

A plugin that contains agent definitions alongside other components gets a note when it targets Codex. A plugin with only agent definitions and packaging files gets a warning because Codex skips the plugin. In JSON, notes appear in the `warnings` array with `"level": "note"`. The status line counts warnings only.

In text mode, each package folder with executable parts that its targeted
agents load gets one advisory note in the same layout as the trust review.
Within each topic, findings appear in file, line, and name order. The
default view shows one definition-site location per name in each group.
Use `-v` to list every distinct finding and each location the reader could
not follow. `--quiet` suppresses these notes.

With `--json`, executable findings appear in the top-level `code` array, which
contains `{plugin, plugin_path, kind, id, path, code, sandbox}` entries. `plugin` is
the manifest package name, or the package folder name if the manifest gives
none. `plugin_path` is relative to the checked folder, or null for the checked
folder itself. `path` is relative to the package folder. `code` uses the
[local info format](#ks-info).

For Claude Code targets, `ks check` also reports shell command lines in skill
and command Markdown. Use `-v` to see counts by file. `--quiet` hides the text
note. When there are matches, JSON includes a top-level `markdown_shell` array
with `{plugin, plugin_path, files}` entries. Each entry in `files` uses the
[local info format](#ks-info).

If the root `SKILL.md` of a bare skill or plugin is a symlink, `ks check`, `ks lock`, and `ks sync` report that plugin components cannot be symlinks. Installation copies the entire source tree, so this also applies to a root file outside the plugin's declared components. Replace the symlink with a regular file.

## ks version

Bump or set the package version.

```sh
ks version <major|minor|patch|version> [options]
```

| Option | Effect |
| --- | --- |
| `--plugin <name>` | In a marketplace, select one of its listed plugins. |
| `--dry-run` | Show the change without writing files. |

An exact version must be greater than the current one. See [authoring](authoring.md#set-the-package-version).

## ks release

Tag the committed version and create the hosted release.

```sh
ks release [options]
```

| Option | Effect |
| --- | --- |
| `--plugin <name>` | In a marketplace, select one of its listed plugins. |
| `--notes <text>` | Set the release notes. |
| `--host <github\|gitlab>` | Choose the hosting service when the remote's host name does not say. |
| `--no-push` | Create only the local annotated tag. |
| `--dry-run` | Check the prerequisites and print the commands that would run. |

See [authoring](authoring.md#release-the-committed-version).

## ks publish

Register a tagged package with the registry.

```sh
ks publish [options]
```

| Option | Effect |
| --- | --- |
| `--tag <tag>` | Use this existing local tag for the package version. |
| `--dry-run` | Print the request and contact nothing. With `--json` the request is printed as JSON. |

The request is built from the local tag and the package's GitHub origin. Before the command asks for or sends a token it fetches and verifies the registry's keys against the roots you pinned. It needs a configured registry.

## ks yank

Mark a published version as yanked. New resolutions skip it, and a project that already locked it can still install it, with a warning. A yank that is marked as malware blocks installation instead.

```sh
ks yank <package> <version> [--reason <text>]
```

| Option | Effect |
| --- | --- |
| `--reason <text>` | Say why the version is being yanked. |

## ks unyank

Restore a version after an ordinary yank.

```sh
ks unyank <package> <version>
```

## ks marketplace build

Write a marketplace's catalogs from its `ks.toml`, preserving hand-written entry fields for plugins with the same name.

```sh
ks marketplace build [options]
```

| Option | Effect |
| --- | --- |
| `--check` | Compare the generated files with what the build would write, without writing. Use it in CI. |

See [authoring](authoring.md#build-the-marketplace-catalogs).

## ks self update

Update knacksack itself.

```sh
ks self update [options]
```

| Option | Effect |
| --- | --- |
| `--check` | Report whether an update is available, without downloading or installing. |

Installs made with Cargo or Homebrew report the upgrade command of that package manager instead of replacing the binary.

## ks cache clean

Delete cached package data and report the space freed.

```sh
ks cache clean [--dry-run]
```

| Option | Effect |
| --- | --- |
| `--dry-run` | Report what would be removed and how much space it would free. Remove nothing. |

The cache folder holds package trees, Git repositories, HTTPS marketplace manifests and registry downloads. [The environment page](environment.md#cache) gives its location. `ks` fetches what it needs again from the package sources, so the next command that needs a package is slower and needs the network. If an upstream repository has been deleted or rewritten, or a marketplace manifest has changed, the cache held the only copy of what you locked. Run `--dry-run` first when that matters.

Installed plugins keep working. Claude Code and Codex load copies that `ks` made in the [state folder](environment.md#state) and in the agents' own folders. `ks cache clean` never reads or changes the state folder, the config folder or the agents' folders, and it does not read your manifest or lock. A `ks sync` that has nothing to change stays a no-op. A command that must change something fetches what it needs again.

```text
$ ks cache clean
Freed 48.2 MiB from the cache in 214ms
```

With `-v` a second line says what was removed and from where. The figure is the size of the files removed, not the disk blocks they used.

What it removes is limited to the entries `ks` writes, in the shapes `ks` writes them. It keeps the cache folder itself, the lock files inside it, and anything else it finds there. It prints a note that counts what it left, and `-v` names the entries. It does not follow symbolic links.

It refuses to run when the cache folder could hold more than cached data: the filesystem root, your home folder or a folder above it, the state folder, the config folder, the Claude Code or Codex folder, or any folder that contains or sits inside one of those. Links are resolved first. This guards against a wrong `KNACKSACK_CACHE_DIR`.

```text
$ KNACKSACK_CACHE_DIR=$HOME ks cache clean
error: refusing to clean `/home/example` as the cache folder
  cause: it is your home folder, which holds more than knacksack data
  help: set KNACKSACK_CACHE_DIR to a folder only knacksack uses, or unset it
```

Another `ks` can run at the same time. `ks cache clean` skips repositories and marketplaces that the other command holds, and package staging folders that an install is writing. It waits up to ten seconds for the package store, then keeps it. A warning counts what it kept. Run the clean again when that command finishes. A `ks` command that is reading a package at the moment it is removed can fail, and the message may name a Git repository or a missing file and read as if the package were broken. Run the command again and it fetches what it needs.

If an entry cannot be removed, for example because of its permissions, the rest is still removed and the command exits with code 1.

`--json` prints `path`, `dry_run`, `freed_bytes`, `removed` (counts of `trees`, `repositories`, `marketplaces` and `registries`), `kept_in_use`, `left_unrecognised` and `skipped_links`.

## ks completions

Print a completion script for a shell.

```sh
ks completions <shell>
```

`<shell>` is `bash`, `elvish`, `fish`, `powershell` or `zsh`. The script goes to stdout and nothing else is printed. One script completes both `ks` and `knacksack`, and either binary prints the same text. `--json`, `--quiet` and `--verbose` do not change it. Hidden commands are not included. A missing or unknown shell is a usage error with exit code 2.

Add the install line for your shell to its startup file. Each line runs `ks` when the shell starts.

| Shell | File | Line |
| --- | --- | --- |
| bash | `~/.bashrc` | `eval "$(ks completions bash)"` |
| zsh | `~/.zshrc`, after `autoload -Uz compinit && compinit` | `eval "$(ks completions zsh)"` |
| fish | `~/.config/fish/config.fish`, inside `if status is-interactive` | `ks completions fish \| source` |
| PowerShell | the file named by `$PROFILE` | `ks completions powershell \| Out-String \| Invoke-Expression` |
| Elvish | `~/.config/elvish/rc.elv` | `eval (ks completions elvish \| slurp)` |

The bash line uses `eval` because the macOS system bash, version 3.2, cannot read `source <(...)`. In zsh, the line must come after `compinit`. Open a new shell, type `ks ` and press Tab to check it.
