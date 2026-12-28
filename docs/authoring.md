<!-- diataxis: how-to -->

# Author a skill, plugin, or marketplace

Run `ks new` with a name to create a package or marketplace in a new folder.

```sh
ks new --skill example-skill
ks new --plugin example-plugin
ks new --marketplace example-marketplace
```

To scaffold inside an empty directory, enter it and omit the name. The
directory name must start with a lowercase ASCII letter or digit. It can
contain up to 64 letters, digits, dots, underscores, and hyphens, with
letters kept lowercase. Scaffolding refuses to overwrite existing files.

A standalone skill contains `ks.toml` and `SKILL.md`. From a plugin root,
run `ks new --skill example-skill` to create
`skills/example-skill/SKILL.md` with no separate manifest, then run
`ks check` in the plugin. Give the skill a name when adding it to a plugin.
Use `ks new --skill --standalone example-skill` to create a separate skill
package from inside a plugin or marketplace.
At a marketplace root, `ks new --skill example-skill` creates a standalone
skill folder beside `ks.toml`.

A new plugin includes a starter skill at `skills/<name>/SKILL.md`. Keep the
frontmatter name equal to the skill folder's name and put the name and
description on one line each.

## Add a plugin to a marketplace

From the marketplace root, run the following commands.

```sh
cd example-marketplace
ks new --plugin example-tools
ks marketplace build
ks check
```

`ks new --plugin` creates the plugin under `plugins/` and adds its path to
`[[marketplace.plugin]]` in the root `ks.toml`. If every listed local plugin has
the same parent directory, the command uses that directory. Run
`ks marketplace build` after adding plugins to refresh the generated files.
Create marketplaces outside existing marketplace directories.

The marketplace description is optional. Each local plugin path is relative
to the marketplace folder and stays inside it. The build takes a local
plugin's name, version, and optional description from its own `[package]`
table. Removing a local plugin's description from `[package]` removes it from
the generated Claude Code catalog entry.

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

Use an HTTPS or SSH URL for `git` and omit any query or fragment. The
build copies the URL into both marketplace files as written, so a URL that
carries credentials is an error in `ks check` and `ks marketplace build`:
user information on an `https` URL (a token is often the user name) or a
password on an `ssh` URL. Use `ssh://git@host/...` or a git credential
helper, and keep credentials out of ks.toml and the generated files. Only
user information is checked: a token placed elsewhere in the URL is not
detected. Give each entry a unique name, including
among local plugins. The entry's `name` must match the plugin's own name
in the remote repository. `description` is optional and appears in
`.claude-plugin/marketplace.json`. List local and remote entries in the
order you want them to appear.

Pin the entry with `rev`, `tag`, or both. Use the full 40-character
lowercase hexadecimal commit hash for `rev` and a Git tag name for
`tag`. A tag can move, so add `rev` for a reproducible pin. To follow
the default branch, set `unpinned = true` and omit both pin fields.
Marketplace entries reject `branch`.

Set `subdir` to the plugin directory within the repository. Use forward
slashes and omit parent components such as `..`. Omit `subdir` for a
plugin at the repository root. Both agents accept these source objects
and reject a `git-subdir` source with a path of `.`.

```json
{"source":"git-subdir","url":"https://example.org/team/tools.git","path":"plugins/example-tools","ref":"v1.2.3","sha":"0123456789abcdef0123456789abcdef01234567"}
```

```json
{"source":"url","url":"https://example.org/team/tools.git","ref":"v1.2.3","sha":"0123456789abcdef0123456789abcdef01234567"}
```

Both catalogs use the same source shape. The build includes `ref` when
`tag` is set and `sha` when `rev` is set. Remote repositories supply
their own plugin metadata. To bump or release a remote plugin, run
`ks version` or `ks release` from its own repository.

## Build the marketplace catalogs

Run `ks marketplace build` from the marketplace folder. It writes
`.claude-plugin/marketplace.json` and `.agents/plugins/marketplace.json`
at the root, and `.claude-plugin/plugin.json` and
`.codex-plugin/plugin.json` in each listed local plugin. The catalogs list
plugins in the order in `ks.toml`. The build matches existing entries by name,
keeps hand-written keys such as `author` and `dependencies`, and preserves
their order and nested values. New entries start with generated keys only,
and entries removed from `ks.toml` disappear. When renaming a plugin, update
its name in both catalogs before rebuilding to carry over its hand-written keys.

In `.claude-plugin/marketplace.json`, the build writes each entry's `name`
and `source`. It writes `description` when the manifest supplies one and
keeps the entry's existing description otherwise. It updates `owner.name`
and preserves other owner keys such as `email` and `url`. In either catalog,
the build drops entry-level `version`, `sha`, and `ref` when a plugin switches
between local and remote sources or changes its remote repository or subdirectory.

In marketplace catalogs, existing keys keep their positions and new
generated keys are appended in sorted order. In `plugin.json` files, the
build sorts generated fields and preserves the order of hand-written fields.
The build writes JSON with two-space indentation and a trailing newline. In
`.agents/plugins/marketplace.json`, it writes `name`, `source`, `category`,
and `policy`. The category comes from the matching entry in
`.claude-plugin/marketplace.json`, then the existing entry in
`.agents/plugins/marketplace.json`, with `Productivity` as the default. The policy
sets `installation` to `AVAILABLE` and `authentication` to `ON_INSTALL`.
These defaults come from the local compatibility fixture. The build also
derives `.codex-mcp.json` from a plugin's `.mcp.json`, using plugin-relative
paths in place of `${CLAUDE_PLUGIN_ROOT}/` and setting `cwd` to `.` for
servers with a command. The generated hooks files omit the `modules` key. See the
[compatibility proof](https://github.com/doyled-it/knacksack/blob/main/docs/proof/agent-assumptions.md#4-codex-plugin-parts-partial).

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

Run `ks check` from the root of the skill, plugin, or marketplace. It checks
`ks.toml`, skill frontmatter, plugin metadata, and executable powers declarations.
To declare powers, add a table keyed by the part's ID.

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

From the marketplace root, `ks check` checks each local plugin's components,
skill frontmatter, and powers. It validates remote entries and warns about
tag-only pins and entries that follow the default branch, and fails on
credentials in Git URLs. It compares
generated metadata with what the build would write and reports local plugin
findings with paths relative to the marketplace root. The status line counts
local and remote plugins separately.

The default check runs offline. Run `ks check --remote` to contact each
Git repository and verify that it advertises any declared tag. If Git
doesn't advertise a pinned commit, the check warns because the commit
may still exist in the repository. If both pins are set, the check warns
when the tag points to a different commit than `rev`. Both modes leave
remote plugin contents and the plugin's own name unverified.

Each remote probe has a 30-second timeout. It disables Git terminal
prompts and uses `ssh -o BatchMode=yes` when neither `GIT_SSH_COMMAND`
nor `GIT_SSH` is set. The check does not inspect Git's `core.sshCommand`
setting. Set `GIT_SSH_COMMAND` explicitly if the probe needs a custom SSH
command.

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

Run `ks check --against HEAD~1` from the folder containing `ks.lock` to review
trust changes. It runs the usual checks and compares the working lock with the
lock at the Git ref. Use a branch, tag, commit ID, or relative ref. This also
works in a project without authoring files. It prints one warning per added
or changed approval, such as `hooky 1.0.4: approval for hook session_start
(hooks/hooks.json) changed, its declared powers changed`. Changes are
reported as code or definition changes, declared powers changes, or both. Use
`-v` to see the digests. If the Git ref has no lock, every approval in the
working lock is new. An unchanged set of approvals produces no approval
warnings. An unresolved ref is an error.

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

Use `major`, `minor`, or `patch` to increment that component. Each bump
resets the lower components and clears prerelease and build metadata.
To enter a prerelease, pass an exact version such as `ks version 1.3.0-rc.1`.
The version must have greater SemVer precedence than the current one.
Changing only build metadata does not increase precedence.

From the marketplace root, add `--plugin <name>` with the listed plugin's
package name. The command updates the package's `ks.toml` and regenerates both
`plugin.json` files for a plugin. A `plugin.json` with CRLF line endings is
rewritten with LF line endings. `--dry-run` previews those writes.
Use `--json` to get one document with the old version, new version, and files.
Commit the changes before releasing.

## Release the committed version

Push the version commit to a remote branch, then run these commands from
the package folder. From a marketplace root, add `--plugin <name>` to
both commands.

```sh
ks release --dry-run
ks release
```

Fix any `ks check` errors before releasing. Commit or stash tracked changes
throughout the repository and clear untracked files from the package folder.
The release tags the current commit with an annotated `v<version>` tag. If a
marketplace in the same Git repository lists the plugin, the tag is
`<plugin>--v<version>`.

The command shows the branch's upstream remote, or `origin` when there is no
upstream. It checks that HEAD is in the selected remote's tracking refs from
the last fetch or push, then pushes the tag and creates the hosted release.
The remote URL can use HTTPS, SSH, or Git's SCP-style syntax. The command
selects GitHub for `github.com` and GitLab for hostnames beginning with
`gitlab.`. For other hosts, supply `--host github` or `--host gitlab`.

Pass `--notes <text>` to supply release notes. Use `--notes=<text>` if the notes
start with a dash. Without notes, GitHub generates
them and GitLab uses the tag as the description. GitHub marks SemVer
prereleases as prereleases. `--no-push` creates only the local tag.
`--dry-run` checks the prerequisites and prints the commands it would run.
`--json` emits a single result document.

If hosted release creation fails after the push, resolve the error and rerun
`ks release` with the same options. When the remote tag points at the current
commit and the hosted release is absent, the command resumes at release
creation. A remote tag at another commit or an existing hosted release stops
the command. If the hosting CLI is missing, the diagnostic prints the command
to create the release manually.
