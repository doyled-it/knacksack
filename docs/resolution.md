<!-- diataxis: explanation -->

# Dependency resolution

`ks lock` resolves project dependencies and writes [`ks.lock`](lock.md) beside `ks.toml`. Use [`-g`](commands.md#global-options) for global scope.

The lock records these details for each selected package.

- Its canonical source.
- Its version, when available.
- Its [tree checksum](checksum.md). For a path package, `ks` hashes the current contents.
- Its commit, for a Git package.

## Package sources and names

The canonical source includes the subdirectory. Two marketplaces offering the same repository and folder offer the same package.

- Different folders identify different sources.
- [Git or HTTPS marketplaces](manifest.md#marketplaces) use a repository string or a `url` table.
- An HTTPS marketplace manifest must point to public HTTPS Git sources for its plugins.

The resolver looks up a named marketplace in this order.

1. The parent’s marketplace context.
2. An explicit marketplace URL.
3. A root alias.
4. The built-in `claude-plugins-official` marketplace.

- **Root alias named `claude-plugins-official`.** It takes precedence over the built-in. The lock command reports the override when it uses the alias.
- **Bare short name.** Only the root can search by short name. The search covers the registry, declared marketplaces, and the built-in marketplace.
- **Registry short-name match.** It must be the only candidate and past its cooling period.
- **Delisted registry package.** Use the full `owner/name`. The lookup warns about the delisting.
- **Ambiguous short name.** Choose a source with [`registry`, `git`, `marketplace`, or `path`](manifest.md#dependencies). The `registry` field takes `owner/name`.

### Folder marketplaces

An inline [`path` table](manifest.md#marketplaces) reads the working-tree catalog and local plugins.

- Unqualified dependencies in the catalog entries or local plugins use that catalog, even when an entry installs a Git package.
- Fetched Git manifests cannot use folder marketplaces.
- Only the root can name a folder alias.
- Relative paths in the lock let other checkouts use the same folder layout.

| Catalog or tree state | Result |
| --- | --- |
| Changed | Lock, sync, and update resolve again. With `--locked`, they exit 4. |
| Folder missing | Exits 1, including with `--locked`. |

## Versions and pins

The resolver prefers a compatible locked version. Otherwise, it tries the newest matching tag first.

| Git version or pin | How the resolver treats it |
| --- | --- |
| `1.2.3` or `v1.2.3` | Both spellings represent the same SemVer version. |
| `<name>--v1.2.3` | Takes precedence for that version in a subdirectory package. See [`ks release`](authoring.md#release-the-committed-version). |
| Prerelease | A prerelease requirement can match a prerelease with the same major, minor, and patch. |
| Tagless package with `*` | Accepts the marketplace commit or the default branch head. |
| `rev`, `branch`, or `tag` | Pins a Git dependency. Omit all three to let the resolver select a version. |
| Tagged commit | Can satisfy a range containing the tag’s version. |

- **Moved tag, existing lock.** A check warns and keeps the locked commit.
- **Moved tag, new lock.** Resolution selects the current commit and checksum.

## Transitive requirements

The resolver combines dependencies from three places.

- `ks.toml`
- `plugin.json`
- The marketplace catalog

The resolver applies these rules to the combined set.

- The selected version satisfies every constraint. For example, `>=1, <3` and `^2` together select 2.x.
- **One name, conflicting sources.** Resolution fails and lists both requirement chains.
- Align the sources or select a dependent version with compatible dependencies.
- Use `-v` to see how the solver derived the conflict.

## Unreadable versions

| Failure | Result |
| --- | --- |
| Transient failure on the newest match, such as a network error | Resolution fails with the source, version, and cause. Retry the command. Falling back could permit a downgrade. |
| Permanent failure, such as an invalid manifest or missing commit | The resolver warns and tries the next version. |

## Checking an existing lock

See [the lock command](commands.md#ks-lock) for when it replaces the file and [the exit codes](environment.md#exit-codes) for locked checks.

### Path packages

- **The lock satisfies the manifest and checksums match.** Verification works offline.
- **A checksum changes.** Resolution runs again and picks up dependency changes.
- The checksum excludes top-level `ks.lock` and `.git`.

### HTTPS marketplaces

| Manifest state | Result |
| --- | --- |
| Cached body matches the locked checksum | Verification works offline. |
| Cached body is missing or differs | The resolver fetches it. |
| Fetched body differs from the lock | Exits 4 with `--locked`. Otherwise, the resolver runs normally. |
| Previous body is available and the fetch changed | Both modes report name and source changes. |
| First lock | Reports the URL, checksum, and plugin count. |

### Platform and offline limits

- Windows lacks executable bits on path packages.
- A macOS or Linux path package lock with executable files fails a Windows `--locked` check.
- Git records executable modes, so Git checksums are portable.
- Offline verification uses locked branch and tag commits.
- Offline verification cannot see new registry yanks or malware flags.
