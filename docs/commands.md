<!-- diataxis: reference -->

# Commands

Use `ks` or `knacksack`. Run `ks <command> --help` for your installed version. See [planned commands](planned.md) and [environment variables and exit codes](environment.md).

<a id="global-options"></a>

**Global options**

`-g`, `--global`
: Use the global manifest, lock and installation instead of the project's.

`-q`, `--quiet`
: Hide status messages. Warnings, notes and errors are still shown. Cannot be combined with `--verbose`.

`-v`, `--verbose`
: Show more detail. Repeat the flag for more.

`--json`
: Print one JSON document on stdout and no status lines. A failure prints `{"status":"error","error":{...}}` on stdout and the readable message on stderr.

`--locked`
: Fail with exit code 4 if the command would change `ks.lock`.

`--no-sandbox`
: Build without wrappers on `add`, `adopt`, `remove`, `sync`, `update`, or `doctor --fix`.

`--color <auto|always|never>`
: Choose when to use colour. The default is `auto`.

`-h`, `--help`
: Print help.

`-V`, `--version`
: Print the version.

See [sandbox enforcement and troubleshooting](sandbox.md) for the effects of
`--no-sandbox` and how to restore wrapping.

**Scope and streams**

- A project has a `ks.toml` with `[dependencies]`, or a `ks.lock` beside its manifest. `ks` searches from the current folder up to the first Git repository root or your home folder. With neither ancestor, it checks only the current folder.
- `ks add` refuses a package-authoring folder whose `ks.toml` has `[package]` and no dependencies.
- The global scope uses the knacksack config folder. Override it with [`KNACKSACK_CONFIG_DIR`](environment.md).
- Data goes to stdout and messages to stderr.

<a id="progress"></a>

**Progress**

- `lock`, `update`, `remove`, `add` and `sync` show progress on terminal stderr. `--quiet`, `--json` and redirecting stderr turn it off.
- The line fits the terminal and shows the phase, agent or package, count and elapsed time when available, as in `Applying claude (1 of 2)  1.1s`. Use `-v` for subprocess details.
- The line clears before prompts and command output. Ctrl-C leaves the last line visible. Without colour or line rewriting, progress prints at each phase change and every five seconds.
- The progress and final durations exclude time spent waiting for a prompt.
- The final summary shows resolution and results, then additions (`+`), updates (`~`) and removals (`-`). Installation rows name the agents. Redirecting stderr keeps the summary. See [restart warnings and incomplete checks](https://github.com/doyled-it/knacksack/blob/main/docs/sync.md#warnings-after-a-change).

## ks init

Create an empty `ks.toml`.

```console
$ ks init [options]
```

- Writes an empty `[dependencies]` table in the current folder. It does not resolve, write a lock, install or create a `[package]` table.
- With `-g`, writes the global manifest and creates the config folder if needed.
- Creates the file atomically. If two runs race, only one can succeed. Text output reports the path and suggests `ks add <package>`.
- With `--json`, returns `path`, `scope` (`project` or `global`) and `created`.

Exits 1 when:

- `ks.toml` already exists, including an empty or broken file, directory or symlink. A package manifest gets a specific message.
- A parent project manifest is within the search boundary. A second manifest would hide it.
- A `ks.lock` sits beside the missing manifest. Restore `ks.toml` or delete the lock to start again.
- The current folder is your home, the global config folder or a folder inside the global config folder, without `-g`.

**Example**

```console
$ ks init
Created ks.toml in /home/example/project
  next: run `ks add <package>` to install one
```

See [starting with an empty manifest](manage-packages.md#start-with-an-empty-manifest), [`ks add`](#ks-add) to create one while adding a package or [`ks new`](#ks-new) to scaffold a package you publish.

## ks add

Add packages and install them.

```console
$ ks add <spec>... [options]
```

`<spec>`
: A name or `name@<requirement>` with a [SemVer](https://semver.org/) requirement. For a bare registry name, records `owner/name`. Give a source if the name is ambiguous.

**Source and pin**

`--git <url>`
: Read the package from this Git repository.

`--subdir <directory>`
: Read it from this folder inside the repository.

`--marketplace <alias>[=<url>]`
: Use a declared or built-in marketplace for every package. With `alias=url`, declare its HTTPS or SSH Git repository and add all packages in one manifest edit.

`--registry <owner/name>`
: Select an exact registry package.

`--path <directory>`
: Read it from a folder inside the project. The path is relative, uses `/`, and has no `..` parts.

`--rev <commit>`, `--branch <branch>`, `--tag <tag>`
: Pin a Git source.

**Install**

`--without <part>`
: Leave out a part. Repeatable. See [exclusion selectors](#excluding-parts).

`--agent <agent>[,<agent>]`
: Install for `claude`, `codex` or both. Defaults to all present agents.

`--trust`
: Accept the executable parts listed for confirmation, without a prompt.

`--skip-registry-check`
: Skip the online registry check and print one warning naming the unchecked packages.

- `--marketplace` lets several packages share a marketplace. `--without` and `--agent` apply to all of them.
- Other source or pin options take one package, even with `--marketplace`. The error shows the command for the first package with your options.
- If any package fails to resolve, `ks.toml` and `ks.lock` stay as they were.
- Adding a package already declared keeps unspecified options. New `--without` and `--agent` values extend the existing lists.
- Writes `ks.toml`, then `ks.lock`, then installs. If the manifest is missing, creates it in the current folder and reports the path. It never creates one in your home folder.

> [!IMPORTANT]
> A failed install keeps the new dependency in both files. Run [`ks sync`](#ks-sync) to retry.
> If no agent is available, `ks` reports whether it wrote the manifest or lock. After an agent is available, run `ks sync` (or `ks sync -g` for the global scope).

See [adding packages from a marketplace](manage-packages.md#add-a-package) for examples.

<a id="excluding-parts"></a>

**Exclusion selectors**

| Selector | Removes |
| --- | --- |
| `hook:<event>` | Hooks in plugin hook files and manifests. Use snake_case, such as `hook:session_start`. |
| `mcp:<name>`, `lsp:<name>` | An MCP or language server. |
| `monitor:<name>`, `setting:<name>` | A monitor or command setting. |
| `module:<path>` | A module by resolved path relative to the plugin root, such as `module:hooks/live/register.js`. |
| `skills/<name>`, `commands/<name>`, `agents/<name>` | A container and its frontmatter hooks. Use these selectors for frontmatter hooks. |
| `hooks`, `commands`, `agents` | All parts of that kind. |

## ks remove

Remove direct dependencies and uninstall unused packages.

```console
$ ks remove <package>... [options]
```

`<package>`
: One or more direct dependencies.

`--agent <agent>[,<agent>]`
: Limit this run to `claude`, `codex` or both.

`--trust`
: Accept the listed executable parts of the packages that remain, without a prompt.

`--skip-registry-check`
: Skip the online registry check.

- Reports indirect dependencies with the packages that need them. A package another dependency needs stays installed.
- Removing the last dependency writes an empty lock and removes knacksack's installations in that scope.
- If no agent is available, reports which files it wrote and how to sync later.

> [!IMPORTANT]
> If a retained package cannot be fetched, `ks` saves the pruned manifest and lock and exits 1. Run `ks sync` when the source is reachable.

## ks sync

Make the installed set match the lock.

```console
$ ks sync [options]
```

`--agent <agent>[,<agent>]`
: Limit this run to `claude`, `codex` or both. The lock keeps each package's requested targets.

`--dry-run`
: Resolve in memory and show planned steps by agent and scope. May use the network, without writing changes.

`--trust`
: Accept the listed executable parts without a prompt.

`--skip-registry-check`
: Skip the online registry check and print one warning naming the unchecked packages.

- Resolves a missing or stale lock first. Use `ks sync --locked` in CI to prevent lock changes.
- When nothing changed, prints `Audited <n> packages` without starting an agent or using the network.
- An agent is present if its program is on `PATH`, its config folder exists, or `ks` installed something for it in this scope. Naming an absent agent with `--agent` is an error.
- For parts that need confirmation, shows the source, what can run per agent and the powers the publisher declares. Use `-v` to see the module line that describes what loads into Claude Code. The default view shows the capability that says the module runs inside the agent.
- Reviews and local queries show unknown hook types with any commands and arguments supplied by their definitions.
- For Claude Code targets, sync and add show a [Markdown shell advisory](sandbox.md) in the trust review or as an install note. The standalone note is hidden by `--quiet` and `--json`.

- Local `ks why` and `ks info` use the same declaration wording.

See [review controls](manage-packages.md#confirm-executable-parts) for accepting, declining and leaving out parts.

**JSON output**

`packages[].approvals`
: `kind`, `id`, `digest` and `powers` from the lock.

`executables`
: [Sandbox status](sandbox.md#reading-json) per package, agent and part.

`needed[].command`
: The command or URL supplied for review. For a module, describes what loads. Otherwise, explains why a command cannot be shown.

## ks lock

Resolve dependencies and write `ks.lock`.

```console
$ ks lock [options]
```

`--restore-cache`
: Fetch only missing remote package trees at the commits and checksums in the existing lock.

`--skip-registry-check`
: Skip the online registry check and print one warning naming the unchecked packages.

- Keeps a lock that satisfies the manifest. Replaces the file only when the result changes. See [dependency resolution](resolution.md).
- With `--locked`, a stale lock is reported and left in place.
- `--restore-cache` leaves the manifest, lock and installations unchanged. It checks registry safety before fetching registry packages unless you pass `--skip-registry-check`.
- Use `--restore-cache -g` for the global lock. With `--restore-cache --json`, the result includes the `restored` count and `warnings` array.

> [!TIP]
> If the cache changes during resolution, wait for the other command to finish and run `ks lock` again.

## ks update

Update locked versions and install the result.

```console
$ ks update [<package>] [options]
```

`<package>`
: Update this package only. Omit it to update every package that can move.

`--dry-run`
: Show the changes and the confirmations they need, without writing files or starting agents.

`--trust`
: Accept the listed executable parts without a prompt.

`--agent <agent>[,<agent>]`
: Limit this run to `claude`, `codex` or both.

`--skip-registry-check`
: Skip the online registry check.

- Reports versions or short commits, packages added or removed, marketplace changes and executable part changes.
- A part whose definition or shared code changed needs a new confirmation.
- If resolution or fetching fails, keeps the existing lock.

<a id="when-approvals-carry-over"></a>

**When updates need approval**

| Change | Approval |
| --- | --- |
| Markdown body with frontmatter-only hashing | None. |
| Version bump without code changes | None. |
| One loader hook definition | That hook only. |
| Hashed frontmatter, script or other shared package file | All executable parts. Look for “code shipped with this package changed”. |
| Declared powers | That part. The preview shows powers gained or lost. |

See [digest inputs](executable-parts.md).

## ks outdated

Show newer versions of your direct dependencies.

```console
$ ks outdated [options]
```

- Shows the locked version, newest compatible and latest versions, and registry status for each direct dependency. A package held back by another shows `held by <package>`.
- An unreachable source is reported on its row. The other checks continue and the command exits 0.
- For a newer compatible registry release, notes added or changed executable records and kinds with undeclared parts.
- With `--json`, returns the rows and notes. This command changes nothing.
- If a concurrent clean clears the Git cache during the check, wait for it to finish and rerun `ks outdated` in the same scope.

## ks tree

Show the locked dependency tree.

```console
$ ks tree [options]
```

- Starts from the direct dependencies in `ks.toml`.
- Marks repeated packages with `(*)` after the first appearance.
- Works offline.

## ks why

Show the dependency chains to a locked package.

```console
$ ks why <package> [options]
```

`<package>`
: A locked package. Use the full source to distinguish packages with the same name.

- Works offline. When the package tree verifies, shows findings below the executable parts and declared powers. Parts with matching findings share a block. Use `-v` for every finding and unfollowed location.
- If the loader cannot be read, text output warns. JSON omits `executables` for an unreadable loader or when only the lock is available.
- With `--json`, `executables` lists `{kind, id, path, code}` for parts a targeted agent loads in the queried package. The `code` field uses the [local info format](#ks-info).
- Reports shell command lines in the queried package's Claude Code skills and commands. Use `-v` for counts by file. When there are matches, JSON includes `markdown_shell` with the [local info file entries](#ks-info).
- An external folder marketplace shows the declared and absolute paths on the `marketplace folder:` line. JSON gives those paths as `marketplace_folder.declared` and `marketplace_folder.resolved`.

> [!TIP]
> For a missing cached remote tree, run [`ks lock --restore-cache`](#ks-lock) in the same scope, then repeat the query shown by `ks why`.

## ks list

List locked packages and their installation status.

```console
$ ks list [options]
```

- Shows recorded status for each present agent: `installed`, `missing`, `failed` or `-` for an untargeted agent.
- Works offline and starts no agents. Prints `No packages` if there is no lock.
- With `-v`, lists indented part labels and raw hook IDs. If the tree is unavailable, lists the lock approvals.

## ks doctor

Check installations, agent state and locked registry packages.

```console
$ ks doctor [options]
```

`--fix`
: Repair managed installations and offer to remove state for missing projects.

`--offline`
: Skip registry checks and use only cached trees for repairs.

`--yes`
: Confirm stale project cleanup with `--fix`, including without a terminal.

- Checks for duplicate or stale agent state and for yanks or malware takedowns of locked registry packages.
- Starts agent processes for inventory and verification.
- Groups unsupported Codex hook events and substitutions into notes by package. These notes leave a healthy installation at exit 0. Use `-v` or `--json` for hook IDs and expressions.

See [doctor and adopt](doctor-adopt.md) for scope, repairs and JSON output.

## ks adopt

Bring native agent plugins under knacksack management.

```console
$ ks adopt [<plugin>...] [options]
```

`<plugin>`
: Native plugin names or `name@marketplace` keys. Omit to scan the scope.

`--dry-run`
: Preview candidates, manifest entries and blockers. Add `-v` for installed sources, manifest edits and version or revision changes.

`--yes`
: Confirm adoption and the displayed version changes.

`--trust`
: Confirm executable parts that need approval.

`--agent claude|codex`
: Select one agent.

`--remove-project-scope`
: Allow removal from shared Claude Code project settings.

- At a terminal, names packages that match enabled native copies. Press `c` to leave packages out.
- Reviews disabled native copies, Codex native copies with hooks, and changed or uncertain code individually. These reviews default to No.
- After confirmation, syncs and verifies the managed copy before trying to remove the native one. New declarations allow updates and `ks.lock` records the selected revision.
- Keeps copies an agent cannot load and excludes them from the confirmation count. With no eligible copies, writes no declaration or lock entry for that package.
- A new declaration that loses its Codex copy and keeps its Claude Code copy gets `agents = ["claude"]`. An unnamed scan notes a skipped copy. A named request for it exits 1.
- Use `-g` for user-scope plugins, including all Codex native installs.

See [previewing adoption](migrate.md) and [adopt verification, recovery and exit codes](doctor-adopt.md#ks-adopt).

## ks search

Search the registry by package name.

```console
$ ks search <query> [options]
```

`<query>`
: The package name to search for.

- Reads a signed snapshot and fetches up to 20 matching package files. Filtering delisted packages after fetching can leave fewer than 20 results.
- Needs a [configured registry](environment.md#registry-settings). Otherwise exits 1 with `no registry is configured`.
- Marks a resolvable version when it has a declared record or undeclared flag of that kind: `[hook]`, `[mcp]`, `[lsp]`, `[monitor]`, `[module]` or `[setting]`.
- With `--json`, returns corresponding booleans `hooks`, `mcp`, `lsp`, `monitor`, `module` and `setting` per result.

## ks info

Show verified registry details or inspect a locked package.

```console
$ ks info <package> [options]
```

`<package>`
: A short name or full `owner/name` for registry lookup, or a locked package with `--local`.

`--local`
: Look up the package in the current lock and read its verified tree.

**Registry lookup**

- Requires a configured registry, like [`ks search`](#ks-search).
- Shows seven commit characters, registered executable parts and their publisher-declared powers. By default, undeclared flags show the part kind.
- With `-v` or `--json`, includes the full commit, numeric IDs, raw part IDs and digests, including the IDs in undeclared flags.
- Look up a delisted package by full `owner/name` to see `[delisted]`.

**Local lookup**

- Works offline without changing the package or cache. Prints the review to stdout without prompting.
- **Source** identifies the package and its match to `ks.lock`. **What it can do** lists capabilities of parts the targeted agents load. **What the code does** shows the publisher's declaration and code findings.
- With `-v`, expands capabilities and shows every finding and unfollowed location, raw part IDs, commands, arguments, part digests and powers digests.
- Lists parts ignored by all targeted agents below the review, with reasons.
- For a bare skill, follows the generated skill wrapper and includes frontmatter hooks. Marks loose hooks that cannot be skipped on their own.
- Reports shell command lines in Claude Code skills and commands. Use `-v` for paths and counts by file.
- If tree verification fails, lists recorded approvals and suggests `ks sync` to refresh the tree. With no approvals, reports that no executable parts can be listed.

**Local JSON output**

`package.executables` contains one object per part.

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

- `code.hosts`, `programs`, `writes`, `env` and `reads` contain `{name, file, line}` observations. `code.unfollowed` contains `{reason, file, line}` entries.
- `code.download` is null or `{spec, source, exact, every_start}` for a recognized package download. `every_start` means the launcher requests a download on every start.
- `code.files` gives `read` paths, `skipped` pairs of `[path, reason]` and `package_limit_reached`. `code.reader_version` identifies the findings format.
- JSON includes every observation regardless of `-v`.
- When shell command lines are found in Claude Code skills or commands, `package.markdown_shell` lists `{path, inline_lines, fenced_lines}` for each matching file.

Lock-only labels in local info, `ks why`, `ks list` and `ks check --against` show the definition file only when the ID carries its path. For example, `pyright-lsp` identifies a server without its loader path.

## ks new

Create a skill, plugin or marketplace folder.

```console
$ ks new <--skill|--plugin|--marketplace> [<name>] [options]
```

`<name>`
: The new folder name. Omit it to scaffold in the current folder, which must be empty.

`--skill`
: Create a skill.

`--plugin`
: Create a plugin with a starter skill.

`--marketplace`
: Create a marketplace.

`--standalone`
: With `--skill`, create a separate skill package even when run inside a plugin or marketplace.

- Refuses to overwrite files. See [authoring](authoring.md).

## ks check

Validate the skill, plugin or marketplace in the current folder.

```console
$ ks check [options]
```

`--remote`
: Also check that each listed Git repository advertises the marketplace's tags and commit pins. Each probe has a 30-second limit.

`--against <ref>`
: Also compare `ks.lock` with the lock at a Git ref. Run from the folder holding `ks.lock`.

- The status line counts warnings only.
- A project check warns about machine-specific absolute marketplace paths.

> [!IMPORTANT]
> `ks check`, `ks lock` and `ks sync` reject a symlink at a bare skill or plugin's root `SKILL.md`. Installation copies the whole tree, so this includes a root file outside the declared components. Replace the symlink with a regular file.

**Code findings**

- Text shows one advisory note per package folder with executable parts its targeted agents load. It uses the trust-review layout, ordered by file, line and name within each topic.
- The default view shows one definition-site location per name in each group. Use `-v` for all distinct findings and unfollowed locations. `--quiet` suppresses these notes.
- JSON puts diagnostic notes in `warnings` with `"level": "note"`. Executable findings appear in the top-level `code` array, as `{plugin, plugin_path, kind, id, path, code, sandbox}`.
- `plugin` is the manifest name or the package folder name if omitted. `plugin_path` is relative to the checked folder, or null for that folder itself. `path` is relative to the package folder. `code` uses the [local info format](#ks-info).
- Reports shell command lines in Claude Code skills and commands as a text note. Use `-v` for counts by file. `--quiet` hides the note. When there are matches, JSON includes a top-level `markdown_shell` array of `{plugin, plugin_path, files}`. Its `files` use the [local info file entries](#ks-info).

**What check validates**

- Manifests.
- Skill frontmatter.
- Plugin metadata.
- Declared powers.

**Marketplace checks**

- Local checks cover the individual components.
- The checker also detects generated-file drift.
- Findings show marketplace-relative paths.
- The summary counts local and remote entries separately.
- Credentialed Git URLs fail the check.
- Tag-only and default-branch pins produce warnings.
- The default check works offline.
- With `--remote`, check warns about unadvertised commit pins and tags that point somewhere other than the pinned commit.
- An unadvertised pin may still exist.
- Remote checks leave contents and plugin names unverified.
- Remote probes disable Git prompts and ignore `core.sshCommand`.
- Use [SSH environment overrides](environment.md#variables) for remote probes.
- Check warns when a local catalog entry and its `plugin.json` list different dependencies.
- The comparison ignores duplicate dependencies and list order.
- The build preserves both dependency lists as written.
- Check warns about the folder-only `git` catalog source kind. Use `url` in a published catalog.
- Check and release inspect generated catalogs and manifests for local paths.
- Check warns about local marketplace dependencies and paths outside a package.
- Release refuses local marketplace dependencies and paths outside a package.

**Part checks**

- Missing declarations for runnable parts warn.
- A powers table naming a missing or universally ignored part fails validation.
- The registry rejects those tables with `unknown_executable`.
- Codex ignores a plugin’s `agents/` directory.
- For Codex, check notes agent definitions in plugins with other components.
- Check warns when Codex skips an agent-only plugin and suggests `agents = ["claude"]` in `[package]`.
- With `without`, check inspects local paths and cached trees for the working lock.
- Check warns about unmatched selectors.
- Check warns when remaining skills, commands or agents refer to removed parts.

**Lock comparisons**

| Case | Result |
| --- | --- |
| Compared ref has no historical lock | Every approval is new. |
| Approval set is unchanged | No approval warning. |
| Ref cannot be resolved | Check fails. |

Accepted Git refs:

- Branch.
- Tag.
- Commit.
- Relative ref.

- Lock comparison runs normal checks.
- It covers all executable kinds.
- Check warns once per added or changed approval.
- The warning names the part and identifies changes to code or definition, declared powers, or both.

**Check results**

| Output | Contents |
| --- | --- |
| Exit 1 | Errors. |
| Exit 0 | Success or warnings only. |
| JSON | One stdout document with `problems` and `warnings`. |
| Marketplace JSON | Includes `remote_plugins` and relative `plugin` paths on listed-plugin findings. |

See [checking your work](authoring.md#check-your-work).

## ks version

Bump or set the package version.

```console
$ ks version <major|minor|patch|version> [options]
```

`<major|minor|patch|version>`
: A version component to bump, or an exact version greater than the current one.

`--plugin <name>`
: In a marketplace, select one of its listed plugins.

`--dry-run`
: Show the change without writing files.

- A component bump resets lower components and clears prerelease and build metadata.
- The new version must increase SemVer precedence.
- Build metadata alone cannot increase precedence.
- The command updates `ks.toml` and both plugin manifests.
- Rewritten plugin manifests use LF line endings instead of CRLF.
- `--json` reports old and new versions and files in one document.

See [authoring](authoring.md#set-the-package-version).

## ks release

Tag the committed version and create the hosted release.

```console
$ ks release [options]
```

`--plugin <name>`
: In a marketplace, select one of its listed plugins.

`--notes <text>`
: Set the release notes.

`--host <github|gitlab>`
: Choose the hosting service when the remote's host name does not say.

`--no-push`
: Create only the local annotated tag.

`--dry-run`
: Check the prerequisites and print the commands that would run.

- Uses an annotated `v<version>` tag.
- **Plugin listed by a marketplace in the same repository.** Uses `<plugin>--v<version>`.
- Names the upstream remote, defaulting to `origin`.
- Checks that HEAD appears in the tracking refs from the last fetch or push.
- Pushes the tag and creates the hosted release.
- Accepts HTTPS, SSH and SCP-style remotes.

| Host | Automatic detection | Default notes |
| --- | --- | --- |
| GitHub | `github.com` | Generates notes and marks SemVer prereleases. |
| GitLab | Hostnames starting with `gitlab.` | Uses the tag as the description. |

- **Other hosts.** Pass `--host github` or `--host gitlab`.
- **Notes start with a dash.** Use `--notes=<text>`.
- `--json` emits one result.

See [authoring](authoring.md#release-the-committed-version).

## ks publish

Register a tagged package with the registry.

```console
$ ks publish [options]
```

`--tag <tag>`
: Select the existing local tag for this package version.

`--dry-run`
: Print the request and contact nothing. With `--json` the request is printed as JSON.

- Builds the request from the local tag and the package's GitHub origin.
- Requires a configured registry. Before asking for or sending a token, verifies the registry's keys against your pinned roots.

## ks yank

Yank a published version.

```console
$ ks yank <package> <version> [options]
```

`<package>`, `<version>`
: The published package and version to yank.

`--reason <text>`
: Say why the version is being yanked.

- New resolutions skip the version. Projects that already locked it can install it with a warning.
- A malware yank blocks installation.

## ks unyank

Restore a version after an ordinary yank.

```console
$ ks unyank <package> <version> [options]
```

`<package>`, `<version>`
: The published package and version to restore.

## ks marketplace build

Generate marketplace catalogs from `ks.toml`.

```console
$ ks marketplace build [options]
```

`--check`
: Compare the generated files with what the build would write, without writing. Use it in CI.

- Preserves hand-written entry fields for plugins with the same name.

See [authoring](authoring.md#build-the-marketplace-catalogs).

## ks self update

Update knacksack itself.

```console
$ ks self update [options]
```

`--check`
: Report whether an update is available, without downloading or installing.

- For a Cargo or Homebrew install, prints the package manager’s upgrade command and leaves the binary in place.

## ks cache clean

Delete cached package data and report the space freed.

```console
$ ks cache clean [options]
```

`--dry-run`
: Report what would be removed and how much space it would free. Remove nothing.

- Cleans recognized package trees, Git repositories, HTTPS marketplace manifests and registry downloads in the [cache folder](environment.md#cache).
- Keeps the cache folder, its lock files and unrecognized entries. Prints a count of entries left and names them with `-v`. Skips symlinks.
- Installed plugins keep working from the [state folder](environment.md#state) and agent folders. The clean command leaves those folders, the config folder, the manifest and lock unread and untouched.
- A no-op sync stays offline. A command that needs missing data fetches it from the source, requiring the network and taking longer.
- Resolves symlinks before checking the cache path. Refuses the filesystem root, your home or its ancestors, state, config, either agent folder, or paths that contain or sit inside those folders. If refused, unset `KNACKSACK_CACHE_DIR` or set it to a folder used only for the cache.
- Skips repositories and marketplaces held by another command and staging folders an install is writing. Waits up to ten seconds for the package store, then keeps it. A warning counts what it kept.
- A concurrent reader may fail with a Git or missing-file error as data is removed. Retry the reader to fetch the missing data, or retry the clean after the other command finishes.
- If removal fails for an entry, for example due to permissions, removes the rest and exits 1.

> [!WARNING]
> The cache can hold the only copy of a locked package if its upstream repository was deleted or rewritten, or its marketplace manifest changed. Run `ks cache clean --dry-run` first.

**Example**

```console
$ ks cache clean
Freed 48.2 MiB from the cache in 214ms
```

The size counts file bytes, excluding filesystem block overhead. With `-v`, a second line shows what was removed and from where.

**Refused cache path**

```console
$ KNACKSACK_CACHE_DIR=$HOME ks cache clean
error: refusing to clean `/home/example` as the cache folder
  cause: it is your home folder, which holds more than knacksack data
  help: set KNACKSACK_CACHE_DIR to a folder only knacksack uses, or unset it
```

`--json` reports `path`, `dry_run`, `freed_bytes`, `removed` (counts of `trees`, `repositories`, `marketplaces` and `registries`), `kept_in_use`, `left_unrecognised` and `skipped_links`.

## ks completions

Print a completion script for a shell.

```console
$ ks completions <shell> [options]
```

`<shell>`
: One of `bash`, `elvish`, `fish`, `powershell` or `zsh`.

- Prints only the script to stdout. Both binaries produce the same script, which completes both names.
- `--json`, `--quiet` and `--verbose` have no effect. Hidden commands are excluded.
- A missing or unknown shell is a usage error (exit 2).

See [installing shell completions](install.md#shell-completions).
