<!-- diataxis: how-to -->

# Author a skill, plugin, or marketplace

Run `ks new` with a name to create a package or marketplace in a new folder.

```console
$ ks new --skill example-skill
$ ks new --plugin example-plugin
$ ks new --marketplace example-marketplace
```

Omit the name in an empty folder. Use a [valid lowercase ASCII name](manifest.md#package). Scaffolding refuses overwrites.

| Skill location | Files |
| --- | --- |
| Standalone or marketplace root | `ks.toml` and `SKILL.md` in the skill folder. |
| Plugin root | Named `skills/<name>/SKILL.md` without a separate manifest. Check from the plugin root. |
| Plugin or marketplace with `--standalone` | Separate skill package. |

A plugin starts with `skills/<name>/SKILL.md`. Match its frontmatter name to the folder. Keep name and description on one line each.

## Add a plugin to a marketplace

Scaffold and check a local plugin from the marketplace root.

```console
$ cd example-marketplace
$ ks new --plugin example-tools
$ ks marketplace build
$ ks check
```

The path goes in `[[marketplace.plugin]]`. Local paths stay inside the marketplace and are relative to it. Scaffolding chooses `plugins/` or the common parent of all local entries. Create marketplaces outside existing ones. Their descriptions are optional.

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

- Use HTTPS or SSH without query or fragment. Names must match remote plugin names and be unique across local and remote entries. Manifest order controls display. Optional `description` goes in the Claude Code catalog.
- Pin with a full lowercase 40-digit hex `rev`, a Git `tag` or both. Tags can move: include `rev` for reproducibility. For the default branch use `unpinned = true` without pins. `branch` is invalid.
- Use `/` and no `..` in `subdir`. Omit it at the repo root. Both catalogs include the repository `url`. Use source `url` for roots and `git-subdir` with `path` for subdirectories. Both agents reject a `git-subdir` path of `.`. Catalog `ref` comes from `tag` and `sha` from `rev`.
- Remote plugins supply their own metadata. Version and release from their repository.

> [!WARNING]
> The URL is copied to both catalogs. Check and build reject HTTPS user info and SSH passwords. Tokens elsewhere in a URL can escape detection. Use `ssh://git@host/...` or a Git credential helper and keep credentials out of manifests and catalogs.

## Build the marketplace catalogs

Regenerate catalogs and plugin metadata from the marketplace root.

```console
$ ks marketplace build
```

| Destination | Generated files |
| --- | --- |
| Root | `.claude-plugin/marketplace.json`, `.agents/plugins/marketplace.json` |
| Each local plugin | `.claude-plugin/plugin.json`, `.codex-plugin/plugin.json` |

- Catalogs use manifest order. Existing local and remote entries match by name. Keep handwritten keys, ordering and nested values, including `author` and `dependencies`. New entries have generated keys only. Removed entries disappear. To keep handwritten fields when renaming, change both catalogs first.
- Catalog fields stay in place and new generated keys append in sorted order. Plugin manifests sort generated keys and preserve handwritten order. JSON uses two spaces and a final newline.
- Local name, version and description come from `[package]`. Removing a local description removes it from Claude Code. The Claude Code catalog writes `name`, `source`, supplied descriptions and `owner.name`. Keep existing remote descriptions when omitted and other owner fields such as `email` and `url`.
- Codex writes `name`, `source`, `category` and `policy`. Category precedence: Claude Code, existing Codex, `Productivity`. Fixture policy: `installation = AVAILABLE`, `authentication = ON_INSTALL`.
- Drop entry `version`, `sha` and `ref` when changing local/remote kind, repository or subdirectory.
- Derive `.codex-mcp.json` from `.mcp.json` with plugin-relative paths for `${CLAUDE_PLUGIN_ROOT}/` and `cwd = "."` for command servers. Generated hooks omit `modules`. See [compatibility proof](https://github.com/doyled-it/knacksack/blob/main/docs/proof/agent-assumptions.md#4-codex-plugin-parts-partial).

### Write shared hook commands

Use `"${CLAUDE_PLUGIN_ROOT:-${PLUGIN_ROOT}}/bin/my-hook.sh"` for both agents.

- Codex 0.170.0 substitutes both braced root tokens with the installed folder, including within or adjacent to quotes. Reverse fallback works. In double quotes, the shell expands unbraced root variables from the hook environment.
- `ks` requires an exact expansion match. It refuses other braced expressions, including custom or nested defaults and `${CLAUDE_PLUGIN_DATA}` (a separate data directory). See IDs and expressions with `ks doctor -v` or `--json`. Run `ks lock` after editing.
- Refresh Codex's installed plugin after changes. In the fixture, `commands/` appeared as skills and hooks ran after trust.

## Check your work

From the package or marketplace root, validate manifests, frontmatter, metadata and powers with `ks check`. Key powers tables by part ID.

| Part | Powers table |
| --- | --- |
| Hook | `[hooks."<file>:<event>:<group>:<hook>"]`. Use the hook ID reported by `ks info --local <package> -v`, including the Markdown path for a frontmatter hook. |
| MCP server | `[mcp.<server>]` |
| Language server | `[lsp.<server>]` |
| Monitor | `[monitor.<name>]` |
| Module | `[module."<path>"]`. Resolve the entry from its hooks file's directory, then use the path relative to the plugin root. For example, `./live/register.js` in `hooks/hooks.json` uses `[module."hooks/live/register.js"]`. |
| Command setting | `[setting.<key>]`, such as `[setting.statusLine]`. |

Use `fs.read`, `fs.write`, `net`, `env` and `exec` lists. Declare every command hook, stdio MCP, remote MCP header helper, LSP command, monitor and command setting. Empty lists add no grants beyond the base. See [platform enforcement](sandbox.md#what-each-platform-enforces).

- Missing declarations for runnable parts warn. Tables for missing or universally ignored parts fail and the registry rejects them as `unknown_executable`.
- Both agents are default targets. Restrict with top-level or `[package]` `agents`. Codex ignores `agents/`. Check notes mixed plugins, or warns and suggests `agents = ["claude"]` in `[package]` for agent definitions plus packaging only.

### Powers values

Registry review displays entries before installation. Limits: 32 entries per list, 128 bytes per entry, 4096 bytes per table. No quotes, backticks or invisible/control characters.

| List | Rules |
| --- | --- |
| `fs.read`, `fs.write` | Rooted paths without `..`. |
| `net` | No spaces. |
| `env` | Start with ASCII letter or underscore. Then ASCII letters, digits, underscores or parentheses (e.g. `ProgramFiles(x86)`). |
| `exec` | Program name without spaces, or rooted path. Use a single ordinary space between words, with none at either end. No tabs or look-alike spaces. |

> [!IMPORTANT]
> Declare every `CLAUDE_PLUGIN_OPTION_<KEY>` the part reads. These can hold secrets. Wrapped commands get `CLAUDE_CODE_MCP_SERVER_NAME` and `CLAUDE_CODE_MCP_SERVER_URL` when supplied by Claude Code.

`exec` roots include `/`, `~/`, `./`, `.\`, a drive with `:\` or `:/`, and `\\`. Slashes, backslashes and spaces delimit `..`. Avoid words starting with `-` or, after the first space, slash plus one ASCII letter (e.g. `/K`). Use programs without arguments: the checks catch common command lines, but `/bin/sh script.sh` passes. See [launch-time path rules](sandbox.md#generated-launcher-contract).

### Marketplace checks

- Checks local components, frontmatter, powers and generated-file drift. Findings use marketplace-relative paths. The summary counts local and remote entries separately.
- Rejects credentialed Git URLs and warns about tag-only and default-branch pins. See [remote probe options and limits](commands.md#ks-check). The default is offline. An unadvertised pin may still exist. Remote checks leave repository contents and plugin names unverified. Probes disable Git prompts and ignore `core.sshCommand`. Use [SSH environment overrides](environment.md#variables).
- Refresh stale files with `ks marketplace build`. CI can use `ks marketplace build --check` to compare without writes. Builds read `[marketplace]`.
- Match Claude Code `dependencies` in the root catalog and local `plugin.json`. Comparison ignores order and duplicates. Edit either list to resolve differences. The build keeps both as written.
- Check and release also inspect generated manifests and catalogs for local path dependencies. Check warns and release refuses local marketplace dependencies and paths outside the package. [Test unpushed files with a folder marketplace](try-local-changes.md).
- For `without`, inspect local paths and cached working-lock trees. Warnings identify unmatched selectors and references from remaining skills, commands or agents to removed parts. See [selectors](commands.md#excluding-parts).

### Review lock approvals

Check a PR from the folder containing `ks.lock`, even without authoring files. Use a branch, tag, commit or relative ref.

```console
$ ks check --against HEAD~1
```

Runs normal checks and includes added or changed approvals for all executable kinds. Use `-v` for digests. Missing historical lock means all approvals are new. An unchanged set stays quiet. Unresolved refs fail.

Errors exit 1. Warnings alone exit 0. JSON puts `problems` and `warnings` on stdout in one document. Marketplace output adds `remote_plugins` and listed-plugin findings add relative `plugin` paths. Fail CI on warnings too:

```console
$ ks check --json | jq -e '.status == "ok" and (.warnings | length == 0)'
```

## Set the package version

From the skill or plugin folder, preview the bump and then apply it.

```console
$ ks version patch --dry-run
$ ks version patch
$ ks check
```

- `major`, `minor` and `patch` reset lower components and clear prerelease/build metadata. For a prerelease, pass an exact version such as `1.3.0-rc.1`. SemVer precedence must increase. Metadata alone cannot do that.
- From a marketplace root, pass `--plugin <name>`. Updates `ks.toml` and both plugin manifests, converting their CRLF to LF. `--dry-run` previews writes. `--json` reports old/new versions and files in one document. Commit before release.

## Release the committed version

Push the version commit. From the package folder, preview then release. At a marketplace root, add `--plugin <name>` to both commands.

```console
$ ks release --dry-run
$ ks release
```

- Fix check errors. Commit or stash tracked changes throughout the repo and clear untracked package files.
- Tags are annotated `v<version>`, or `<plugin>--v<version>` for plugins listed by a marketplace in the same repo.
- Names the upstream remote (default `origin`), checks HEAD in its tracking refs from the last fetch or push, pushes the tag and creates the release.
- Supports HTTPS, SSH and SCP-style remotes. Host detection uses `github.com` or hostnames starting `gitlab.`. For other hosts set `--host github` or `--host gitlab`.
- Use `--notes <text>`, or `--notes=<text>` for leading dashes. GitHub generates notes by default and marks SemVer prereleases. GitLab uses the tag as the default description.
- `--no-push` tags locally. `--dry-run` checks prerequisites and prints planned commands. `--json` emits one result.

> [!TIP]
> If hosted release creation fails after the push, fix it and rerun with the same options. It resumes when the tag points to HEAD and the release is absent. A different commit or existing release stops it. A missing hosting CLI yields the manual command.
