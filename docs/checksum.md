# Package checksum

<!-- diataxis: reference -->

Every package in `ks.lock` carries a checksum, a fingerprint of its files. `ks` checks it before it installs anything. This page defines the bytes that are hashed so that another tool can reproduce the checksum. You need it only to verify a package yourself or to write a reader.

The registry index records this checksum for each published version. See the [registry index](registry-index.md).

The Git reader uses the bytes and modes recorded in the commit. Changes in
the working tree and checkout line-ending conversions have no effect on
checksums from the Git reader. Directories, including empty directories,
produce no entries. The exec domain uses the same framing for the shared
code used in [executable part digests](executable-parts.md).

## Entries and path validity

Each entry has a path, a kind and content bytes. A path must be a non-empty,
relative UTF-8 string with `/` separators. Leading slashes, absolute drive paths
such as `C:/src`, backslashes and NUL bytes are invalid. Every segment must be
non-empty and different from `.`, `..` and `.git`. The Git reader rejects paths
that are invalid UTF-8. Duplicate paths are invalid, as is any entry whose
path is a directory prefix of another entry, such as `a` with `a/b`.

Sort by lexicographic UTF-8 byte order, comparing byte values as unsigned
integers and placing a shorter identical prefix first. Preserve the exact
path bytes, including case and Unicode representation. Paths that differ
only in case can appear in the checksum input. The format also accepts
drive-relative paths such as `C:foo` and `C:`, and case variants of `.git`
such as `.Git`. The package store must reject drive-relative paths and
case variants of `.git` before extraction.

| Git mode | Kind | Kind byte | Content bytes |
| --- | --- | --- | --- |
| `100644` | File | `f` (`0x66`) | Blob bytes |
| `100755` | Executable | `x` (`0x78`) | Blob bytes |
| `120000` | Symlink | `l` (`0x6c`) | Blob bytes containing the link target |
| `160000` | Submodule | | Error |

`entries_from_dir` reads test fixtures and local path dependencies. It skips
`.git` entries at any depth and returns an error for non-UTF-8 names, sockets,
FIFOs and devices. It hashes working-tree file bytes as read, so
`core.autocrlf` can change a path dependency's digest. It reads symlink
targets without following them. On Windows, it uses the target bytes as
reported by the Rust standard library.

On Unix, a regular file is executable if its owner execute bit (`0o100`) is
set. On Windows, a regular file is always a File. Git's recorded modes govern
commit checksums on every platform.

## Byte layout

Start the SHA-256 stream with the ASCII domain tag, including its final NUL.
Use `knacksack-tree-v1\0` for the tree domain or `knacksack-exec-v2\0` for the exec
domain. The exec v1 tag is retired. For each sorted entry, append the
following fields in order.

| Field | Encoding |
| --- | --- |
| Kind | One byte from the table above |
| Path length | Unsigned 64-bit big-endian byte count |
| Path | UTF-8 bytes |
| Content length | Unsigned 64-bit big-endian byte count |
| Content | Raw bytes |

The stream ends immediately after the last entry. Format the SHA-256 digest
as `sha256:` followed by exactly 64 lowercase hexadecimal digits. Any change
to the bytes needs a new domain tag version.

## Test vectors

Each fenced block contains one JSON vector. The `bytes_hex` field encodes the
raw content as hexadecimal. V5 lists the Unicode paths as escapes for U+FF5E
and U+1F600. Their relative order differs between UTF-8 bytes and UTF-16 code
units. V3 and V6 contain the same entry and use different domain tags.

Run `python3 docs/checksum-reference.py docs/checksum.md` to verify the vectors.
The checker also accepts a JSON file containing one vector or an array of
vectors.

### V1

```checksum-vector
{
  "name": "V1",
  "domain": "tree",
  "checksum": "sha256:73b42d66c11b696aaec1d2c5a5b81c03aff5d4f67e0a5eccd5e38c8727469ed4",
  "entries": []
}
```

### V2

```checksum-vector
{
  "name": "V2",
  "domain": "tree",
  "checksum": "sha256:182056c67e60b2328482f4dedd260d46cc6b4d83788549458f1d998e3d174e92",
  "entries": [
    {
      "path": "a.txt",
      "kind": "f",
      "bytes_hex": "68656c6c6f0a"
    }
  ]
}
```

### V3

```checksum-vector
{
  "name": "V3",
  "domain": "tree",
  "checksum": "sha256:3b85ae22b3ee3823341c8f9b7886626f7aaf440aa29e66c0062038ec9766c9f5",
  "entries": [
    {
      "path": "bin/run",
      "kind": "x",
      "bytes_hex": "23212f62696e2f73680a"
    }
  ]
}
```

### V4

```checksum-vector
{
  "name": "V4",
  "domain": "tree",
  "checksum": "sha256:ad054d5646b1528e10697d322f20e5fdee4876e11db02ace79f884fed5bd56bc",
  "entries": [
    {
      "path": "link",
      "kind": "l",
      "bytes_hex": "612e747874"
    }
  ]
}
```

### V5

```checksum-vector
{
  "name": "V5",
  "domain": "tree",
  "checksum": "sha256:e7debfccf5f54264aabd604512ce14bf52c100ebb2d86353ec1102f8ef58d543",
  "entries": [
    {
      "path": "b",
      "kind": "f",
      "bytes_hex": "62"
    },
    {
      "path": "a",
      "kind": "f",
      "bytes_hex": "61"
    },
    {
      "path": "\ud83d\ude00",
      "kind": "f",
      "bytes_hex": "ff"
    },
    {
      "path": "\uff5e",
      "kind": "f",
      "bytes_hex": "00"
    }
  ]
}
```

### V6

```checksum-vector
{
  "name": "V6",
  "domain": "exec",
  "checksum": "sha256:5b1e2c35010ce5eb09e0f50da03a1e9288f1d389d97d82276373766ef82f275f",
  "entries": [
    {
      "path": "bin/run",
      "kind": "x",
      "bytes_hex": "23212f62696e2f73680a"
    }
  ]
}
```

### V7

V7 distinguishes whole-path byte order from segment-wise order. Its byte order
is `a-`, `a.txt`, `a/b`, `a0`. The 300-byte payload also exercises a content
length larger than one byte.

```checksum-vector
{
  "name": "V7",
  "domain": "tree",
  "checksum": "sha256:bba31d8e2ca0935a1b31ca71d08e00559db59d16cd5c407478fc413fec0d7e91",
  "entries": [
    {"path": "a/b", "kind": "f", "bytes_hex": "78"},
    {"path": "a-", "kind": "x", "bytes_hex": "79"},
    {"path": "a.txt", "kind": "l", "bytes_hex": "612f62"},
    {"path": "a0", "kind": "f", "bytes_hex": "414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141414141"}
  ]
}
```

### Rejection vectors

A vector with `expect_error` gives the required error kind.

```checksum-vector
{
  "name": "E1",
  "domain": "tree",
  "expect_error": "EmptyPath",
  "entries": [
    {"path": "", "kind": "f", "bytes_hex": ""}
  ]
}
```

```checksum-vector
{
  "name": "E2",
  "domain": "tree",
  "expect_error": "AbsolutePath",
  "entries": [
    {"path": "/a", "kind": "f", "bytes_hex": ""}
  ]
}
```

```checksum-vector
{
  "name": "E3",
  "domain": "tree",
  "expect_error": "DotSegment",
  "entries": [
    {"path": "a/./b", "kind": "f", "bytes_hex": ""}
  ]
}
```

```checksum-vector
{
  "name": "E4",
  "domain": "tree",
  "expect_error": "DotDotSegment",
  "entries": [
    {"path": "a/../b", "kind": "f", "bytes_hex": ""}
  ]
}
```

```checksum-vector
{
  "name": "E5",
  "domain": "tree",
  "expect_error": "EmptySegment",
  "entries": [
    {"path": "a//b", "kind": "f", "bytes_hex": ""}
  ]
}
```

```checksum-vector
{
  "name": "E6",
  "domain": "tree",
  "expect_error": "Backslash",
  "entries": [
    {"path": "a\\b", "kind": "f", "bytes_hex": ""}
  ]
}
```

```checksum-vector
{
  "name": "E7",
  "domain": "tree",
  "expect_error": "GitSegment",
  "entries": [
    {"path": "a/.git/b", "kind": "f", "bytes_hex": ""}
  ]
}
```

```checksum-vector
{
  "name": "E8",
  "domain": "tree",
  "expect_error": "Nul",
  "entries": [
    {"path": "a\u0000b", "kind": "f", "bytes_hex": ""}
  ]
}
```

```checksum-vector
{
  "name": "E9",
  "domain": "tree",
  "expect_error": "DuplicatePath",
  "entries": [
    {"path": "a", "kind": "f", "bytes_hex": ""},
    {"path": "a", "kind": "f", "bytes_hex": ""}
  ]
}
```

```checksum-vector
{
  "name": "E10",
  "domain": "tree",
  "expect_error": "DirectoryPrefix",
  "entries": [
    {"path": "a", "kind": "f", "bytes_hex": ""},
    {"path": "a/b", "kind": "f", "bytes_hex": ""}
  ]
}
```

```checksum-vector
{
  "name": "E11",
  "domain": "tree",
  "expect_error": "DirectoryPrefix",
  "entries": [
    {"path": "a", "kind": "f", "bytes_hex": ""},
    {"path": "a/b/c", "kind": "f", "bytes_hex": ""}
  ]
}
```

## TypeScript sketch

This Node.js sketch assumes the entries have passed the validity rules above.
Reject unpaired UTF-16 surrogates before encoding paths, since `TextEncoder`
would replace them. Use `Buffer.compare` to compare the encoded bytes.
JavaScript's default string sort compares UTF-16 code units.

```typescript
import { createHash } from "node:crypto";

type Entry = { path: string; kind: "f" | "x" | "l"; bytes: Uint8Array };

function checksum(domain: "tree" | "exec", entries: Entry[]): string {
  const utf8 = new TextEncoder();
  const sorted = entries
    .map(({ path, ...entry }) => ({ ...entry, path: utf8.encode(path) }))
    .sort((a, b) => Buffer.compare(a.path, b.path));

  const hash = createHash("sha256");
  hash.update(utf8.encode(domain === "tree" ? "knacksack-tree-v1\0" : "knacksack-exec-v2\0"));
  const length = Buffer.alloc(8);
  for (const { kind, path, bytes } of sorted) {
    hash.update(utf8.encode(kind));
    for (const field of [path, bytes]) {
      length.writeBigUInt64BE(BigInt(field.length));
      hash.update(length);
      hash.update(field);
    }
  }
  return "sha256:" + hash.digest("hex");
}
```
