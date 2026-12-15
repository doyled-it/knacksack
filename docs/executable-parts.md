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
or a duplicate part ID is an error. Loader files may be at most 1 MiB. The JSON reader strips a leading UTF-8
BOM and rejects duplicate keys at every depth.

Hook IDs use `<file>:<event in snake_case>:<group index>:<hook index>`. Both
indices start at zero. An MCP server's ID is its server name. A hook's
definition is an object with keys `event`, `group`, and `hook`. The value of
`event` is the original event spelling. The value of `group` contains the
group's fields except its `hooks` array. The value of `hook` is the handler
object. An MCP server's definition is its server object.

## Shared code and extra loader fields

Shared code includes every entry except the regular files in this table.
Executable-bit files and symlinks always contribute their entry kind and
original bytes to the shared code.

| Excluded regular files | Matching |
| --- | --- |
| `ks.toml` | Base name, case-insensitive. Declared powers have their own digest. |
| Loaders | The paths that discovery reads. Extra fields are included separately. |
| `.claude-plugin/marketplace.json`, `.agents/plugins/marketplace.json` | Package-relative path, case-insensitive |
| `md mdx txt rst adoc png jpg jpeg gif svg webp ico pdf` | Extension, case-insensitive |
| `LICENSE*`, `COPYING*`, `NOTICE*`, `AUTHORS*`, `CHANGELOG*`, `README*`, `.gitignore`, `.gitattributes`, `.editorconfig` | Base name, case-insensitive |

For a Markdown file with a frontmatter line starting with `hooks:`, add a
regular entry at the file's path containing only the raw bytes between the
opening and closing `---` lines. Command Markdown body shell lines and
frontmatter keys such as `allowed-tools` remain under the agent's tool prompts.
Files outside the package tree are outside the checksum.

A hook loader contributes all top-level fields except `hooks`. A wrapped
MCP loader contributes all top-level fields except `mcpServers`, and a bare
MCP loader contributes no extra fields. A plugin manifest contributes every
field except `hooks`, `mcpServers`, `name`, `version`, `description`,
`author`, `homepage`, `repository`, `license`, `keywords`, `interface`,
`skills`, `commands`, and `agents`. Fields such as `lspServers` and `monitors`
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
signed 64-bit integers. Decimals, exponent notation, and `-0` are errors.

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

### Duplicate part

```executable-parts-vector
{
  "name": "duplicate part",
  "base": "base",
  "entries": [
    {"path": ".codex-mcp.json", "kind": "f", "text": "{\"one\":{}}"}
  ],
  "expect_error": "duplicate mcp ID"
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
