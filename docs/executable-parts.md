<!-- diataxis: reference -->

# Executable parts

Before it installs a package, `ks` decides which of its files count as programs and asks you about them. This page is that rule. Read it to learn what triggers the [confirmation prompt](manage-packages.md#confirm-hooks-and-mcp-servers).

The executable selection rule is **provisional**. The final rule will be set
before the first release and may differ from what is written here.

The input to `select_executable_paths` is a package tree listing of
package-relative UTF-8 paths and entry kinds. Kind `f` means regular file,
`x` means executable file, and `l` means symlink. The rule selects every
entry of kind `x` and every entry whose path starts with `hooks/`, `bin/`,
`scripts/`, or `mcp/`. The match is a literal, case-sensitive prefix on
the raw path string, including the slash. Regular files named `hooks`,
`./hooks/x`, or `/hooks/x` fall outside the rule. The function returns the
selected paths sorted by lexicographic UTF-8 byte order without validating them.

The `executable_parts_digest` function computes the [exec-domain checksum](checksum.md)
over the selected entries, including their kinds and content bytes. An empty
selection uses the exec checksum of an empty list. Every hook and MCP server
in the package shares this digest under the provisional rule.

The digest function returns an error if a selected path is empty or absolute,
contains a backslash or NUL byte, or has an empty segment or a segment named
`.`, `..`, or `.git`. It also rejects duplicate selected paths and a selected
path that is a directory prefix of another selected path.

## Test vectors

Each block gives the input entries, the expected sorted paths, and the expected
digest. The `bytes_hex` field encodes the content bytes in hexadecimal.
P3 uses a synthetic listing with both `hooks` and `hooks/run.sh` to test the
slash boundary. P5 distinguishes UTF-8 byte order from UTF-16 code unit order
with U+FF5E and U+10000.

### P1

```executable-parts-vector
{
  "name": "P1",
  "entries": [],
  "selected": [],
  "checksum": "sha256:14e8b708631b1ea4b7ceb82b341b276a17a5adbec60f9c266c2989809b777ec1"
}
```

### P2

```executable-parts-vector
{
  "name": "P2",
  "entries": [
    {"path": "SKILL.md", "kind": "f", "bytes_hex": "736b696c6c0a"}
  ],
  "selected": [],
  "checksum": "sha256:14e8b708631b1ea4b7ceb82b341b276a17a5adbec60f9c266c2989809b777ec1"
}
```

### P3

```executable-parts-vector
{
  "name": "P3",
  "entries": [
    {"path": "hooks/run.sh", "kind": "f", "bytes_hex": "6563686f0a"},
    {"path": "bin/run", "kind": "f", "bytes_hex": "72756e"},
    {"path": "scripts/run.py", "kind": "f", "bytes_hex": "7072696e742831290a"},
    {"path": "mcp/server", "kind": "f", "bytes_hex": "736572766572"},
    {"path": "run", "kind": "x", "bytes_hex": "23212f62696e2f73680a"},
    {"path": "bin/link", "kind": "l", "bytes_hex": "72756e"},
    {"path": "docs/README.md", "kind": "f", "bytes_hex": "446f6373"},
    {"path": "hooks", "kind": "f", "bytes_hex": ""},
    {"path": "Hooks/x", "kind": "f", "bytes_hex": ""}
  ],
  "selected": ["bin/link", "bin/run", "hooks/run.sh", "mcp/server", "run", "scripts/run.py"],
  "checksum": "sha256:515039430f31725c44816868c34e20e81e5e81ed596ae94300f6124c08d79a1f"
}
```

### P4

```executable-parts-vector
{
  "name": "P4",
  "entries": [
    {"path": "scripts/lib/util.py", "kind": "f", "bytes_hex": "706173730a"}
  ],
  "selected": ["scripts/lib/util.py"],
  "checksum": "sha256:48676e4eb941bfeed148edd092328589787849aed1b3c4ecaca9b683077236f4"
}
```

### P5

```executable-parts-vector
{
  "name": "P5",
  "entries": [
    {"path": "hooks/\ud800\udc00", "kind": "f", "bytes_hex": "01"},
    {"path": "hooks/\uff5e", "kind": "f", "bytes_hex": "02"}
  ],
  "selected": ["hooks/\uff5e", "hooks/\ud800\udc00"],
  "checksum": "sha256:eb9b7e3ffdacf374ad3e3fca26d2bed8a1c80d17030ecf2245c706cf6476f97d"
}
```

### P6

```executable-parts-vector
{
  "name": "P6",
  "entries": [
    {"path": "binx/a", "kind": "f", "bytes_hex": ""},
    {"path": "scripts-old/a", "kind": "f", "bytes_hex": ""},
    {"path": "mcpx", "kind": "f", "bytes_hex": ""},
    {"path": "docs/hooks/run", "kind": "f", "bytes_hex": ""},
    {"path": "x/bin/run", "kind": "f", "bytes_hex": ""},
    {"path": "link", "kind": "l", "bytes_hex": "62696e2f72756e"},
    {"path": "run", "kind": "x", "bytes_hex": "72756e0a"},
    {"path": "hooks/run", "kind": "f", "bytes_hex": "686f6f6b0a"},
    {"path": "bin/run", "kind": "f", "bytes_hex": "62696e0a"},
    {"path": "scripts/run", "kind": "f", "bytes_hex": "7363726970740a"},
    {"path": "mcp/run", "kind": "f", "bytes_hex": "6d63700a"}
  ],
  "selected": ["bin/run", "hooks/run", "mcp/run", "run", "scripts/run"],
  "checksum": "sha256:c3dffc27ef07c5ee3bfaa6ea360c3a8e9953198cbd730ef2faf910f6c731afea"
}
```
