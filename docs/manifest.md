<!-- diataxis: reference -->

# ks.toml

`ks.toml` is the manifest. A project has one next to its `ks.lock`, and the global scope has one in the knacksack config folder. The same format describes a package you publish and the packages you want to install, and one file can do both, like `Cargo.toml`.

[`ks init`](commands.md#ks-init) creates an empty one. Unknown keys are an error. `ks` edits the file in place when you use `ks add` and `ks remove`, so comments, key order and line endings stay as you wrote them.

## Top-level tables

| Table | Used for |
| --- | --- |
| `[package]` | Describes a package you publish. |
| `[dependencies]` | The packages a project or the global scope installs. |
| `[marketplaces]` | Extra marketplaces to look names up in. Read only from the root manifest. |
| `[marketplace]` and `[[marketplace.plugin]]` | Describes a marketplace you publish. |
| `agents` | Limits the agents a package or manifest targets. |
| `[hooks.<id>]`, `[mcp.<server>]`, `[lsp.<server>]`, `[monitor.<name>]`, `[module."<path>"]`, `[setting.<key>]` | Declare the powers of executable plugin parts. |

## [package]

| Key | Type | Meaning |
| --- | --- | --- |
| `name` | string | Required. 1 to 64 characters: lowercase letters, digits, `.`, `_` and `-`, starting with a letter or digit. |
| `version` | string | Required. A [SemVer](https://semver.org/) version. |
| `description` | string | One line describing the package. |
| `license` | string | The package's license. |
| `agents` | array of strings | The agents the package supports: `claude`, `codex`. Both when omitted. |

## [dependencies]

Each key is a package name. The value is a version requirement string or a table.

```toml
[dependencies]
superpowers = "^7"
roadmap = { git = "https://github.com/example-org/skills", subdir = "plugins/roadmap", version = "^1.3" }
local-skill = { path = "skills/local-skill" }
```

A string is a version requirement for a name that `ks` looks up (a short name). A table can carry these keys.

| Key | Type | Meaning |
| --- | --- | --- |
| `version` | string | A SemVer requirement such as `^1.2`, `>=1, <3` or `*`. |
| `git` | string | Read the package from this Git repository. |
| `subdir` | string | The folder inside the repository. |
| `marketplace` | string | Read the package from this marketplace. |
| `registry` | string | The exact registry package, as `owner/name`. Its name part must equal the dependency name. |
| `path` | string | A folder inside the project. Relative, `/` separators, no `..` parts. |
| `rev`, `branch`, `tag` | string | Pin a Git source to a commit, branch or tag. |
| `without` | array of strings | Parts of the package to leave out, using the selectors listed below. |
| `agents` | array of strings | Install for these agents only. |

A source key (`git`, `marketplace`, `registry` or `path`) says where the package comes from. `ks` rejects a table that breaks these rules:

- Set only one of `git`, `marketplace` and `path`. `registry` cannot be combined with any of them.
- Set only one of `rev`, `branch` and `tag`. A pin needs `git` or `marketplace`.
- `subdir` needs `git`.
- `registry` cannot be combined with `subdir` or a pin. Use `version` to choose a release.
- A pinned Git dependency can only use `version = "*"`.
- Each `without` entry is `hooks`, `hook:<event>`, `mcp:<name>`, `lsp:<name>`, `monitor:<name>`, `module:<path>`, `setting:<key>`, `skills/<name>`, `commands/<name>`, `agents/<name>`, `commands` or `agents`. Use the resolved plugin-root-relative path for a module. `hook:<event>` masks hooks from plugin hook loaders. Use `skills/<name>` or `commands/<name>` to leave out a frontmatter hook together with its skill or command.
- A dependency name follows the package name rule: 1 to 64 characters of lowercase letters, digits, `.`, `_` and `-`, starting with a letter or digit.

A bare name or a name with only `version` is a short name, resolved only in the root manifest: `ks` checks the registry, every marketplace you declare and the built-in one. The [resolution page](resolution.md) explains the order and the pins.

## [marketplaces]

Declares marketplaces beyond the built-in `claude-plugins-official`. A string
identifies a Git repository. An inline table with `url` identifies an HTTPS
marketplace manifest. An inline table with `path` identifies a working-tree folder.
Use `ks add <package>... --marketplace <alias>=<url>` to add a Git marketplace and its dependencies in the same edit.

```toml
[marketplaces]
example = "https://example.org/skills.git"
tools = { url = "https://example.org/catalog/marketplace.json" }
work = { path = "../skills" }
```

Folder paths use forward slashes. In a project, use an absolute path or a
path relative to the manifest folder starting with `./` or `../`. A global
manifest requires an absolute path. Tilde and environment variables are
unsupported, as are UNC, device and drive-relative paths.

The folder must contain `.claude-plugin/marketplace.json` or
`.agents/plugins/marketplace.json`. The first takes precedence. A catalog's
local source must stay inside the folder. Symlinks within those plugin trees
or on the way to their manifests are refused. See
[Try your changes before you publish](try-local-changes.md).

## Authoring tables

The tables for [marketplaces you publish](authoring.md#add-a-plugin-to-a-marketplace) and for [declaring powers](authoring.md#check-your-work) are described in the authoring guide, where the commands that use them are.

| Table | Keys |
| --- | --- |
| `[marketplace]` | `name` and `owner` (required, not blank), `description` (optional) |
| `[[marketplace.plugin]]` | A local plugin by path, or a remote one with `name`, `git`, `subdir`, `rev`, `tag`, `description` and `unpinned`. |
| Each powers table | `fs.read`, `fs.write`, `net`, `env` and `exec` are lists of short entries. |

See also the [ks.lock format](lock.md), which `ks` writes from this file.
