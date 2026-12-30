<!-- diataxis: reference -->

# Registry index format

Version 1 of the public registry index locates packages through signed files.

- The publish service writes the index.
- `ks search`, `ks info`, and the registry checks in `ks sync` read it.
- No public registry is live yet.
- Package authors need only the [declared powers](#declared-powers) section.
- For how the client checks the named commit and uses the lock, see [record verification](#verifying-a-record-against-git).
- The index contains metadata only.
- Package files stay in the author's repository.

## Change notes

| Field | Version 1 change |
| --- | --- |
| `executables[].declared` | Adds the hook or server's [canonical powers table](#declared-powers), which must hash to `powers`. The change predates release. No index used the old shape, so a client reading this field needs no migration. `v`, the path, and `min_client` stay the same. |
| `executables[].digest` | Holds the digest of one hook or MCP server, replacing the package-wide executable digest. No index was published with the earlier meaning. The byte layout, `v`, and `min_client` stay the same. |
| `executables[].kind` | Also accepts `lsp`, `monitor`, `module`, and `setting`. The record fields, `v`, index path, and `min_client` stay the same. |

## Layout

The index is a tree of static files.

| Path | Content |
| --- | --- |
| `v1/meta.json` | Freshness and signature for the whole index. |
| `v1/p/<owner>/<name>.jsonl` | One package: an append-only event log, one JSON object per line. |
| `v1/s/<short>.json` | Short-name hint: the packages that use this short name. Derived, never authoritative. |

- The client fetches one file per package with conditional requests (`ETag`), as in the crates.io sparse index.
- See [versioning](#versioning) for the boundary between compatible and breaking changes.

## Keys and names

The package key is `<owner>/<name>` in the file path and in the lock locator `registry:<owner>/<name>`.

| Field | Rule |
| --- | --- |
| `owner` | GitHub login, at most 39 bytes. Use lowercase `[a-z0-9]` with single hyphens between characters. Leading and trailing hyphens are invalid. |
| `name` | [Manifest package name](manifest.md#package), 1 to 64 bytes matching `[a-z0-9][a-z0-9._-]*`. |

- Both fields reject uppercase, Unicode, and percent-encoding.
- Clients reject keys that are not already lowercase.
- Version 1 accepts package sources on `github.com` only.
- Registry lock locators require a `github.com` source and a repository owner matching the registry `owner`.
- The publisher proves the namespace by controlling that owner's repository.
- Registry `name` must equal `[package].name` in `ks.toml` at the published commit.
- The lock uses this registry name.
- A name's skeleton removes every `-`, `_`, and `.`.
- **Same owner and skeleton.** The service rejects the new name.
- **Different owners and same skeleton.** Both names may exist. A short name matching both never resolves because it is ambiguous.

## Package file

A package file is a UTF-8, append-only JSON Lines log.

- Use LF line endings and omit the byte order mark.
- Each line contains one JSON object.
- The limit is 65,536 bytes per line, excluding the line feed.
- Reject carriage returns anywhere in a line.
- Reject blank lines.
- Reject duplicate keys at every depth because different parsers can select different values.
- **Supported `v`.** The reader ignores unknown fields.
- **`v` newer than the reader supports.** The reader rejects the line with the help text `run ks self update`.
- The first line must have type `identity`.
- No other line may have type `identity`.
- Existing lines are never edited or removed.
- Append a line for each new fact.

| Field on every line | Meaning |
| --- | --- |
| `v` | Integer, 1. |
| `type` | Event type. |

### identity

| Field | Type | Meaning |
| --- | --- | --- |
| `owner` | String | Registry owner. Must match the file path. |
| `name` | String | Package name. Must match the file path. |
| `owner_id` | Integer | Immutable numeric GitHub account id. |
| `repo_id` | Integer | Immutable numeric GitHub repository id. |
| `created_at` | Timestamp | When the service created the entry. |

- Use only UTC timestamps in `YYYY-MM-DDTHH:MM:SSZ` format.

### transfer

A `transfer` line is the only way to replace the recorded `owner_id` or `repo_id`.

| Field | Meaning |
| --- | --- |
| `owner_id` | GitHub account ID. |
| `repo_id` | GitHub repository ID. |
| `at` | Timestamp. |
| `reason` | Reason for the transfer. |

- The service writes a transfer only after manual review.
- The service refuses a publish whose source repository does not match the latest recorded IDs.
- This prevents a recycled login or a transferred repository from taking over a name.

### publish

| Field | Type | Meaning |
| --- | --- | --- |
| `version` | String | Semantic version, from the git tag. |
| `source` | String | Canonical source, `git+https://github.com/<owner>/<repo>` with an optional `?subdir=<path>`. It must parse and print back unchanged. |
| `commit` | String | 40 lowercase hex digits. The service requires the commit to be on the default branch of the repository. |
| `tag` | String | The git tag that named the version. |
| `checksum` | String | Tree checksum of the package folder at `commit`, `sha256:` and 64 lowercase hex digits. See [checksum](checksum.md). |
| `dependencies` | Array | Declared dependencies, each `{name, req, source}`. `source` is a canonical `git+` source (a `path+` source is invalid) and is required, so a record never causes a short-name lookup. |
| `executables` | Array | One `{kind, id, digest, powers, declared}` per executable part with declared powers that at least one supported agent runs. See the [lock approval fields](lock.md#approval-entries) for `kind`, `id`, `digest`, and `powers`. See [declared powers](#declared-powers) for `declared`. |
| `agents` | Array | Supported agents, `claude` and `codex`. |
| `description` | String | Optional one-line description. |
| `checks` | Object | Static check results: `manifest_valid` (boolean) and `flagged` (array of strings, empty when nothing was flagged). |
| `publisher` | String | How the caller proved control: `oidc` or `device`. |
| `published_at` | Timestamp | Set by the service. |

- See [hook IDs for skill and command frontmatter](executable-parts.md#loaders-and-part-ids).
- Omit agent frontmatter hooks ignored by all supported agents from `executables`.
- Each version is immutable.
- A second `publish` with the same version makes the file invalid.
- Build metadata is invalid in a version, so `1.0.0+a` and `1.0.0+b` cannot coexist.
- `published_at` must be at or after the identity's `created_at`.

#### Declared powers

The required `declared` table records what the publisher's `ks.toml` declares for an executable part.

| Field | Type |
| --- | --- |
| `fs` | Object with exactly `read` and `write`, both lists. |
| `net` | List. |
| `env` | List. |
| `exec` | List. |

- Every list is required, even when empty.
- A missing or extra key invalidates the file.

A canonical table has this shape:

```json
{"fs":{"read":["~/.config/foo"],"write":[]},"net":["api.example.org"],"env":[],"exec":["git"]}
```

**Order, limits, and digest**

- Each list is strictly ascending by UTF-8 bytes, which rules out duplicates.
- The manifest can declare entries in any order and can repeat them.
- The service writes the sorted, distinct set used by the [powers digest](lock.md#approval-entries).
- Compare UTF-8 bytes, not UTF-16 code units.
- `"\uff5e"` sorts before `"\ud800\udc00"` (U+10000) because the UTF-8 bytes start with `ef` and `f0`, respectively.

| Scope | Maximum | Constant in `knacksack_index::powers` |
| --- | --- | --- |
| List | 32 entries | `MAX_POWER_ENTRIES` |
| Entry | 128 bytes | `MAX_POWER_ENTRY_BYTES` |
| Table | 4,096 bytes of entries | `MAX_POWER_TABLE_BYTES` |

- Manifest validation and the index parser use the same limits.
- The table must hash to `powers`.
- A digest mismatch invalidates the line and the whole file, as any invalid line does.
- The service refuses the publish before it writes such a line.

**Parser, publisher, and client**

- Entries must be nonempty.
- The parser checks shape, order, limits, and the digest.
- The parser never checks which characters an entry contains, so a longer unsafe-character list cannot invalidate previously valid lines.
- The service writes only entries that pass the manifest rules.
- When displaying entries, clients remove unsafe characters and replace backticks.
- The index records the declaration without enforcing it.
- The client checks the table against the fetched manifest only when writing a lock. See [record verification](#verifying-a-record-against-git).

**Manifest entry rules**

Both `ks.toml` validation and the publish service apply these rules.

- Reject blank entries.
- Reject quotes and backticks.
- Reject the following characters using `knacksack_index::text::is_unsafe_entry`:
  - Control
  - Bidirectional
  - Zero-width
  - Joiner
  - Variation selector
  - Filler
  - Tag
  - Non-ASCII space
- The service uses the same list for hook and server IDs.
- Descriptions and other prose use the narrower `is_unsafe`.

| Entry | Rule |
| --- | --- |
| `net` | ASCII without spaces, commas, or semicolons. |
| `fs` | Rooted paths without `..` components. |
| `env` and `exec` | See the [authoring guide](authoring.md#check-your-work). |

### yank, unyank, delist

| Line type | Fields | Result |
| --- | --- | --- |
| `yank` | `version`, `kind`, `reason`, and `at` | New resolutions skip the version. A plain yank leaves the locked version installable, with a warning. |
| `unyank` | `version` and `at` | Invalid after a `malware` yank for the version. |
| `delist` | `reason` and `at` | Removes the package from short-name resolution and search. Full `owner/name` still resolves, and install warns. |

- Yank `kind` is `yank` or `malware`.
- **`malware` yank.** Any resolution that keeps the locked version fails, with or without `--locked`. `ks update <name>` replaces it once the owner publishes a clean version.
- Any version referenced by `yank`, `unyank`, or `delist` must have an earlier `publish` line.
- A `delist` needs at least one earlier `publish`.
- A plain `yank` after a `malware` yank leaves the version in the `malware` state.
- Read lines in order to determine the version state.

## meta.json

`meta.json` describes and authenticates a snapshot.

| Field | Type | Meaning |
| --- | --- | --- |
| `index_version` | Integer | 1. |
| `serial` | Integer | Increases with every publication of the index. |
| `generated_at` | Timestamp | When the snapshot was built. |
| `expires_at` | Timestamp | The client refuses the snapshot after this time. |
| `cooling_days` | Integer | Cooling period for short names, 7 in version 1. |
| `min_client` | String | Lowest client version that can read this index. |
| `snapshot_digest` | String | SHA-256 of the exact bytes served as `v1/snapshot.json`, written as `sha256:` and 64 lowercase hex digits. |
| `signature` | Object | `{key_id, value}`, where `value` is base64. |

- The client fetches `meta.json` and `v1/snapshot.json`, then checks the snapshot digest.
- It checks each package file or hint it reads against the snapshot.
- It never needs to read the whole index.

The signed message is these lines in order, each ending in a line feed:

```text
knacksack-index-v1
serial=<serial>
generated_at=<generated_at>
expires_at=<expires_at>
cooling_days=<cooling_days>
min_client=<min_client>
snapshot_digest=<snapshot_digest>
```

- The signature covers `min_client` so a mirror cannot lower it to push an old client onto a newer index.
- The parser rejects a line break in `min_client` because the value must fit on one signed line.
- An online signing key listed in `v1/keys.json` signs those bytes using Ed25519.
- The client pins root keys only.
- Neither `meta.json` nor `keys.json` supplies a trusted root.
- The parser preserves the signature as text.
- Signature verification belongs to the client.
- The client checks the signature's base64 form during verification.
- The client enforces `min_client` and `cooling_days`.
- The registry service decides who holds the key and how to rotate it.

## snapshot.json

The snapshot lists every file under `v1/p/` and `v1/s/`.

A snapshot entry has this shape:

```json
{"v":1,"files":{"v1/p/owner/name.jsonl":{"sha256":"<64 hex>","len":123}}}
```

| Field | Meaning |
| --- | --- |
| `v` | Format version, 1. |
| `files` | Map keyed by file path relative to the index root. |
| `sha256` | Lowercase hexadecimal SHA-256 of the file bytes. |
| `len` | File length in bytes. |

- A path outside `v1/p/` and `v1/s/`, such as `meta.json`, is invalid.
- The reader rejects duplicate keys.
- The service writes keys in UTF-8 byte order with no insignificant whitespace.
- The digest in `meta.json` covers those exact bytes.
- Every file the client reads must appear in the snapshot.
- The file must match both `sha256` and `len`.
- **Missing entry or mismatch.** The client treats the snapshot as stale and refetches once without cache before failing.

## keys.json

An offline root key signs `keys.json` to delegate signing to online keys.

A key list has this shape:

```json
{"v":1,"serial":1,"expires_at":"2027-01-01T00:00:00Z","keys":[{"key_id":"k1","public":"<base64>","not_before":"2026-12-01T00:00:00Z","not_after":"2027-03-01T00:00:00Z"}],"signature":{"key_id":"root1","value":"<base64>"}}
```

| Field | Meaning |
| --- | --- |
| `v` | Format version, 1. |
| `serial` | Key-list publication serial. |
| `expires_at` | Key-list expiration timestamp. |
| `keys` | Listed online keys and their validity windows. |
| `key_id` | Key identifier. |
| `public` | Online public key, kept as text by the parser. |
| `not_before` | Start of a key's signing window. |
| `not_after` | End of a key's signing window. |
| `signature` | Root signature with a `key_id` and `value`. The parser keeps `value` as text. |

**Signed lines**

Each line ends in a line feed.

1. `knacksack-keys-v1`
2. `serial=<serial>`
3. `expires_at=<expires_at>`
4. One `key=<key_id>,<public>,<not_before>,<not_after>` per key in UTF-8 byte order of `key_id`.

**Signature acceptance**

The client accepts a `meta.json` signature only when all these conditions hold.

- Its `key_id` appears in the key list.
- The signing time falls between `not_before` and `not_after`.
- The list verifies against a pinned root key.

**Rotation and freshness**

- Revoke an online key by publishing a new `keys.json` without it.
- Rotate a root key through a client release.
- The client keeps the highest `keys.json` serial it has accepted.
- The client also stores the highest `meta.json` `serial` it has accepted.

| Snapshot case | Client result |
| --- | --- |
| Serial below the highest accepted | Refuse. |
| Expired snapshot | Refuse. |
| `generated_at` more than one day ahead of the client's clock | Refuse. |

## Short-name hint

`v1/s/<short>.json` identifies candidate package files for a short name.

The hint has this shape:

```json
{"v":1,"short":"<short>","candidates":[{"owner":"...","name":"..."}]}
```

| Field | Meaning |
| --- | --- |
| `v` | Format version, 1. |
| `short` | Short name used for the lookup. |
| `candidates` | Package identities, each with an `owner` and a `name`. |

- The client reads each candidate's package file and trusts only that file.
- **Candidate name differs from `short`.** Ignore it.
- **Candidate missing from the snapshot.** Report an error because the hint would otherwise hide a package from the ambiguity check.

## Short-name resolution

`ks add <short>` resolves to a registry package only when all the following conditions hold.

1. Exactly one candidate exists across the hint and the user's own sources.
2. The package's `identity.created_at` is at least `cooling_days` before the client's effective time.
3. The package is not delisted.

- **Two candidates.** Resolution reports an error listing the full names.
- The effective time is the signed `meta.json` field `generated_at`.
- The local clock never determines the cooling period.
- A user setting may lengthen the period and never shorten it.
- A delisted candidate still counts toward rule 1.
- Delisting never makes another candidate unambiguous.
- A full `owner/name` skips these rules.
- A minimum release age for upgrades is a client policy with no index field.

## Verifying a record against git

The client checks the record against the named commit before writing anything to the lock.

- Any mismatch in these steps stops the install.

1. Fetch `source` and read `commit`. The commit must exist.
2. Compute the package folder's tree checksum at that commit. Require it to equal `checksum`.
3. Read `ks.toml` at that commit. Require `[package].name` to equal the registry `name`.
4. Verify `executables` as described below.
5. Require `source` to name the same GitHub owner as the registry `owner`.

**Executable verification**

- Match the set of parts with manifest powers tables to `executables` by kind and ID.
- Each powers table must name a part a supported agent runs.
- Compute each matching [per-part digest](executable-parts.md) and require it to equal `digest`.
- Compute the digest of the matching manifest powers table and require it to equal `powers`.

**Existing lock**

- A lock entry takes precedence over the index.
- The client separately compares the lock's `source`, `commit`, and `checksum` with the record.
- All three fields must match.
- The client reports differences and leaves the lock unchanged.
- See [yank handling](#yank-unyank-delist) for a locked version with a `malware` yank.
- The client reports a changed `owner_id`.

## Trust model

Version 1 relies on the signing key pinned by the client and the publish service that holds the private key.

- A compromised CDN can withhold updates until `expires_at`.
- It cannot alter an index file or roll back the index.
- The lock's pinned `commit` and `checksum` keep a changed index from changing an installed package.
- `ks check` reports lock changes that add approvals.

## Versioning

The format uses `index_version`, the `v1` path, and each line's `v`.

| Change | Version effect |
| --- | --- |
| Add an optional field | Keep `v`. |
| Remove or reinterpret a field | Raise `v` and change the path. |
| Make any change old clients cannot read | Use a new directory. |
