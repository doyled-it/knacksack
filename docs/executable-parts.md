# Executable part digests

<!-- diataxis: reference -->

Knacksack hashes each hook and MCP server using its own definition, extra
loader fields, and the package's shared code. A hook definition edit affects
that hook. A shared code edit affects every part in the package.

## Loaders and part IDs

| Loader | Parts it defines |
| --- | --- |
| `hooks/hooks.json` and files named by `hooks` | Groups under the `hooks` key |
| `.mcp.json`, `.codex-mcp.json`, and files named by `mcpServers` | Servers under `mcpServers`, or a bare map of servers |
| `.claude-plugin/plugin.json` and `.codex-plugin/plugin.json` | Inline `hooks` and `mcpServers`, or references to their files |

Match loader paths case-insensitively and use the tree's spelling in hook
IDs. References must resolve to files inside the package. An unreadable
loader, two entries that match one loader path, a missing referenced loader,
or conflicting handlers for the same hook ID is an error. Loader files may
be at most 1 MiB. The JSON reader strips a leading UTF-8 BOM and rejects
duplicate keys at every depth.

Hook IDs use `<file>:<event in snake_case>:<group index>:<hook index>`. Both
indices start at zero. An MCP server's ID is its server name. A hook's
definition is an object with keys `event`, `group`, and `hook`. The value of
`event` is the original event spelling. The value of `group` contains the
group's fields except its `hooks` array. The value of `hook` is the handler
object. An MCP server's definition is its server object. When several
loaders define the same server name, one part covers all definitions. Its
definition is a JSON array of `[loader path, definition]` pairs sorted by UTF-8
loader path. Hook entries with the same ID must agree on the command and
handler type. Their distinct definitions use the same array form. The
reported definition path is the first loader path.

## Shared code and extra loader fields

Shared code includes every entry except the regular files in this table.
Executable-bit files and symlinks always contribute their entry kind and
original bytes to the shared code. A relative symlink that resolves inside
the package also includes the full contents of its target, even if the target
would otherwise be excluded. A directory target includes every entry below it.
Links with outside or unresolved targets contribute only their own bytes.

| Excluded regular files | Matching |
| --- | --- |
| `ks.toml` | Package root, case-insensitive. Declared powers have their own digest. |
| Loaders | The paths that discovery reads. Extra fields are included separately. |
| `.claude-plugin/marketplace.json`, `.agents/plugins/marketplace.json` | Package-relative path, case-insensitive |
| `md mdx rst adoc png jpg jpeg gif svg webp ico pdf` | Extension, case-insensitive |
| `LICENSE`, `COPYING`, `NOTICE`, `AUTHORS`, `CHANGELOG`, `README` | Case-insensitive base name, with an optional suffix starting with a hyphen or underscore and containing only ASCII letters, digits, hyphens and underscores. A single `md`, `mdx`, `txt`, `rst` or `adoc` extension is allowed. |
| `.gitignore`, `.gitattributes`, `.editorconfig` | Base name, case-insensitive |

For Markdown frontmatter containing the substring `hooks` in any case,
include the raw bytes between the opening and closing `---` lines. The
opening line may start with a UTF-8 BOM and may have trailing whitespace.
The first later line that trims to `---` closes the block. Command Markdown body shell lines and
frontmatter keys such as `allowed-tools` remain under the agent's tool prompts.
Files outside the package tree are outside the checksum.

A hook loader contributes all top-level fields except `hooks`. A wrapped
MCP loader contributes all top-level fields except `mcpServers`, and a bare
MCP loader contributes no extra fields. A plugin manifest contributes every
field except `hooks`, `mcpServers`, `name`, `version`, `description`,
`author`, `homepage`, `repository`, `license`, `keywords`, `interface`,
`skills`, `commands`, `agents`, and `dependencies`. Fields such as `lspServers` and `monitors`
contribute to every part. Empty extra-field objects contribute no bytes.

## Byte layout

Hash the shared code using the [exec checksum domain](checksum.md). Start the
part's SHA-256 stream with `knacksack-part-v1\0` including the NUL. Append
each field with its unsigned, 64-bit big-endian byte length.

| Field | Encoding |
| --- | --- |
| Kind | ASCII `hook` or `mcp` |
| Part ID | UTF-8 |
| Definition | Canonical JSON |
| Loader path and extra fields | For each nonempty object in UTF-8 loader path order, append two fields. The first is the UTF-8 path and the second is the canonical JSON object. |
| Shared code digest | The raw 32 bytes of the exec checksum |

Canonical JSON sorts object keys by UTF-8 bytes, preserves array order, and
writes no whitespace between tokens. It encodes quotes and backslashes as
`\"` and `\\`, and characters U+0000 through U+001F as lowercase
`\u00xx` escapes. Other characters use their UTF-8 bytes. Numbers use decimal
signed 64-bit integers. Decimals, exponent notation, and `-0` are errors
in part definitions and loader remainders. Inert manifest fields can contain
noninteger numbers.

## Known re-ask causes

- Other agents’ manifests, such as `.cursor-plugin/plugin.json`, `gemini-extension.json` and `.hermes-plugin/plugin.yaml`, stay in the code set. A version bump in one of them alone re-asks every part of the package.

## Test vectors

Each vector gives its input entries and expected code and part digests or
an expected error. A vector with a `base` starts with that earlier vector's
entries. Its own entries replace paths of the same name, and `remove` drops
paths from the base. The Rust integration tests and the
[Python reference](checksum-reference.py) both check these vectors.

### Base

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:089909e0ad64d0492e613398068b6ed65aef76df9c470ad16603cc0efdcb3934"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:7ac8461f2532514e1cea519a5bfe4d314f3880b0e00c3df5f052aab2e6dfbab6"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:7a219d74d422de2822962c56ef9188bdbbd3a29b5d6dec338c8bbb5c11ed740f"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:f3026236d57f36dcea4c4ad242fcd0770d27bf827e4b491060d35b58bee91020"}
    }
  }
}
```

### Hook-only edit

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:2255f5f398f46385418c4486d06ddb637b03106528894211f157a07242caa30f"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:7ac8461f2532514e1cea519a5bfe4d314f3880b0e00c3df5f052aab2e6dfbab6"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:7a219d74d422de2822962c56ef9188bdbbd3a29b5d6dec338c8bbb5c11ed740f"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:f3026236d57f36dcea4c4ad242fcd0770d27bf827e4b491060d35b58bee91020"}
    }
  }
}
```

### MCP-only edit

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:089909e0ad64d0492e613398068b6ed65aef76df9c470ad16603cc0efdcb3934"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:7ac8461f2532514e1cea519a5bfe4d314f3880b0e00c3df5f052aab2e6dfbab6"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:c9f65b4285dd2625e8ae489f247a85ad57f6c7f64bf1d858a4d8696887b421b2"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:f3026236d57f36dcea4c4ad242fcd0770d27bf827e4b491060d35b58bee91020"}
    }
  }
}
```

### Shared helper edit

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:5613361a6539fb20397266e08f21bcd7b350265b11128a4841d14ecae93c8712"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:107e0886c8097c580dbf42f1bc306f94385c7db321e29f2db1462ae77b91ae44"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:b1bc49462a32dee5ff8097235e2d5ef99f2ac49ef7666cf23b9ab00e892d8c8f"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:1fc7fe78146b9e696fcbe6a5d796ef4309ba9af96b74e37165557ffb8df77235"}
    }
  }
}
```

### Inline plugin parts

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
      "hook:.codex-plugin/plugin.json:session_start:0:0": {"path": ".codex-plugin/plugin.json", "digest": "sha256:4309377343b7408db500f18f114e9ee69c9e53ed33503aa7c8366356f8e5b3d9"},
      "mcp:inline": {"path": ".codex-plugin/plugin.json", "digest": "sha256:93d1d5790dd2fccb27529194d942cc6702942d057855eb25d10ed75c296b042a"}
    }
  }
}
```

### Bare MCP loader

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:089909e0ad64d0492e613398068b6ed65aef76df9c470ad16603cc0efdcb3934"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:7ac8461f2532514e1cea519a5bfe4d314f3880b0e00c3df5f052aab2e6dfbab6"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:7a219d74d422de2822962c56ef9188bdbbd3a29b5d6dec338c8bbb5c11ed740f"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:f3026236d57f36dcea4c4ad242fcd0770d27bf827e4b491060d35b58bee91020"}
    }
  }
}
```

### Version and documentation edits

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:089909e0ad64d0492e613398068b6ed65aef76df9c470ad16603cc0efdcb3934"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:7ac8461f2532514e1cea519a5bfe4d314f3880b0e00c3df5f052aab2e6dfbab6"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:7a219d74d422de2822962c56ef9188bdbbd3a29b5d6dec338c8bbb5c11ed740f"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:f3026236d57f36dcea4c4ad242fcd0770d27bf827e4b491060d35b58bee91020"}
    }
  }
}
```

### Markdown frontmatter hook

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:7d1e3f00c7f3b7360436af072ffca14187a48de76fc31af0c2e3689fc6eb7bbd"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:b4b8a93b2eeaf2c72890bf55600b2a1809529bcd868fd13eb0e53064289f3c57"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:b80eddb0edd5afff1f17061ba820ce68cc0f7f7a9576e009b01ca56c85f84223"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:265ef8995869313172fbd9990bc0714d53c22ecd5a4f15ed1a1784e5dfc1524e"}
    }
  }
}
```

### Case-variant loader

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
      "hook:Hooks/Hooks.JSON:session_start:0:0": {"path": "Hooks/Hooks.JSON", "digest": "sha256:7c546c8d068f82ba759e0dbdf2340bcd798433e26b3f1d87d865339619dc219d"},
      "hook:Hooks/Hooks.JSON:session_start:0:1": {"path": "Hooks/Hooks.JSON", "digest": "sha256:10e0f64b4eff8fe8e883ef616108324c1be2c5d34b522da8fa54131ea0c59f9b"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:7a219d74d422de2822962c56ef9188bdbbd3a29b5d6dec338c8bbb5c11ed740f"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:f3026236d57f36dcea4c4ad242fcd0770d27bf827e4b491060d35b58bee91020"}
    }
  }
}
```

### Loader collision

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:47a1b396e4bd3141d21636ea979714fb3390548e129ca479f90728a9ed3dbc77"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:34683385e58996d1374714b0283cd404430cf031eb02bf0d07293fa8a2754659"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:02a8c53728a2a08f5f894f5333d52651cb5b7deed8f1e5a78645bc5a2c79abd4"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:fc5f93e48af1d90cd6c3b86aa5371dee9a8bfce4f50469b61043fd4d96b9e828"}
    }
  }
}
```

### UTF-8 order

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
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:3cacfb5880574ac76456a40474799d8b8f453f2a3493fb6e0d02b21eeeab995d"}
    }
  }
}
```

### Manifest and loader remainders

```executable-parts-vector
{
  "name": "manifest and loader remainders",
  "entries": [
    {"path": ".claude-plugin/plugin.json", "kind": "f", "text": "{\"name\":\"demo\",\"hooks\":\"./config/setup.json\",\"lspServers\":{\"ls\":{}}}"},
    {"path": "config/setup.json", "kind": "f", "text": "{\"hooks\":{\"SessionStart\":[{\"hooks\":[{}]}]},\"extra\":true}"},
    {"path": ".mcp.json", "kind": "f", "text": "{\"mcpServers\":{\"one\":{}},\"other\":[3,2,1]}"}
  ],
  "expected": {
    "shared": [],
    "code": "sha256:b18aef64fec6afd4ae19e37665b12d36f66169d813701e03bc3712cf1a4c3964",
    "parts": {
      "hook:config/setup.json:session_start:0:0": {"path": "config/setup.json", "digest": "sha256:f8a4dbc512b6cd0348a46380e0ff02a60dbf999c5eacb1e1b22a3dfb8ececf25"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:75285554577557baf947b1de230a5b0a420a9c7353d150478e6827ae93ac0f66"}
    }
  }
}
```

### BOM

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:089909e0ad64d0492e613398068b6ed65aef76df9c470ad16603cc0efdcb3934"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:7ac8461f2532514e1cea519a5bfe4d314f3880b0e00c3df5f052aab2e6dfbab6"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:7a219d74d422de2822962c56ef9188bdbbd3a29b5d6dec338c8bbb5c11ed740f"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:f3026236d57f36dcea4c4ad242fcd0770d27bf827e4b491060d35b58bee91020"}
    }
  }
}
```

### Missing loader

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:fb96fffb7748ce7c609d8804693afbe80a120188e930eff143dec331c69cf4ff"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:f8a110b331fe7edfece303519ff05c68c80a592aabe3aafc05103f1cf9c9f1bd"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:b7002896b3930d86af77a16b6339a3af2db60a2890ecc229abbbc7e2d0b804e1"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:fb09a0e889d6659227b93f731448dcc3392e8c5c978e3781ee91a7734244301d"}
    }
  }
}
```

### Requirements file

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:bdfd1886129fe59b3ef920e0fe31ae55e09b6a4e3180de619bdcc52e75589577"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:10f9578657b31d4b93866a9eeafa928b73152446201cf8ea45c22381bce71333"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:4aa4e841227041f6a06c9acaca9b5536be72def768653f94ed8ead3dd96d1b55"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:3315b6a244d99fc173f82349ec7e07fc1cee7202abbf61e8dfb202bb572af58e"}
    }
  }
}
```

### Requirements file edit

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:7f904fa5aa12f6dcb6c2600b1f2f2d246ff0fa6bdec10b9935c5b3d54db0c5e4"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:b25aa6465780d445df6ab80423642539d89b18f35913da659440d0332bb6f90a"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:a0290b4744454bb94675f868d9790c1fba3fbe88922a210ab82e6cc54b83544d"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:35e9e22954658f711a4a98080834d14243a5362280384f6c1a81770195b63368"}
    }
  }
}
```

### Symlink to notes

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:d934bb44ffb375bceaba07f184440155dfc33002f7e11d8e92efc926b068e3e4"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:ced544d00d35e84ac635694446c9f91513b3a42e53e669f9e21ee3927cd4fa33"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:aabe443fa46f70776958eb7f5641efbeea7ef862e13e906a52198d392f126168"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:4af304c030812e7ecdb237d7b8130f277404cb5d8e9c5c3bbae338d3bdb853f9"}
    }
  }
}
```

### Symlink target edit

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:a93d598ee82d335fbe75f9051cd8ba5e7875bcda49fd469672b197925d7c6bd7"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:07a1b6fb59a2be56a4eb3e232eeab2dd52ea8c055e0a9129b41ce35f1bee0fd0"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:f04f04d0892be2c36d52f1204ee5d60e3ce8045558bf42c17918d466e05d49e9"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:ab20a533caf4c51c3112d516adedea687e72b70fcf81f9181d92dc7b63e31891"}
    }
  }
}
```

### Symlink to inert files via a directory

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:883ea4e82d4d55507095a5b69e84d1e9edf8444db3ecafbcad84ed4ee88ca4e1"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:b6298a4067cd8b8f8ffee8699e26f62284b0e2ec0103a2554a07d2f0c15aedd9"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:d1802481f72fb0b8d8bf3a6f2a996ef9d156387743db6ba6fde9b9b4b591a90e"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:92207554b9e1f17e905e2e83660cb41261eb496cf46ffed7f5874c5f96ada96f"}
    }
  }
}
```

### Outside and dangling symlinks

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:fcdd50644732e2f93356cb8d78623b50ace20a76f1be65f8549c8cdf842bf5f8"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:9dcd12117979425cc5c7f4e4917e2c2ffb362eee44e1264c1070a293595f9166"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:f4be472c9a46d2c0adef514a7ce264f701d3a7d6562876175b75b209837b2899"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:8046834bb238d5ed5e62027b47d6c5e8f871d3dd32eed43b8b656601e0bbb246"}
    }
  }
}
```

### Quoted frontmatter hooks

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:8ef6f028365ad7b2bbcddd4c5823ef57bce26f5f464abf4b8b5f904408120f89"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:48caf9828f6ebced0284daa44ecb90ad3933fe1aa80ee5b4759f7609aff0b894"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:7cf70b5e98c9bc4a71b4b0e99087cfef2d119b16bd3205e4e66fa7346059f25b"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:43d0e55eed6c5824b8cef25bdf9ac1411df643cffb8ee55bd6f25f2041d0d807"}
    }
  }
}
```

### Frontmatter hooks with spaces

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:0e2bf7780ee8fbf767bd4cc4c9c4f34776c099be8d3ea4c201ae150759028666"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:ab3233893ce510fec39ef0ba4b66eb27c80e7f6f311aac8e60277df78b0e34dc"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:7c00b61624cbc6f35449c26bf940e6871999cd050d290f6ee1f91e1db9233353"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:241d7525a48017318063d165920b608f2517960f0e9570b1be7e88da61ec866e"}
    }
  }
}
```

### Indented frontmatter hooks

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:0f14624901210194eaa3b374f3b4652cafcd0c340ca519a62bbc4257b3efca56"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:438a134c0f249e39e57db113f7f11dbf648ac38ff0f879b3273b9303b07d1c54"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:8165bdad9e373c13bbaf675b91741d2420bb1ecbc5f03d6eae9cf6582968ab28"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:60035a24f1a8906731b96d12a082ab9ed70ddc38eddbeea921d24d113a6da4ea"}
    }
  }
}
```

### BOM and CRLF frontmatter hooks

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:0e1a0921706c583b72d9f13a1291737967fbb3a06d7ff9633ca1b38f374c79a6"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:0ecce63355b624616a94a01ec862104b7de948a773a5d17010d3f346c35e59b1"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:c2bc8c3f95f85da4d8ce2d0e34ccce014a69dc083d6e622a4fa36c43e88eae95"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:b7b6a8718f852120ee63965887dd4845647ffc0626f4cda0bb361753ba2233f9"}
    }
  }
}
```

### Nested dependency manifest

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:9a9d0d46d5b5d46e466a2fb7b82328c6eab8f651a232acc27d8cd2f3df690285"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:35c5b9d9ab1be3e6789df5d4c5be61b874a392f5b2387767bca421c2ca949b94"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:a0d87718bd4a12705fefe5b43cb46baef68fb8acfe931edc6d844feef718f23d"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:e89e655480297e0f6c854b8c7cc9a0da94c5f996bf58118ae743f9ef1daf076c"}
    }
  }
}
```

### Plugin version and dependencies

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:089909e0ad64d0492e613398068b6ed65aef76df9c470ad16603cc0efdcb3934"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:7ac8461f2532514e1cea519a5bfe4d314f3880b0e00c3df5f052aab2e6dfbab6"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:7a219d74d422de2822962c56ef9188bdbbd3a29b5d6dec338c8bbb5c11ed740f"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:f3026236d57f36dcea4c4ad242fcd0770d27bf827e4b491060d35b58bee91020"}
    }
  }
}
```

### Dual MCP definitions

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:089909e0ad64d0492e613398068b6ed65aef76df9c470ad16603cc0efdcb3934"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:7ac8461f2532514e1cea519a5bfe4d314f3880b0e00c3df5f052aab2e6dfbab6"},
      "mcp:one": {"path": ".codex-mcp.json", "digest": "sha256:04f7e665c4efa8eaca2f772bdf39bb78a538109afa3fbde813ccd3d0f8568338"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:f3026236d57f36dcea4c4ad242fcd0770d27bf827e4b491060d35b58bee91020"}
    }
  }
}
```

### Dual MCP Claude definition edit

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:089909e0ad64d0492e613398068b6ed65aef76df9c470ad16603cc0efdcb3934"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:7ac8461f2532514e1cea519a5bfe4d314f3880b0e00c3df5f052aab2e6dfbab6"},
      "mcp:one": {"path": ".codex-mcp.json", "digest": "sha256:8c701b467eebb566c7bc43a67d82b3758f60ecfe723f8e276defa05e5f34fead"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:f3026236d57f36dcea4c4ad242fcd0770d27bf827e4b491060d35b58bee91020"}
    }
  }
}
```

### Dual MCP Codex definition edit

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:089909e0ad64d0492e613398068b6ed65aef76df9c470ad16603cc0efdcb3934"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:7ac8461f2532514e1cea519a5bfe4d314f3880b0e00c3df5f052aab2e6dfbab6"},
      "mcp:one": {"path": ".codex-mcp.json", "digest": "sha256:63989240c7a39dbfe7841a89c0eab96c6ce713b5685a1b6b13c36b6aaf5ea91e"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:f3026236d57f36dcea4c4ad242fcd0770d27bf827e4b491060d35b58bee91020"}
    }
  }
}
```

### Duplicate hook ID with identical handlers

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
      "hook:hooks/hooks.json:session_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:089909e0ad64d0492e613398068b6ed65aef76df9c470ad16603cc0efdcb3934"},
      "hook:hooks/hooks.json:session_start:0:1": {"path": "hooks/hooks.json", "digest": "sha256:7ac8461f2532514e1cea519a5bfe4d314f3880b0e00c3df5f052aab2e6dfbab6"},
      "mcp:one": {"path": ".mcp.json", "digest": "sha256:7a219d74d422de2822962c56ef9188bdbbd3a29b5d6dec338c8bbb5c11ed740f"},
      "mcp:two": {"path": ".mcp.json", "digest": "sha256:f3026236d57f36dcea4c4ad242fcd0770d27bf827e4b491060d35b58bee91020"}
    }
  }
}
```

### Inert fields with duplicate keys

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

```executable-parts-vector
{
  "name": "float in loader remainder",
  "entries": [
    {
      "path": "hooks/hooks.json",
      "kind": "f",
      "text": "{\"hooks\":{},\"x\":1.5}"
    }
  ],
  "expect_error": "signed 64-bit JSON integer"
}
```

### Acronym and maximum signed integer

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
      "hook:hooks/hooks.json:hook_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:c371392773ef3e769b79a707e0e8a06ccfe8e04389094199a4cb84610d5b949d"}
    }
  }
}
```

### Integer beyond maximum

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
      "hook:hooks/hooks.json:hook_start:0:0": {"path": "hooks/hooks.json", "digest": "sha256:2fee2e5d439709a3a947115680e3e876fbacda98edb781f734d451817ac72e5f"}
    }
  }
}
```

### Symlink hook loader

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
