<!-- diataxis: reference -->

# ks.toml

Projects keep `ks.toml` beside `ks.lock`.

- Global scope uses the [config folder](environment.md#config).
- [`ks init`](commands.md#ks-init) creates an empty manifest.
- Unknown keys fail validation.
- Add and remove preserve comments, order, and line endings.

## Top-level tables

| Entry | Purpose |
| --- | --- |
| `[package]` | Package metadata. |
| `[dependencies]` | Project or global installs. |
| `[marketplaces]` | Extra lookup sources. Only the root manifest can declare sources for resolution. |
| `[marketplace]` | Marketplace publishing metadata. |
| `[[marketplace.plugin]]` | Plugin entries for marketplace publishing. |
| `agents` | Package or manifest targets. |
| `[hooks.<id>]` | Hook powers. |
| `[mcp.<server>]` | MCP powers. |
| `[lsp.<server>]` | LSP powers. |
| `[monitor.<name>]` | Monitor powers. |
| `[module."<path>"]` | Module powers. |
| `[setting.<key>]` | Command setting powers. |

## [package]

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `name` | string | Required | 1 to 64 lowercase ASCII letters, digits, periods, underscores, or hyphens. Starts with a letter or digit. |
| `version` | string | Required | A [SemVer](https://semver.org/) version. |
| `description` | string | Omitted | One line describing the package. |
| `license` | string | Omitted | The package's license. |
| `agents` | array of strings | Both agents | The package supports `claude`, `codex`, or both. |

## [dependencies]

Declare dependencies by name using a SemVer string or table:

```toml
[dependencies]
superpowers = "^7"

[dependencies.example]
marketplace = "tools"

[dependencies.roadmap]
git = "https://github.com/example-org/skills"
subdir = "plugins/roadmap"
version = "^1.3"

[dependencies.example-skill]
path = "skills/example-skill"
```

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `version` | string | `*` | SemVer requirement such as `^1.2`, `>=1, <3`, or `*`. |
| `git` | string | Omitted | Git repository to read. |
| `subdir` | string | Repository root | Folder within the Git repository. Requires `git`. |
| `marketplace` | string | Omitted | Marketplace to read. |
| `registry` | string | Omitted | Exact registry package as `owner/name`. The name must match the dependency key. Use `version` to select a release. |
| `path` | string | Omitted | Folder inside the project. Use a relative path with `/` and no `..` components. |
| `rev` | string | Omitted | Pin a Git source to a commit. |
| `branch` | string | Omitted | Pin a Git source to a branch. |
| `tag` | string | Omitted | Pin a Git source to a tag. |
| `without` | array of strings | Empty | Exclude parts using [part selectors](commands.md#excluding-parts). |
| `agents` | array of strings | Manifest `agents` if set, otherwise all present agents | Install for the listed agents only. |

- Dependency keys follow the [package naming rule](#package).
- **Bare name or version-only entry.** Use [root-only short-name lookup](resolution.md#package-sources-and-names).
- Choose at most one source among `git`, `marketplace`, `registry`, and `path`.
- Choose at most one pin among `rev`, `branch`, and `tag`.
- Pins require `git` or `marketplace`.
- Pins allow only `version = "*"` when a version is specified.

## [marketplaces]

Declare extra marketplaces alongside the built-in `claude-plugins-official`:

```toml
[marketplaces]
example = "https://example.org/skills.git"
tools = { url = "https://example.org/catalog/marketplace.json" }
work = { path = "../skills" }
```

| Alias value | Source | Default |
| --- | --- | --- |
| String | Git repository URL. | None |
| Inline table with `url` | HTTPS marketplace manifest. | None |
| Inline table with `path` | Working-tree folder. | None |

- Use [`ks add --marketplace <alias>=<url>`](commands.md#ks-add) to declare a Git marketplace and add packages together.
- Use forward slashes in folder paths.
- **Project manifest.** Use an absolute path or a manifest-relative `./` or `../` path.
- **Global manifest.** Use an absolute path.
- The folder path rejects tilde and environment variables.
- UNC, device, and drive-relative folder paths are unsupported.
- The folder needs `.claude-plugin/marketplace.json` (preferred) or `.agents/plugins/marketplace.json`.
- Local sources must stay inside the folder.
- Symlinks are forbidden in plugin trees and on the path to manifests.
- See [testing a checkout](try-local-changes.md).

## Authoring tables

- See the authoring guide for [marketplace entries](authoring.md#add-a-plugin-to-a-marketplace) and [powers](authoring.md#check-your-work).

| `[marketplace]` key | Default | Meaning |
| --- | --- | --- |
| `name` | Required | Nonblank marketplace name. |
| `owner` | Required | Nonblank owner name. |
| `description` | Omitted | Marketplace description. |

### Marketplace entry rules

Each `[[marketplace.plugin]]` entry describes a local or remote plugin.

| Entry | Default | Rules |
| --- | --- | --- |
| Local plugin `path` | Required for local entries | Relative to the marketplace and inside that folder. |
| Local scaffold location | `plugins/` | Use the common parent of all listed local plugins when they share one. |
| Remote `name` | Required | Match the remote plugin name. Names must be unique across local and remote entries. |
| Remote `git` | Required | HTTPS or SSH, with no query or fragment. The URL is copied into both catalogs. |
| Remote `rev` | Omitted | Full lowercase 40-digit hexadecimal commit. |
| Remote `tag` | Omitted | Git tag, optionally paired with `rev`. |
| Remote `unpinned` | `false` | Set to `true` for the default branch. Omit both pins. |
| Remote `branch` | Unsupported | Omit this key. |
| Remote `subdir` | Repository root | Use forward slashes without parent components such as `..`. |
| Remote `description` | Omitted | Included in the Claude Code catalog when supplied. |

- Both agents reject `git-subdir` with a path of `.`.
- Remote plugins supply their own metadata.

| Catalog pin | Manifest key |
| --- | --- |
| `ref` | `tag` |
| `sha` | `rev` |

### Generated marketplace files

- The build reads `[marketplace]` and writes two-space JSON with a final newline.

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
| Existing local or remote entry with the same name | Retains handwritten keys, their positions, and nested values, including `author` and `dependencies`. |
| New entry | Contains only generated keys. |
| Entry removed from manifest | Disappears from both catalogs. |
| Plugin switches between local and remote or changes remote repository or subdirectory | Drops entry-level `version`, `sha`, and `ref`. |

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

| List | Default | Rules |
| --- | --- | --- |
| `fs.read` | Empty | Rooted paths without `..`. |
| `fs.write` | Empty | Rooted paths without `..`. |
| `net` | Empty | No spaces. |
| `env` | Empty | ASCII letter or underscore first. Remaining characters can be ASCII letters, digits, underscores, or parentheses. Example `ProgramFiles(x86)`. |
| `exec` | Empty | Program name without spaces, or rooted path. Use single ordinary spaces between words, none at either end. No tabs or look-alike spaces. |

`exec` path roots:

- `/`
- `~/`
- `./`
- `.\`
- Drive prefix followed by `:\` or `:/`
- `\\`

- Slashes, backslashes, and spaces delimit `..` components.
- Avoid words that start with `-`.
- After the first space, avoid a slash plus one ASCII letter such as `/K`.
- Supply the program without arguments.
- The checks catch common command lines. `/bin/sh script.sh` passes validation.
- See [launch-time path rules](sandbox.md#generated-launcher-contract).

Wrapped commands receive Claude Code's values when supplied:

- `CLAUDE_CODE_MCP_SERVER_NAME`
- `CLAUDE_CODE_MCP_SERVER_URL`

- See the [ks.lock format](lock.md) for the lock that `ks` writes from this manifest.
