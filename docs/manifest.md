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
- For `without`, use the [exclusion selectors](commands.md#excluding-parts). Use the resolved plugin-relative path for modules. Frontmatter hooks require container exclusions.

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

### Marketplace entry rules

Marketplace entries describe local and remote plugins.

| Entry | Rules |
| --- | --- |
| Marketplace `description` | Optional. |
| Local plugin `path` | Relative to the marketplace. It must stay inside that folder. |
| Local scaffold location | `plugins/`, or the common parent of all listed local plugins when they share one. |
| Remote `name` | Match the remote plugin name. Names must be unique across local and remote entries. |
| Remote `git` | HTTPS or SSH, with no query or fragment. The URL is copied into both catalogs. |
| Remote `rev` | Full lowercase 40-digit hexadecimal commit. |
| Remote `tag` | Git tag, optionally paired with `rev`. |
| Remote `unpinned` | Set to `true` for the default branch. Omit both pins. |
| Remote `branch` | Unsupported. |
| Remote `subdir` | Use forward slashes without parent components such as `..`. Omit at the repository root. |
| Remote `description` | Optional. Included in the Claude Code catalog. |

- Both agents reject `git-subdir` with a path of `.`.
- Remote plugins supply their own metadata.

| Catalog pin | Manifest key |
| --- | --- |
| `ref` | `tag` |
| `sha` | `rev` |

### Generated marketplace files

The build reads `[marketplace]` and writes two-space JSON with a final newline.

Both catalogs contain this `source` field for the [pinned subdirectory example](authoring.md#list-a-plugin-from-another-git-repository):

```json
"source": {
  "path": "plugins/example-tools",
  "ref": "v1.2.3",
  "sha": "0123456789abcdef0123456789abcdef01234567",
  "source": "git-subdir",
  "url": "https://example.org/team/tools.git"
}
```

- A repository-root entry has only `"source": "url"` and `url` in its source object, plus any pins.

| Entry change | Catalog result |
| --- | --- |
| Existing local or remote entry with the same name | Retains handwritten keys, their positions and nested values, including `author` and `dependencies`. |
| New entry | Contains only generated keys. |
| Entry removed from manifest | Disappears from both catalogs. |
| Plugin switches between local and remote or changes remote repository or subdirectory | Drops entry-level `version`, `sha` and `ref`. |

- Catalogs follow manifest entry order.
- New generated catalog keys append in sorted order.
- Plugin manifests sort generated keys and keep handwritten field order.
- Each local entry takes its metadata from `[package]`:
  - Name
  - Version
  - Description

| Claude Code field | Behavior |
| --- | --- |
| `name` | Written from the entry. |
| `source` | Written from the entry. |
| `description` | Removes an omitted local description. Keeps a remote entry's existing description if the manifest omits it. |
| `owner.name` | Updated while keeping other owner fields such as `email` and `url`. |

| Codex field | Behavior |
| --- | --- |
| `name` | Written from the entry. |
| `source` | Written from the entry. |
| `category` | Uses the Claude Code category, then the existing Codex category, then `Productivity`. |
| `policy.installation` | Always written as `AVAILABLE`. |
| `policy.authentication` | Always written as `ON_INSTALL`. |

- The build overwrites handwritten `policy` values.

- The build derives `.codex-mcp.json` from `.mcp.json`.
- It replaces `${CLAUDE_PLUGIN_ROOT}/` paths with plugin-relative paths.
- It sets `cwd` to `.` for command servers.
- Generated hooks omit `modules`.
- See the [compatibility proof](https://github.com/doyled-it/knacksack/blob/main/docs/proof/agent-assumptions.md#4-codex-plugin-parts-partial).

### Executable powers tables

Declare powers for each runnable command part.

- Both agents are targets by default.
- Narrow the targets with top-level or `[package]` `agents`.

| Part | Table |
| --- | --- |
| Command hook | `[hooks."<file>:<event>:<group>:<hook>"]` |
| Stdio MCP server or remote MCP header helper | `[mcp.<server>]` |
| LSP command | `[lsp.<server>]` |
| Monitor | `[monitor.<name>]` |
| Module | `[module."<path>"]` |
| Command setting | `[setting.<key>]`, such as `[setting.statusLine]` |

- The registry shows these entries before installation.
- Each list allows up to 32 entries.
- Each entry allows up to 128 bytes.
- Each table allows up to 4096 bytes.
- Entries cannot contain quotes, backticks, or invisible or control characters.

| List | Rules |
| --- | --- |
| `fs.read` | Rooted paths without `..`. |
| `fs.write` | Rooted paths without `..`. |
| `net` | No spaces. |
| `env` | ASCII letter or underscore first. Remaining characters can be ASCII letters, digits, underscores or parentheses. Example: `ProgramFiles(x86)`. |
| `exec` | Program name without spaces, or rooted path. Use single ordinary spaces between words, none at either end. No tabs or look-alike spaces. |

`exec` path roots:

- `/`
- `~/`
- `./`
- `.\`
- Drive prefix followed by `:\` or `:/`
- `\\`

- Slashes, backslashes and spaces delimit `..` components.
- Avoid words that start with `-`.
- After the first space, avoid a slash plus one ASCII letter such as `/K`.
- Supply the program without arguments.
- The checks catch common command lines, but `/bin/sh script.sh` passes.
- See [launch-time path rules](sandbox.md#generated-launcher-contract).

Wrapped commands receive Claude Code's values when supplied:

- `CLAUDE_CODE_MCP_SERVER_NAME`
- `CLAUDE_CODE_MCP_SERVER_URL`

See also the [ks.lock format](lock.md), which `ks` writes from this file.
