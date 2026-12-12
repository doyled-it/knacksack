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
`[[marketplace.plugin]]` in the root `ks.toml`. If every listed plugin has
the same parent directory, the command uses that directory. Run
`ks marketplace build` after adding plugins to refresh the generated files.
Create marketplaces outside existing marketplace directories.

The marketplace description is optional. Each plugin path is relative to the marketplace
folder and stays inside it. The build takes each plugin's name, version,
and optional description from its own `[package]` table. Marketplace
entries support local paths. Re-exporting plugins from Git is planned
separately.

Run `ks marketplace build` from the marketplace folder. It writes
`.claude-plugin/marketplace.json` and `.agents/plugins/marketplace.json`
at the root, and `.claude-plugin/plugin.json` and
`.codex-plugin/plugin.json` in each listed plugin. The build preserves
unmanaged top-level keys and keeps their order, including within nested
objects. It replaces the entire `plugins` array and `owner` object,
discarding extra keys inside them.
The build sorts generated manifest keys and writes JSON with two-space
indentation and a trailing newline.

For Codex entries, the generated category is `Productivity` and the policy
sets `installation` to `AVAILABLE` and `authentication` to `ON_INSTALL`.
These defaults come from the local compatibility fixture. The build also
derives `.codex-mcp.json` from a plugin's `.mcp.json`, using plugin-relative
paths in place of `${CLAUDE_PLUGIN_ROOT}/` and setting `cwd` to `.` for
servers with a command. Use `${CLAUDE_PLUGIN_ROOT:-${PLUGIN_ROOT}}` in shared hook
commands. The build leaves `hooks/hooks.json` alone. See the
[compatibility proof](proof/agent-assumptions.md#4-codex-plugin-parts-partial).

When testing the result on Codex, refresh the installed plugin after source
changes so the cache picks up the new files. In the local fixture,
`commands/` entries appeared as skills and hooks ran after trust was granted.

## Check your work

Run `ks check` from the root of the skill, plugin, or marketplace. It checks
`ks.toml`, skill frontmatter, plugin metadata, and whether each declared
hook or MCP powers table has a corresponding component. Declare powers in
`[hooks.<event>]` and `[mcp.<server>]`. Undeclared powers trigger a warning.

Both agents are targets by default. Use `agents` at the top level or in
`[package]` to narrow the targets. Codex ignores a plugin's `agents/`
directory. For a Claude-only plugin, set `agents = ["claude"]` in `[package]`.

From the marketplace root, `ks check` checks every listed plugin's
components, skill frontmatter, and powers. It compares generated metadata
with what the build would write and reports plugin findings with paths
relative to the marketplace root. The status line counts the marketplace
and its listed plugins.
Run `ks marketplace build` to refresh stale files. For a build-only check
in CI, run `ks marketplace build --check` to compare without writing.

`ks check` exits 1 for errors and 0 when there are only warnings.
`ks check --json` writes one document to stdout with `problems` and
`warnings` arrays. Findings from a listed plugin include a `plugin` field
with its relative path. To fail CI on warnings as well as errors, use
`ks check --json | jq -e '.status == "ok" and (.warnings | length == 0)'`.
