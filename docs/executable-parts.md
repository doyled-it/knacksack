# Executable part digests

<!-- diataxis: reference -->

Each part digest covers its definition, extra loader fields, and the package's shared code.

- **Definition edit.** The digest changes for that part.
- **Shared code edit.** The digest changes for every part in the package.
- Before installation, `ks` identifies executable parts and asks for [confirmation](manage-packages.md#confirm-executable-parts).
- See [recorded approval prompts](https://github.com/doyled-it/knacksack/blob/main/docs/proof/powers.md) for examples of both kinds of edit.

## Loaders and part IDs

| Loader | Parts it defines |
| --- | --- |
| `hooks/hooks.json` and files named by `hooks` | Hook groups under `hooks` and module paths under `modules` |
| Component Markdown frontmatter in `.md` and `.mdx` files | Hook groups under a top-level `hooks` key |
| `.mcp.json`, `.codex-mcp.json`, and files named by `mcpServers` | Servers under `mcpServers`, or a bare map of servers |
| `.lsp.json` and files named by `lspServers` | Servers under `lspServers`, or a bare map of servers |
| `monitors/monitors.json` and files named by `experimental.monitors` or `monitors` | A bare monitor array or an array under `monitors` |
| `settings.json` at the plugin root | Command objects under `statusLine` and `subagentStatusLine` |
| `.claude-plugin/plugin.json` and `.codex-plugin/plugin.json` | Inline definitions or file references for `hooks`, `mcpServers`, `lspServers`, `experimental.monitors`, and `monitors` |

**Accepted loader fields**

| Location and field | Accepted form |
| --- | --- |
| Manifest `lspServers` | A relative path, a server map, or an array mixing both forms. |
| Manifest `experimental.monitors` or legacy `monitors` | A relative path or an inline array. Each monitor needs a string `name` and a string `command`. |
| Root `settings.json` command setting | An object with a string `command`. A top-level `hooks` key is a loader error. |
| Standalone hooks file | Only `hooks`, `description`, and `modules` at the top level, including in a module-only file. Event groups go inside the `hooks` object. |
| Inline hooks object | A `modules` field is a loader error. List modules in `hooks/hooks.json` or a hooks file referenced by the manifest. |
| LSP or monitor file wrapper | Only its wrapper key, `lspServers` or `monitors` respectively. |
| Inline MCP or LSP entries | A server map directly under the manifest key. Its wrapper name, `mcpServers` or `lspServers`, is reserved as a server name in that map. |

- **`$schema` in a hooks file.** `ks` rejects it. Claude Code documents it for the plugin manifest and omits it from the standalone hooks file format. [Hooks reference](https://code.claude.com/docs/en/hooks), [plugin manifest reference](https://code.claude.com/docs/en/plugins/manifest-reference).

**Module paths**

- Resolve each module relative to its hooks file's directory.
- For example, `./live/register.js` in `hooks/hooks.json` names `hooks/live/register.js`.
- A `..` segment may move up a directory within the package.
- The resolved path must name an existing file inside the package.
- `ks` refuses `$`, `~`, `%`, trailing slashes, and `..` after a named segment.
- The [runtime proof](https://github.com/doyled-it/knacksack/blob/main/docs/proof/hook-module-paths.md) observed `./` in default and referenced hooks files, and leading `../` within the package.

**Loader validation**

- Match paths with NFC normalization and Unicode simple case folding using the store's lowercase rule.
- Loader references must resolve inside the package.
- Reject an unreadable loader.
- Reject multiple entries that match one loader path.
- Reject a missing referenced loader.
- Reject conflicting handlers for the same hook ID.
- Loader files may be at most 1 MiB.
- The JSON reader strips a leading UTF-8 BOM.
- The JSON reader rejects duplicate keys at every depth.

**IDs and definitions**

| Part | ID | Definition |
| --- | --- | --- |
| Hook | `<file>:<event in snake_case>:<group index>:<hook index>`. Both indices start at zero. Use the path spelling from the tree, including the Markdown path for frontmatter hooks. | Three keys, described below. |
| Server or monitor | Its name, consisting of 1 to 128 ASCII letters, digits, dots, underscores, or hyphens. | Its configuration object. |
| Module | Resolved path relative to the plugin root, with forward slashes. | The same path as the ID. |
| Command setting | The top-level key, `statusLine` or `subagentStatusLine`, when it declares a command in root `settings.json`. | Its configuration object. |

| Hook definition key | Value |
| --- | --- |
| `event` | Original event spelling. |
| `group` | Group fields excluding its `hooks` array. |
| `hook` | Handler object. |

- A root-level file with the same relative name does not become a module part.
- Both files remain subject to the [shared-code rules](#shared-code-and-extra-loader-fields).
- **Same kind and name across loaders.** One part covers all definitions.
- **Same LSP or monitor name.** The definitions must agree.
- **Same hook ID.** The command and handler type must agree.
- Every part hashes a JSON array of `[loader path, definition]` pairs, including parts with a single definition.
- Sort the pairs by UTF-8 loader path.
- Report the first loader path as the definition path.
- A part's reach is the sorted set of definition paths, shared code paths, and loader paths with nonempty remainders.

**Markdown component scope**

- The Markdown loader matches the top-level `hooks` key without regard to ASCII case.
- It expects the same event map as the JSON hook loader.
- An empty value, `~`, or an empty string defines no hooks.
- `ks` parses component Markdown at any depth under these plugin directories:
  - `skills/`
  - `commands/`
  - `agents/`
- It parses files named by the manifest's `skills`, `commands`, or `agents` keys and all Markdown beneath directories named there.
- Use `.` to include the entire package for that component kind.
- The reader ignores empty segments and `.` segments.
- For example, `./`, `./.`, `.//`, and `././` all mean the same thing.
- The reader refuses parent segments (`..`).
- **Bare skill.** A bare skill is a package with a root `SKILL.md` and no plugin manifest.
- The reader matches the root filename using the loader path folding rule.
- Installation uses the name `SKILL.md` for the root file.
- Installation copies the entire bare skill under `skills/<name>/`, so `ks` reads all its Markdown as skill content.
- Bare skill hook IDs use the source package paths.
- These rules describe the `ks` reader. The issue design records how the agents load components.
- Other Markdown follows the [shared-code rules](#shared-code-and-extra-loader-fields) without YAML parsing, so malformed documentation cannot block discovery.
- The store's path matching rules classify files by component directory.
- **Manifest `skills` or `commands` entry.** It classifies the file as that component even under `agents/`.
- The reader refuses component paths reached through symlinks.
- **Hook loaded only as a plugin agent.** Claude Code ignores it, so `ks` skips the approval prompt.
- **Loose hook.** A hook such as one in `skills/check/reference.md` has no individual skip selector.
- **Bare skill root hook.** A root `SKILL.md` hook has no individual skip selector. Excluding its container excludes the whole skill.

**Action descriptions**

Sync review, `ks why`, and `ks info --local` show the same action descriptions.

| Action | Details shown |
| --- | --- |
| Command setting | The command setting. |
| Command hook | Explicit `shell` or `args`. |
| HTTP hook | URL. |
| Action with `cwd` or `envFile` | The field when present. |
| Server arguments | Every argument, with non-string values rendered as JSON. |
| MCP `headersHelper` or `http_headers_helper` | The command beside its endpoint. |
| MCP `env` map | Variable names can appear. |

- The descriptions never show environment variable values.

**YAML trigger and limits**

- The loader parses a Markdown frontmatter block as YAML when it contains a backslash or the substring `hooks` in any ASCII case.
- It accepts one document up to 1 MiB and 16 levels of nesting.
- Mapping keys must be scalars.
- The loader rejects YAML syntax errors, duplicate keys, anchors, aliases, tags, merge keys, and floats under `hooks`.
- It also rejects these characters inside the block:
  - Vertical tab
  - Form feed
  - Next line
  - Line separator
  - Paragraph separator
  - Byte order mark
- The loader refuses a manifest command's inline `content` if its frontmatter would trigger YAML parsing.
- **In-scope Markdown whose block triggers parsing.** Lock, check, sync preview, and installation reject invalid frontmatter.
- This includes README and reference files in bare skills or a plugin's declared skill directory.
- Fix the YAML or move the file outside component scope.
- For example, replace `description: Use when: setting up hooks` with `description: "Use when: setting up hooks"`.

### YAML reader behaviour

`ks` uses the YAML 1.2 core schema as read by `yaml-rust2`.

- Differences in scalar interpretation with Claude Code affect the digest.
- Hook discovery follows the top-level `hooks` mapping.
- `docs/checksum-reference.py` reads a YAML subset for vector consistency checks only.
- The Rust tests cover the reader's acceptance and rejection rules.

| YAML input | Result |
| --- | --- |
| `async: yes` | `yes` remains a string. |
| `timeout: 0755` | Decimal integer `755`. |
| Keys `yes` and `true` | Distinct keys. |
| Tab as the only separator after a colon in a flow mapping, before a plain word such as `command:<tab>c` | Loader error. |

### Why yaml-rust2

`yaml-rust2` 0.13.2 is pure Rust and licensed under MIT OR Apache-2.0.

- Its event API exposes anchors, tags, alias IDs, and source marks.
- Disabling default features drops `encoding_rs`.
- Its Rust minimum is 1.85, within the project's Rust 1.89 minimum.
- The lint job builds `knacksack-index` for `wasm32-unknown-unknown` on Rust 1.89.
- Its locked Cargo tree has four dependencies:

| Dependency | Version |
| --- | --- |
| `arraydeque` | 0.5.1 |
| `hashlink` | 0.12.3 |
| `hashbrown` | 0.17.2 |
| `foldhash` | 0.2.0 |

- On 2026-12-15, RustSec listed no advisories for `yaml-rust2`, `hashlink`, or `arraydeque`. [RustSec advisory database](https://rustsec.org/packages/)
- The older `yaml-rust` was ruled out as unmaintained. [RUSTSEC-2024-0320](https://rustsec.org/advisories/RUSTSEC-2024-0320.html)

## Shared code and extra loader fields

Shared code includes every entry except the regular files in this table.

| Excluded regular files | Matching |
| --- | --- |
| `ks.toml` | Package root, case-insensitive. Declared powers have their own digest. |
| Loaders | The paths that discovery reads. Extra fields are included separately. |
| `.claude-plugin/marketplace.json`, `.agents/plugins/marketplace.json` | Package-relative path, case-insensitive |
| `md mdx rst adoc png jpg jpeg gif svg webp ico pdf` | Extension, case-insensitive |
| `LICENSE`, `COPYING`, `NOTICE`, `AUTHORS`, `CHANGELOG`, `README` | Case-insensitive base name, with an optional suffix starting with a hyphen or underscore and containing only ASCII letters, digits, hyphens, and underscores. A single `md`, `mdx`, `txt`, `rst`, or `adoc` extension is allowed. |
| `.gitignore`, `.gitattributes`, `.editorconfig` | Base name, case-insensitive |

**Executable files, links, and referenced files**

| Case | What contributes to shared code |
| --- | --- |
| Executable-bit file or symlink | Always its entry kind and original bytes. |
| Relative symlink that resolves inside the package | Also the target's full contents, even if otherwise excluded. For a directory target, include every entry below it. |
| Outside or unresolved symlink target | Only the link's own bytes. |
| Otherwise excluded file named by a part definition or loader remainder | Full bytes when its relative path or base name appears as a case-insensitive substring in a string value of a part definition or loader remainder. Inert manifest fields such as `description` are outside this check. |
| File outside the package tree | No bytes. |

**Markdown frontmatter bytes**

- Include raw block bytes if it contains a backslash, `hooks`, or `mcpservers`, matching the substrings in any case.
- After an optional leading UTF-8 BOM, a first line that starts with `---` opens the block.
- The first later line whose Unicode-trimmed text starts with `---` closes the block.
- **Agent closes the block earlier.** The reader can report extra hooks for review.
- **No closing line.** The block extends to the end of the file.
- Recognized line breaks:
  - CR
  - LF
  - CRLF
  - Vertical tab
  - Form feed
  - Next line
  - Line separator
  - Paragraph separator
- **Edit inside a hashed block.** Every part digest changes, including when the edit only changes a description.
- **Body-only edit.** Part digests stay the same when only the frontmatter is hashed.

**Loader remainders**

| Loader | Extra fields |
| --- | --- |
| Hook loader | All top-level fields except `hooks` and `modules`. |
| Wrapped MCP loader | All fields outside `mcpServers`. |
| Bare loader | None. |
| Settings loader | All fields except those defining command parts. |
| Plugin manifest | All fields except `hooks`, `mcpServers`, `lspServers`, `monitors`, `name`, `version`, `description`, `author`, `homepage`, `repository`, `license`, `keywords`, `interface`, `skills`, `commands`, `agents`, and `dependencies`. |
| Plugin manifest `experimental` | Remove only `monitors`. If the object is then empty, it contributes no extra fields. |
| Inline hook wrapper | Only its inner `hooks` key is allowed. Any sibling key is a loader error. |

- Empty extra-field objects contribute no bytes.
- Recognizing these loaders changes existing hook and MCP digests for packages using them:
  - `settings.json`
  - `.lsp.json`
  - `monitors/monitors.json`
- Removing manifest `lspServers` from the remainder also changes those digests for packages using that field.
- These changes need no migration because registry index v1 and the lock format are unreleased.

## Byte layout

Hash shared code using the [exec checksum domain](checksum.md#byte-layout).

- Start the part's SHA-256 stream with `knacksack-part-v1\0`, including the NUL.
- Append each field with its unsigned, 64-bit big-endian byte length.
- The unreleased format keeps the `knacksack-part-v1` tag with the updated definition array.

| Field | Encoding |
| --- | --- |
| Kind | ASCII `hook`, `mcp`, `lsp`, `monitor`, `module`, or `setting` |
| Part ID | UTF-8 |
| Definition | Canonical JSON array of loader path and definition pairs |
| Loader path and extra fields | For each nonempty object in UTF-8 loader path order, append two fields. The first is the UTF-8 path and the second is the canonical JSON object. |
| Shared code digest | The raw 32 bytes of the exec checksum |

**Canonical JSON**

| Input | Encoding or rule |
| --- | --- |
| Object keys | Sort by UTF-8 bytes. |
| Array elements | Preserve input order. |
| Whitespace between tokens | Omit. |
| Quotes and backslashes | Use `\"` and `\\`. |
| U+0000 through U+001F | Use lowercase `\u00xx` escapes. |
| Other characters | Use their UTF-8 bytes. |
| Numbers | Write decimal signed 64-bit integers. |
| Decimals, exponent notation, and `-0` | Reject in part definitions and loader remainders. Inert manifest fields can contain noninteger numbers. |

## Known re-ask causes

- **First sync after upgrading to hooks-file-relative module paths.** It asks again for each installed module whose resolved ID changed.
- Other agents' manifests stay in the shared code set, for example:
  - `.cursor-plugin/plugin.json`
  - `gemini-extension.json`
  - `.hermes-plugin/plugin.yaml`
- A version bump in one of those manifests alone prompts for every part in the package again.

## Accepted gaps

- Loader and link paths use NFC normalization and the store's Unicode simple case folding rule.
- Some filesystems equate characters that Unicode simple case folding leaves distinct.
- The offline proof checks discovery and installation of skill frontmatter hooks.
- Running these hooks in Claude Code requires a login and remains unverified by that proof.
- Programs under `bin/` and scripts matching `workflows/*.js` can contribute shared code. They have no dedicated part IDs.
- Shell lines in skill and command Markdown bodies and `allowed-tools` frontmatter remain under the agent's tool permissions.
- Those shell lines and frontmatter have no dedicated part IDs.
- The named-file rule matches literal path and base-name substrings.
- Names formed at run time by a glob or concatenation can fall outside that check.
- An array in a manifest's `hooks` or `mcpServers` field is a loader error.
- **Wrapped `.mcp.json`.** `ks` lists only servers inside `mcpServers`.
- Whether an agent also reads sibling keys is unverified.
- Sibling keys contribute canonical bytes to the part digest, so changing them prompts for approval again.

## Test vectors

Each vector gives input entries and expected code and part digests or an expected error.

| Field | Meaning |
| --- | --- |
| `sources` | Optional map of the expected source for each Markdown hook. |
| `base` | Optional earlier vector whose entries form the starting tree. The current vector's entries replace matching paths. |
| `remove` | Paths to drop from the base. |

- The Rust integration tests and the [Python reference](https://github.com/doyled-it/knacksack/blob/main/docs/checksum-reference.py) both check these vectors.

### Base

The fixture is:

```executable-parts-vector
{
  "name": "base",
  "entries": [
    {"path": "hooks/hooks.json", "kind": "f", "text": "{\"hooks\":{\"SessionStart\":[{\"matcher\":\"all\",\"hooks\":[{\"command\":\"one\"},{\"command\":\"two\"}]}]}}"},
    {"path": ".mcp.json", "kind": "f", "text": "{\"mcpServers\":{\"one\":{\"command\":\"mcp\"},\"two\":{\"url\":\"https://example.org\"}}}"},
    {"path": ".claude-plugin/plugin.json", "kind": "f", "text": "{\"name\":\"demo\",\"version\":\"1\",\"description\":\"Sample\"}"},
    {"path": "skills/demo/SKILL.md", "kind": "f", "text": "---\nname: demo\n---\nbody\n"},
    {"path": "src/helpers.py", "kind": "f", "text": "return 1\n"},
    {"path": "README", "kind": "f", "text": "hello\n"},
    {"path": "icon.PNG", "kind": "f", "text": "image"}
  ],
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:2e06308914b93f278cf4793b43196e6dcef2fbce26bb2ba62e163bc078a567f5",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:db91cb30b227a9fcac76bea898100964eed95f72b7fcd0a68f8549bdfbc804a7"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:cb8f68d11ed8b535dbe54ce8263ec6b804adc6d597e7b29d36d72a221b9c9121"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:2134a796317c9a21ca5583a05981c1e72a14d0a828ece17c8445a2113ee6059b"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:17878e42ff81a0ccb4cf96494b59bd1334355516736e7bbdf66290c8e26a62c8"}
    }
  }
}
```

### Hook-only edit

The fixture is:

```executable-parts-vector
{
  "name": "hook-only edit",
  "base": "base",
  "entries": [
    {"path": "hooks/hooks.json", "kind": "f", "text": "{\"hooks\":{\"SessionStart\":[{\"matcher\":\"all\",\"hooks\":[{\"command\":\"changed\"},{\"command\":\"two\"}]}]}}"}
  ],
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:2e06308914b93f278cf4793b43196e6dcef2fbce26bb2ba62e163bc078a567f5",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:4ac565beb460bdffe858534ebdcbb67edd4c172d24f8e67a3cc9d1783d3e7f7b"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:cb8f68d11ed8b535dbe54ce8263ec6b804adc6d597e7b29d36d72a221b9c9121"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:2134a796317c9a21ca5583a05981c1e72a14d0a828ece17c8445a2113ee6059b"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:17878e42ff81a0ccb4cf96494b59bd1334355516736e7bbdf66290c8e26a62c8"}
    }
  }
}
```

### MCP-only edit

The fixture is:

```executable-parts-vector
{
  "name": "MCP-only edit",
  "base": "base",
  "entries": [
    {"path": ".mcp.json", "kind": "f", "text": "{\"mcpServers\":{\"one\":{\"command\":\"updated\"},\"two\":{\"url\":\"https://example.org\"}}}"}
  ],
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:2e06308914b93f278cf4793b43196e6dcef2fbce26bb2ba62e163bc078a567f5",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:db91cb30b227a9fcac76bea898100964eed95f72b7fcd0a68f8549bdfbc804a7"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:cb8f68d11ed8b535dbe54ce8263ec6b804adc6d597e7b29d36d72a221b9c9121"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:d61a2051c19b9d7dbdc3c6220260a873251879b698f057d754a2f572ff0e862c"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:17878e42ff81a0ccb4cf96494b59bd1334355516736e7bbdf66290c8e26a62c8"}
    }
  }
}
```

### Shared helper edit

The fixture is:

```executable-parts-vector
{
  "name": "shared helper edit",
  "base": "base",
  "entries": [
    {"path": "src/helpers.py", "kind": "f", "text": "return 2\n"}
  ],
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:304100a7bf7e1204dbc7fef62742fa29855fa5ec8b56b302b1485f5ad0b68301",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:114b472ce02550d1c1d6900a0312154c3db62c97e49a8fd9d29d33d31a3a0684"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:07ae3f4daf1704108d0dc74a91f7612be90cb24e9ae4adb49aa8c01824984b3c"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:488de461b1c998204c76587ea0e43a3cf99cc9aee98443ef62da590ab68ce636"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:efd7a272aca497da50fc0d249a87f37e08833c0081fe80b1bd3f8c069ee853cb"}
    }
  }
}
```

### Inline plugin parts

The fixture is:

```executable-parts-vector
{
  "name": "inline plugin parts",
  "entries": [
    {"path": ".codex-plugin/plugin.json", "kind": "f", "text": "{\"hooks\":{\"SessionStart\":[{\"hooks\":[{}]}]},\"mcpServers\":{\"inline\":{}}}"}
  ],
  "expected": {
    "shared": [],
    "code": "sha256:b18aef64fec6afd4ae19e37665b12d36f66169d813701e03bc3712cf1a4c3964",
    "parts": {
      "hook:.codex-plugin/plugin.json:session_start:0:0": {"path": ".codex-plugin/plugin.json", "digest": "sha256:26ccbe9cf2b704298acf1764fc3cad09a862923dabf16e7b2dbeaee62c0fff67"},
      "mcp:inline": {"path": ".codex-plugin/plugin.json", "digest": "sha256:fdf1ea23cdcb3ddc8242ef38de67687143a3aa4cccee7f02e8f5b868535f951f"}
    }
  }
}
```

### Bare MCP loader

The fixture is:

```executable-parts-vector
{
  "name": "bare MCP loader",
  "base": "base",
  "entries": [
    {"path": ".mcp.json", "kind": "f", "text": "{\"one\":{\"command\":\"mcp\"},\"two\":{\"url\":\"https://example.org\"}}"}
  ],
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:2e06308914b93f278cf4793b43196e6dcef2fbce26bb2ba62e163bc078a567f5",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:db91cb30b227a9fcac76bea898100964eed95f72b7fcd0a68f8549bdfbc804a7"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:cb8f68d11ed8b535dbe54ce8263ec6b804adc6d597e7b29d36d72a221b9c9121"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:2134a796317c9a21ca5583a05981c1e72a14d0a828ece17c8445a2113ee6059b"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:17878e42ff81a0ccb4cf96494b59bd1334355516736e7bbdf66290c8e26a62c8"}
    }
  }
}
```

### Version and documentation edits

The fixture is:

```executable-parts-vector
{
  "name": "version and documentation edits",
  "base": "base",
  "entries": [
    {"path": ".claude-plugin/plugin.json", "kind": "f", "text": "{\"name\":\"demo\",\"version\":\"2\",\"description\":\"Revised\"}"},
    {"path": "skills/demo/SKILL.md", "kind": "f", "text": "---\nname: demo\n---\nnew body\n"},
    {"path": "README", "kind": "f", "text": "new words\n"},
    {"path": "icon.PNG", "kind": "f", "text": "new image"}
  ],
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:2e06308914b93f278cf4793b43196e6dcef2fbce26bb2ba62e163bc078a567f5",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:db91cb30b227a9fcac76bea898100964eed95f72b7fcd0a68f8549bdfbc804a7"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:cb8f68d11ed8b535dbe54ce8263ec6b804adc6d597e7b29d36d72a221b9c9121"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:2134a796317c9a21ca5583a05981c1e72a14d0a828ece17c8445a2113ee6059b"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:17878e42ff81a0ccb4cf96494b59bd1334355516736e7bbdf66290c8e26a62c8"}
    }
  }
}
```

### Markdown frontmatter hook

The fixture is:

```executable-parts-vector
{
  "name": "Markdown frontmatter hook",
  "base": "base",
  "entries": [
    {"path": "skills/demo/SKILL.md", "kind": "f", "text": "---\nname: demo\nhooks: {}\n---\nbody\n"}
  ],
  "expected": {
    "shared": ["skills/demo/SKILL.md", "src/helpers.py"],
    "code": "sha256:327bcfcef624d76e95010eb67bb23bf76bcd51681ac8bcfd8bbda7c953bfb9ca",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:21f21f0b6548571fe488adb28a73af7cf4cbffb4659d8e884b088c3ad6c1d5ff"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:167cc70f2212f026e0babb028b16fee937f5ce5d75efcd2e90727a627ed77f81"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:3cb8e93cba675a584d5f331ae9deee825334e00012ce50cee86abce364f05cf4"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:a5b84beaa12255720ec29db42c46d7763eb2d0e3e091235cd260523a8cb1bc93"}
    }
  }
}
```

### Case-variant loader

The fixture is:

```executable-parts-vector
{
  "name": "case-variant loader",
  "base": "base",
  "remove": ["hooks/hooks.json"],
  "entries": [
    {"path": "Hooks/Hooks.JSON", "kind": "f", "text": "{\"hooks\":{\"SessionStart\":[{\"matcher\":\"all\",\"hooks\":[{\"command\":\"one\"},{\"command\":\"two\"}]}]}}"}
  ],
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:2e06308914b93f278cf4793b43196e6dcef2fbce26bb2ba62e163bc078a567f5",
    "parts": {
      "hook:Hooks/Hooks.JSON:session_start:0:0": {"path": "Hooks/Hooks.JSON", "digest": "sha256:917f28a23394376fab1ff113514a27ea67c532de949c35f86d18d58387adebb1"},
      "hook:Hooks/Hooks.JSON:session_start:0:1": {"path": "Hooks/Hooks.JSON", "digest": "sha256:c950ffbb0ad3017af911b5f12bf2172b6f122dac1f80b64f2084688de06e6a99"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:2134a796317c9a21ca5583a05981c1e72a14d0a828ece17c8445a2113ee6059b"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:17878e42ff81a0ccb4cf96494b59bd1334355516736e7bbdf66290c8e26a62c8"}
    }
  }
}
```

### Loader collision

The fixture is:

```executable-parts-vector
{
  "name": "loader collision",
  "base": "base",
  "entries": [
    {"path": "Hooks/Hooks.JSON", "kind": "f", "text": "{\"hooks\":{\"SessionStart\":[{\"matcher\":\"all\",\"hooks\":[{\"command\":\"one\"},{\"command\":\"two\"}]}]}}"}
  ],
  "expect_error": "multiple loader paths"
}
```

### Duplicate JSON key

The fixture is:

```executable-parts-vector
{
  "name": "duplicate JSON key",
  "base": "base",
  "entries": [
    {"path": ".mcp.json", "kind": "f", "text": "{\"one\":{\"command\":\"a\",\"command\":\"b\"}}"}
  ],
  "expect_error": "duplicate JSON key"
}
```

### Float

The fixture is:

```executable-parts-vector
{
  "name": "float",
  "base": "base",
  "entries": [
    {"path": ".mcp.json", "kind": "f", "text": "{\"one\":{\"value\":1.5}}"}
  ],
  "expect_error": "signed 64-bit JSON integer"
}
```

### Symlink and executable

The fixture is:

```executable-parts-vector
{
  "name": "symlink and executable",
  "base": "base",
  "entries": [
    {"path": "README", "kind": "l", "text": "src/helpers.py"},
    {"path": "icon.PNG", "kind": "x", "text": "run"}
  ],
  "expected": {
    "shared": ["README", "icon.PNG", "src/helpers.py"],
    "code": "sha256:8d8bba83de4080906a09a3b251800612615fcc5f0fd5e827946db461f6684241",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:c59474338ed05fb507d3eb90abcb6fce9ca68dc6271422e23770de3bd946c20f"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:7fb8eec21d68b03c23f0c9996b673b00f798e7bcd3f5d2804c1a97c4ce5ea7d9"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:68056c6e94e6214377e5b0d4470ab5e2e20d8ed941e8cf576177cffe7dcdadef"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:9459ddd087bf2ff72dc4c3e48e263ee71350274dfd7537e7b3b58d27e3906d52"}
    }
  }
}
```

### UTF-8 order

The fixture is:

```executable-parts-vector
{
  "name": "UTF-8 order",
  "entries": [
    {"path": ".mcp.json", "kind": "f", "text": "{\"one\":{\"𐀀\":\"\\n\\t\",\"～\":\"\\u0000\",\"z\":-42}}"}
  ],
  "expected": {
    "shared": [],
    "code": "sha256:b18aef64fec6afd4ae19e37665b12d36f66169d813701e03bc3712cf1a4c3964",
    "parts": {
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:980492436af3b22f984b02250d4d7f15088d291b9dbe57481fef6f4881745e5b"}
    }
  }
}
```

### Manifest and loader remainders

The fixture is:

```executable-parts-vector
{
  "name": "manifest and loader remainders",
  "entries": [
    {"path": ".claude-plugin/plugin.json", "kind": "f", "text": "{\"name\":\"demo\",\"hooks\":\"./config/setup.json\",\"lspServers\":{\"ls\":{}}}"},
    {"path": "config/setup.json", "kind": "f", "text": "{\"hooks\":{\"SessionStart\":[{\"hooks\":[{}]}]},\"description\":\"metadata\"}"},
    {"path": ".mcp.json", "kind": "f", "text": "{\"mcpServers\":{\"one\":{}},\"other\":[3,2,1]}"}
  ],
  "expected": {
    "shared": [],
    "code": "sha256:b18aef64fec6afd4ae19e37665b12d36f66169d813701e03bc3712cf1a4c3964",
    "parts": {
      "hook:config/setup.json:session_start:0:0": {"path": "config/setup.json", "digest": "sha256:3f0d9a7b2f47b5d71dd2a8d0375aed641a917e6045d2738179aa776c4ba393bd"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:8eb291b204e316779b70864a06a1b8b71644a61e6562ca4563ef9a945b6d0212"},
      "lsp:ls": {"path": ".claude-plugin/plugin.json", "digest": "sha256:d7dc03989c1c01882c638b6bf058b1fefa0e8a85da342d8265c257f36fa61f0b"}
    }
  }
}
```

### BOM

The fixture is:

```executable-parts-vector
{
  "name": "BOM",
  "base": "base",
  "entries": [
    {"path": ".mcp.json", "kind": "f", "text": "\ufeff{\"mcpServers\":{\"one\":{\"command\":\"mcp\"},\"two\":{\"url\":\"https://example.org\"}}}"}
  ],
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:2e06308914b93f278cf4793b43196e6dcef2fbce26bb2ba62e163bc078a567f5",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:db91cb30b227a9fcac76bea898100964eed95f72b7fcd0a68f8549bdfbc804a7"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:cb8f68d11ed8b535dbe54ce8263ec6b804adc6d597e7b29d36d72a221b9c9121"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:2134a796317c9a21ca5583a05981c1e72a14d0a828ece17c8445a2113ee6059b"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:17878e42ff81a0ccb4cf96494b59bd1334355516736e7bbdf66290c8e26a62c8"}
    }
  }
}
```

### Missing loader

The fixture is:

```executable-parts-vector
{
  "name": "missing loader",
  "entries": [
    {"path": ".claude-plugin/plugin.json", "kind": "f", "text": "{\"hooks\":\"config/missing.json\"}"}
  ],
  "expect_error": "missing"
}
```

### Notice names and code extensions

The fixture is:

```executable-parts-vector
{
  "name": "notice names and code extensions",
  "base": "base",
  "entries": [
    {"path": "README.sh", "kind": "f", "text": "run"},
    {"path": "docs/readme.py", "kind": "f", "text": "run"},
    {"path": "NOTICE.js", "kind": "f", "text": "run"},
    {"path": "LICENSE-MIT", "kind": "f", "text": "license"},
    {"path": "docs/LICENSE.txt", "kind": "f", "text": "license"},
    {"path": "docs/README.md", "kind": "f", "text": "read"}
  ],
  "expected": {
    "shared": ["NOTICE.js", "README.sh", "docs/readme.py", "src/helpers.py"],
    "code": "sha256:7c290c840ac025969b81db1d006b53f0a5263581ebf11f4558fb25edf7faab4a",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:0f53d2a3532e166c3adab17bae0b6aa811e38ded6ec07c3bd8e9233d11812a63"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:4b1593415ee8c063456a5517bf0281c74e3dce0b42f584f1c7f479a56058519c"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:c74d55309b53246cb92c66bbe99214a3d819ef15e464434c64f303a65f9bc184"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:16369501f44b3a39fca2e4120d5e40926c74c29d5c5ad84d76ba65767f38aa65"}
    }
  }
}
```

### Requirements file

The fixture is:

```executable-parts-vector
{
  "name": "requirements file",
  "base": "base",
  "entries": [
    {"path": "requirements.txt", "kind": "f", "text": "example==1"}
  ],
  "expected": {
    "shared": ["requirements.txt", "src/helpers.py"],
    "code": "sha256:665b5efc10fa4f9d68d400d9238bf85c2990a3c035f460795cb4f691453c000c",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:7db91596815c4341d22cda689bdd7a083f7ef3bc7b16abc51739d068b4e45c2f"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:b2d04c5c7c706f0f5dca34293411084805680feddee720f02214286e2f99cf06"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:b9ba0339bddf54188fb24331660a7b1596cc6bfeed02554426a82368b8fa82ac"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:0ae012db83fb7181c3c6e5fa1662b08fcbaf23e93a34d0ef8a0059069046a73f"}
    }
  }
}
```

### Requirements file edit

The fixture is:

```executable-parts-vector
{
  "name": "requirements file edit",
  "base": "requirements file",
  "entries": [
    {"path": "requirements.txt", "kind": "f", "text": "example==2"}
  ],
  "expected": {
    "shared": ["requirements.txt", "src/helpers.py"],
    "code": "sha256:f27021bced195dd68d7a0b15ce063c73ddb28f5dcb1e098ca7f06ad8be6c360f",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:83aacde9798c4baca66d52ab314cb8dd42844aacdde7c6903fa3860c3679022f"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:b24e334e071b4d0a44aab5054d11c40c381b4ea5d2168c1cc6e3b858a6ba82fe"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:6f00e78081f401b15a66bec64274b041a6b7a1ff33969dc0df63175b4ce8fcde"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:988d264f56676dd73d40a6320900c3add9271852432ff535d1e7381e577ee4e8"}
    }
  }
}
```

### Symlink to notes

The fixture is:

```executable-parts-vector
{
  "name": "symlink to notes",
  "base": "base",
  "entries": [
    {"path": "bin/run", "kind": "l", "text": "../notes.txt"},
    {"path": "notes.txt", "kind": "f", "text": "first"}
  ],
  "expected": {
    "shared": ["bin/run", "notes.txt", "src/helpers.py"],
    "code": "sha256:c7afd10248a00ca10ed7fbb5b4ef020d652776bb93b20242b078d7aa46199690",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:c0b89ca25ab36bc8bc368dc62a681319b51d254ba645324e36df5970635b2c62"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:500bca51d72c54af39347afa7b9ec81d41e2bebff06e1e0f621a267965d711de"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:fc95aa16b4c0963ad02dfa0825c20ea78b908cb83ed18e48364de1e90df5b23e"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:0b7ee4310cd6b62dba0d9b912cb470d64b7f41aca18c93bc056c5d5483623672"}
    }
  }
}
```

### Symlink target edit

The fixture is:

```executable-parts-vector
{
  "name": "symlink target edit",
  "base": "symlink to notes",
  "entries": [
    {"path": "notes.txt", "kind": "f", "text": "second"}
  ],
  "expected": {
    "shared": ["bin/run", "notes.txt", "src/helpers.py"],
    "code": "sha256:c41b85990d4d6691054186914e48781d011ef89140abc2367f4c718fc7292ea9",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:92ed3037c3ae5c6bd5c78f3c8dd7dd2cc2e83eaf81716843380f1f20e3cc8cfb"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:ed88ef49bc7a3af4c26c337c7b9f56265b04c85d3895a7317a36fb00a4c7f8d5"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:0ba6abaecc3bdcfe341645c4d11f51e8523ed9bee1e12bce59dd739a2940d120"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:c49712d60e4c08c92d165203b16e2e1ea079b283769bcf3406f2f12d38e8fb38"}
    }
  }
}
```

### Symlink to inert files via a directory

The fixture is:

```executable-parts-vector
{
  "name": "symlink to inert files via a directory",
  "base": "base",
  "entries": [
    {"path": "bin/run", "kind": "l", "text": "../alias/docs"},
    {"path": "alias", "kind": "l", "text": "resources"},
    {"path": "resources/docs/README.md", "kind": "f", "text": "# Help\n"},
    {"path": "resources/docs/file.pdf", "kind": "f", "text": "data"}
  ],
  "expected": {
    "shared": ["alias", "bin/run", "resources/docs/README.md", "resources/docs/file.pdf", "src/helpers.py"],
    "code": "sha256:024758255e3648939c3c8adbc14042e675b6b9396202004f574f8569c4c5a336",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:d2737dc821011c71a9e873ee2172923edecb0ddcc1f1a6b38fee32196d3c4f51"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:0b09c429be180f47acd3d0cf004f6b030e9db4ddcd995bba364526d2d71ae39b"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:3acbb54af950d92cb559ca410217aebbd92171e62158b7a4c562206ee2a53f49"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:dfb81079ed1eb6fc54e6a1943edd2a7201152e83f092f7b2a817ccad3e9b3121"}
    }
  }
}
```

### Outside and dangling symlinks

The fixture is:

```executable-parts-vector
{
  "name": "outside and dangling symlinks",
  "base": "base",
  "entries": [
    {"path": "outside", "kind": "l", "text": "../README"},
    {"path": "dangling", "kind": "l", "text": "missing/../README"}
  ],
  "expected": {
    "shared": ["dangling", "outside", "src/helpers.py"],
    "code": "sha256:33c490a038a9fe319a6ac27ce3bbe08c3a858baae9794c56041f45349de8b1ce",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:dfd80988c355e000df03a16d078443ef8aa326dafa70f20fe45cf305091afe15"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:4f90595fe9dcfdac4948958f9cf341650fe63da70b7448cdeb752f392bc4c7cf"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:1332ce3d5b23c0b0518bdcc965869a9afbeb357011fca64c3ae7d54d68e9d5c2"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:36ed4469954b9c0ae0216c941afe1599e590eee4a3a4e3d52cb071a61b06e991"}
    }
  }
}
```

### Quoted frontmatter hooks

The fixture is:

```executable-parts-vector
{
  "name": "quoted frontmatter hooks",
  "base": "base",
  "entries": [
    {"path": "commands/example.md", "kind": "f", "text": "---\n\"hooks\": {}\n---\nbody"}
  ],
  "expected": {
    "shared": ["commands/example.md", "src/helpers.py"],
    "code": "sha256:6c271df8e2f2e198583ffb6d43e5eaff8f4a13513d92a1b9540c931a3c3588aa",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:f10ef781e51e0ad40c202085cfc3119c1eb9c4d16d030ce2979351760d180b9c"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:2e2d5462ba81f65531840fa90cb3386c1720e290c610bc2d3bb91fd13a69a5a8"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:1b60c9060fa53d60b279146f084a9905df89bc7831cca8b651454c6bfe157d65"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:1749ddf5ff5752cbdf0eae8cb120b9324ad2238fc0b1b498b4eea0ca313d7e7f"}
    }
  }
}
```

### Frontmatter hooks with spaces

The fixture is:

```executable-parts-vector
{
  "name": "frontmatter hooks with spaces",
  "base": "base",
  "entries": [
    {"path": "commands/example.md", "kind": "f", "text": "---\nhooks : {}\n---\nbody"}
  ],
  "expected": {
    "shared": ["commands/example.md", "src/helpers.py"],
    "code": "sha256:4708507c7a106707e11eee18ae297138db0a9beffac1044931908656d6fe89a5",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:3826f73e343ad85d07e8bf250d9c04d2d5d402eec3d5472c805a97f16e53c325"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:f668ae8619152987f4a0418638dd27178215358009ff0055039534486b3496cb"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:f33693626736db7915353c4dfccef565de1a7f222d0584b2b520ebe98e0c7f74"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:d0715c5c10c0ebd9aa750b659b43dab38f03e820ee4a340adbcde7b6611a88ac"}
    }
  }
}
```

### Indented frontmatter hooks

The fixture is:

```executable-parts-vector
{
  "name": "indented frontmatter hooks",
  "base": "base",
  "entries": [
    {"path": "commands/example.md", "kind": "f", "text": "---\nconfig:\n  HOOKS: {}\n---\nbody"}
  ],
  "expected": {
    "shared": ["commands/example.md", "src/helpers.py"],
    "code": "sha256:95fe2f3be673237dc30c2d65e072cb785723afa8ff47e24f41a52ae2aa82b2e4",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:3501a9b225774e759dc91338ce32fb15d91eff4c806a3974fb142010a0c24bd7"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:acef01c82174bec12c1af9ee99c3dd75bb779479a935b71ce21399671bf7d6f8"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:0654e960c7fdc3fe9b6a13a026cf4e26a30221342ee2399c0ce25bc3ecd86cca"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:622f3fdc1e202be79f0b48af9887355d96d71133acd02dc3fc09bc501b398576"}
    }
  }
}
```

### BOM and CRLF frontmatter hooks

The fixture is:

```executable-parts-vector
{
  "name": "BOM and CRLF frontmatter hooks",
  "base": "base",
  "entries": [
    {"path": "commands/example.mdx", "kind": "f", "text": "\ufeff--- \t\r\nHooks: {}\r\n  --- \t\r\nbody"}
  ],
  "expected": {
    "shared": ["commands/example.mdx", "src/helpers.py"],
    "code": "sha256:aa8ac087707f05c40aebb51bff76e571331ed98941ea0fe9e72d6887495c3ce6",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:4d6ede6fa21b614bee29bd43b6b01f6394bde17ae9828af26fc0124361c06da5"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:393a63fe2ad73fb9a1059f2df3efab2abc8c683fafc79ad1194ce6c0572d5caa"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:c51cb486f6fc901b50261bcec757234d0345f27ec5c35a2bcdc92196ee08d745"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:d29ef1f419d98089ef4934a231ae2bbcfba80ec934b7625a5ce946f16535d363"}
    }
  }
}
```

### Nested dependency manifest

The fixture is:

```executable-parts-vector
{
  "name": "nested dependency manifest",
  "base": "base",
  "entries": [
    {"path": "ks.toml", "kind": "f", "text": "root"},
    {"path": "vendor/KS.TOML", "kind": "f", "text": "nested"}
  ],
  "expected": {
    "shared": ["src/helpers.py", "vendor/KS.TOML"],
    "code": "sha256:9bc533b04c2c2ed47afdb017e793aea81153c5ecbfb9db5d8548c6fb27701159",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:1f2e0ed94bc5ba6267a75afb9ccfc39a47705d9a3ff5f92847b12941698fc839"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:5a3cddecdcfa7a3ab7b24af6b51e692a676c86268504d5f62a16a00135b5f695"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:47f0ae3746556c7697a6ec582a84c41421a1229fdf0a2f71917abb4f747f4a3d"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:7b1fa1f36b8c27dbea786cf02312fb335670187b533d62e8e3d497fa277a7226"}
    }
  }
}
```

### Plugin version and dependencies

The fixture is:

```executable-parts-vector
{
  "name": "plugin version and dependencies",
  "base": "base",
  "entries": [
    {"path": ".claude-plugin/plugin.json", "kind": "f", "text": "{\"name\":\"demo\",\"version\":\"2\",\"description\":\"Sample\",\"dependencies\":[\"example\"]}"}
  ],
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:2e06308914b93f278cf4793b43196e6dcef2fbce26bb2ba62e163bc078a567f5",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:db91cb30b227a9fcac76bea898100964eed95f72b7fcd0a68f8549bdfbc804a7"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:cb8f68d11ed8b535dbe54ce8263ec6b804adc6d597e7b29d36d72a221b9c9121"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:2134a796317c9a21ca5583a05981c1e72a14d0a828ece17c8445a2113ee6059b"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:17878e42ff81a0ccb4cf96494b59bd1334355516736e7bbdf66290c8e26a62c8"}
    }
  }
}
```

### Dual MCP definitions

The fixture is:

```executable-parts-vector
{
  "name": "dual MCP definitions",
  "base": "base",
  "entries": [
    {"path": ".codex-mcp.json", "kind": "f", "text": "{\"one\":{\"command\":\"codex\"}}"}
  ],
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:2e06308914b93f278cf4793b43196e6dcef2fbce26bb2ba62e163bc078a567f5",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:db91cb30b227a9fcac76bea898100964eed95f72b7fcd0a68f8549bdfbc804a7"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:cb8f68d11ed8b535dbe54ce8263ec6b804adc6d597e7b29d36d72a221b9c9121"},
      "mcp:one": {"path": ".codex-mcp.json", "digest": "sha256:04f7e665c4efa8eaca2f772bdf39bb78a538109afa3fbde813ccd3d0f8568338"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:17878e42ff81a0ccb4cf96494b59bd1334355516736e7bbdf66290c8e26a62c8"}
    }
  }
}
```

### Dual MCP Claude definition edit

The fixture is:

```executable-parts-vector
{
  "name": "dual MCP Claude definition edit",
  "base": "dual MCP definitions",
  "entries": [
    {"path": ".mcp.json", "kind": "f", "text": "{\"one\":{\"command\":\"edited\"},\"two\":{\"url\":\"https://example.org\"}}"}
  ],
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:2e06308914b93f278cf4793b43196e6dcef2fbce26bb2ba62e163bc078a567f5",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:db91cb30b227a9fcac76bea898100964eed95f72b7fcd0a68f8549bdfbc804a7"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:cb8f68d11ed8b535dbe54ce8263ec6b804adc6d597e7b29d36d72a221b9c9121"},
      "mcp:one": {"path": ".codex-mcp.json", "digest": "sha256:8c701b467eebb566c7bc43a67d82b3758f60ecfe723f8e276defa05e5f34fead"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:17878e42ff81a0ccb4cf96494b59bd1334355516736e7bbdf66290c8e26a62c8"}
    }
  }
}
```

### Dual MCP Codex definition edit

The fixture is:

```executable-parts-vector
{
  "name": "dual MCP Codex definition edit",
  "base": "dual MCP definitions",
  "entries": [
    {"path": ".codex-mcp.json", "kind": "f", "text": "{\"one\":{\"command\":\"edited\"}}"}
  ],
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:2e06308914b93f278cf4793b43196e6dcef2fbce26bb2ba62e163bc078a567f5",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:db91cb30b227a9fcac76bea898100964eed95f72b7fcd0a68f8549bdfbc804a7"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:cb8f68d11ed8b535dbe54ce8263ec6b804adc6d597e7b29d36d72a221b9c9121"},
      "mcp:one": {"path": ".codex-mcp.json", "digest": "sha256:63989240c7a39dbfe7841a89c0eab96c6ce713b5685a1b6b13c36b6aaf5ea91e"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:17878e42ff81a0ccb4cf96494b59bd1334355516736e7bbdf66290c8e26a62c8"}
    }
  }
}
```

### Duplicate hook ID with identical handlers

The fixture is:

```executable-parts-vector
{
  "name": "duplicate hook ID with identical handlers",
  "entries": [
    {"path": "hooks/hooks.json", "kind": "f", "text": "{\"hooks\":{\"HookStart\":[{\"hooks\":[{\"command\":\"one\"}]}],\"hook_start\":[{\"hooks\":[{\"command\":\"one\"}]}]}}"}
  ],
  "expected": {
    "shared": [],
    "code": "sha256:b18aef64fec6afd4ae19e37665b12d36f66169d813701e03bc3712cf1a4c3964",
    "parts": {
      "hook:hooks/hooks.json:hook_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:ad77da4c20e1ab4bd9a76e7059348d44cabe1f52c63e732e22e5aab54ac7b157"}
    }
  }
}
```

### Conflicting duplicate hook ID

The fixture is:

```executable-parts-vector
{
  "name": "conflicting duplicate hook ID",
  "entries": [
    {
      "path": "hooks/hooks.json",
      "kind": "f",
      "text": "{\"hooks\":{\"HookStart\":[{\"hooks\":[{\"command\":\"one\"}]}],\"hook_start\":[{\"hooks\":[{\"command\":\"two\"}]}]}}"
    }
  ],
  "expect_error": "duplicate hook ID"
}
```

### Inert floats and exponents

The fixture is:

```executable-parts-vector
{
  "name": "inert floats and exponents",
  "base": "base",
  "entries": [
    {"path": ".claude-plugin/plugin.json", "kind": "f", "text": "{\"name\":\"demo\",\"interface\":{\"x\":1.5},\"description\":1e2}"}
  ],
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:2e06308914b93f278cf4793b43196e6dcef2fbce26bb2ba62e163bc078a567f5",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:db91cb30b227a9fcac76bea898100964eed95f72b7fcd0a68f8549bdfbc804a7"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:cb8f68d11ed8b535dbe54ce8263ec6b804adc6d597e7b29d36d72a221b9c9121"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:2134a796317c9a21ca5583a05981c1e72a14d0a828ece17c8445a2113ee6059b"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:17878e42ff81a0ccb4cf96494b59bd1334355516736e7bbdf66290c8e26a62c8"}
    }
  }
}
```

### Inert fields with duplicate keys

The fixture is:

```executable-parts-vector
{
  "name": "inert fields with duplicate keys",
  "base": "base",
  "entries": [
    {
      "path": ".claude-plugin/plugin.json",
      "kind": "f",
      "text": "{\"interface\":{\"x\":1.5,\"x\":2}}"
    }
  ],
  "expect_error": "duplicate JSON key"
}
```

### Float in hook handler

The fixture is:

```executable-parts-vector
{
  "name": "float in hook handler",
  "entries": [
    {
      "path": "hooks/hooks.json",
      "kind": "f",
      "text": "{\"hooks\":{\"HOOKStart\":[{\"hooks\":[{\"x\":1.5}]}]}}"
    }
  ],
  "expect_error": "signed 64-bit JSON integer"
}
```

### Float in loader remainder

The fixture is:

```executable-parts-vector
{
  "name": "float in loader remainder",
  "entries": [
    {
      "path": "hooks/hooks.json",
      "kind": "f",
      "text": "{\"hooks\":{},\"description\":1.5}"
    }
  ],
  "expect_error": "signed 64-bit JSON integer"
}
```

### Acronym and maximum signed integer

The fixture is:

```executable-parts-vector
{
  "name": "acronym and maximum signed integer",
  "entries": [
    {"path": "hooks/hooks.json", "kind": "f", "text": "{\"hooks\":{\"HOOKStart\":[{\"hooks\":[{\"x\":9223372036854775807,\"y\":-9223372036854775808}]}]}}"}
  ],
  "expected": {
    "shared": [],
    "code": "sha256:b18aef64fec6afd4ae19e37665b12d36f66169d813701e03bc3712cf1a4c3964",
    "parts": {
      "hook:hooks/hooks.json:hook_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:003b647a1b9ae8d13d61f4c9c46a69fc613d7e621962b5739265c5e3c75219b7"}
    }
  }
}
```

### Integer beyond maximum

The fixture is:

```executable-parts-vector
{
  "name": "integer beyond maximum",
  "entries": [
    {
      "path": "hooks/hooks.json",
      "kind": "f",
      "text": "{\"hooks\":{\"HOOKStart\":[{\"hooks\":[{\"x\":9223372036854775808}]}]}}"
    }
  ],
  "expect_error": "signed 64-bit JSON integer"
}
```

### Negative zero in hook handler

The fixture is:

```executable-parts-vector
{
  "name": "negative zero in hook handler",
  "entries": [
    {
      "path": "hooks/hooks.json",
      "kind": "f",
      "text": "{\"hooks\":{\"HOOKStart\":[{\"hooks\":[{\"x\":-0}]}]}}"
    }
  ],
  "expect_error": "signed 64-bit JSON integer"
}
```

### Exponent in hook handler

The fixture is:

```executable-parts-vector
{
  "name": "exponent in hook handler",
  "entries": [
    {
      "path": "hooks/hooks.json",
      "kind": "f",
      "text": "{\"hooks\":{\"HOOKStart\":[{\"hooks\":[{\"x\":1e0}]}]}}"
    }
  ],
  "expect_error": "signed 64-bit JSON integer"
}
```

### Executable hook loader

The fixture is:

```executable-parts-vector
{
  "name": "executable hook loader",
  "entries": [
    {"path": "hooks/hooks.json", "kind": "x", "text": "{\"hooks\":{\"HOOKStart\":[{\"hooks\":[{}]}]}}"}
  ],
  "expected": {
    "shared": ["hooks/hooks.json"],
    "code": "sha256:6986bdf75e5adfb6bef2c0b0baeb43aa84e22e68ae4f4b7d3f5e3de5830efa70",
    "parts": {
      "hook:hooks/hooks.json:hook_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:7f2f8994efa17839151da701b25b48e85e78621d15c01656cacd57e843aabcf1"}
    }
  }
}
```

### Symlink hook loader

The fixture is:

```executable-parts-vector
{
  "name": "symlink hook loader",
  "entries": [
    {
      "path": "hooks/hooks.json",
      "kind": "l",
      "text": "../other.json"
    },
    {
      "path": "other.json",
      "kind": "f",
      "text": "{\"hooks\":{\"HOOKStart\":[{\"hooks\":[{}]}]}}"
    }
  ],
  "expect_error": "symlink"
}
```

### Notice named by hook

The fixture is:

```executable-parts-vector
{
  "name": "notice named by hook",
  "base": "base",
  "entries": [
    {"path": "hooks/hooks.json", "kind": "f", "text": "{\"hooks\":{\"SessionStart\":[{\"matcher\":\"all\",\"hooks\":[{\"command\":\"sh ./NoTiCe\"},{\"command\":\"two\"}]}]}}"},
    {"path": "NOTICE", "kind": "f", "text": "first"}
  ],
  "expected": {
    "shared": ["NOTICE", "src/helpers.py"],
    "code": "sha256:5b6b2256e70d98132ee60751b2e39c953a3ff5fa94ea19478164576818b2beb4",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:70d8787de9b26469f4c7c68195934830abfe879d5466c7cf4f5dc856de24c858"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:53a32816fc5e0246b613644a5b65e84224a13c1f0911de547ea56ee3697b51e2"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:67e644d99a357370edbd7a601fcd0a679f03742734749554d25c18e2ca394edb"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:22e741ff23d0b7081cac359a365b572a7607323d94247546ab8c1c9629e19992"}
    }
  }
}
```

### Edit notice named by hook

The fixture is:

```executable-parts-vector
{
  "name": "edit notice named by hook",
  "base": "notice named by hook",
  "entries": [
    {"path": "NOTICE", "kind": "f", "text": "second"}
  ],
  "expected": {
    "shared": ["NOTICE", "src/helpers.py"],
    "code": "sha256:6450bcefbcebf0dce3216639ac46d1c40feb1fb602002d391e39a55d369c2ca8",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:ff7052c2e75afeca334746e9d21b0d89aeb645f226412b5132bad7ef8736d227"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:14fde7ab66ba0e1b2ff8e3f2fe75262eb281919226f6682056e69ec228f49b39"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:4158c4c6b89c7c80974dc8559a9e86d6c4c491325d5d3520f629a631473ee6b1"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:8746efe9f52adf42c1398a69a97eaa11e2e4ab177c5a2e9c5b19616328a780e5"}
    }
  }
}
```

### Unnamed notice

The fixture is:

```executable-parts-vector
{
  "name": "unnamed notice",
  "base": "base",
  "entries": [
    {"path": "NOTICE", "kind": "f", "text": "first"}
  ],
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:2e06308914b93f278cf4793b43196e6dcef2fbce26bb2ba62e163bc078a567f5",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:db91cb30b227a9fcac76bea898100964eed95f72b7fcd0a68f8549bdfbc804a7"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:cb8f68d11ed8b535dbe54ce8263ec6b804adc6d597e7b29d36d72a221b9c9121"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:2134a796317c9a21ca5583a05981c1e72a14d0a828ece17c8445a2113ee6059b"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:17878e42ff81a0ccb4cf96494b59bd1334355516736e7bbdf66290c8e26a62c8"}
    }
  }
}
```

### Edit unnamed notice

The fixture is:

```executable-parts-vector
{
  "name": "edit unnamed notice",
  "base": "unnamed notice",
  "entries": [
    {"path": "NOTICE", "kind": "f", "text": "second"}
  ],
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:2e06308914b93f278cf4793b43196e6dcef2fbce26bb2ba62e163bc078a567f5",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:db91cb30b227a9fcac76bea898100964eed95f72b7fcd0a68f8549bdfbc804a7"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:cb8f68d11ed8b535dbe54ce8263ec6b804adc6d597e7b29d36d72a221b9c9121"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:2134a796317c9a21ca5583a05981c1e72a14d0a828ece17c8445a2113ee6059b"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:17878e42ff81a0ccb4cf96494b59bd1334355516736e7bbdf66290c8e26a62c8"}
    }
  }
}
```

### Notice in inert description

The fixture is:

```executable-parts-vector
{
  "name": "notice in inert description",
  "base": "unnamed notice",
  "entries": [
    {"path": ".claude-plugin/plugin.json", "kind": "f", "text": "{\"name\":\"demo\",\"description\":\"Please read NOTICE\"}"}
  ],
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:2e06308914b93f278cf4793b43196e6dcef2fbce26bb2ba62e163bc078a567f5",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:db91cb30b227a9fcac76bea898100964eed95f72b7fcd0a68f8549bdfbc804a7"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:cb8f68d11ed8b535dbe54ce8263ec6b804adc6d597e7b29d36d72a221b9c9121"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:2134a796317c9a21ca5583a05981c1e72a14d0a828ece17c8445a2113ee6059b"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:17878e42ff81a0ccb4cf96494b59bd1334355516736e7bbdf66290c8e26a62c8"}
    }
  }
}
```

### Edit notice in inert description

The fixture is:

```executable-parts-vector
{
  "name": "edit notice in inert description",
  "base": "notice in inert description",
  "entries": [
    {"path": "NOTICE", "kind": "f", "text": "second"}
  ],
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:2e06308914b93f278cf4793b43196e6dcef2fbce26bb2ba62e163bc078a567f5",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:db91cb30b227a9fcac76bea898100964eed95f72b7fcd0a68f8549bdfbc804a7"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:cb8f68d11ed8b535dbe54ce8263ec6b804adc6d597e7b29d36d72a221b9c9121"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:2134a796317c9a21ca5583a05981c1e72a14d0a828ece17c8445a2113ee6059b"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:17878e42ff81a0ccb4cf96494b59bd1334355516736e7bbdf66290c8e26a62c8"}
    }
  }
}
```

### Name in loader remainder

The fixture is:

```executable-parts-vector
{
  "name": "name in loader remainder",
  "base": "base",
  "entries": [
    {"path": ".claude-plugin/plugin.json", "kind": "f", "text": "{\"extras\":{\"env\":[\"DocS/NOTE.RST\"]}}"},
    {"path": "docs/note.rst", "kind": "f", "text": "first"}
  ],
  "expected": {
    "shared": ["docs/note.rst", "src/helpers.py"],
    "code": "sha256:18ba0edbcf96042f26fd511aadea2b898a7a8efacf55c8c0cd6b425b484b1f64",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:5bce62c561b2d918d8cbfabb0124d5eefe1dc5cdd401afe92ea105c3dec3559c"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:148952e5bad5a27235980d17b5461da511e0234a36fbec0bb9f5acc9f8de8b7e"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:cc4153ebf51fb5ab3413403ea201b97b3bfd57ced50b133f388f13b4a37e1dc0"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:f2cbd99a3ebb94ae24bed07fc99df44debcadc06b3e606462e4c5d20b75f04d3"}
    }
  }
}
```

### Edit file named in loader remainder

The fixture is:

```executable-parts-vector
{
  "name": "edit file named in loader remainder",
  "base": "name in loader remainder",
  "entries": [
    {"path": "docs/note.rst", "kind": "f", "text": "second"}
  ],
  "expected": {
    "shared": ["docs/note.rst", "src/helpers.py"],
    "code": "sha256:38750ef74d82208a7a306dade670d4e5359c11066a2ac963e4fe18d782ac7679",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:809bcb6e4bf930ceb7b45d4c4870f9b634675922f3164af4ae0c5b932e2ea375"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:d08090a5fcbe83e9b578523c567e833fbd3cf37940a05abd7d2a47c804a744d4"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:c4a3e8577a81de29c7bd27bacfe116f79de3e2495726dcbad1228faaa9c384f8"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:28c6d51262f884a0cdf26601a1b434c9853008e2877fa6e8d7aad5f1503b2da2"}
    }
  }
}
```

### Frontmatter escaped hook key

The fixture is:

```executable-parts-vector
{
  "name": "frontmatter escaped hook key",
  "base": "base",
  "entries": [
    {"path": "commands/example.md", "kind": "f", "text": "---\n\"\\x68ooks\": {Stop: [{hooks: [{command: first}]}]}\n---\nbody"}
  ],
  "expected": {
    "shared": [
      "commands/example.md",
      "src/helpers.py"
    ],
    "code": "sha256:1c7d7e935696fbd40e50f5f9cd4be9335a3a2adc0a724c6afaf9c70b3d185f29",
    "parts": {
      "hook:commands/example.md:stop:0:0": {"path": "commands/example.md", "digest": "sha256:406f5f420d03d66795d2c9247f5546ef795a91abbeeff12e92403b980cc21dd1"},
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:447b4b10427ceb0006f34be991d01d053ed865d3602f91844b26b0b9cc9c5df9"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:a59bab3f1cac8d6afb73faa120ab65c35f5ecb4708f16531e90ed9c66a716401"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:1bc71627b1ec74dfacc14a1c35ddbb347ad6945ddc5e1e57b9ef3ca6db9779bf"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:10af2895ff2e1e50b1ff566394e845601a885d9f7001897de69fa0055ec484a6"}
    },
    "sources": {
      "hook:commands/example.md:stop:0:0": "command"
    }
  }
}
```

### Edit escaped frontmatter hook key

The fixture is:

```executable-parts-vector
{
  "name": "edit escaped frontmatter hook key",
  "base": "frontmatter escaped hook key",
  "entries": [
    {"path": "commands/example.md", "kind": "f", "text": "---\n\"\\x68ooks\": {Stop: [{hooks: [{command: second}]}]}\n---\nbody"}
  ],
  "expected": {
    "shared": [
      "commands/example.md",
      "src/helpers.py"
    ],
    "code": "sha256:78e2a0bc8814060ef682d4ff5cf17c03d7be30fc464d8dcdcd98ab0003260b8f",
    "parts": {
      "hook:commands/example.md:stop:0:0": {"path": "commands/example.md", "digest": "sha256:0fffcf0f2144e48a1d866ffd6b5bcf1f86661a59cfe5f7fbb829cd7934782cca"},
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:b413cd793db6e9554364b0f85926281db1a46d96ebd3046ddbda12727f83dd82"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:c2d397da59e5f02f469326fc3aa2befe5ede523c3d9bc928d46de9afba74430e"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:96ccbe2f7f674dc2d9d9ffcba99d8473bf2c5b123c31a02318916e6a4f546ad1"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:e29d90167aa7c427397b660f62e4e58142485ba13baf5ed304b52dabda684574"}
    },
    "sources": {
      "hook:commands/example.md:stop:0:0": "command"
    }
  }
}
```

### Quote a frontmatter hook key

The fixture is:

```executable-parts-vector
{
  "name": "quote a frontmatter hook key",
  "base": "base",
  "entries": [
    {"path": "commands/example.md", "kind": "f", "text": "---\n\"hooks\": {Stop: [{hooks: [{command: first}]}]}\n---\nbody"}
  ],
  "expected": {
    "shared": [
      "commands/example.md",
      "src/helpers.py"
    ],
    "code": "sha256:9adb5ac22ad9992d630cd2e79b10f3065f6d469e5c1b31701a8801cd137d9b25",
    "parts": {
      "hook:commands/example.md:stop:0:0": {"path": "commands/example.md", "digest": "sha256:67239602301ee5cf1247f5b1133e61af5f5802aa21e136c0a46e8c39a089e535"},
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:5d731ea6c56b5b4d806b3570296d18da308b6acd719acebc43fc11eba3a95aed"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:3ff6ae2883b08913af2c5fafbba3faebc1c39f672a2d8cf01df590c272ba2b25"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:76d445b065c6f952ee3bf973e12a4c8444990b3bf3eaa07b7709fb315ed62aa5"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:30c91cfd84f3855f3239ca5849a3145312ca584d22775d43b8dadb1347d6b7bc"}
    },
    "sources": {
      "hook:commands/example.md:stop:0:0": "command"
    }
  }
}
```

### Edit quoted frontmatter hook value

The fixture is:

```executable-parts-vector
{
  "name": "edit quoted frontmatter hook value",
  "base": "quote a frontmatter hook key",
  "entries": [
    {"path": "commands/example.md", "kind": "f", "text": "---\n\"hooks\": {Stop: [{hooks: [{command: second}]}]}\n---\nbody"}
  ],
  "expected": {
    "shared": [
      "commands/example.md",
      "src/helpers.py"
    ],
    "code": "sha256:dfddbd5a37500fc5fdaddb26b3c0c07e2e2bcddf916e984a9f26d702077059a9",
    "parts": {
      "hook:commands/example.md:stop:0:0": {"path": "commands/example.md", "digest": "sha256:1a84c50f657d84c4da35b907d0adabead89dde2ffca5c559cd77e2bd679782ce"},
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:76a481666bfff0c9f9218efcd38b2d363d17388a92b4b42f2afcc2eb47642e5a"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:5603942607a78cbcabb32e1bd253acd955861be8377e941eac9a949ecf9d2086"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:20f4f4fe2d61b7c80442e0f3dc29f2741be4c62bc18920b54485b07945eebfef"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:d328f9692fa7d3366c824bfb84b95d74310bc9e70abebf531caf74abecae70b0"}
    },
    "sources": {
      "hook:commands/example.md:stop:0:0": "command"
    }
  }
}
```

### Move MCP to Codex loader

The fixture is:

```executable-parts-vector
{
  "name": "move MCP to Codex loader",
  "base": "base",
  "entries": [
    {"path": ".mcp.json", "kind": "f", "text": "{\"mcpServers\":{\"two\":{\"url\":\"https://example.org\"}}}"},
    {"path": ".codex-mcp.json", "kind": "f", "text": "{\"mcpServers\":{\"one\":{\"command\":\"mcp\"}}}"}
  ],
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:2e06308914b93f278cf4793b43196e6dcef2fbce26bb2ba62e163bc078a567f5",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:db91cb30b227a9fcac76bea898100964eed95f72b7fcd0a68f8549bdfbc804a7"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:cb8f68d11ed8b535dbe54ce8263ec6b804adc6d597e7b29d36d72a221b9c9121"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:17878e42ff81a0ccb4cf96494b59bd1334355516736e7bbdf66290c8e26a62c8"},
      "mcp:one": {"path": ".codex-mcp.json", "digest": "sha256:c802072ad728e6096371cde7c7f4304c5772e57d6f456390cdf2d1eca268a34c"}
    }
  }
}
```

### Loader name with alternate Unicode spelling

The fixture is:

```executable-parts-vector
{
  "name": "loader name with alternate Unicode spelling",
  "base": "base",
  "entries": [
    {"path": ".claude-plugin/plugin.json", "kind": "f", "text": "{\"hooks\":\"./cafe\\u0301.json\"}"},
    {"path": "café.json", "kind": "f", "text": "{\"hooks\":{\"Start\":[{\"hooks\":[{}]}]}}"}
  ],
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:2e06308914b93f278cf4793b43196e6dcef2fbce26bb2ba62e163bc078a567f5",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:db91cb30b227a9fcac76bea898100964eed95f72b7fcd0a68f8549bdfbc804a7"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:cb8f68d11ed8b535dbe54ce8263ec6b804adc6d597e7b29d36d72a221b9c9121"},
      "hook:café.json:start:0:0": {"path": "café.json", "digest": "sha256:60d5e1a1421125f3c37c3781d4d8dfbba99370e698a261c9dee0473cfa57d580"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:2134a796317c9a21ca5583a05981c1e72a14d0a828ece17c8445a2113ee6059b"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:17878e42ff81a0ccb4cf96494b59bd1334355516736e7bbdf66290c8e26a62c8"}
    }
  }
}
```

### Long s in hook loader filename

The fixture is:

```executable-parts-vector
{
  "name": "long s in hook loader filename",
  "entries": [
    {"path": "hooks/hookſ.json", "kind": "f", "text": "{\"hooks\":{\"Stop\":[{\"hooks\":[{\"command\":\"echo example\"}]}]}}"}
  ],
  "expected": {
    "shared": [],
    "code": "sha256:b18aef64fec6afd4ae19e37665b12d36f66169d813701e03bc3712cf1a4c3964",
    "parts": {
      "hook:hooks/hookſ.json:stop:0:0": {"path": "hooks/hookſ.json", "digest": "sha256:95f8c6c88064d51e02bbfa82e6c5f38b96f582ef42661c476e8c9cbfed544ef6"}
    }
  }
}
```

### Long s in hook loader directory

The fixture is:

```executable-parts-vector
{
  "name": "long s in hook loader directory",
  "entries": [
    {"path": "hookſ/hooks.json", "kind": "f", "text": "{\"hooks\":{\"Stop\":[{\"hooks\":[{\"command\":\"echo example\"}]}]}}"}
  ],
  "expected": {
    "shared": [],
    "code": "sha256:b18aef64fec6afd4ae19e37665b12d36f66169d813701e03bc3712cf1a4c3964",
    "parts": {
      "hook:hookſ/hooks.json:stop:0:0": {"path": "hookſ/hooks.json", "digest": "sha256:4123b5cd4faf672abef55d34d49e8c59ee4c5eeb5f023d73e5e33798aa96c1d2"}
    }
  }
}
```

### Long s in MCP loader filename

The fixture is:

```executable-parts-vector
{
  "name": "long s in MCP loader filename",
  "entries": [
    {"path": ".mcp.jſon", "kind": "f", "text": "{\"example\":{\"command\":\"echo example\"}}"}
  ],
  "expected": {
    "shared": [],
    "code": "sha256:b18aef64fec6afd4ae19e37665b12d36f66169d813701e03bc3712cf1a4c3964",
    "parts": {
      "mcp:example": {"path": ".mcp.jſon", "digest": "sha256:eb44b3f9152575128a38f826e72ca7e1080b978bac201406c177efa8a76be0fe"}
    }
  }
}
```

### Long s in plugin manifest filename

The fixture is:

```executable-parts-vector
{
  "name": "long s in plugin manifest filename",
  "entries": [
    {"path": ".claude-plugin/plugin.jſon", "kind": "f", "text": "{\"mcpServers\":{\"example\":{\"command\":\"echo example\"}}}"}
  ],
  "expected": {
    "shared": [],
    "code": "sha256:b18aef64fec6afd4ae19e37665b12d36f66169d813701e03bc3712cf1a4c3964",
    "parts": {
      "mcp:example": {"path": ".claude-plugin/plugin.jſon", "digest": "sha256:8039332c7f1cb60bc3d8b2ca563782fb3c197341f59ed168247b2ff171a2827b"}
    }
  }
}
```

### Long s loader collision

The fixture is:

```executable-parts-vector
{
  "name": "long s loader collision",
  "entries": [
    {
      "path": "hooks/hooks.json",
      "kind": "f",
      "text": "{\"hooks\":{\"Stop\":[{\"hooks\":[{\"command\":\"echo example\"}]}]}}"
    },
    {
      "path": "hooks/hook\u017f.json",
      "kind": "f",
      "text": "{\"hooks\":{\"Stop\":[{\"hooks\":[{\"command\":\"echo example\"}]}]}}"
    }
  ],
  "expect_error": "multiple loader paths"
}
```

### Simple case fold in a named loader

The fixture is:

```executable-parts-vector
{
  "name": "simple case fold in a named loader",
  "entries": [
    {"path": ".claude-plugin/plugin.json", "kind": "f", "text": "{\"hooks\":\"settings/β.json\"}"},
    {"path": "settings/ϐ.json", "kind": "f", "text": "{\"hooks\":{\"Stop\":[{\"hooks\":[{\"command\":\"echo example\"}]}]}}"}
  ],
  "expected": {
    "shared": [],
    "code": "sha256:b18aef64fec6afd4ae19e37665b12d36f66169d813701e03bc3712cf1a4c3964",
    "parts": {
      "hook:settings/ϐ.json:stop:0:0": {"path": "settings/ϐ.json", "digest": "sha256:76cb2f83a7c7fbc5fe44a2d6d3f0f017da7ba5f5eec26ca67ac954f8491b6b86"}
    }
  }
}
```

### Inline hook wrapper sibling

The fixture is:

```executable-parts-vector
{
  "name": "inline hook wrapper sibling",
  "base": "base",
  "entries": [
    {
      "path": ".claude-plugin/plugin.json",
      "kind": "f",
      "text": "{\"hooks\":{\"hooks\":{},\"SessionStart\":[{\"matcher\":\"first\"}]}}"
    }
  ],
  "expect_error": "inline hooks wrapper may only contain `hooks`"
}
```

### Edit inline hook wrapper sibling

The fixture is:

```executable-parts-vector
{
  "name": "edit inline hook wrapper sibling",
  "base": "inline hook wrapper sibling",
  "entries": [
    {
      "path": ".claude-plugin/plugin.json",
      "kind": "f",
      "text": "{\"hooks\":{\"hooks\":{},\"SessionStart\":[{\"matcher\":\"second\"}]}}"
    }
  ],
  "expect_error": "inline hooks wrapper may only contain `hooks`"
}
```

### Float in inline hook wrapper sibling

The fixture is:

```executable-parts-vector
{
  "name": "float in inline hook wrapper sibling",
  "base": "base",
  "entries": [
    {
      "path": ".claude-plugin/plugin.json",
      "kind": "f",
      "text": "{\"hooks\":{\"hooks\":{},\"sibling\":1.5}}"
    }
  ],
  "expect_error": "inline hooks wrapper may only contain `hooks`"
}
```

### Array hook manifest

The fixture is:

```executable-parts-vector
{
  "name": "array hook manifest",
  "entries": [
    {
      "path": ".claude-plugin/plugin.json",
      "kind": "f",
      "text": "{\"hooks\":[]}"
    }
  ],
  "expect_error": "must be an object or a relative file path"
}
```

### Array MCP manifest

The fixture is:

```executable-parts-vector
{
  "name": "array MCP manifest",
  "entries": [
    {
      "path": ".claude-plugin/plugin.json",
      "kind": "f",
      "text": "{\"mcpServers\":[]}"
    }
  ],
  "expect_error": "must be an object or a relative file path"
}
```

### Frontmatter closes with attached text

The fixture is:

```executable-parts-vector
{
  "name": "frontmatter closes with attached text",
  "base": "base",
  "entries": [
    {"path": "commands/example.md", "kind": "f", "text": "---\nhooks: {}\n---body\nbody"}
  ],
  "expected": {
    "shared": ["commands/example.md", "src/helpers.py"],
    "code": "sha256:07be35eaa8c704af934199f016f009c7e0e7e5605ee5ec3b7e6e7e509ed83c07",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:68f5a148a1566e21cce7da891445b0bf2488d083d950cbee62e32ce13b44a34a"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:86a23c2acfab2fe54be5849b4d73ca79a7016a8bcac501e3d79c1737d3fcc597"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:a41b7f1ec81c2d71a1b2ae13cdfbe73bb9af488a8e5687170a5384576ee0e274"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:cb0892eac5d50ea33f30a0e3ce30264451f8b165f9176cdc2d47d4fe86e52a78"}
    }
  }
}
```

### Frontmatter closes with trailing text

The fixture is:

```executable-parts-vector
{
  "name": "frontmatter closes with trailing text",
  "base": "base",
  "entries": [
    {"path": "commands/example.md", "kind": "f", "text": "---\nhooks: {}\n--- x\nbody"}
  ],
  "expected": {
    "shared": ["commands/example.md", "src/helpers.py"],
    "code": "sha256:07be35eaa8c704af934199f016f009c7e0e7e5605ee5ec3b7e6e7e509ed83c07",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:68f5a148a1566e21cce7da891445b0bf2488d083d950cbee62e32ce13b44a34a"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:86a23c2acfab2fe54be5849b4d73ca79a7016a8bcac501e3d79c1737d3fcc597"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:a41b7f1ec81c2d71a1b2ae13cdfbe73bb9af488a8e5687170a5384576ee0e274"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:cb0892eac5d50ea33f30a0e3ce30264451f8b165f9176cdc2d47d4fe86e52a78"}
    }
  }
}
```

### Frontmatter closes with nonbreaking space

The fixture is:

```executable-parts-vector
{
  "name": "frontmatter closes with nonbreaking space",
  "base": "base",
  "entries": [
    {"path": "commands/example.md", "kind": "f", "text": "---\nhooks: {}\n--- \nbody"}
  ],
  "expected": {
    "shared": ["commands/example.md", "src/helpers.py"],
    "code": "sha256:07be35eaa8c704af934199f016f009c7e0e7e5605ee5ec3b7e6e7e509ed83c07",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:68f5a148a1566e21cce7da891445b0bf2488d083d950cbee62e32ce13b44a34a"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:86a23c2acfab2fe54be5849b4d73ca79a7016a8bcac501e3d79c1737d3fcc597"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:a41b7f1ec81c2d71a1b2ae13cdfbe73bb9af488a8e5687170a5384576ee0e274"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:cb0892eac5d50ea33f30a0e3ce30264451f8b165f9176cdc2d47d4fe86e52a78"}
    }
  }
}
```

### Frontmatter opens with vertical tab

The fixture is:

```executable-parts-vector
{
  "name": "frontmatter opens with vertical tab",
  "base": "base",
  "entries": [
    {"path": "commands/example.md", "kind": "f", "text": "---\u000b\nhooks: {}\n---\nbody"}
  ],
  "expected": {
    "shared": ["commands/example.md", "src/helpers.py"],
    "code": "sha256:79b7874e59b6fd30ca8dd8f5aca6a1c8783b01eb7efd6dcad4139e01c187e6c6",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:ee2e1980adf530205b7310626775646f4bc42ec860f0b6fe4e5e5472d4e4dc74"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:17f4e072c5ecf3ee51bee511a37f9d89030bc2e400d9a4dd0fc2e508ddcc46e8"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:eece26a92e986e133ebab3caaf1d76b8055b779b3f11eb429dcfd3115b1a48a4"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:d36c3b3434362b9d39a46918b34632ca7aa5dbaecec284dcfbe6e714240fc4fc"}
    }
  }
}
```

### Frontmatter opens with nonbreaking space

The fixture is:

```executable-parts-vector
{
  "name": "frontmatter opens with nonbreaking space",
  "base": "base",
  "entries": [
    {"path": "commands/example.md", "kind": "f", "text": "--- \nhooks: {}\n---\nbody"}
  ],
  "expected": {
    "shared": ["commands/example.md", "src/helpers.py"],
    "code": "sha256:07be35eaa8c704af934199f016f009c7e0e7e5605ee5ec3b7e6e7e509ed83c07",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:68f5a148a1566e21cce7da891445b0bf2488d083d950cbee62e32ce13b44a34a"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:86a23c2acfab2fe54be5849b4d73ca79a7016a8bcac501e3d79c1737d3fcc597"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:a41b7f1ec81c2d71a1b2ae13cdfbe73bb9af488a8e5687170a5384576ee0e274"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:cb0892eac5d50ea33f30a0e3ce30264451f8b165f9176cdc2d47d4fe86e52a78"}
    }
  }
}
```

### CR-only frontmatter

The fixture is:

```executable-parts-vector
{
  "name": "CR-only frontmatter",
  "base": "base",
  "entries": [
    {"path": "commands/example.md", "kind": "f", "text": "---\rhooks: {}\r---\rbody"}
  ],
  "expected": {
    "shared": ["commands/example.md", "src/helpers.py"],
    "code": "sha256:2f5744a9a967c696e24db5f36ba196fe655ea802a90f1c5fbfaaad0781b16a05",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:1766df73461fe457f72110ab5e56ac0ea9cdf1f8a56a56fff8cb7c4e62ffce12"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:b289a82eb21afd9190891fbcf337a6d956022f36d92875f7e334789981ac6a13"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:00e17f07bc42124731987139e7f126f12169e73cba51bbe53b571c2752f1dc12"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:0335585fac0acfbc8ac8fdade8c1962efd4101288cb0d4b820d31fbeec3aae1e"}
    }
  }
}
```

### Form feed frontmatter

The fixture is:

```executable-parts-vector
{
  "name": "form feed frontmatter",
  "base": "base",
  "entries": [
    {"path": "commands/example.md", "kind": "f", "text": "---\fhooks: {}\f---\fbody"}
  ],
  "expect_error": "ambiguous line break in frontmatter"
}
```

### Next line frontmatter

The fixture is:

```executable-parts-vector
{
  "name": "next line frontmatter",
  "base": "base",
  "entries": [
    {"path": "commands/example.md", "kind": "f", "text": "---\u0085hooks: {}\u0085---\u0085body"}
  ],
  "expect_error": "ambiguous line break in frontmatter"
}
```

### Line separator frontmatter

The fixture is:

```executable-parts-vector
{
  "name": "line separator frontmatter",
  "base": "base",
  "entries": [
    {"path": "commands/example.md", "kind": "f", "text": "---\u2028hooks: {}\u2028---\u2028body"}
  ],
  "expect_error": "ambiguous line break in frontmatter"
}
```

### Paragraph separator frontmatter

The fixture is:

```executable-parts-vector
{
  "name": "paragraph separator frontmatter",
  "base": "base",
  "entries": [
    {"path": "commands/example.md", "kind": "f", "text": "---\u2029hooks: {}\u2029---\u2029body"}
  ],
  "expect_error": "ambiguous line break in frontmatter"
}
```

### Frontmatter without a closing delimiter

The fixture is:

```executable-parts-vector
{
  "name": "frontmatter without a closing delimiter",
  "base": "base",
  "entries": [
    {"path": "commands/example.md", "kind": "f", "text": "---\nhooks: {}\n# no closing delimiter\n"}
  ],
  "expected": {
    "shared": [
      "commands/example.md",
      "src/helpers.py"
    ],
    "code": "sha256:b83d4c9a3e6062bafa15807a2694a2f81f70443177cc3a40c1b562dcaac81456",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:4f465f5d9ee31559fbe77b03a0b911897a33f0b1498837698f064606fa59c2d6"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:9c6dc659b5405f832bb57561472dc98b406c19bbad7cb13443146a732b6c4313"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:986252ce48cf603480782283cc11634415c078d19284222d1df9e755484248a2"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:f8835e96dcd44b5073498271c9b5c36a9d7efc825cb9fefb5ccd51c90ae9b652"}
    }
  }
}
```

### Frontmatter MCP servers

The fixture is:

```executable-parts-vector
{
  "name": "frontmatter MCP servers",
  "base": "base",
  "entries": [
    {"path": "commands/example.md", "kind": "f", "text": "---\nMcpServers: {}\n---\nbody"}
  ],
  "expected": {
    "shared": ["commands/example.md", "src/helpers.py"],
    "code": "sha256:4f44f0bdd262bc0a2ef915e059cbe53d229f5732ba4f569f73083806856b6aa9",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:a72061255c1fae432db59dc6c654b0aa969e4bc1c3cfd569ee881349a08c7517"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:b38a6f3c1405c2033fd2f3ff0fc82bba9ccea9c23ee68a853e4dc03f19d050dd"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:984b88d78761950d987d6540489b982eff5d12f9ab05aff3c219c706248afe6d"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:01e6eb9436886499809855211a9e54c6e7ac0fef8fafc7b997a70691f8e062ad"}
    }
  }
}
```

### Frontmatter opens with trailing BOM

The fixture is:

```executable-parts-vector
{
  "name": "frontmatter opens with trailing BOM",
  "base": "base",
  "entries": [
    {"path": "skills/a/SKILL.md", "kind": "f", "text": "---\ufeff\nhooks: x\n---\nbody"}
  ],
  "expect_error": "hooks must be a JSON object"
}
```

### Frontmatter opens with attached YAML label

The fixture is:

```executable-parts-vector
{
  "name": "frontmatter opens with attached YAML label",
  "base": "base",
  "entries": [
    {"path": "skills/a/SKILL.md", "kind": "f", "text": "---yaml\nhooks: x\n---\nbody"}
  ],
  "expect_error": "hooks must be a JSON object"
}
```

### Frontmatter opens with spaced YAML label

The fixture is:

```executable-parts-vector
{
  "name": "frontmatter opens with spaced YAML label",
  "base": "base",
  "entries": [
    {"path": "skills/a/SKILL.md", "kind": "f", "text": "--- yaml\nhooks: x\n---\nbody"}
  ],
  "expect_error": "hooks must be a JSON object"
}
```

### Frontmatter opens with four dashes

The fixture is:

```executable-parts-vector
{
  "name": "frontmatter opens with four dashes",
  "base": "base",
  "entries": [
    {"path": "skills/a/SKILL.md", "kind": "f", "text": "----\nhooks: x\n---\nbody"}
  ],
  "expect_error": "hooks must be a JSON object"
}
```

### Clean inline hook wrapper

The fixture is:

```executable-parts-vector
{
  "name": "clean inline hook wrapper",
  "base": "base",
  "entries": [
    {"path": ".claude-plugin/plugin.json", "kind": "f", "text": "{\"hooks\":{\"hooks\":{\"SessionStart\":[{\"hooks\":[{}]}]}}}"}
  ],
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:2e06308914b93f278cf4793b43196e6dcef2fbce26bb2ba62e163bc078a567f5",
    "parts": {
      "hook:.claude-plugin/plugin.json:session_start:0:0": {"path": ".claude-plugin/plugin.json", "digest": "sha256:f57f0ff13baa11c95db7b7b6ed8cd10aebe34f83bf6b3c8aacb4f55b52f3a477"},
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:db91cb30b227a9fcac76bea898100964eed95f72b7fcd0a68f8549bdfbc804a7"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:cb8f68d11ed8b535dbe54ce8263ec6b804adc6d597e7b29d36d72a221b9c9121"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:2134a796317c9a21ca5583a05981c1e72a14d0a828ece17c8445a2113ee6059b"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:17878e42ff81a0ccb4cf96494b59bd1334355516736e7bbdf66290c8e26a62c8"}
    }
  }
}
```

### LSP server in a file

The fixture is:

```executable-parts-vector
{
  "name": "LSP server in a file",
  "entries": [
    {"path":".lsp.json","kind":"f","text":"{\"server\":{\"command\":\"serve\",\"args\":[\"README.md\"]}}"},
    {"path":"README.md","kind":"f","text":"original script"}
  ],
  "expected": {
    "shared": ["README.md"],
    "code": "sha256:f8d250472bc5eeada4324f34233a11bdb7f26065b14c938c9e2e0c9b2fcd38d7",
    "parts": {
      "lsp:server": {"path": ".lsp.json", "digest": "sha256:b3d1ba76dd906aadb2ebe97a737a676e2149eab9cafb6168e52248596e4d72a1"}
    }
  }
}
```

### Edit script named in LSP args

The fixture is:

```executable-parts-vector
{
  "name": "Edit script named in LSP args",
  "base": "LSP server in a file",
  "entries": [
    {"path":"README.md","kind":"f","text":"edited script"}
  ],
  "expected": {
    "shared": ["README.md"],
    "code": "sha256:15505b09c833e6b1b955d544455b2e164ef35b9f55ed9e110052fe80840f816c",
    "parts": {
      "lsp:server": {"path": ".lsp.json", "digest": "sha256:4ee39dfc944b583b5c93486e129bba18483ce40626eb8408cf0e60dfe2211d69"}
    }
  }
}
```

### Inline LSP server

The fixture is:

```executable-parts-vector
{
  "name": "Inline LSP server",
  "entries": [
    {"path":".claude-plugin/plugin.json","kind":"f","text":"{\"lspServers\":{\"inline\":{\"command\":\"serve\"}}}"}
  ],
  "expected": {
    "shared": [],
    "code": "sha256:b18aef64fec6afd4ae19e37665b12d36f66169d813701e03bc3712cf1a4c3964",
    "parts": {
      "lsp:inline": {"path": ".claude-plugin/plugin.json", "digest": "sha256:3008d3be0feb356417f58627d8ccba18156a36ea5873028e2b6fb59b6f9e3983"}
    }
  }
}
```

### LSP manifest array

The fixture is:

```executable-parts-vector
{
  "name": "LSP manifest array",
  "base": "Inline LSP server",
  "entries": [
    {"path":".claude-plugin/plugin.json","kind":"f","text":"{\"lspServers\":[\"./config/lsp.json\",{\"inline\":{\"command\":\"serve\"}},\"CONFIG/LSP.JSON\"]}"},
    {"path":"config/lsp.json","kind":"f","text":"{\"lspServers\":{\"referenced\":{\"command\":\"start\"}}}"}
  ],
  "expected": {
    "shared": [],
    "code": "sha256:b18aef64fec6afd4ae19e37665b12d36f66169d813701e03bc3712cf1a4c3964",
    "parts": {
      "lsp:referenced": {"path": "config/lsp.json", "digest": "sha256:f8228c31f815a31f9c03a413187953497747c0e98a49ec79003d08784c9db361"},
      "lsp:inline": {"path": ".claude-plugin/plugin.json", "digest": "sha256:3008d3be0feb356417f58627d8ccba18156a36ea5873028e2b6fb59b6f9e3983"}
    }
  }
}
```

### Identical LSP definitions

The fixture is:

```executable-parts-vector
{
  "name": "Identical LSP definitions",
  "base": "Inline LSP server",
  "entries": [
    {"path":".lsp.json","kind":"f","text":"{\"inline\":{\"command\":\"serve\"}}"}
  ],
  "expected": {
    "shared": [],
    "code": "sha256:b18aef64fec6afd4ae19e37665b12d36f66169d813701e03bc3712cf1a4c3964",
    "parts": {
      "lsp:inline": {"path": ".claude-plugin/plugin.json", "digest": "sha256:bc3cbb44a4bdc09c54b796b0c69460e107185601980d069a8df18a96b90bae46"}
    }
  }
}
```

### Conflicting LSP definitions

The fixture is:

```executable-parts-vector
{
  "name": "Conflicting LSP definitions",
  "base": "Identical LSP definitions",
  "entries": [
    {"path":".lsp.json","kind":"f","text":"{\"inline\":{\"command\":\"different\"}}"}
  ],
  "expect_error": "duplicate lsp ID"
}
```

### Monitor in a file

The fixture is:

```executable-parts-vector
{
  "name": "Monitor in a file",
  "entries": [
    {"path":"monitors/monitors.json","kind":"f","text":"[{\"name\":\"watch\",\"command\":\"watch\",\"when\":\"skill\"}]"}
  ],
  "expected": {
    "shared": [],
    "code": "sha256:b18aef64fec6afd4ae19e37665b12d36f66169d813701e03bc3712cf1a4c3964",
    "parts": {
      "monitor:watch": {"path": "monitors/monitors.json", "digest": "sha256:f433d63837e1ee502d73e7eb0b03f235418a9f5633baff930ff29a3539e783ae"}
    }
  }
}
```

### Monitors in a manifest

The fixture is:

```executable-parts-vector
{
  "name": "Monitors in a manifest",
  "entries": [
    {"path":".claude-plugin/plugin.json","kind":"f","text":"{\"experimental\":{\"monitors\":\"./config/watch.json\",\"themes\":{\"dark\":{}}},\"monitors\":[{\"name\":\"inline\",\"command\":\"inline-watch\"}]}"},
    {"path":"config/watch.json","kind":"f","text":"{\"monitors\":[{\"name\":\"wrapped\",\"command\":\"watch\"}]}"}
  ],
  "expected": {
    "shared": [],
    "code": "sha256:b18aef64fec6afd4ae19e37665b12d36f66169d813701e03bc3712cf1a4c3964",
    "parts": {
      "monitor:inline": {"path": ".claude-plugin/plugin.json", "digest": "sha256:4e54a2753579adb121fe0a6b1cfb718a09ef5135aab92bb50164b1f3b2475223"},
      "monitor:wrapped": {"path": "config/watch.json", "digest": "sha256:faa29c0db627a933ba5634d75f52ef4d9e5f11b8fd44fe72567500d1919e2d38"}
    }
  }
}
```

### Module-only hooks loader

The fixture is:

```executable-parts-vector
{
  "name": "Module-only hooks loader",
  "entries": [
    {"path":"hooks/hooks.json","kind":"f","text":"{\"modules\":[\"./code/mod.js\"]}"},
    {"path":"hooks/code/mod.js","kind":"f","text":"export {};"},
    {"path":"code/mod.js","kind":"f","text":"export const decoy = true;"}
  ],
  "expected": {
    "shared": ["code/mod.js","hooks/code/mod.js"],
    "code": "sha256:f7143bf9fe2e3cf71b2ca792d83da3eb28a0f98dae3ba526d0c2eba273e3e852",
    "parts": {
      "module:hooks/code/mod.js": {"path": "hooks/hooks.json", "digest": "sha256:1650c81ce70464f10fac12853bbcd7fbd070066b9c283d29528cf3b53e12d403"}
    }
  }
}
```

### Missing module

The fixture is:

```executable-parts-vector
{
  "name": "Missing module",
  "base": "Module-only hooks loader",
  "remove": ["hooks/code/mod.js"],
  "entries": [],
  "expect_error": "hooks/code/mod.js"
}
```

### Escaping module

The fixture is:

```executable-parts-vector
{
  "name": "Escaping module",
  "entries": [
    {"path":"hooks/hooks.json","kind":"f","text":"{\"modules\":[\"../../mod.js\"]}"}
  ],
  "expect_error": "invalid module path"
}
```

### Dollar sign in a module path

The fixture is:

```executable-parts-vector
{
  "name": "Dollar sign in a module path",
  "entries": [
    {"path":"hooks/hooks.json","kind":"f","text":"{\"modules\":[\"./$root/m.js\"]}"}
  ],
  "expect_error": "Module paths cannot contain '$', '~', or '%'"
}
```

### Tilde in a module path

The fixture is:

```executable-parts-vector
{
  "name": "Tilde in a module path",
  "entries": [
    {"path":"hooks/hooks.json","kind":"f","text":"{\"modules\":[\"~/m.js\"]}"}
  ],
  "expect_error": "Module paths cannot contain '$', '~', or '%'"
}
```

### Percent sign in a module path

The fixture is:

```executable-parts-vector
{
  "name": "Percent sign in a module path",
  "entries": [
    {"path":"hooks/hooks.json","kind":"f","text":"{\"modules\":[\"m%2ejs\"]}"}
  ],
  "expect_error": "Module paths cannot contain '$', '~', or '%'"
}
```

### Trailing slash in a module path

The fixture is:

```executable-parts-vector
{
  "name": "Trailing slash in a module path",
  "entries": [
    {"path":"hooks/hooks.json","kind":"f","text":"{\"modules\":[\"m.js/\"]}"}
  ],
  "expect_error": "Module paths cannot end with '/'"
}
```

### Nonleading parent segment in a module path

The fixture is:

```executable-parts-vector
{
  "name": "Nonleading parent segment in a module path",
  "entries": [
    {"path":"hooks/hooks.json","kind":"f","text":"{\"modules\":[\"a/../m.js\"]}"}
  ],
  "expect_error": "Parent segments ('..') must precede all named segments"
}
```

### Modules in a referenced hooks file

The fixture is:

```executable-parts-vector
{
  "name": "Modules in a referenced hooks file",
  "entries": [
    {"path":".claude-plugin/plugin.json","kind":"f","text":"{\"hooks\":\"./config/hooks.json\"}"},
    {"path":"config/hooks.json","kind":"f","text":"{\"modules\":[\"./a.js\",\"../b.js\"]}"},
    {"path":"config/a.js","kind":"f","text":"export const a = true;"},
    {"path":"b.js","kind":"f","text":"export const b = true;"}
  ],
  "expected": {
    "shared": ["b.js", "config/a.js"],
    "code": "sha256:cd04ecfcf0a6b40168167efef70f125fdd21a0366b6c19d26f49c526bf4ea961",
    "parts": {
      "module:b.js": {"path": "config/hooks.json", "digest": "sha256:476032d1c0e40d8b2ac1da798a0fe9b6fc61444286c825d38fc33136d9bab788"},
      "module:config/a.js": {"path": "config/hooks.json", "digest": "sha256:aa99442a71fb93bdf1cf687ff3616eeca76520b55011881de0f5adfc15cf3345"}
    }
  }
}
```

### Invalid module entry

The fixture is:

```executable-parts-vector
{
  "name": "Invalid module entry",
  "entries": [
    {"path":"hooks/hooks.json","kind":"f","text":"{\"modules\":[42]}"}
  ],
  "expect_error": "modules must contain string paths"
}
```

### Command settings

The fixture is:

```executable-parts-vector
{
  "name": "Command settings",
  "entries": [
    {"path":"settings.json","kind":"f","text":"{\"statusLine\":{\"type\":\"command\",\"command\":\"status\"},\"subagentStatusLine\":{\"type\":\"command\"},\"agent\":\"demo\"}"}
  ],
  "expected": {
    "shared": [],
    "code": "sha256:b18aef64fec6afd4ae19e37665b12d36f66169d813701e03bc3712cf1a4c3964",
    "parts": {
      "setting:statusLine": {"path": "settings.json", "digest": "sha256:0e201280c6f235db3e7b335236550f71dfa995eaf97889bc12d1cc387aca9af4"}
    }
  }
}
```

### Hooks in plugin settings

The fixture is:

```executable-parts-vector
{
  "name": "Hooks in plugin settings",
  "entries": [
    {"path":"settings.json","kind":"f","text":"{\"hooks\":{\"Stop\":[{\"hooks\":[{}]}]}}"}
  ],
  "expect_error": "hooks in plugin settings.json are not supported"
}
```

### Modules in inline hooks

The fixture is:

```executable-parts-vector
{
  "name": "Modules in inline hooks",
  "entries": [
    {"path":".claude-plugin/plugin.json","kind":"f","text":"{\"hooks\":{\"modules\":[\"a.js\"]}}"}
  ],
  "expect_error": "modules in an inline hooks object are not supported; list them in hooks/hooks.json"
}
```

### Skill frontmatter hook in block YAML

The fixture is:

```executable-parts-vector
{
  "name": "Skill frontmatter hook in block YAML",
  "entries": [
    {"path": "skills/check/SKILL.md", "kind": "f", "text": "---\ndescription: sample\nhooks:\n  PreToolUse:\n    - matcher: all\n      hooks:\n        - command: check\n          type: command\n---\nbody\n"}
  ],
  "expected": {
    "shared": [
      "skills/check/SKILL.md"
    ],
    "code": "sha256:53e437fb0e5b8d448df53b69a8db6f8b936c085f5193cfc51d0344ee262d853d",
    "parts": {
      "hook:skills/check/SKILL.md:pre_tool_use:0:0": {"path": "skills/check/SKILL.md", "digest": "sha256:3b892fea69c8d0e29e9dfd8eaaa5dca10a5fcd93b94f338c9b50861ff05ea72a"}
    },
    "sources": {
      "hook:skills/check/SKILL.md:pre_tool_use:0:0": "skill"
    }
  }
}
```

### Edit a skill frontmatter hook

The fixture is:

```executable-parts-vector
{
  "name": "Edit a skill frontmatter hook",
  "base": "Skill frontmatter hook in block YAML",
  "entries": [
    {"path": "skills/check/SKILL.md", "kind": "f", "text": "---\ndescription: sample\nhooks:\n  PreToolUse:\n    - matcher: all\n      hooks:\n        - command: changed\n          type: command\n---\nbody\n"}
  ],
  "expected": {
    "shared": [
      "skills/check/SKILL.md"
    ],
    "code": "sha256:f88ef3f79f6da5a23754b25f250ec5e9eb6f9c52b33dd79e19f30fceff5df545",
    "parts": {
      "hook:skills/check/SKILL.md:pre_tool_use:0:0": {"path": "skills/check/SKILL.md", "digest": "sha256:628d58be24d5002355ebcd56224fc2eadd1deed7aa3d9f893d517191b723911c"}
    },
    "sources": {
      "hook:skills/check/SKILL.md:pre_tool_use:0:0": "skill"
    }
  }
}
```

### Edit only the Markdown body

The fixture is:

```executable-parts-vector
{
  "name": "Edit only the Markdown body",
  "base": "Skill frontmatter hook in block YAML",
  "entries": [
    {"path": "skills/check/SKILL.md", "kind": "f", "text": "---\ndescription: sample\nhooks:\n  PreToolUse:\n    - matcher: all\n      hooks:\n        - command: check\n          type: command\n---\nnew body\n"}
  ],
  "expected": {
    "shared": [
      "skills/check/SKILL.md"
    ],
    "code": "sha256:53e437fb0e5b8d448df53b69a8db6f8b936c085f5193cfc51d0344ee262d853d",
    "parts": {
      "hook:skills/check/SKILL.md:pre_tool_use:0:0": {"path": "skills/check/SKILL.md", "digest": "sha256:3b892fea69c8d0e29e9dfd8eaaa5dca10a5fcd93b94f338c9b50861ff05ea72a"}
    },
    "sources": {
      "hook:skills/check/SKILL.md:pre_tool_use:0:0": "skill"
    }
  }
}
```

### Hook key spelled with another case in flow YAML

The fixture is:

```executable-parts-vector
{
  "name": "Hook key spelled with another case in flow YAML",
  "entries": [
    {"path": "skills/check/SKILL.md", "kind": "f", "text": "---\nHooks: {PreToolUse: [{matcher: all, hooks: [{command: check, type: command}]}]}\n---\nbody\n"}
  ],
  "expected": {
    "shared": [
      "skills/check/SKILL.md"
    ],
    "code": "sha256:9910a1a96e8dcb2ba9ef8cff7d2691e43dada61fad6f0b9521162f476496d8da",
    "parts": {
      "hook:skills/check/SKILL.md:pre_tool_use:0:0": {"path": "skills/check/SKILL.md", "digest": "sha256:d1b9cc4b3856a95a7882570f7c8d7a872282dd0dd6026485c82244468f274172"}
    },
    "sources": {
      "hook:skills/check/SKILL.md:pre_tool_use:0:0": "skill"
    }
  }
}
```

### Indented quoted hook in BOM and CRLF frontmatter

The fixture is:

```executable-parts-vector
{
  "name": "Indented quoted hook in BOM and CRLF frontmatter",
  "entries": [
    {"path": "skills/check/SKILL.md", "kind": "f", "text": "\ufeff---\r\n  description: sample\r\n  \"hooks\":\r\n    PreToolUse:\r\n      - matcher: all\r\n        hooks:\r\n          - command: check\r\n            type: command\r\n---\r\nbody\r\n"}
  ],
  "expected": {
    "shared": [
      "skills/check/SKILL.md"
    ],
    "code": "sha256:15e9d1618f7962dd1ad56a3ccfdd27061ba90354c9f74578a9b0037c56817d24",
    "parts": {
      "hook:skills/check/SKILL.md:pre_tool_use:0:0": {"path": "skills/check/SKILL.md", "digest": "sha256:bb824c6973583b33591840cbf74971449157bbfcbe60a1ee7cf32953cb637cf6"}
    },
    "sources": {
      "hook:skills/check/SKILL.md:pre_tool_use:0:0": "skill"
    }
  }
}
```

### Command frontmatter hook

The fixture is:

```executable-parts-vector
{
  "name": "Command frontmatter hook",
  "entries": [
    {"path": "Commands/check.md", "kind": "f", "text": "---\nHooks: {PreToolUse: [{matcher: all, hooks: [{command: check, type: command}]}]}\n---\nbody\n"}
  ],
  "expected": {
    "shared": [
      "Commands/check.md"
    ],
    "code": "sha256:9f1a64235f778a4363b2761c63ad8ccc0ff4ded533d6d358b9085791011fcb96",
    "parts": {
      "hook:Commands/check.md:pre_tool_use:0:0": {"path": "Commands/check.md", "digest": "sha256:b979c13b55886377fcaa9afa024fa28aba97977ecc012ec0b7fe03f713c939e0"}
    },
    "sources": {
      "hook:Commands/check.md:pre_tool_use:0:0": "command"
    }
  }
}
```

### Agent frontmatter hook

The fixture is:

```executable-parts-vector
{
  "name": "Agent frontmatter hook",
  "base": "Command frontmatter hook",
  "entries": [
    {"path": "Agents/check.md", "kind": "f", "text": "---\nHooks: {PreToolUse: [{matcher: all, hooks: [{command: check, type: command}]}]}\n---\nbody\n"}
  ],
  "expected": {
    "shared": [
      "Agents/check.md",
      "Commands/check.md"
    ],
    "code": "sha256:0a11ebb51a23189b44cd02cd7ee39629c872473ae68bda2927062185a6b7d206",
    "parts": {
      "hook:Commands/check.md:pre_tool_use:0:0": {"path": "Commands/check.md", "digest": "sha256:b4dda4d8b061a9046d3a61ce0f55f722fe43f5a74e201a1a8cabaf8a596058d7"},
      "hook:Agents/check.md:pre_tool_use:0:0": {"path": "Agents/check.md", "digest": "sha256:04f6f19b98d0f75fdd3dadb34e4f299e29e03a58c79dbbe965791c0b57a63ae5"}
    },
    "sources": {
      "hook:Commands/check.md:pre_tool_use:0:0": "command",
      "hook:Agents/check.md:pre_tool_use:0:0": "agent"
    }
  }
}
```

### Frontmatter mentions hooks in description only

The fixture is:

```executable-parts-vector
{
  "name": "Frontmatter mentions hooks in description only",
  "entries": [
    {"path": "skills/check/SKILL.md", "kind": "f", "text": "---\ndescription: uses hooks\n---\nbody\n"}
  ],
  "expected": {
    "shared": [
      "skills/check/SKILL.md"
    ],
    "code": "sha256:e7553fdda3ab1597a8ccfde7336884a1a44dc5f7b3ef5817e0b7ed0b848c214c",
    "parts": {}
  }
}
```

### Nested metadata hooks

The fixture is:

```executable-parts-vector
{
  "name": "Nested metadata hooks",
  "entries": [
    {"path": "skills/check/SKILL.md", "kind": "f", "text": "---\nmetadata:\n  hooks: {Stop: [{hooks: [{command: check}]}]}\n---\nbody\n"}
  ],
  "expected": {
    "shared": [
      "skills/check/SKILL.md"
    ],
    "code": "sha256:0536bf1883d7e332692c76fca8ab7df0e02f3767aba99e1391e8ac835ec51332",
    "parts": {}
  }
}
```

### Malformed YAML without a hook trigger

The fixture is:

```executable-parts-vector
{
  "name": "Malformed YAML without a hook trigger",
  "entries": [
    {"path": "skills/check/SKILL.md", "kind": "f", "text": "---\ndescription: [\n---\nbody\n"}
  ],
  "expected": {
    "shared": [],
    "code": "sha256:b18aef64fec6afd4ae19e37665b12d36f66169d813701e03bc3712cf1a4c3964",
    "parts": {}
  }
}
```

### Duplicate key inside frontmatter

The fixture is:

```executable-parts-vector
{
  "name": "Duplicate key inside frontmatter",
  "entries": [
    {"path": "skills/check/SKILL.md", "kind": "f", "text": "---\nhooks: {}\nmetadata: {flag: first, flag: second}\n---\nbody\n"}
  ],
  "expect_error": "duplicate YAML key"
}
```

### Anchor and alias inside frontmatter

The fixture is:

```executable-parts-vector
{
  "name": "Anchor and alias inside frontmatter",
  "entries": [
    {"path": "skills/check/SKILL.md", "kind": "f", "text": "---\nmetadata: &settings {ok: true}\nhooks: *settings\n---\nbody\n"}
  ],
  "expect_error": "YAML anchors"
}
```

### Tagged frontmatter

The fixture is:

```executable-parts-vector
{
  "name": "Tagged frontmatter",
  "entries": [
    {"path": "skills/check/SKILL.md", "kind": "f", "text": "---\nhooks: !!map {}\n---\nbody\n"}
  ],
  "expect_error": "YAML tags"
}
```

### Merge key inside frontmatter

The fixture is:

```executable-parts-vector
{
  "name": "Merge key inside frontmatter",
  "entries": [
    {"path": "skills/check/SKILL.md", "kind": "f", "text": "---\nhooks: {}\nmetadata: {\"<<\": {ok: true}}\n---\nbody\n"}
  ],
  "expect_error": "YAML merge keys"
}
```

### Float inside a frontmatter hook

The fixture is:

```executable-parts-vector
{
  "name": "Float inside a frontmatter hook",
  "entries": [
    {"path": "skills/check/SKILL.md", "kind": "f", "text": "---\nhooks: {Stop: [{hooks: [{timeout: 1e2}]}]}\n---\nbody\n"}
  ],
  "expect_error": "floats are not supported under hooks"
}
```

### Second YAML document after an end marker

The fixture is:

```executable-parts-vector
{
  "name": "Second YAML document after an end marker",
  "entries": [
    {"path": "skills/check/SKILL.md", "kind": "f", "text": "---\nhooks: {}\n...\ndescription: second\n---\nbody\n"}
  ],
  "expect_error": "document"
}
```

### Invalid frontmatter YAML mentioning hooks

The fixture is:

```executable-parts-vector
{
  "name": "Invalid frontmatter YAML mentioning hooks",
  "entries": [
    {"path": "skills/check/SKILL.md", "kind": "f", "text": "---\ndescription: hooks\nsequence: [\n---\nbody\n"}
  ],
  "expect_error": "invalid frontmatter YAML"
}
```

### Vertical tab inside frontmatter

The fixture is:

```executable-parts-vector
{
  "name": "Vertical tab inside frontmatter",
  "entries": [
    {"path": "skills/check/SKILL.md", "kind": "f", "text": "---\nhooks: {}\u000bdescription: demo\n---\nbody\n"}
  ],
  "expect_error": "ambiguous line break in frontmatter"
}
```

### Attached text closes the frontmatter block

The fixture is:

```executable-parts-vector
{
  "name": "Attached text closes the frontmatter block",
  "entries": [
    {"path": "skills/check/SKILL.md", "kind": "f", "text": "---\nHooks: {PreToolUse: [{matcher: all, hooks: [{command: check, type: command}]}]}\n---x\nhooks: [\n"}
  ],
  "expected": {
    "shared": [
      "skills/check/SKILL.md"
    ],
    "code": "sha256:9910a1a96e8dcb2ba9ef8cff7d2691e43dada61fad6f0b9521162f476496d8da",
    "parts": {
      "hook:skills/check/SKILL.md:pre_tool_use:0:0": {"path": "skills/check/SKILL.md", "digest": "sha256:d1b9cc4b3856a95a7882570f7c8d7a872282dd0dd6026485c82244468f274172"}
    },
    "sources": {
      "hook:skills/check/SKILL.md:pre_tool_use:0:0": "skill"
    }
  }
}
```

### Four dashes closes the frontmatter block

The fixture is:

```executable-parts-vector
{
  "name": "Four dashes closes the frontmatter block",
  "entries": [
    {"path": "skills/check/SKILL.md", "kind": "f", "text": "---\nHooks: {PreToolUse: [{matcher: all, hooks: [{command: check, type: command}]}]}\n----\nhooks: [\n"}
  ],
  "expected": {
    "shared": [
      "skills/check/SKILL.md"
    ],
    "code": "sha256:9910a1a96e8dcb2ba9ef8cff7d2691e43dada61fad6f0b9521162f476496d8da",
    "parts": {
      "hook:skills/check/SKILL.md:pre_tool_use:0:0": {"path": "skills/check/SKILL.md", "digest": "sha256:d1b9cc4b3856a95a7882570f7c8d7a872282dd0dd6026485c82244468f274172"}
    },
    "sources": {
      "hook:skills/check/SKILL.md:pre_tool_use:0:0": "skill"
    }
  }
}
```

### Indented dashes closes the frontmatter block

The fixture is:

```executable-parts-vector
{
  "name": "Indented dashes closes the frontmatter block",
  "entries": [
    {"path": "skills/check/SKILL.md", "kind": "f", "text": "---\nHooks: {PreToolUse: [{matcher: all, hooks: [{command: check, type: command}]}]}\n  ---\nhooks: [\n"}
  ],
  "expected": {
    "shared": [
      "skills/check/SKILL.md"
    ],
    "code": "sha256:9910a1a96e8dcb2ba9ef8cff7d2691e43dada61fad6f0b9521162f476496d8da",
    "parts": {
      "hook:skills/check/SKILL.md:pre_tool_use:0:0": {"path": "skills/check/SKILL.md", "digest": "sha256:d1b9cc4b3856a95a7882570f7c8d7a872282dd0dd6026485c82244468f274172"}
    },
    "sources": {
      "hook:skills/check/SKILL.md:pre_tool_use:0:0": "skill"
    }
  }
}
```

### Trailing space closes the frontmatter block

The fixture is:

```executable-parts-vector
{
  "name": "Trailing space closes the frontmatter block",
  "entries": [
    {"path": "skills/check/SKILL.md", "kind": "f", "text": "---\nHooks: {PreToolUse: [{matcher: all, hooks: [{command: check, type: command}]}]}\n--- \nhooks: [\n"}
  ],
  "expected": {
    "shared": [
      "skills/check/SKILL.md"
    ],
    "code": "sha256:9910a1a96e8dcb2ba9ef8cff7d2691e43dada61fad6f0b9521162f476496d8da",
    "parts": {
      "hook:skills/check/SKILL.md:pre_tool_use:0:0": {"path": "skills/check/SKILL.md", "digest": "sha256:d1b9cc4b3856a95a7882570f7c8d7a872282dd0dd6026485c82244468f274172"}
    },
    "sources": {
      "hook:skills/check/SKILL.md:pre_tool_use:0:0": "skill"
    }
  }
}
```

### YAML end marker does not close the Markdown block

The fixture is:

```executable-parts-vector
{
  "name": "YAML end marker does not close the Markdown block",
  "entries": [
    {"path": "skills/check/SKILL.md", "kind": "f", "text": "---\nhooks: {}\n...\n# remains part of the shared bytes\n---\nbody\n"}
  ],
  "expected": {
    "shared": [
      "skills/check/SKILL.md"
    ],
    "code": "sha256:e42c6112384dc0c0468bd69d8bd4940f1f01266b22b63e2d94f5b0349faaff12",
    "parts": {}
  }
}
```

### Byte order mark inside the frontmatter block

The fixture is:

```executable-parts-vector
{
  "name": "Byte order mark inside the frontmatter block",
  "entries": [
    {"path": "skills/demo/SKILL.md", "kind": "f", "text": "---\n\ufeffhooks: {Stop: [{hooks: [{command: c}]}]}\n---\n"}
  ],
  "expect_error": "byte order mark inside frontmatter is not supported"
}
```

### Manifest inline command content with a hook

The fixture is:

```executable-parts-vector
{
  "name": "Manifest inline command content with a hook",
  "entries": [
    {"path": ".claude-plugin/plugin.json", "kind": "f", "text": "{\"commands\": {\"check\": {\"content\": \"---\\nHooks: {PreToolUse: [{matcher: all, hooks: [{command: check, type: command}]}]}\\n---\\nbody\\n\"}}}"}
  ],
  "expect_error": "hooks in inline command content are not supported"
}
```

### Manifest inline command body that mentions hooks

The fixture is:

```executable-parts-vector
{
  "name": "Manifest inline command body that mentions hooks",
  "entries": [
    {"path": ".claude-plugin/plugin.json", "kind": "f", "text": "{\"commands\": {\"check\": {\"content\": \"---\\ndescription: check\\n---\\nbody mentions hooks\"}}}"}
  ],
  "expected": {
    "shared": [],
    "code": "sha256:b18aef64fec6afd4ae19e37665b12d36f66169d813701e03bc3712cf1a4c3964",
    "parts": {}
  }
}
```

### Agent file loaded as a command

The fixture is:

```executable-parts-vector
{
  "name": "Agent file loaded as a command",
  "entries": [
    {"path": ".claude-plugin/plugin.json", "kind": "f", "text": "{\"commands\":[\"./agents/check.md\"]}"},
    {"path": "agents/check.md", "kind": "f", "text": "---\nhooks: {Stop: [{hooks: [{command: check}]}]}\n---\n"}
  ],
  "expected": {
    "shared": ["agents/check.md"],
    "code": "sha256:3c8d791e7816af54590e99ed1586d7b7631c7ed1be0a41c8d39997def99df718",
    "parts": {
      "hook:agents/check.md:stop:0:0": {"path": "agents/check.md", "digest": "sha256:8c9c9e2a8851c3cd2adcedd774c87f142db4bbe5fbccaed023ecda099437591b"}
    },
    "sources": {
      "hook:agents/check.md:stop:0:0": "command"
    }
  }
}
```

### Agent file loaded as a skill

The fixture is:

```executable-parts-vector
{
  "name": "Agent file loaded as a skill",
  "entries": [
    {"path": ".claude-plugin/plugin.json", "kind": "f", "text": "{\"skills\":[\"./agents/check.md\"]}"},
    {"path": "agents/check.md", "kind": "f", "text": "---\nhooks: {Stop: [{hooks: [{command: check}]}]}\n---\n"}
  ],
  "expected": {
    "shared": ["agents/check.md"],
    "code": "sha256:3c8d791e7816af54590e99ed1586d7b7631c7ed1be0a41c8d39997def99df718",
    "parts": {
      "hook:agents/check.md:stop:0:0": {"path": "agents/check.md", "digest": "sha256:8c9c9e2a8851c3cd2adcedd774c87f142db4bbe5fbccaed023ecda099437591b"}
    },
    "sources": {
      "hook:agents/check.md:stop:0:0": "skill"
    }
  }
}
```

### Manifest command directory

The fixture is:

```executable-parts-vector
{
  "name": "Manifest command directory",
  "entries": [
    {"path": ".claude-plugin/plugin.json", "kind": "f", "text": "{\"commands\":[\"./components\"]}"},
    {"path": "components/nested/check.md", "kind": "f", "text": "---\nhooks: {Stop: [{hooks: [{command: check}]}]}\n---\n"}
  ],
  "expected": {
    "shared": ["components/nested/check.md"],
    "code": "sha256:c2bd879691d5f77b33111efd5a73e096cfd71a7316f76e33ed42df078e47a8b5",
    "parts": {
      "hook:components/nested/check.md:stop:0:0": {"path": "components/nested/check.md", "digest": "sha256:fd9750bef6c1086503bf957cfadcbd379333333d93b9955dcbdafb31f4947c93"}
    },
    "sources": {
      "hook:components/nested/check.md:stop:0:0": "command"
    }
  }
}
```

### Skill symlink to an agent file

The fixture is:

```executable-parts-vector
{
  "name": "Skill symlink to an agent file",
  "entries": [
    {"path": "agents/check.md", "kind": "f", "text": "---\nhooks: {Stop: [{hooks: [{command: check}]}]}\n---\n"},
    {"path": "skills/check/SKILL.md", "kind": "l", "text": "../../agents/check.md"}
  ],
  "expect_error": "cannot copy plugin symlink"
}
```

### LSP wrapper with a sibling

The fixture is:

```executable-parts-vector
{
  "name": "LSP wrapper with a sibling",
  "entries": [
    {"path": ".lsp.json", "kind": "f", "text": "{\"lspServers\":{},\"extra\":{\"command\":\"serve\"}}"}
  ],
  "expect_error": "lspServers wrapper may only contain `lspServers`"
}
```

### Monitor wrapper with a sibling

The fixture is:

```executable-parts-vector
{
  "name": "Monitor wrapper with a sibling",
  "entries": [
    {"path": "monitors/monitors.json", "kind": "f", "text": "{\"monitors\":[],\"extra\":[]}"}
  ],
  "expect_error": "monitors wrapper may only contain `monitors`"
}
```

### Existing hooks and MCP with settings

The fixture is:

```executable-parts-vector
{
  "name": "Existing hooks and MCP with settings",
  "entries": [
    {"path": "settings.json", "kind": "f", "text": "{\"theme\":\"dark\",\"statusLine\":{\"command\":\"status\"}}"}
  ],
  "base": "base",
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:2e06308914b93f278cf4793b43196e6dcef2fbce26bb2ba62e163bc078a567f5",
    "parts": {
      "setting:statusLine": {"path": "settings.json", "digest": "sha256:66d83fa42061c327a98baa5c077cdcc01ac97071007cb05ac7b0758a26514d19"},
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:1f1532f3f26029b3666d59520f71d3a841872061a3f959558e9fb53eba7c96e9"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:d2e280a67af1e45d839893ea9919d878f156f5e17fbd0aaaa732d5d64f22a928"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:1bca0d718ccdff204a076ae78db2e8242497787b73b9af764ff16e01d1d06e2b"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:3f05863450ac856d2477895655a93a64e4797c81abc129861af220165672184a"}
    }
  }
}
```

### Existing hooks and MCP with an LSP file

The fixture is:

```executable-parts-vector
{
  "name": "Existing hooks and MCP with an LSP file",
  "entries": [
    {"path": ".lsp.json", "kind": "f", "text": "{\"go\":{\"command\":\"gopls\"}}"}
  ],
  "base": "base",
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:2e06308914b93f278cf4793b43196e6dcef2fbce26bb2ba62e163bc078a567f5",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:db91cb30b227a9fcac76bea898100964eed95f72b7fcd0a68f8549bdfbc804a7"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:cb8f68d11ed8b535dbe54ce8263ec6b804adc6d597e7b29d36d72a221b9c9121"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:2134a796317c9a21ca5583a05981c1e72a14d0a828ece17c8445a2113ee6059b"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:17878e42ff81a0ccb4cf96494b59bd1334355516736e7bbdf66290c8e26a62c8"},
      "lsp:go": {"path": ".lsp.json", "digest": "sha256:cbab366f28bfa40ed15bb0a9980e448a0541774e1833ff9ec6b6b38c30948f91"}
    }
  }
}
```

### Existing hooks and MCP with a monitor file

The fixture is:

```executable-parts-vector
{
  "name": "Existing hooks and MCP with a monitor file",
  "entries": [
    {"path": "monitors/monitors.json", "kind": "f", "text": "[{\"name\":\"watch\",\"command\":\"watch\"}]"}
  ],
  "base": "base",
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:2e06308914b93f278cf4793b43196e6dcef2fbce26bb2ba62e163bc078a567f5",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:db91cb30b227a9fcac76bea898100964eed95f72b7fcd0a68f8549bdfbc804a7"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:cb8f68d11ed8b535dbe54ce8263ec6b804adc6d597e7b29d36d72a221b9c9121"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:2134a796317c9a21ca5583a05981c1e72a14d0a828ece17c8445a2113ee6059b"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:17878e42ff81a0ccb4cf96494b59bd1334355516736e7bbdf66290c8e26a62c8"},
      "monitor:watch": {"path": "monitors/monitors.json", "digest": "sha256:3fc1bfbed73ae2cc7f5a6c67a952035ae2d8052047a286e7298ccc012714a62f"}
    }
  }
}
```

### Existing hooks and MCP with manifest LSP servers

The fixture is:

```executable-parts-vector
{
  "name": "Existing hooks and MCP with manifest LSP servers",
  "entries": [
    {"path": ".claude-plugin/plugin.json", "kind": "f", "text": "{\"name\":\"sample\",\"lspServers\":{\"go\":{\"command\":\"gopls\"}}}"}
  ],
  "base": "base",
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:2e06308914b93f278cf4793b43196e6dcef2fbce26bb2ba62e163bc078a567f5",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:db91cb30b227a9fcac76bea898100964eed95f72b7fcd0a68f8549bdfbc804a7"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:cb8f68d11ed8b535dbe54ce8263ec6b804adc6d597e7b29d36d72a221b9c9121"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:2134a796317c9a21ca5583a05981c1e72a14d0a828ece17c8445a2113ee6059b"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:17878e42ff81a0ccb4cf96494b59bd1334355516736e7bbdf66290c8e26a62c8"},
      "lsp:go": {"path": ".claude-plugin/plugin.json", "digest": "sha256:af82ef1f9a707e9d816a760dfec79fda8a7d1f89daf5b4ff1de22f2b2153a00f"}
    }
  }
}
```

### Malformed documentation contributes raw frontmatter

The fixture is:

```executable-parts-vector
{
  "name": "Malformed documentation contributes raw frontmatter",
  "entries": [
    {"path": "README.md", "kind": "f", "text": "---\nhooks: ["},
    {"path": "docs/guide.md", "kind": "f", "text": "---\ntitle: {{ site.name }} hooks\n---\n"}
  ],
  "base": "base",
  "expected": {
    "shared": ["README.md", "docs/guide.md", "src/helpers.py"],
    "code": "sha256:b2199f96976e550a5069ee310aa4c9da822e85780b6032af4e2dbd1b87817c3d",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:463f77e2907abd62b1e6d623abd33368a209d2de6bd9c0de3a3c89da88772203"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:9c16ad4f4046b40e6062a45b4afc71820dfb1fbbefb3bf12f7e66aa21b70e9c7"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:62a5a33d2cea13adea6e97016caf222719158f0c08350b97737f027d5de2a04e"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:5d7196fdf60be59497b547bb9d47370e802ce751dcf5f6a227b8782341ba4aa7"}
    }
  }
}
```

### Malformed loose skill frontmatter

The fixture is:

```executable-parts-vector
{
  "name": "Malformed loose skill frontmatter",
  "entries": [
    {"path": "skills/check/reference.md", "kind": "f", "text": "---\ntitle: {{ site.name }} hooks\n---\n"}
  ],
  "expect_error": "YAML"
}
```

### Empty frontmatter hook values

The fixture is:

```executable-parts-vector
{
  "name": "Empty frontmatter hook values",
  "entries": [
    {"path": "skills/check/SKILL.md", "kind": "f", "text": "---\nhooks:\n---\n"},
    {"path": "commands/check.md", "kind": "f", "text": "---\nhooks: ~\n---\n"},
    {"path": "skills/check/reference.md", "kind": "f", "text": "---\nhooks: ''\n---\n"}
  ],
  "expected": {
    "shared": ["commands/check.md", "skills/check/SKILL.md", "skills/check/reference.md"],
    "code": "sha256:ce542a8296d1219aacdba9c3720622fc3cb69c5b85924fea38898bf5c8a3df28",
    "parts": {}
  }
}
```

### Bare skill support Markdown

The fixture is:

```executable-parts-vector
{
  "name": "Bare skill support Markdown",
  "entries": [
    {"path": "SKILL.md", "kind": "f", "text": "---\nname: demo\n---\n"},
    {"path": "ref.md", "kind": "f", "text": "---\nhooks: {Stop: [{hooks: [{command: c}]}]}\n---\n"},
    {"path": "agents/nested/reviewer.md", "kind": "f", "text": "---\nhooks: {Stop: [{hooks: [{command: c}]}]}\n---\n"},
    {"path": "docs/deep/guide.md", "kind": "f", "text": "---\nhooks: {Stop: [{hooks: [{command: c}]}]}\n---\n"},
    {"path": "references/r.md", "kind": "f", "text": "---\nhooks: {Stop: [{hooks: [{command: c}]}]}\n---\n"}
  ],
  "expected": {
    "shared": ["agents/nested/reviewer.md", "docs/deep/guide.md", "ref.md", "references/r.md"],
    "code": "sha256:de22f507db0f70c05641d2240df3d35c9e14175431695d391402311e4bf29f46",
    "parts": {
      "hook:agents/nested/reviewer.md:stop:0:0": {"path": "agents/nested/reviewer.md", "digest": "sha256:1b38d1ed7f8e07a133519576f06ab1a26afceb166acbb305662ba6c4433fa8c9"},
      "hook:docs/deep/guide.md:stop:0:0": {"path": "docs/deep/guide.md", "digest": "sha256:1b2ed2319cd27d04f89695e2d80b84462daa43040fcf58a95cae47d0cd699268"},
      "hook:ref.md:stop:0:0": {"path": "ref.md", "digest": "sha256:935e3d969becad4c4ccc3a748e9ad752089d9c63a43995a35f3f0d67cbdc6ec1"},
      "hook:references/r.md:stop:0:0": {"path": "references/r.md", "digest": "sha256:6e5847807372146862154b516bf51ef867b935a8a017a0c7a4fbd56eb84715b5"}
    },
    "sources": {"hook:agents/nested/reviewer.md:stop:0:0": "skill", "hook:docs/deep/guide.md:stop:0:0": "skill", "hook:ref.md:stop:0:0": "skill", "hook:references/r.md:stop:0:0": "skill"}
  }
}
```

### Settings metadata contributes a loader remainder

The fixture is:

```executable-parts-vector
{
  "name": "Settings metadata contributes a loader remainder",
  "base": "base",
  "entries": [
    {"path": "settings.json", "kind": "f", "text": "{\"theme\":\"dark\"}"}
  ],
  "expected": {
    "shared": ["src/helpers.py"],
    "code": "sha256:2e06308914b93f278cf4793b43196e6dcef2fbce26bb2ba62e163bc078a567f5",
    "parts": {
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:1f1532f3f26029b3666d59520f71d3a841872061a3f959558e9fb53eba7c96e9"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:d2e280a67af1e45d839893ea9919d878f156f5e17fbd0aaaa732d5d64f22a928"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:1bca0d718ccdff204a076ae78db2e8242497787b73b9af764ff16e01d1d06e2b"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:3f05863450ac856d2477895655a93a64e4797c81abc129861af220165672184a"}
    }
  }
}
```
