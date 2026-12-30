<!-- diataxis: reference -->

# Commands

Both `ks` and `knacksack` run the same commands.

- Use `ks <command> --help` for the options in your installed version.
- See [planned commands](planned.md) and [environment variables and exit codes](environment.md).

<a id="global-options"></a>

**Global options**

`-g`, `--global`
: Use the global manifest, lock, and installation. Defaults to project scope.

`-q`, `--quiet`
: Hide status messages while keeping warnings, notes, and errors visible. Conflicts with `--verbose`.

`-v`, `--verbose`
: Show more detail than the default. Repeat for more detail.

`--json`
: Print one JSON document on stdout and omit status lines. The default is text output.

`--locked`
: Exit 4 if the command would change `ks.lock`. By default, commands can change the lock.

`--no-sandbox`
: Build without wrappers on `add`, `adopt`, `remove`, `sync`, `update`, or `doctor --fix`. See [its effects and how to restore wrapping](sandbox.md).

`--color <auto|always|never>`
: Choose when to use colour. Defaults to `auto`.

`-h`, `--help`
: Print help.

`-V`, `--version`
: Print the version.

- **JSON failure.** Stdout gets `{"status":"error","error":{...}}` and stderr gets the readable message.

**Scope and streams**

- A project has a `ks.toml` with `[dependencies]`, or a `ks.lock` beside its manifest.
- The search starts in the current folder and stops at the first Git repository root or your home folder.
- **No Git root or home folder above you.** Search only the current folder.
- The global scope uses the knacksack config folder. Override it with [`KNACKSACK_CONFIG_DIR`](environment.md).
- Data goes to stdout and messages go to stderr.

**Lock-only labels**

- In local info, `ks why`, `ks list`, and `ks check --against`, definition paths appear only when the IDs carry them.
- For example, `pyright-lsp` identifies a server without its loader path.

<a id="progress"></a>

**Progress**

- `lock`, `update`, `remove`, `add`, and `sync` show progress on terminal stderr.
- `--quiet`, `--json`, and redirecting stderr hide progress.
- The line fits the terminal and shows the phase, agent or package, count, and elapsed time when available.

For example, while applying changes to the first of two agents:

```console
Applying claude (1 of 2)  1.1s
```
- Use `-v` for subprocess details.
- The line clears before prompts and command output.
- Ctrl-C leaves the last line visible.
- **No colour or line rewriting.** Progress prints at each phase change and every five seconds.
- Progress and final durations exclude time spent waiting for a prompt.
- The final summary shows resolution and results, then additions (`+`), updates (`~`), and removals (`-`).
- Installation rows name the agents.
- Redirecting stderr keeps the summary.
- See [restart warnings and incomplete checks](https://github.com/doyled-it/knacksack/blob/main/docs/sync.md#warnings-after-a-change).

## ks init

Create an empty `ks.toml`:

```console
$ ks init [options]
```

- Writes an empty `[dependencies]` table in the current folder.
- Leaves dependency resolution, lock creation, and installation for later commands.
- Omits a `[package]` table.
- **Global scope.** Writes the global manifest and creates the config folder if needed.
- Creates the file atomically, so only one concurrent run can succeed.
- Text output reports the path and suggests `ks add <package>`.

| Case | Exit 1 |
| --- | --- |
| Existing `ks.toml` | Refuses even an empty or broken file, directory, or symlink. A package manifest gets a specific message. |
| Parent project manifest within the search boundary | Refuses a second manifest that would hide the parent. |
| `ks.lock` beside the missing manifest | Restore `ks.toml` or delete the lock to start again. |
| Home folder or global config folder without `-g` | Refuses project initialization, including inside the global config folder. |

**Init JSON output**

With `--json`, the result has these fields.

| JSON field | Meaning |
| --- | --- |
| `path` | Manifest path. |
| `scope` | `project` or `global`. |
| `created` | Whether the command created the manifest. |

To initialize a project and see the next command:

```console
$ ks init
Created ks.toml in /home/example/project
  next: run `ks add <package>` to install one
```

- See [starting with an empty manifest](manage-packages.md#start-with-an-empty-manifest).
- Use [`ks add`](#ks-add) to create a manifest while adding a package.
- Use [`ks new`](#ks-new) to scaffold a package you publish.

## ks add

Add packages and install them:

```console
$ ks add <spec>... [options]
```

`<spec>`
: A name or `name@<requirement>` with a [SemVer](https://semver.org/) requirement.

- A bare registry name records `owner/name`.
- **Ambiguous name.** Give an explicit source.

**Source and pin**

`--git <url>`
: Read from a Git repository.

`--subdir <directory>`
: Read from a folder inside the repository. Defaults to the repository root.

`--marketplace <alias>[=<url>]`
: Use a declared or built-in marketplace for every package. With `alias=url`, declare its HTTPS or SSH Git repository.

`--registry <owner/name>`
: Select an exact registry package.

`--path <directory>`
: Read from a folder inside the project. Use a relative path with `/` and no `..` components.

`--rev <commit>`
: Pin a Git source to a commit. Unset by default.

`--branch <branch>`
: Pin a Git source to a branch. Unset by default.

`--tag <tag>`
: Pin a Git source to a tag. Unset by default.

**Installation**

`--without <part>`
: Add a repeatable [exclusion selector](#excluding-parts). Omit to leave exclusions as they are.

`--agent <agent>[,<agent>]`
: Install for `claude`, `codex`, or both. Defaults to all present agents.

`--trust`
: Accept the executable parts listed for confirmation. By default, review them at a prompt.

`--skip-registry-check`
: Skip the online registry check and print one warning naming the unchecked packages. The check runs by default.

- **Marketplace alias with a URL.** Add the marketplace and all packages in one manifest edit.
- **Shared marketplace.** Agent targets and exclusions apply to every package in the command.
- Other source or pin options require one package, even with `--marketplace`.
- **Extra packages with a source or pin option.**
  The error shows the command for the first package with your options.
- **Resolution fails.** The manifest and lock stay as they were.
- **Already declared.** Keep unspecified options and append new exclusions and agent targets.
- Writes the manifest first, then the lock, then installs.
- **Missing manifest.** Create it in the current folder and report its path.
- Refuses to create a manifest in your home folder.
- Refuses a package-authoring manifest with `[package]` and no dependencies.
- **No agent available.** Reports whether it wrote the manifest or lock.
- **Agent becomes available.** Run scoped [`ks sync`](#ks-sync), with `-g` for global scope.

> [!WARNING]
> A failed install keeps the new dependency in both files. Run [`ks sync`](#ks-sync) to retry.

- See [adding packages from a marketplace](manage-packages.md#add-a-package).

<a id="excluding-parts"></a>

**Excluding parts**

| Selector | Removes |
| --- | --- |
| `hook:<event>` | Hooks in plugin hook files and manifests. Use snake_case, such as `hook:session_start`. |
| `mcp:<name>`, `lsp:<name>` | An MCP or language server. |
| `monitor:<name>`, `setting:<name>` | A monitor or command setting. |
| `module:<path>` | A module by resolved path relative to the plugin root, such as `module:hooks/live/register.js`. |
| `skills/<name>`, `commands/<name>`, `agents/<name>` | A container and its frontmatter hooks. Use these selectors for frontmatter hooks. |
| `hooks`, `commands`, `agents` | All parts of that kind. |

## ks remove

Remove direct dependencies and uninstall unused packages:

```console
$ ks remove <package>... [options]
```

`<package>`
: One or more direct dependencies.

`--agent <agent>[,<agent>]`
: Limit this run to `claude`, `codex`, or both. Defaults to all eligible agents.

`--trust`
: Accept the listed executable parts of the remaining packages. By default, review them at a prompt.

`--skip-registry-check`
: Skip the online registry check. The check runs by default.

- Reports indirect dependencies with the packages that need them.
- A package another dependency needs stays installed.
- **Last dependency removed.** Writes an empty lock and removes knacksack's installations in that scope.
- **No agent available.** Reports which files it wrote and how to sync later.
- **A retained package cannot be fetched.** `ks` saves the pruned manifest and lock and exits 1.
- Run `ks sync` when the source is reachable.

## ks sync

Make the installed set match the lock:

```console
$ ks sync [options]
```

`--agent <agent>[,<agent>]`
: Limit this run to `claude`, `codex`, or both. Defaults to all eligible agents.

`--dry-run`
: Resolve in memory and show planned steps by agent and scope, without writing changes. May use the network.

`--trust`
: Accept the listed executable parts without a prompt. By default, review them at a prompt.

`--skip-registry-check`
: Skip the online registry check and print one warning naming the unchecked packages. The check runs by default.

- Resolves a missing or stale lock first.
- The lock keeps each package's requested targets.
- Use `ks sync --locked` in CI to prevent lock changes.
- **Nothing changed.** Prints `Audited <n> packages` without starting an agent or using the network.
- An agent counts as present if any of these conditions apply:
  - Its program is on `PATH`.
  - Its config folder exists.
  - `ks` installed a package for it in this scope.
- Naming an absent agent with `--agent` is an error.
- **Parts that need confirmation.** The review shows the source, per-agent capabilities, and publisher-declared powers.
- Use `-v` to see the module line that describes what loads into Claude Code.
- The default view shows the capability that says the module runs inside the agent.
- Reviews and local queries show unknown hook types with their supplied commands and arguments.
- Local `ks why` and `ks info` use the same declaration wording.
- **Claude Code targets.** Sync and add show a [Markdown shell advisory](sandbox.md) in the trust review or as an install note.
- `--quiet` and `--json` hide the standalone note.
- See [review controls](manage-packages.md#confirm-executable-parts) for accepting, declining, and leaving out parts.

**JSON output**

`packages[].approvals`
: `kind`, `id`, `digest`, and `powers` from the lock.

`executables`
: [Sandbox status](sandbox.md#reading-json) per package, agent, and part.

`needed[].command`
: The command or URL supplied for review, or a description of what a module loads. If neither applies, it says why no command can be shown.

## ks lock

Resolve dependencies and write `ks.lock`:

```console
$ ks lock [options]
```

`--restore-cache`
: Fetch only missing remote trees at the commits and checksums in the lock. The default is dependency resolution.

`--skip-registry-check`
: Skip the online registry check and print one warning naming the unchecked packages. The check runs by default.

- Keeps a lock that satisfies the manifest.
- Replaces the file only when the result changes.
- See [dependency resolution](resolution.md).
- **With `--locked`.** A stale lock is reported and left in place.
- `--restore-cache` leaves the manifest, lock, and installations unchanged.
- It checks registry safety before fetching registry packages unless you pass `--skip-registry-check`.
- Use `--restore-cache -g` for the global lock.
- **With `--restore-cache --json`.** The result includes the `restored` count and `warnings` array.
- **The cache changes during resolution.** Wait for the other command to finish and run `ks lock` again.

## ks update

Update locked versions and install the result:

```console
$ ks update [<package>] [options]
```

`<package>`
: Update this package only. Omit it to update every package that can move.

`--dry-run`
: Show changes and required confirmations without writing files or starting agents. The default installs the result.

`--trust`
: Accept the listed executable parts without a prompt. By default, review them at a prompt.

`--agent <agent>[,<agent>]`
: Limit this run to `claude`, `codex`, or both. Defaults to all eligible agents.

`--skip-registry-check`
: Skip the online registry check. The check runs by default.

- Reports updates by version or short commit.
- Lists packages added and removed.
- Lists marketplace changes.
- Lists executable part changes.
- A part whose definition or shared code changed needs a new confirmation.
- **Resolution or fetching fails.** Keeps the existing lock.

<a id="when-approvals-carry-over"></a>

**When updates need approval**

| Change | Approval |
| --- | --- |
| Markdown body with frontmatter-only hashing | None. |
| Version bump without code changes | None. |
| One loader hook definition | That hook only. |
| Hashed frontmatter, script, or other shared package file | All executable parts. Look for “code shipped with this package changed”. |
| Declared powers | That part. The preview shows powers gained or lost. |

- See [digest inputs](executable-parts.md).

## ks outdated

Show newer versions of your direct dependencies:

```console
$ ks outdated [options]
```

- Lists each direct dependency with its locked, newest compatible, and latest versions.
- Includes registry status for each row.
- A package held back by another shows `held by <package>`.
- An unreachable source is reported on its row.
- The other checks continue and the command exits 0.
- **For a newer compatible registry release.** Notes added or changed executable records and kinds with undeclared parts.
- **With `--json`.** Returns the rows and notes.
- This command changes nothing.
- **Concurrent clean clears the Git cache.** Wait for it to finish, then rerun `ks outdated` in the same scope.

## ks tree

Show the locked dependency tree:

```console
$ ks tree [options]
```

- Starts from the direct dependencies in `ks.toml`.
- Marks repeated packages with `(*)` after the first appearance.
- Works offline.

## ks why

Show the dependency chains to a locked package:

```console
$ ks why <package> [options]
```

`<package>`
: A locked package. Use the full source to distinguish packages with the same name.

- Works offline.
- **The package tree verifies.** Shows findings below the executable parts and declared powers.
- Parts with matching findings share a block.
- Use `-v` for every finding and unfollowed location.
- **The loader cannot be read.** Text output warns.
- JSON omits `executables` for an unreadable loader or when only the lock is available.
- **With `--json`.** `executables` lists parts a targeted agent loads in the queried package.
- Each executable entry has `kind`, `id`, `path`, and `code`.
- The `code` field uses the [local info format](#ks-info).
- Reports shell command lines in the queried package's Claude Code skills and commands. Use `-v` for counts by file.
- With `--json`, matches appear in `markdown_shell` with the [local info file entries](#ks-info).
- An external folder marketplace shows the declared and absolute paths on the `marketplace folder:` line.
- JSON gives those paths as `marketplace_folder.declared` and `marketplace_folder.resolved`.
- **Missing cached remote tree.** Run [`ks lock --restore-cache`](#ks-lock) in the same scope, then repeat the query shown by `ks why`.

## ks list

List locked packages and their installation status:

```console
$ ks list [options]
```

- Shows recorded status for each present agent.

| Status | Meaning |
| --- | --- |
| `installed` | Recorded as installed. |
| `missing` | Missing installation. |
| `failed` | Installation failed. |
| `-` | Untargeted agent. |
- Works offline and starts no agents.
- Prints `No packages` if there is no lock.
- **With `-v`.** Lists indented part labels and raw hook IDs.
- **The tree is unavailable.** Lists the lock approvals.

## ks doctor

Check installations, agent state, and locked registry packages:

```console
$ ks doctor [options]
```

`--fix`
: [Repair managed installations and offer cleanup](doctor-adopt.md#repair). Read-only by default.

`--offline`
: Skip registry checks and repair from cached trees only. Online by default. See [offline doctor options](doctor-adopt.md#ks-doctor).

`--yes`
: [Confirm stale-project cleanup](doctor-adopt.md#ks-doctor). Cleanup requires confirmation by default.

- See [doctor findings and exit codes](doctor-adopt.md#doctor-results).

## ks adopt

Bring native agent plugins under knacksack management:

```console
$ ks adopt [<plugin>...] [options]
```

`<plugin>`
: Native plugin names or `name@marketplace` keys. Omit to scan the scope (see [how adoption selects plugins](doctor-adopt.md#selection-and-resolution)).

`--dry-run`
: Preview candidates, manifest entries, and blockers. The default applies after confirmation (see [adoption previews](doctor-adopt.md#preview-and-approval)).

`--yes`
: [Confirm adoption](doctor-adopt.md#ks-adopt). The default asks for confirmation.

`--trust`
: Approve executable parts that need it. The default reviews them (see [adoption approvals](doctor-adopt.md#preview-and-approval)).

`--agent claude|codex`
: Limit [native inventory](doctor-adopt.md#selection-and-resolution) to one agent. The default scans all eligible agents in scope.

`--remove-project-scope`
: [Permit shared Claude Code removal](doctor-adopt.md#verification-and-removal). The default asks first.

- Use `-g` for user-scope plugins, including all Codex native installs.
- See [previewing adoption](migrate.md) and [adopt results](doctor-adopt.md#adopt-results).

## ks search

Search the registry by package name:

```console
$ ks search <query> [options]
```

`<query>`
: The package name to search for.

- Reads a signed snapshot and fetches up to 20 matching package files.
- Filtering delisted packages after fetching can leave fewer than 20 results.
- **No [configured registry](environment.md#registry-settings).** Exits 1 with `no registry is configured`.
- Marks resolvable versions with a declared record or undeclared flag of the matching kind.

| Text marker | JSON boolean on each result |
| --- | --- |
| `[hook]` | `hooks` |
| `[mcp]` | `mcp` |
| `[lsp]` | `lsp` |
| `[monitor]` | `monitor` |
| `[module]` | `module` |
| `[setting]` | `setting` |

## ks info

Show verified registry details or inspect a locked package:

```console
$ ks info <package> [options]
```

`<package>`
: A short name or full `owner/name` for registry lookup, or a locked package with `--local`.

`--local`
: Look up the package in the lock and read its verified tree. Defaults to registry lookup.

**Registry lookup**

- Requires a configured registry, like [`ks search`](#ks-search).
- Shows seven commit characters, registered executable parts, and their publisher-declared powers.
- By default, undeclared flags show the part kind.
- **With `-v` or `--json`.** Includes the full commit, numeric IDs, raw part IDs, and digests.
- Those modes also show IDs from undeclared flags.
- Look up a delisted package by full `owner/name` to see `[delisted]`.

**Local lookup**

- Works offline without changing the package or cache.
- Prints the review to stdout without prompting.
- **Source** identifies the package and its match to `ks.lock`.
- **What it can do** lists capabilities of parts the targeted agents load.
- **What the code does** shows the publisher's declaration and code findings.
- **With `-v`.** Expands capabilities and shows every finding and unfollowed location.
- Verbose output also shows raw part IDs, commands, arguments, part digests, and powers digests.
- Lists parts ignored by all targeted agents below the review, with reasons.
- **For a bare skill.** Follows the generated skill wrapper and includes frontmatter hooks.
- Marks loose hooks that cannot be skipped on their own.
- Reports shell command lines in Claude Code skills and commands. Use `-v` for paths and counts by file.
- **Tree verification fails.** Lists recorded approvals and suggests `ks sync` to refresh the tree.
- **With no approvals.** Reports that no executable parts can be listed.

**Local JSON output**

`package.executables` contains one object per part.

| Field | Meaning |
| --- | --- |
| `kind` | Part kind. |
| `id` | Raw part ID. |
| `digest` | Part digest. |
| `powers` | Digest of the publisher's declaration. Null if no targeted agent runs the part. |
| `declared` | Publisher's declaration. Null when unavailable. |
| `sandbox` | The per-part [sandbox status](sandbox.md#reading-json) when the command definition is available. |
| `path` | Definition file path, or null when only the lock is available. |
| `agents` | Names of the targeted agents that can run the part. |
| `ignored_reason` | Reason the targeted agents do not run the part, or null. |
| `code` | Full findings for a runnable part. Null for lock-only entries. Also null if no targeted agent loads the part, including an unsupported hook when Codex is the only target. |

| Code field | Meaning |
| --- | --- |
| `hosts` | Host observations as `{name, file, line}`. |
| `programs` | Program observations as `{name, file, line}`. |
| `writes` | Write observations as `{name, file, line}`. |
| `env` | Environment observations as `{name, file, line}`. |
| `reads` | Read observations as `{name, file, line}`. |
- `code.unfollowed` contains `{reason, file, line}` entries.
- `code.download` is null or `{spec, source, exact, every_start}` for a recognized package download.
- `every_start` means the launcher requests a download on every start.
- `code.files` gives `read` paths, `skipped` pairs of `[path, reason]`, and `package_limit_reached`.
- `code.reader_version` identifies the findings format.
- JSON includes every observation regardless of `-v`.
- When shell command lines are found in Claude Code skills or commands, `package.markdown_shell` lists `{path, inline_lines, fenced_lines}` for each matching file.

## ks new

Create a skill, plugin, or marketplace folder:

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
: With `--skill`, create a separate skill package. The default uses the containing plugin or marketplace when applicable.

- Refuses to overwrite files.
- See [authoring](authoring.md).

## ks check

Validate the skill, plugin, or marketplace in the current folder:

```console
$ ks check [options]
```

`--remote`
: Also check advertised marketplace tags and commit pins. Each Git probe has a 30-second limit.

`--against <ref>`
: Also compare `ks.lock` with the lock at a Git ref. Run from the folder holding `ks.lock`.

- The status line counts warnings only.
- A project check warns about machine-specific absolute marketplace paths.
- `ks check`, `ks lock`, and `ks sync` reject a symlink at a bare skill or plugin's root `SKILL.md`.
- Installation copies the whole tree, so this includes a root file outside the declared components.
- Replace the symlink with a regular file.

**Code findings**

- Text shows one advisory note per package folder when its targeted agents load executable parts.
- It uses the trust-review layout, ordered by file, line, and name within each topic.
- The default view shows one definition-site location per name in each group.
- Use `-v` for all distinct findings and unfollowed locations.
- `--quiet` suppresses these notes.
- Reports shell command lines in Claude Code skills and commands as a text note. Use `-v` for counts by file.
- With `--json`, matches appear in a top-level `markdown_shell` array of `{plugin, plugin_path, files}`. Its `files` use the [local info file entries](#ks-info).
- JSON puts notes in `warnings` with `"level": "note"`.
- Findings appear only in the top-level `code` array.

| Finding field | Meaning |
| --- | --- |
| `plugin` | Manifest name, or package folder name if the manifest omits it. |
| `plugin_path` | Path relative to the checked folder. Null for that folder itself. |
| `kind` | Part kind. |
| `id` | Part ID. |
| `path` | Path relative to the package folder. |
| `code` | [Local info format](#ks-info). |
| `sandbox` | [Sandbox status](sandbox.md#reading-json). |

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
- **With `--remote`.** Check warns about unadvertised commit pins and tags that point somewhere other than the pinned commit.
- An unadvertised pin may still exist.
- Remote checks leave contents and plugin names unverified.
- Remote probes disable Git prompts and ignore `core.sshCommand`.
- Use [SSH environment overrides](environment.md#variables) for remote probes.
- Check warns when a local catalog entry and its `plugin.json` list different dependencies.
- The comparison ignores duplicate dependencies and list order.
- The build preserves both dependency lists as written.
- Check warns about the folder-only `git` catalog source kind.
- Use `url` in a published catalog.
- Check and release inspect generated catalogs and manifests for local paths.
- Check warns about local marketplace dependencies and paths outside a package.
- Release refuses local marketplace dependencies and paths outside a package.

**Part checks**

- Missing declarations for runnable parts warn.
- A powers table naming a missing or universally ignored part fails validation.
- The registry rejects those tables with `unknown_executable`.
- Codex ignores a plugin’s `agents/` directory.
- **For Codex.** Check notes agent definitions in plugins with other components.
- Check warns when Codex skips an agent-only plugin and suggests `agents = ["claude"]` in `[package]`.
- **With `without`.** Check inspects local paths and cached trees for the working lock.
- Check warns about unmatched selectors.
- Check warns when remaining skills, commands, or agents refer to removed parts.

**Lock comparisons**

| Case | Result |
| --- | --- |
| Compared ref has no historical lock | Every approval is new. |
| Approval set is unchanged | No approval warning. |
| Ref cannot be resolved | Check fails. |

- Accepted Git refs include branches, tags, commits, and relative refs.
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

- See [checking your work](authoring.md#check-your-work).

## ks version

Bump or set the package version:

```console
$ ks version <major|minor|patch|version> [options]
```

`<major|minor|patch|version>`
: A version component to bump, or an exact version greater than the current one.

`--plugin <name>`
: In a marketplace, select one of its listed plugins.

`--dry-run`
: Show the change without writing files. The default writes the new version.

- A component bump resets lower components and clears prerelease and build metadata.
- The new version must increase SemVer precedence.
- Build metadata alone cannot increase precedence.
- The command updates `ks.toml` and both plugin manifests.
- Rewritten plugin manifests use LF line endings instead of CRLF.
- `--json` reports old and new versions and files in one document.
- See [authoring](authoring.md#set-the-package-version).

## ks release

Tag the committed version and create the hosted release:

```console
$ ks release [options]
```

`--plugin <name>`
: In a marketplace, select one of its listed plugins.

`--notes <text>`
: Set the release notes. The default depends on the host.

`--host <github|gitlab>`
: Choose the hosting service. The default detects it from the remote host name.

`--no-push`
: Create only the local annotated tag. The default also pushes it and creates the hosted release.

`--dry-run`
: Check prerequisites and print the commands that would run. The default runs them.

- Uses an annotated `v<version>` tag.
- **Plugin listed by a marketplace in the same repository.** Uses `<plugin>--v<version>`.
- Names the upstream remote, defaulting to `origin`.
- Checks that HEAD appears in the tracking refs from the last fetch or push.
- Pushes the tag and creates the hosted release.
- Accepts HTTPS, SSH, and SCP-style remotes.

| Host | Automatic detection | Default notes |
| --- | --- | --- |
| GitHub | `github.com` | Generates notes and marks SemVer prereleases. |
| GitLab | Hostnames starting with `gitlab.` | Uses the tag as the description. |

- **Other hosts.** Pass `--host github` or `--host gitlab`.
- **Notes start with a dash.** Use `--notes=<text>`.
- `--json` emits one result.
- See [authoring](authoring.md#release-the-committed-version).

## ks publish

Register a tagged package with the registry:

```console
$ ks publish [options]
```

`--tag <tag>`
: Select an existing local tag. The default derives the tag from the package and version.

`--dry-run`
: Print the request instead of submitting it, without contacting the registry. Add `--json` for JSON.

- Builds the request from the local tag and the package's GitHub origin.
- Requires a configured registry.
- Before asking for or sending a token, verifies the registry's keys against your pinned roots.

## ks yank

Yank a published version:

```console
$ ks yank <package> <version> [options]
```

`<package>`, `<version>`
: The published package and version to yank.

`--reason <text>`
: Give an optional reason for the yank. Omitted by default.

- New resolutions skip the version.
- Projects that already locked it can install it with a warning.
- A malware yank blocks installation.

## ks unyank

Restore a version after an ordinary yank:

```console
$ ks unyank <package> <version> [options]
```

`<package>`, `<version>`
: The published package and version to restore.

## ks marketplace build

Generate marketplace catalogs from `ks.toml`:

```console
$ ks marketplace build [options]
```

`--check`
: Compare on-disk files with generated output without writing. The default writes the catalogs.

- Use `--check` in CI.
- See the [rules for preserving handwritten fields](manifest.md#generated-marketplace-files).
- See [authoring](authoring.md#build-the-marketplace-catalogs).

## ks self update

Update knacksack itself:

```console
$ ks self update [options]
```

`--check`
: Report whether an update is available without downloading or installing. The default attempts an update.

- **For a Cargo or Homebrew install.** Prints the package manager’s upgrade command and leaves the binary in place.

## ks cache clean

Delete cached package data and report the space freed:

```console
$ ks cache clean [options]
```

`--dry-run`
: Report what the clean would remove and how much space it would free. The default removes eligible entries.

- Cleans these recognized entries in the [cache folder](environment.md#cache):
  - Package trees.
  - Git repositories.
  - HTTPS marketplace manifests.
  - Registry downloads.
- Keeps the cache folder, its lock files, and unrecognized entries.
- Prints a count of entries left and names them with `-v`.
- Skips symlinks.
- Installed plugins keep working from the [state folder](environment.md#state) and agent folders.
- The clean command leaves those folders, the config folder, the manifest, and the lock unread and untouched.
- A no-op sync stays offline.
- A command that needs missing data fetches it from the source, requiring the network and taking longer.
- Resolves symlinks before checking the cache path.
- Refuses these cache paths:
  - The filesystem root.
  - Your home or its ancestors.
  - The state folder.
  - The config folder.
  - Either agent folder.
  - Paths that contain or sit inside the protected folders.
- **Refused cache path.** Unset `KNACKSACK_CACHE_DIR` or set it to a folder used only for the cache.
- Skips repositories and marketplaces held by another command and staging folders an install is writing.
- Waits up to ten seconds for the package store, then keeps it.
- A warning counts what it kept.
- A concurrent reader may fail with a Git or missing-file error as data is removed.
- Retry the reader to fetch the missing data, or retry the clean after the other command finishes.
- **Removal fails for an entry.** Removes the rest and exits 1.
- Insufficient permissions can cause a removal failure.

> [!WARNING]
> A changed marketplace manifest or a deleted or rewritten upstream repository can leave the cache as your only copy.
> Run `ks cache clean --dry-run` first.

To report the space freed by a clean:

```console
$ ks cache clean
Freed 48.2 MiB from the cache in 214ms
```

- The size counts file bytes, excluding filesystem block overhead.
- With `-v`, a second line shows what was removed and from where.

To see the refusal when your home is the cache path:

```console
$ KNACKSACK_CACHE_DIR=$HOME ks cache clean
error: refusing to clean `/home/example` as the cache folder
  cause: it is your home folder, which holds more than knacksack data
  help: set KNACKSACK_CACHE_DIR to a folder only knacksack uses, or unset it
```

**JSON output**

| Field | Meaning |
| --- | --- |
| `path` | Cache path. |
| `dry_run` | Whether this was a dry run. |
| `freed_bytes` | Bytes freed, or the estimated bytes in a dry run. |
| `removed.trees` | Package tree count. |
| `removed.repositories` | Git repository count. |
| `removed.marketplaces` | Marketplace count. |
| `removed.registries` | Registry count. |
| `kept_in_use` | Count of entries kept because they were in use. |
| `left_unrecognised` | Count of unrecognized entries left in the cache. |
| `skipped_links` | Count of symlinks skipped. |

## ks completions

Print a completion script for a shell:

```console
$ ks completions <shell> [options]
```

`<shell>`
: One of `bash`, `elvish`, `fish`, `powershell`, or `zsh`.

- Prints only the script to stdout.
- Both binaries produce the same script, which completes both names.
- `--json`, `--quiet`, and `--verbose` have no effect.
- Hidden commands are excluded.
- A missing or unknown shell is a usage error (exit 2).
- See [installing shell completions](install.md#shell-completions).
