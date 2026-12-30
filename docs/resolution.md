<!-- diataxis: explanation -->

# Dependency resolution

`ks lock` resolves project dependencies and writes [`ks.lock`](lock.md) beside `ks.toml`. Add `-g` for global scope. Locks record canonical source, available version and [tree checksum](checksum.md), plus the Git commit for Git packages. Path packages hash current contents.

## Package sources and names

Canonical source includes the subdirectory. Marketplaces pointing to the same repo and folder offer one package. Distinct folders make distinct packages.

- A marketplace dependency looks up its name in the parent's marketplace context first, then explicit URL, root alias and built-in `claude-plugins-official`. A root alias with that name shadows the built-in and `ks lock` reports it when used.
- A [Git or HTTPS marketplace](manifest.md#marketplaces) uses a repository string or `url` table. HTTPS manifests require public HTTPS Git sources for each plugin.
- Root-only short names search the registry, declared marketplaces and built-in marketplace. A registry match needs to be the only candidate and past its cooling period. Delisted packages require full `owner/name` and warn. Disambiguate with `registry = "owner/name"`, `git`, `marketplace` or `path`.

### Folder marketplaces

A [`path` table](manifest.md#marketplaces) reads the working-tree catalog and local plugins.

- Unqualified dependencies in its catalog entries or local plugins use that catalog, even for entries installing Git packages. Fetched Git manifests cannot use folder marketplaces. Only the root can name a folder alias.
- Lock, sync and update re-resolve a changed catalog or tree. With `--locked`, changes exit 4 and a missing folder exits 1. Relative lock paths let other checkouts use the same layout.

## Versions and pins

Compatible locked versions win. Otherwise, the resolver tries the newest matching tag first.

- Git tags `1.2.3` and `v1.2.3` denote SemVer. For subdirectories, `<name>--v1.2.3` wins for that version, matching [`ks release`](authoring.md).
- A prerelease requirement can match a prerelease with the same major, minor and patch.
- For a tagless package, `*` accepts the marketplace commit or default branch head. Use `rev`, `branch` or `tag` to pin. A tagged commit can satisfy a range containing its version.
- If a tag moved, checking the locked version warns and keeps its commit. A new lock chooses the current commit and checksum.

## Transitive requirements

Resolution combines `ks.toml`, `plugin.json` and marketplace dependencies. Versions must satisfy every constraint (`>=1, <3` plus `^2` selects 2.x).

One name with conflicting sources fails and lists both requirement chains. Align sources or select a dependent version with compatible dependencies. Use `-v` for the solver derivation.

## Unreadable versions

| Failure | Result |
| --- | --- |
| Transient (such as network) on the newest match | Fail and show source, version and cause. Retry. Falling back could permit a downgrade. |
| Permanent (such as invalid manifest or missing commit) | Warn and try the next version. |

## Checking an existing lock

`ks lock` replaces changed locks only. `ks lock --locked` checks without writing and exits 4 if creation or update is needed.

- **Path packages:** if the lock satisfies the manifest and checksums match, verification works offline. Changed checksums trigger resolution, including dependency changes. Top-level `ks.lock` and `.git` are excluded.
- **HTTPS marketplaces:** a cached manifest with the locked checksum works offline. Missing or different cache bodies trigger a fetch. A changed fetch exits 4 with `--locked` or resolves normally. Both modes report name and source changes when the old body is available. First locks report URL, checksum and plugin count.
- **Cross-platform:** Windows lacks executable bits on path packages. A macOS or Linux lock for a path package with executable files fails Windows `--locked`. Git records modes, keeping Git checksums portable.
- **Offline limits:** uses locked branch and tag commits and cannot see new registry yanks or malware flags.
