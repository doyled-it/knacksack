<!-- diataxis: how-to -->

# Author a skill, plugin, or marketplace

Run `ks new` with a name to create a package or marketplace in a new folder.

```sh
ks new --skill example-skill
ks new --plugin example-plugin
ks new --marketplace example-marketplace
```

Enter an empty directory and omit the name to scaffold there. Names start with a lowercase ASCII letter or digit and contain at most 64 lowercase letters, digits, dots, underscores or hyphens. Scaffolding refuses to overwrite files.

| Where you run `ks new --skill` | What it writes |
| --- | --- |
| Standalone folder or marketplace root | A skill folder with `ks.toml` and `SKILL.md`. |
| Plugin root | `skills/<name>/SKILL.md` without a separate manifest. Supply the name, then run `ks check` in the plugin. |
| Plugin or marketplace with `--standalone` | A separate skill package. |

A new plugin includes `skills/<name>/SKILL.md`. Match the frontmatter name to the skill folder. Keep the name and description to one line each.

## Add a plugin to a marketplace

From the marketplace root, run the following commands.

```sh
cd example-marketplace
ks new --plugin example-tools
ks marketplace build
ks check
```

- `ks new --plugin` adds the path to `[[marketplace.plugin]]` and scaffolds under `plugins/`, or under the common parent of all listed local plugins. Local paths are relative to the marketplace and stay inside it.
- Run `ks marketplace build` to refresh generated files. The build reads each local plugin's name, version and optional description from `[package]`. Removing its description removes it from the generated Claude Code entry.
- Marketplace descriptions are optional. Create each marketplace outside existing ones.

### List a plugin from another Git repository

Add an entry to the marketplace's `ks.toml`, then run `ks marketplace build`.

```toml
[[marketplace.plugin]]
name = "example-tools"
git = "https://example.org/team/tools.git"
subdir = "plugins/example-tools"
tag = "v1.2.3"
rev = "0123456789abcdef0123456789abcdef01234567"
description = "Tools maintained in a separate repository"
```

- Use HTTPS or SSH, with no query or fragment. Each name must be unique across local and remote entries and match the remote plugin's name. List entries in display order. An optional `description` goes in `.claude-plugin/marketplace.json`.
- Pin with `rev` (full 40-character lowercase hex commit), `tag`, or both. Add `rev` for a reproducible pin because tags can move. To follow the default branch, set `unpinned = true` and omit both. Marketplace entries reject `branch`.
- Use forward slashes and no parent components such as `..` in `subdir`. Omit it for a root plugin. Both agents accept the source shapes below and reject `git-subdir` with path `.`.

> [!WARNING]
> The build copies the URL to both catalogs. Check and build reject HTTPS user information and SSH passwords, but cannot detect tokens elsewhere in a URL. Keep credentials out of manifests and catalogs. Use `ssh://git@host/...` or a Git credential helper.

```json
{"source":"git-subdir","url":"https://example.org/team/tools.git","path":"plugins/example-tools","ref":"v1.2.3","sha":"0123456789abcdef0123456789abcdef01234567"}
```

```json
{"source":"url","url":"https://example.org/team/tools.git","ref":"v1.2.3","sha":"0123456789abcdef0123456789abcdef01234567"}
```

Both catalogs use the same shape, with `ref` from `tag` and `sha` from `rev` when set. Remote plugins supply their own metadata. Run `ks version` or `ks release` in that plugin's repository.

## Build the marketplace catalogs

From the marketplace folder, run:

```sh
ks marketplace build
```

| Where | Files written |
| --- | --- |
| Marketplace root | `.claude-plugin/marketplace.json`, `.agents/plugins/marketplace.json` |
| Each listed local plugin | `.claude-plugin/plugin.json`, `.codex-plugin/plugin.json` |

- Lists plugins in manifest order and matches existing entries by name. Preserves hand-written keys such as `author` and `dependencies`, their order and nested values. New entries have generated keys only. Removed entries disappear. Rename a plugin in both catalogs before rebuilding to carry over its keys.
- Drops entry `version`, `sha` and `ref` when switching between local and remote or changing the remote repository or subdirectory.
- Catalog keys keep their positions. New keys are appended in sorted order. Plugin manifests sort generated fields and keep hand-written field order. JSON uses two spaces and a trailing newline.
- The Claude Code catalog updates `name`, `source` and `owner.name`, keeping other owner keys such as `email` and `url`. It writes supplied descriptions and preserves existing remote descriptions if omitted.
- The Codex catalog writes `name`, `source`, `category` and `policy`. The category comes from the Claude Code entry, then the existing Codex entry, then defaults to `Productivity`. The fixture's policy defaults are `installation = AVAILABLE` and `authentication = ON_INSTALL`.
- Derives `.codex-mcp.json` from `.mcp.json`. Replaces `${CLAUDE_PLUGIN_ROOT}/` with plugin-relative paths and sets `cwd` to `.` for command servers. Generated hook files omit `modules`. See [the compatibility proof](https://github.com/doyled-it/knacksack/blob/main/docs/proof/agent-assumptions.md#4-codex-plugin-parts-partial).

### Write shared hook commands

Use `"${CLAUDE_PLUGIN_ROOT:-${PLUGIN_ROOT}}/bin/my-hook.sh"` for shared hook
commands. In Codex 0.170.0, both `${PLUGIN_ROOT}` and `${CLAUDE_PLUGIN_ROOT}`
resolve to the installed plugin folder. Codex substitutes every literal
occurrence, including inside single and double quotes and immediately before
or after a quote. It also supports the reverse fallback,
`${PLUGIN_ROOT:-${CLAUDE_PLUGIN_ROOT}}`. In double quotes, the unbraced
`$PLUGIN_ROOT` and `$CLAUDE_PLUGIN_ROOT` forms expand through the shell using
values from the hook environment.

`ks` requires the reported command to match the verified expansion exactly.
It refuses other braced expressions, including arbitrary defaults, nested
defaults and `${CLAUDE_PLUGIN_DATA}`. The data variable points to a separate
plugin data directory. Run `ks doctor -v` or `ks doctor --json` to see the hook
IDs and expressions that were refused. Run `ks lock` after editing the commands.

When testing the result on Codex, refresh the installed plugin after source
changes so the cache picks up the new files. In the local fixture,
`commands/` entries appeared as skills and hooks ran after trust was granted.

## Check your work

Run `ks check` from the skill, plugin or marketplace root to validate its manifest, skill frontmatter, plugin metadata and declared powers. Key each powers table by the part's ID.

| Part | Powers table |
| --- | --- |
| Hook | `[hooks."<file>:<event>:<group>:<hook>"]`. Use the hook ID reported by `ks info --local <package> -v`, including the Markdown path for a frontmatter hook. |
| MCP server | `[mcp.<server>]` |
| Language server | `[lsp.<server>]` |
| Monitor | `[monitor.<name>]` |
| Module | `[module."<path>"]`. Resolve the entry from its hooks file's directory, then use the path relative to the plugin root. For example, `./live/register.js` in `hooks/hooks.json` uses `[module."hooks/live/register.js"]`. |
| Command setting | `[setting.<key>]`, such as `[setting.statusLine]`. |

Each table accepts `fs.read`, `fs.write`, `net`, `env` and `exec` lists.
Declare a table for every command hook, stdio MCP server, remote MCP header
helper, LSP command, monitor and command setting. Empty lists ask for no
permissions beyond the base profile. On macOS and Linux, `fs.read` and
`fs.write` add file grants, `env` adds names to the inherited environment,
and `exec` adds direct program grants. macOS applies `net` as a proxy host
allowlist. Linux distinguishes empty and nonempty lists for TCP, with effects
that depend on the Landlock ABI. Windows displays declarations. See
[platform restrictions](sandbox.md#what-each-platform-enforces).
`ks check` warns when a supported agent runs a part that has no powers table.
A table naming a missing part or a part that all supported agents ignore fails
the check. The registry rejects those tables with `unknown_executable`.
Use `ks check --against <ref>` from the folder that holds `ks.lock` to report
added and changed approvals for every executable kind.

The registry shows each declared power to people in plain words before install, so
entries are short and plain: at most 32 entries per list, 128 bytes per entry and 4096
bytes per table. An entry has no quotes, backticks, control or invisible characters.
An `env` entry starts with an ASCII letter or underscore. The rest may contain
ASCII letters, digits, underscores, and parentheses, as in `ProgramFiles(x86)`.
The sandbox passes `CLAUDE_CODE_MCP_SERVER_NAME` and
`CLAUDE_CODE_MCP_SERVER_URL` to wrapped commands when Claude Code supplies them.
Declare each `CLAUDE_PLUGIN_OPTION_<KEY>` variable the part reads in its `env`
list. These values can contain secrets.
A `net` entry has no spaces. A filesystem entry is a rooted path without `..`.

Use `exec` to name a program. Keep command lines and arguments out of the entry.
On macOS and Linux, a missing program or Windows-style path in this list grants
no access. The part's own program must still be available at launch.
A bare name such as `git` has no spaces. Ordinary spaces are allowed in rooted
paths such as `C:\Program Files\Git\bin\git.exe`. The path must begin with `/`,
`~/`, `./`, `.\`, a drive letter followed by `:\` or `:/`, or `\\`. Use single
spaces between words and omit leading and trailing spaces. Slashes, backslashes,
and spaces all delimit `..` components. Avoid words starting with `-` and,
after the first space, words that consist of `/` and one ASCII letter, such as
`/c` or `/K`. Tabs and look-alike spaces are rejected. These checks catch
common command lines. A string such as `/bin/sh script.sh` still passes.

Both agents are targets by default. Use `agents` at the top level or in
`[package]` to narrow the targets. Codex ignores a plugin's `agents/`
directory. If the plugin also has other loadable components, `ks check`
reports this as a note. If only agent definitions and packaging files
remain, it warns and suggests `agents = ["claude"]` in `[package]`.

**Marketplace checks**

- Checks local components, frontmatter and powers, then compares generated metadata with build output. Findings use paths relative to the marketplace root. The status line counts local and remote plugins separately.
- Validates remote entries, warns about tag-only and default branch pins, and rejects credentials in Git URLs.
- Works offline by default. With `--remote`, checks advertised tags and commits. An unadvertised pin may still exist. If both pins are set, warns when the tag points to a different commit. Neither mode verifies remote contents or the plugin's own name.
- Each probe stops after 30 seconds and disables Git terminal prompts. It uses `ssh -o BatchMode=yes` unless `GIT_SSH_COMMAND` or `GIT_SSH` is set. It does not read Git's `core.sshCommand` setting. Set `GIT_SSH_COMMAND` for custom SSH.

Run `ks marketplace build` to refresh stale files. For a build-only check
in CI, run `ks marketplace build --check` to compare without writing.

Use a [folder marketplace](try-local-changes.md) to try unpushed changes.
Folder installs include Git-ignored files inside the installed plugin
trees. Sync warns once per marketplace when it installs such files.
Use `-v` to list up to 20 paths.

`ks check` warns about local marketplace dependencies and paths that escape
a package. `ks release` refuses these dependencies. Both commands also check
the dependency declarations in generated plugin manifests and catalogs for
local path references. The marketplace build uses the authoring table
`[marketplace]`.

For a local plugin, `ks check` compares the `dependencies` list in the root
`.claude-plugin/marketplace.json` entry with the list in the plugin's
`.claude-plugin/plugin.json`. Order and repeated entries do not affect the
comparison. If the sets differ, edit either list so they match. The build
preserves both lists as written.

For dependencies with `without` entries, `ks check` inspects local path packages
and package trees already in the cache for the working lock. It warns when a
selector matches no part or a remaining skill, command, or agent file refers to
an excluded part. See the [exclusion selectors](https://github.com/doyled-it/knacksack/blob/main/docs/sync.md#exclusion-selectors).

**Review lock approvals**

Review the trust a pull request adds from the folder holding `ks.lock`. Compare with a branch, tag, commit or relative ref. This works in a project without authoring files.

```sh
ks check --against HEAD~1
```

- Runs the usual checks and warns once per added or changed approval. Use `-v` for digests. See [how the comparison reports changes](commands.md#ks-check).
- If the ref has no lock, every approval is new. An unchanged set produces no warnings. A ref that cannot be resolved is an error.

`ks check` exits 1 for errors and 0 when there are only warnings.
`ks check --json` writes one document to stdout with `problems` and
`warnings` arrays. Marketplace results also include a `remote_plugins` count. Findings from a listed plugin include a `plugin` field
with its relative path. To fail CI on warnings as well as errors, use
`ks check --json | jq -e '.status == "ok" and (.warnings | length == 0)'`.

## Set the package version

From the skill or plugin folder, preview the bump and then apply it.

```sh
ks version patch --dry-run
ks version patch
ks check
```

- A `major`, `minor` or `patch` bump resets lower components and clears prerelease and build metadata. Supply an exact version for a prerelease, such as `1.3.0-rc.1`. It must have greater SemVer precedence. A build metadata change alone does not qualify.
- From a marketplace root, add `--plugin <name>` with the listed package name.
- Updates `ks.toml` and regenerates both plugin manifests, converting CRLF line endings there to LF. `--dry-run` previews the writes. `--json` reports the old version, new version and files in one document.
- Commit the changes before releasing.

## Release the committed version

Push the version commit to a remote branch, then run these commands from
the package folder. From a marketplace root, add `--plugin <name>` to
both commands.

```sh
ks release --dry-run
ks release
```

- Fix check errors, commit or stash tracked changes throughout the repository, and clear untracked files from the package folder.
- Releases get an annotated `v<version>` tag, or `<plugin>--v<version>` if a marketplace in the repository lists that plugin.
- The command names the upstream remote (default `origin`), checks that its tracking refs from the last fetch or push contain HEAD, then pushes the tag and creates the hosted release.
- Use an HTTPS, SSH or SCP-style remote. It selects GitHub for `github.com` and GitLab for hostnames starting with `gitlab.`. For other hosts, use `--host github` or `--host gitlab`.
- Supply `--notes <text>`, or `--notes=<text>` when the notes start with a dash. By default GitHub generates notes and GitLab uses the tag as its description. GitHub marks SemVer prereleases.
- `--no-push` creates only the local tag. `--dry-run` checks prerequisites and prints the planned commands. `--json` emits one result document.

> [!TIP]
> If hosted release creation fails after pushing the tag, fix the error and retry with the same options. It resumes if the remote tag points at HEAD and no hosted release exists. A tag at another commit or an existing release stops it. If the hosting CLI is missing, the diagnostic gives the manual command.
