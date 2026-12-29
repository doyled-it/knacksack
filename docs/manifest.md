<!-- diataxis: reference -->

# ks.toml

Projects keep `ks.toml` beside `ks.lock`. Global scope uses the [config folder](environment.md#config). [`ks init`](commands.md#ks-init) creates an empty manifest. Unknown keys fail validation. Add and remove preserve comments, order and line endings.

## Top-level tables

| Entry | Purpose |
| --- | --- |
| `[package]` | Package metadata. |
| `[dependencies]` | Project or global installs. |
| `[marketplaces]` | Extra lookup sources (root only). |
| `[marketplace]`, `[[marketplace.plugin]]` | Marketplace publishing. |
| `agents` | Package or manifest targets. |
| `[hooks.<id>]`, `[mcp.<server>]`, `[lsp.<server>]`, `[monitor.<name>]`, `[module."<path>"]`, `[setting.<key>]` | Executable powers. |

## [package]

| Key | Type | Meaning |
| --- | --- | --- |
| `name` | string | Required. 1 to 64 characters: lowercase letters, digits, `.`, `_` and `-`, starting with a letter or digit. |
| `version` | string | Required. A [SemVer](https://semver.org/) version. |
| `description` | string | One line describing the package. |
| `license` | string | The package's license. |
| `agents` | array of strings | The agents the package supports: `claude`, `codex`. Both when omitted. |

## [dependencies]

Keys follow the package naming rule. Use a SemVer string or a table. A bare name or version-only entry uses [root-only short-name lookup](resolution.md#package-sources-and-names).

```toml
[dependencies]
superpowers = "^7"
example = { marketplace = "tools" }
roadmap = { git = "https://github.com/example-org/skills", subdir = "plugins/roadmap", version = "^1.3" }
example-skill = { path = "skills/example-skill" }
```

| Key | Type | Meaning |
| --- | --- | --- |
| `version` | string | A SemVer requirement such as `^1.2`, `>=1, <3` or `*`. |
| `git` | string | Read the package from this Git repository. |
| `subdir` | string | The folder inside the repository. |
| `marketplace` | string | Read the package from this marketplace. |
| `registry` | string | The exact registry package, as `owner/name`. Its name part must equal the dependency name. |
| `path` | string | A folder inside the project. Relative, `/` separators, no `..` parts. |
| `rev`, `branch`, `tag` | string | Pin a Git source to a commit, branch or tag. |
| `without` | array of strings | Parts of the package to leave out, using [part selectors](commands.md#excluding-parts). |
| `agents` | array of strings | Install for these agents only. |

- Choose at most one source: `git`, `marketplace`, `registry` or `path`.
- Choose at most one pin: `rev`, `branch` or `tag`. Pins need `git` or `marketplace` and allow only `version = "*"`.
- `subdir` needs `git`. With `registry`, use `version` to select a release.
- For `without`, use the [exclusion selectors](commands.md#excluding-parts),. Use the resolved plugin-relative path for modules. Frontmatter hooks require container exclusions.

## [marketplaces]

Declare extra marketplaces alongside `claude-plugins-official`. Use a Git string, an HTTPS manifest with `url`, or a working-tree folder with `path`. [`ks add --marketplace <alias>=<url>`](commands.md#ks-add) can declare Git and add packages together.

```toml
[marketplaces]
example = "https://example.org/skills.git"
tools = { url = "https://example.org/catalog/marketplace.json" }
work = { path = "../skills" }
```

- Use forward slashes and either an absolute path or a manifest-relative `./` or `../` path. Global scope requires absolute. Tilde, environment variables and UNC, device and drive-relative paths are unsupported.
- The folder needs `.claude-plugin/marketplace.json` (preferred) or `.agents/plugins/marketplace.json`.
- Local sources must stay inside the folder. No symlinks in plugin trees or on the path to manifests. See [testing a checkout](try-local-changes.md).

## Authoring tables

Use the authoring guide for [marketplace entries](authoring.md#add-a-plugin-to-a-marketplace) and [powers](authoring.md#check-your-work).

| Table | Keys |
| --- | --- |
| `[marketplace]` | `name` and `owner` (required, not blank), `description` (optional) |
| `[[marketplace.plugin]]` | A local plugin by path, or a remote one with `name`, `git`, `subdir`, `rev`, `tag`, `description` and `unpinned`. |
| Each powers table | `fs.read`, `fs.write`, `net`, `env` and `exec` are lists of short entries. |

See also the [ks.lock format](lock.md), which `ks` writes from this file.
