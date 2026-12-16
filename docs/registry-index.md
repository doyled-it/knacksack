<!-- diataxis: reference -->

# Registry index format

A registry publishes its packages as an index of signed files. `ks search`, `ks info` and the registry checks in `ks sync` read it. No public registry is live yet. Package authors need only the [declared powers](#declared-powers) section.

This page defines the public registry index, version 1. The publish service writes it and the client reads it. The index is a locator: the client verifies every record against the git commit it names, and a lock entry always wins over the index.

## Change notes

- Each entry of `executables` now carries `declared`, the declared powers of the hook or server as a canonical table that must hash to `powers`. This changes version 1 before any release, so `v`, the path and `min_client` stay as they are and no index with the old shape was ever published. A client that reads the new field needs no migration path.
- `executables[].digest` now holds the per-part digest of one hook or MCP server. It previously meant the package-wide executable digest. No index with that earlier meaning was published. The change keeps the index byte layout, `v`, and `min_client`.
- `executables[].kind` also accepts `lsp`, `monitor`, `module` and `setting`. The record fields, `v`, index path and `min_client` stay the same.

The index holds metadata only. Package files stay in the author's repository.

## Layout

The index is a tree of static files. A client fetches one file per package, with conditional requests (`ETag`), as the crates.io sparse index does.

| Path | Content |
| --- | --- |
| `v1/meta.json` | Freshness and signature for the whole index. |
| `v1/p/<owner>/<name>.jsonl` | One package: an append-only event log, one JSON object per line. |
| `v1/s/<short>.json` | Short-name hint: the packages that use this short name. Derived, never authoritative. |

`v1` in the path is the breaking-change boundary. A change that old clients cannot read gets a new directory.

## Keys and names

A package is keyed `<owner>/<name>`, written the same way in the file path and in a lock `via` locator (`registry:<owner>/<name>`).

- `owner` is a GitHub login in lowercase: `[a-z0-9]`, single hyphens between them, no leading or trailing hyphen, at most 39 bytes.
- `name` follows the package-name rule from the manifest: 1 to 64 bytes matching `[a-z0-9][a-z0-9._-]*`.
- Uppercase, Unicode and percent-encoding are invalid in both. Clients lowercase nothing: a key that is not already lowercase is an error.
- Version 1 accepts only `github.com` sources for a package, and a lock entry with a `via` locator must have a `github.com` source, and the owner of the source repository must equal the registry `owner`. The namespace is proven by the publisher controlling that owner's repository.
- `name` must equal `[package].name` in the package's `ks.toml` at the published commit, so a lock entry's `name` is the registry name.
- The name skeleton is the name with every `-`, `_` and `.` removed. The service refuses a new name whose skeleton matches another name of the same owner. Names of different owners may share a skeleton; a short name that matches both is ambiguous and never resolves.

## Package file

A package file is UTF-8 with LF line endings, without a byte order mark. Each line is one JSON object of at most 65536 bytes, not counting the line feed. A carriage return anywhere in a line is invalid. Blank lines are invalid. Duplicate keys in an object are invalid at any depth, because two parsers can pick different values. A reader ignores unknown fields when the line's `v` is supported and rejects any line whose `v` is greater than it supports with the help line `run ks self update`.

Every line has `v` (integer, 1) and `type`. The first line has type `identity` and no other line does. Lines are never edited or removed. A new fact is a new line.

### identity

| Field | Type | Meaning |
| --- | --- | --- |
| `owner` | String | Registry owner. Must match the file path. |
| `name` | String | Package name. Must match the file path. |
| `owner_id` | Integer | Immutable numeric GitHub account id. |
| `repo_id` | Integer | Immutable numeric GitHub repository id. |
| `created_at` | Timestamp | When the service created the entry. |

Timestamps are UTC, written `YYYY-MM-DDTHH:MM:SSZ`, and nothing else.

### transfer

A `transfer` line replaces the recorded `owner_id` or `repo_id`, and it is the only way to change them. It has `owner_id`, `repo_id`, `at` and `reason`. The service writes it only after a manual review. A `publish` line whose source repository does not match the latest recorded ids is refused by the service, so a recycled login or a transferred repository cannot take over a name.

### publish

| Field | Type | Meaning |
| --- | --- | --- |
| `version` | String | Semantic version, from the git tag. |
| `source` | String | Canonical source, `git+https://github.com/<owner>/<repo>` with an optional `?subdir=<path>`. It must parse and print back unchanged. |
| `commit` | String | 40 lowercase hex digits. The service requires the commit to be on the default branch of the repository. |
| `tag` | String | The git tag that named the version. |
| `checksum` | String | Tree checksum of the package folder at `commit`, `sha256:` and 64 lowercase hex digits. See [checksum](checksum.md). |
| `dependencies` | Array | Declared dependencies, each `{name, req, source}`. `source` is a canonical `git+` source (a `path+` source is invalid) and is required, so a record never causes a short-name lookup. |
| `executables` | Array | One `{kind, id, digest, powers, declared}` per executable part with declared powers that at least one supported agent runs. `kind`, `id`, `digest` and `powers` have the shape of a lock approval. `kind` is `hook`, `mcp`, `lsp`, `monitor`, `module` or `setting`. `digest` is the [per-part digest](executable-parts.md). `declared` is described in [declared powers](#declared-powers). |
| `agents` | Array | Supported agents, `claude` and `codex`. |
| `description` | String | Optional one-line description. |
| `checks` | Object | Static check results: `manifest_valid` (boolean) and `flagged` (array of strings, empty when nothing was flagged). |
| `publisher` | String | How the caller proved control: `oidc` or `device`. |
| `published_at` | Timestamp | Set by the service. |

Skill and command frontmatter hooks use the Markdown file path in a `hook` ID.
Agent frontmatter hooks ignored by all supported agents are absent from
`executables`.

#### Declared powers

`declared` is required. It has exactly the keys `fs` (an object with `read` and `write`), `net`, `env` and `exec`, and every list is present, even when empty. A missing or extra key makes the file invalid. It holds the powers the package's `ks.toml` declares for the executable part.

```json
{"fs":{"read":["~/.config/foo"],"write":[]},"net":["api.example.org"],"env":[],"exec":["git"]}
```

- Each list is strictly ascending by UTF-8 bytes, so it has no duplicates. The manifest may declare entries in any order, with duplicates. The service writes the sorted, distinct set, which is the set the powers digest already hashes. Compare bytes, not UTF-16 code units: `"\uff5e"` sorts before `"\ud800\udc00"` (U+10000) because its UTF-8 bytes begin with `ef` and the others with `f0`.
- At most 32 entries per list, at most 128 bytes per entry, and at most 4096 bytes of entries in one table. The constants are `MAX_POWER_ENTRIES`, `MAX_POWER_ENTRY_BYTES` and `MAX_POWER_TABLE_BYTES` in `knacksack_index::powers`. The manifest validation and the index parser use the same ones.
- The `powers` digest must equal the [powers digest](lock.md#approval-entries) of this table. A line where it does not is invalid, and so is the whole file, like any other invalid line. The service refuses a publish before it would write such a line.
- An entry is not empty. The parser checks shape, order, the caps and the digest, and nothing about the characters in an entry, because a stricter parser would invalidate lines that were valid when published if the unsafe-character list grows. The service writes only entries that passed the manifest rules below, and clients remove unsafe characters, and replace backticks, when they show an entry.

Manifest entries follow these rules, in `ks.toml` validation and again in the service: no blank entry; no control, bidirectional, zero-width, joiner, variation selector, filler, tag or non-ASCII space character (`knacksack_index::text::is_unsafe_entry`, the same list the service applies to hook and server IDs; descriptions and other prose use the narrower `is_unsafe`); no quote or backtick; `net` entries are ASCII without spaces, commas or semicolons; `fs` entries are rooted paths without `..` components. See the [authoring guide](authoring.md#check-your-work) for the `env` and `exec` entry rules.

The table is the publisher's declaration. Nothing in the index enforces it, and the client checks it against the real manifest only when it writes a lock: it recomputes the digest from the fetched `ks.toml` and requires it to equal `powers`.

A version appears once. A second `publish` line with the same `version` makes the file invalid, and a `version` with build metadata (`1.0.0+a`) is invalid, so `1.0.0+a` and `1.0.0+b` cannot both exist. `published_at` must not be earlier than the identity's `created_at`. Versions are immutable.

### yank, unyank, delist

- `yank` has `version`, `kind`, `reason` and `at`. `kind` is `yank` or `malware`. A yanked version is skipped by new resolutions and stays installable from a lock, with a warning. A `malware` yank also fails a `--locked` install.
- `unyank` has `version` and `at`. It is invalid for a version with a `malware` yank.
- `delist` has `reason` and `at`. It removes the package from short-name resolution and search. A full `owner/name` still resolves, and install warns.

A `yank`, `unyank` or `delist` line may only refer to a version that an earlier line published, and a `delist` needs at least one earlier `publish`. A plain `yank` after a `malware` yank leaves the version in the `malware` state. The state of a version is the result of its lines read in order.

## meta.json

| Field | Type | Meaning |
| --- | --- | --- |
| `index_version` | Integer | 1. |
| `serial` | Integer | Increases with every publication of the index. |
| `generated_at` | Timestamp | When the snapshot was built. |
| `expires_at` | Timestamp | The client refuses the snapshot after this time. |
| `cooling_days` | Integer | Cooling period for short names, 7 in version 1. |
| `min_client` | String | Lowest client version that can read this index. |
| `snapshot_digest` | String | `sha256:` digest of the exact bytes of `v1/snapshot.json`. |
| `signature` | Object | `{key_id, value}`, `value` is base64. |

`snapshot_digest` is SHA-256 of the bytes of `v1/snapshot.json` as served, written `sha256:` and 64 lowercase hex digits. A client fetches `meta.json` and `v1/snapshot.json`, checks the digest, and then checks every package file or hint it reads against the snapshot. It never needs to read the whole index.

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

`min_client` is signed so that a mirror cannot lower it to push an old client onto a newer index. The parser rejects a `min_client` that contains a line break, because it would not fit on one signed line. The signature is Ed25519 over those bytes, made by an online signing key that `v1/keys.json` lists. The client pins root keys only; neither `meta.json` nor `keys.json` supplies a trusted root. The index format carries `signature` and the parser keeps it as text. The client enforces `min_client` and `cooling_days`, and checks the base64 form of the signature when it verifies it. Signature verification belongs to the client, and the key holder and the rotation steps are a decision for the registry service.

## snapshot.json

```json
{"v":1,"files":{"v1/p/owner/name.jsonl":{"sha256":"<64 hex>","len":123}}}
```

`files` lists every file under `v1/p/` and `v1/s/`, keyed by its path relative to the index root. `sha256` is the lowercase hex SHA-256 of the file bytes and `len` its length in bytes. A path outside `v1/p/` and `v1/s/`, such as `meta.json`, is invalid. The reader rejects duplicate keys. The service writes keys in UTF-8 byte order with no insignificant whitespace, and the digest in `meta.json` covers those exact bytes. A file the client reads must be listed, and its bytes must match `sha256` and `len`, or the client treats the snapshot as stale and refetches without cache once before failing.

## keys.json

```json
{"v":1,"serial":1,"expires_at":"2027-01-01T00:00:00Z","keys":[{"key_id":"k1","public":"<base64>","not_before":"2026-12-01T00:00:00Z","not_after":"2027-03-01T00:00:00Z"}],"signature":{"key_id":"root1","value":"<base64>"}}
```

`keys.json` delegates signing to online keys. A root key held offline signs it. The signed message is `knacksack-keys-v1`, then `serial=<serial>`, `expires_at=<expires_at>`, and one `key=<key_id>,<public>,<not_before>,<not_after>` line per key in UTF-8 byte order of `key_id`, each line ending in a line feed. A `meta.json` signature is valid only when its `key_id` is listed, the signing time falls between `not_before` and `not_after`, and the list verifies against a pinned root key. The client keeps the highest `serial` of `keys.json` it has accepted. Revoking an online key means publishing a new `keys.json` without it. Rotating a root key needs a client release. The parser keeps `public` and `value` as text; verification belongs to the client.

A client stores the highest `serial` it has accepted and refuses a lower one, an expired snapshot, or a `generated_at` more than one day ahead of its own clock.

## Short-name hint

`v1/s/<short>.json` is `{"v":1,"short":"<short>","candidates":[{"owner":"...","name":"..."}]}`. A client treats it as a list of files to read. It reads each candidate's package file, trusts only that file, and ignores a candidate whose name differs from `short`. A candidate that the hint names and the snapshot does not list is an error, because the hint would otherwise hide a package from the ambiguity check.

## Short-name resolution

`ks add <short>` resolves to a registry package only when all of these hold:

1. Exactly one candidate exists across the hint and the user's own sources. Two candidates make an error that lists the full names.
2. The package's `identity.created_at` is at least `cooling_days` before the client's effective time, which is the `generated_at` of the signed `meta.json`, never the local clock. A user setting may lengthen the period and never shorten it.
3. The package is not delisted. A delisted candidate still counts toward rule 1, so delisting a package never makes another candidate unambiguous.

A full `owner/name` skips these rules. A minimum release age for upgrades is a client policy and has no field in the index.

## Verifying a record against git

The client checks a record before it writes anything to the lock. Any mismatch stops the install.

1. Fetch `source` and read `commit`. The commit must exist.
2. Compute the tree checksum of the package folder at that commit and require it to equal `checksum`.
3. Read `ks.toml` at that commit and require `[package].name` to equal the registry `name`.
4. The set of executable parts with powers tables in the package must match `executables` by kind and ID. Every table must name a part that a supported agent runs. For each entry, compute the [per-part digest](executable-parts.md) of the matching part and require it to equal `digest`. The `powers` digest must equal the digest of the matching powers table in the manifest.
5. Require `source` to name the same GitHub owner as the registry `owner`.

Agreement with an existing lock entry is a separate check. The lock's `source`, `commit` and `checksum` must equal the record's. A difference is reported and the lock is not changed. A locked package whose version carries a `malware` yank fails `--locked` installs, and a changed `owner_id` is reported.

## Trust model

The root of trust in version 1 is the signing key the client pins, together with the publish service that holds the private key. A compromised CDN can withhold updates until `expires_at` and cannot alter a file or roll the index back. The lock pins `commit` and `checksum`, so a changed index cannot change an installed package, and `ks check` reports lock changes that add approvals.

## Versioning

`index_version`, the `v1` path and the `v` of each line version the format. A change that adds an optional field keeps `v`. A change that removes or reinterprets a field raises `v` and the path.
