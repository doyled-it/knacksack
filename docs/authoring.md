<!-- diataxis: how-to -->

# Author a skill, plugin, or marketplace

Create a package or marketplace in a new folder:

```console
$ ks new --skill example-skill
$ ks new --plugin example-plugin
$ ks new --marketplace example-marketplace
```

- **Empty current folder.** Omit the name to scaffold there.
- Use a [valid lowercase ASCII name](manifest.md#package).
- Scaffolding refuses to overwrite files.

| Skill location | Files |
| --- | --- |
| Standalone or marketplace root | `ks.toml` and `SKILL.md` in the skill folder. |
| Plugin root | Named `skills/<name>/SKILL.md` without a separate manifest. Run `ks check` from the plugin root. |
| Plugin or marketplace with `--standalone` | Separate skill package. |

- **New plugin.** Start with `skills/<name>/SKILL.md`.
- Match the frontmatter name to the folder.
- Put the name and description on one line each.

## Add a plugin to a marketplace

Create and check a local plugin from the marketplace root:

```console
$ cd example-marketplace
$ ks new --plugin example-tools
$ ks marketplace build
$ ks check
```

- Create marketplaces outside existing ones.
- The scaffold adds the path to `[[marketplace.plugin]]`.
- See [local plugin paths and defaults](manifest.md#marketplace-entry-rules).

<a id="list-a-plugin-from-another-git-repository"></a>

### Add a plugin from Git

Add a remote entry to the marketplace's `ks.toml`:

```toml
[[marketplace.plugin]]
name = "example-tools"
git = "https://example.org/team/tools.git"
subdir = "plugins/example-tools"
tag = "v1.2.3"
rev = "0123456789abcdef0123456789abcdef01234567"
description = "Tools maintained in a separate repository"
```

| Goal | Entry |
| --- | --- |
| Reproduce the same commit | Pin `rev`. Add `tag` to include the tag too. |
| Follow a tag | Set `tag`. Tags can move. |
| Follow the default branch | Set `unpinned = true` without pins. |

- Use a [valid source URL and entry](manifest.md#marketplace-entry-rules).
- Run `ks marketplace build` after adding the entry.
- Use the remote plugin's repository to set its version or release it.

> [!WARNING]
> The build copies the URL to both catalogs. Check and build reject HTTPS user info and SSH passwords.
>
> Tokens elsewhere can escape detection. Keep credentials out of manifests and catalogs.

- Use a Git credential helper or `ssh://git@host/...`.

## Build the marketplace catalogs

Regenerate catalogs and plugin metadata from the marketplace root:

```console
$ ks marketplace build
```

| Destination | Generated files |
| --- | --- |
| Marketplace root | `.claude-plugin/marketplace.json` |
| Marketplace root | `.agents/plugins/marketplace.json` |
| Each local plugin | `.claude-plugin/plugin.json` |
| Each local plugin | `.codex-plugin/plugin.json` |

- Order the catalog entries in `ks.toml`.
- Edit the local plugin's `[package]` table to set its metadata.
- To preserve handwritten fields, rename the plugin in both catalogs first. Then rename it in `[package]` and rebuild.
- **Stale files in CI.** Use [`ks marketplace build --check`](commands.md#ks-marketplace-build) to compare without writing.
- See the [generated catalog rules](manifest.md#generated-marketplace-files).

### Write shared hook commands

Use the same hook path for both agents:

```sh
"${CLAUDE_PLUGIN_ROOT:-${PLUGIN_ROOT}}/bin/my-hook.sh"
```

- Run `ks lock` after editing hook commands.
- Refresh the Codex installation after changes.
- See [accepted substitutions and diagnostics](doctor-adopt.md#check-hook-path-expansion).

## Check your work

<a id="marketplace-checks"></a>

Run the checker from the package or marketplace root:

```console
$ ks check
```

- Use [`--remote`](commands.md#ks-check) to check remote marketplace pins.
- [Test unpublished changes](try-local-changes.md) with a folder marketplace.
- **Stale catalogs.** [Rebuild them](#build-the-marketplace-catalogs), then check again.
- **Mismatched Claude Code dependencies.** Edit the catalog entry or the local plugin manifest until the sets match.
- **Local marketplace or out-of-package dependency.** Replace it before releasing.
- See the [full check results](commands.md#ks-check).

<a id="powers-values"></a>

### Declare executable powers

Key each table by the part's ID. See [table names and value limits](manifest.md#executable-powers-tables).

| To find | Run or inspect |
| --- | --- |
| Hook ID, including the Markdown path for a frontmatter hook | `ks info --local <package> -v` |
| Module ID | Resolve the entry from its hooks file, then use the path relative to the plugin root. |

Declare the module at `./live/register.js` from `hooks/hooks.json` and list the access it needs:

```toml
[module."hooks/live/register.js"]
fs.read = ["/etc/hosts"]
fs.write = ["/tmp/example-tools"]
net = ["api.example.org"]
env = ["EXAMPLE_MODE"]
exec = ["curl"]
```

- An empty list adds no grants beyond the base.
- See [platform enforcement](sandbox.md#what-each-platform-enforces).
- For an agent-only plugin, set `agents = ["claude"]` in `[package]`. Codex ignores `agents/`.

> [!WARNING]
> Declare each `CLAUDE_PLUGIN_OPTION_<KEY>` the part reads. These values can hold secrets.

<a id="review-lock-approvals"></a>

### Compare approvals in a pull request

Compare the current lock with a Git ref from the folder containing `ks.lock`:

```console
$ ks check --against HEAD~1
```

- This works even without authoring files.
- Add `-v` to see approval digests.
- See [`ks check` results](commands.md#ks-check) for the comparison rules and output fields.

Fail CI on warnings too:

```console
$ ks check --json | jq -e '.status == "ok" and (.warnings | length == 0)'
```

## Set the package version

Preview, then apply a patch bump from the skill or plugin folder:

```console
$ ks version patch --dry-run
$ ks version patch
$ ks check
```

| Goal | Option or argument |
| --- | --- |
| Bump a component | `major`, `minor` or `patch` |
| Set a prerelease | Exact version, such as `1.3.0-rc.1` |
| Select a plugin from a marketplace root | `--plugin <name>` |
| Preview writes | `--dry-run` |
| Get the old and new versions and written files in one document | `--json` |

- The [version rules](commands.md#ks-version) require an increase in SemVer precedence.
- Commit the version changes before releasing.

## Release the committed version

- Push the version commit.
- Fix check errors.
- Commit or stash tracked changes throughout the repository.
- Clear untracked files from the package folder.

Preview, then release from the package folder:

```console
$ ks release --dry-run
$ ks release
```

| Option | Effect |
| --- | --- |
| `--plugin <name>` | Add to both commands when running from a marketplace root. |
| `--host github\|gitlab` | Select a host that automatic detection cannot identify. |
| `--notes <text>` | Supply release notes. |
| `--notes=<text>` | Supply notes that start with a dash. |
| `--no-push` | Create only a local tag. |
| `--dry-run` | Check prerequisites and print planned commands. |
| `--json` | Emit one result document. |

See the [release reference](commands.md#ks-release) for tag names, remote checks and host defaults.

### Recover a release after pushing its tag

**Hosted release creation failed.** Fix the error and rerun with the same options.

| Case | Result |
| --- | --- |
| Tag points to HEAD and the release is absent | The command resumes. |
| Tag points to a different commit | The command stops. |
| Release already exists | The command stops. |
| Hosting CLI is missing | The diagnostic gives a manual command. |
