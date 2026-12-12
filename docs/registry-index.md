<!-- diataxis: reference -->

# Registry index format

This page defines the public registry index, version 1. The publish service writes it and the client reads it. The index is a locator: the client verifies every record against the git commit it names, and a lock entry always wins over the index.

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
| `executables` | Array | One `{kind, id, digest, powers}` per hook or MCP server, in the same shape as a lock approval. `kind` is `hook` or `mcp`. |
| `agents` | Array | Supported agents, `claude` and `codex`. |
| `description` | String | Optional one-line description. |
| `checks` | Object | Static check results: `manifest_valid` (boolean) and `flagged` (array of strings, empty when nothing was flagged). |
| `publisher` | String | How the caller proved control: `oidc` or `device`. |
| `published_at` | Timestamp | Set by the service. |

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
| `root_digest` | String | Digest over every file under `v1/p` and `v1/s`. |
| `signature` | Object | `{key_id, value}`, `value` is base64. |

`root_digest` is SHA-256 over the ASCII tag `knacksack-index-root-v1`, a zero byte, then for each file in UTF-8 byte order of its path relative to the index root: the path, a zero byte, the file's lowercase hex SHA-256 and a line feed. The text form is `sha256:` and 64 lowercase hex digits. The package files and the short-name hints are therefore covered by the signature. The caller supplies the file list. A path outside `v1/p` and `v1/s`, such as `meta.json`, and a duplicate path are errors.

The signed message is these lines in order, each ending in a line feed:

```text
knacksack-index-v1
serial=<serial>
generated_at=<generated_at>
expires_at=<expires_at>
cooling_days=<cooling_days>
root_digest=<root_digest>
```

The signature is Ed25519 over those bytes. The client pins the public keys; `meta.json` never supplies a trusted key. The index format carries `signature` and the parser keeps it as text. The client enforces `min_client` and `cooling_days`, and checks the base64 form of the signature when it verifies it. Signature verification belongs to the client (issue #23), and the key holder and the rotation steps are a service decision (issue #22).

A client stores the highest `serial` it has accepted and refuses a lower one, an expired snapshot, or a `generated_at` more than one day ahead of its own clock.

## Short-name hint

`v1/s/<short>.json` is `{"v":1,"short":"<short>","candidates":[{"owner":"...","name":"..."}]}`. A client treats it as a list of files to read. It reads each candidate's package file, trusts only that file, and ignores a candidate whose file is missing or whose name differs from `short`.

## Short-name resolution

`ks add <short>` resolves to a registry package only when all of these hold:

1. Exactly one candidate exists across the hint and the user's own sources. Two candidates make an error that lists the full names.
2. The package's `identity.created_at` is at least `cooling_days` before the client's effective time, which is the later of its own clock and the snapshot's `generated_at`. A user setting may lengthen the period and never shorten it.
3. The package is not delisted.

A full `owner/name` skips these rules. A minimum release age for upgrades is a client policy and has no field in the index.

## Verifying a record against git

The client checks a record before it writes anything to the lock. Any mismatch stops the install.

1. Fetch `source` and read `commit`. The commit must exist.
2. Compute the tree checksum of the package folder at that commit and require it to equal `checksum`.
3. Read `ks.toml` at that commit and require `[package].name` to equal the registry `name`.
4. The set of hooks and servers in the package must equal the set in `executables`: an extra or a missing one is a mismatch. For each entry of `executables`, compute the executable digest of the matching hook or server files and require it to equal `digest`. The `powers` digest must equal the digest of the declared powers in the manifest.
5. Require `source` to name the same GitHub owner as the registry `owner`.

Agreement with an existing lock entry is a separate check. The lock's `source`, `commit` and `checksum` must equal the record's. A difference is reported and the lock is not changed. A locked package whose version carries a `malware` yank fails `--locked` installs, and a changed `owner_id` is reported.

## Trust model

The root of trust in version 1 is the signing key the client pins, together with the publish service that holds the private key. A compromised CDN can withhold updates until `expires_at` and cannot alter a file or roll the index back. The lock pins `commit` and `checksum`, so a changed index cannot change an installed package, and `ks check` reports lock changes that add approvals.

## Versioning

`index_version`, the `v1` path and the `v` of each line version the format. A change that adds an optional field keeps `v`. A change that removes or reinterprets a field raises `v` and the path.
