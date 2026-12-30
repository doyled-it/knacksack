# Package checksum

<!-- diataxis: reference -->

This format defines the bytes to hash when reproducing a package's checksum.

- Every package in [`ks.lock`](lock.md#package-entries) records a checksum of its files.
- `ks` verifies the checksum before installation.
- Use these rules to verify a package yourself or write a reader.
- The [registry index](registry-index.md#publish) records the checksum of each published version.
- The Git reader uses the bytes and modes recorded in the commit.
- Working-tree edits and checkout line-ending conversions leave Git reader checksums unchanged.
- Directories, including empty ones, produce no entries.
- The exec domain uses the same framing for shared code in [executable part digests](executable-parts.md).

## Entries and path validity

Each entry has a path, a kind, and content bytes.

**Path rules**

- A path must be a nonempty, relative UTF-8 string with `/` separators.
- The Git reader rejects paths with invalid UTF-8.
- Reject leading slashes, absolute drive paths such as `C:/src`, backslashes, and NUL bytes.
- Reject empty segments, `.`, `..`, and `.git`.
- Reject duplicate paths.
- Reject an entry whose path is a directory prefix of another entry, such as `a` with `a/b`.
- Sort lexicographically by UTF-8 bytes, comparing each byte as unsigned.
- Sort a shorter identical prefix first.
- Preserve exact path bytes, including case and Unicode representation.
- Paths that differ only in case can appear in the checksum input.
- The format accepts drive-relative paths such as `C:foo` and `C:`.
- The format accepts case variants of `.git` such as `.Git`.
- The package store must reject drive-relative paths and case variants of `.git` before extraction.

**Git entries**

| Git mode | Kind | Kind byte | Content bytes |
| --- | --- | --- | --- |
| `100644` | File | `f` (`0x66`) | Blob bytes |
| `100755` | Executable | `x` (`0x78`) | Blob bytes |
| `120000` | Symlink | `l` (`0x6c`) | Blob bytes containing the link target |
| `160000` | Submodule | | Error |

**Directory entries**

- `entries_from_dir` reads test fixtures and local path dependencies.
- It skips `.git` entries at any depth.
- It returns an error for non-UTF-8 names, sockets, FIFOs, and devices.
- It hashes working-tree file bytes as read.
- **`core.autocrlf`.** Line-ending conversion can change a path dependency's digest.
- It reads symlink targets without following them.
- **Windows symlinks.** It uses the target bytes reported by the Rust standard library.

| Reader and platform | Mode rule |
| --- | --- |
| Directory reader on Unix | A regular file is Executable if its owner execute bit (`0o100`) is set. |
| Directory reader on Windows | A regular file is always a File. |
| Git reader on any platform | The commit checksum uses Git's recorded modes. |

## Byte layout

Start the SHA-256 stream with the ASCII domain tag, including its final NUL.

| Domain | Tag |
| --- | --- |
| Tree | `knacksack-tree-v1\0` |
| Exec | `knacksack-exec-v2\0`. The exec v1 tag is retired. |

For each sorted entry, append the following fields in order.

| Field | Encoding |
| --- | --- |
| Kind | One byte from the table above |
| Path length | Unsigned 64-bit big-endian byte count |
| Path | UTF-8 bytes |
| Content length | Unsigned 64-bit big-endian byte count |
| Content | Raw bytes |

- End the stream immediately after the last entry.
- Format the SHA-256 digest as `sha256:` followed by exactly 64 lowercase hexadecimal digits.
- Any change to the bytes needs a new domain tag version.

## Test vectors

Each fenced vector is one JSON object.

- `bytes_hex` encodes raw content in hexadecimal.
- **V5.** The Unicode paths use escapes for U+FF5E and U+1F600.
- **V5 ordering.** Their relative order differs between UTF-8 bytes and UTF-16 code units.
- **V3 and V6.** The same entry uses different domain tags.
- The checker also accepts a JSON file containing one vector or an array of vectors.

To verify these vectors:

```console
$ python3 docs/checksum-reference.py docs/checksum.md
```

### V1

The V1 fixture is:

```checksum-vector
{
  "name": "V1",
  "domain": "tree",
  "checksum": "sha256:73b42d66c11b696aaec1d2c5a5b81c03aff5d4f67e0a5eccd5e38c8727469ed4",
  "entries": []
}
```

### V2

The V2 fixture is:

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

The V3 fixture is:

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

The V4 fixture is:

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

The V5 fixture is:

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

The V6 fixture is:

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

V7 distinguishes whole-path byte order from segment-wise order.

- The expected byte order is `a-`, `a.txt`, `a/b`, then `a0`.
- The 300-byte payload exercises a content length larger than one byte.

The whole-path ordering fixture is:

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

The checker tests this input:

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

The checker tests this input:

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

The checker tests this input:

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

The checker tests this input:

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

The checker tests this input:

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

The checker tests this input:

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

The checker tests this input:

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

The checker tests this input:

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

The checker tests this input:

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

The checker tests this input:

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

The checker tests this input:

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

The Node.js sketch assumes the entries meet the [validity rules](#entries-and-path-validity).

- Reject unpaired UTF-16 surrogates before path encoding because `TextEncoder` would replace them.
- Use `Buffer.compare` to compare encoded bytes.
- JavaScript's default string sort compares UTF-16 code units.

To frame and hash validated entries in Node.js:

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
