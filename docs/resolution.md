<!-- diataxis: explanation -->

# Dependency resolution

`ks lock` resolves the `[dependencies]` in your project or global `ks.toml`.
It writes the resulting dependency graph to `ks.lock` beside the manifest.
Run `ks lock -g` for the global configuration. The lock records each package's
canonical source, selected version when available, and tree checksum. Git
packages also record a commit. Path packages use the current directory contents
for their checksum. See the [lockfile format](lock.md) and
[checksum format](checksum.md).

## Package sources and names

Knacksack identifies a package by its canonical source, including the package
subdirectory. Two marketplaces that point to the same repository and
subdirectory provide the same package. Two subdirectories in one repository
are separate packages.

A marketplace dependency selects a package by name within that marketplace.
For a dependency inherited from a marketplace, resolution first uses the
parent's marketplace context. It then checks an explicit marketplace URL, a
name in the root manifest's `[marketplaces]` table, and the built-in
`claude-plugins-official` marketplace, in that order. The root table can define
`claude-plugins-official` itself. When resolution uses that entry, `ks lock`
reports that the root entry shadows the built-in one.

A string in `[marketplaces]` identifies a Git repository. Use an inline
table for an HTTPS marketplace manifest. Each plugin in the manifest must
have its own public HTTPS Git source.

```toml
[marketplaces]
example-org = "https://example.org/skills.git"
tools = { url = "https://example.org/catalog/marketplace.json" }

[dependencies]
example = { marketplace = "tools" }
```

A `path` table selects a [folder marketplace](manifest.md#marketplaces). The
catalog and local plugins come from the working tree. An unqualified
dependency in a folder catalog entry uses that same catalog, even when
the entry installs a Git package. A local plugin's own manifest can also
resolve an unqualified dependency in the folder catalog that supplied it.
Dependencies declared in a fetched Git package cannot use a folder
marketplace. Only the root manifest can name a folder marketplace alias.

When the catalog or a plugin tree changes, the next lock, sync or update
resolves it again. With `--locked`, changed content exits 4 and a missing
marketplace folder exits 1. A relative folder path in the lock lets another
checkout use the same arrangement of folders.

A bare dependency in your root manifest is a short name. The resolver checks
the registry, every marketplace you declare and the built-in marketplace, and
uses the registry package only when it is the one candidate and has passed the
cooling period. Pin a package with `registry = "owner/name"`, or give an
explicit source such as `git`, `marketplace`, or `path`. Short names resolve
only in the root manifest. A delisted package still resolves by its full
`owner/name` with a warning, and is never chosen as a short name.

## Versions and pins

Knacksack recognizes Git tags such as `1.2.3` and `v1.2.3` as semantic
versions. For a package in a repository subdirectory, the tag
`<name>--v1.2.3` takes precedence for that version, matching
[`ks release`](authoring.md). The resolver prefers a compatible locked
version and otherwise tries the newest matching tagged version first.
A prerelease can match a requirement that names a prerelease with the
same major, minor, and patch numbers.

For a tagless package, use the wildcard requirement `*` to accept the
marketplace's selected commit or the repository's default branch head.
Use `rev`, `branch`, or `tag` to pin Git resolution to a specific revision.
A commit with a recognized semantic version tag can also satisfy a version
range that includes that version.

If a tag has moved and resolution encounters it while checking a locked
version, `ks lock` warns and keeps the locked commit. A new lock selects
and records the commit and its checksum at the time of resolution.

## Transitive requirements

For each package, Knacksack combines dependency declarations from its
`ks.toml`, its `plugin.json`, and its marketplace entry. If several
declarations name the same dependency, the chosen version must satisfy
every constraint. For example, `>=1, <3` and `^2` together require a version
in the 2.x series.

If one dependency name points to two sources, the resolver reports the
conflicting sources and the requirements that led to them. Change the
declarations to use a shared source, or select a version of a dependent
package whose dependencies agree with the rest of the graph. The error lists
the requirement chains that reach each source. Add `-v` to see the solver's
step-by-step derivation as well.

## Unreadable versions

When the newest matching version cannot be read, the resolver does not pick an
older one by itself. A network failure is worth retrying, and silently falling
back would let a flaky or hostile network downgrade a package. In that case
`ks lock` fails, names the source, the version and the cause, and asks you to
retry. A version that can never be read, such as one with an invalid manifest
or a missing commit, is skipped with a warning and the next version is used.

## Checking an existing lock

A regular `ks lock` only replaces `ks.lock` when the resolved lock changes.
`ks lock --locked` checks for changes without writing the file. It exits
with status 4 when the lock needs to be created or updated. An existing
lock that satisfies the manifest can be checked offline while the path
package checksums still match. A changed path checksum triggers resolution
so changes to that package's dependencies reach the lock. Path checksums
exclude the package's top-level `ks.lock` and `.git` entries.

For an HTTPS marketplace, the lock records the checksum of the manifest.
A cached body that matches the lock can be checked offline. If the current
cache entry is missing or has a different checksum, Knacksack fetches the URL.
When the fetched checksum changes, `ks lock --locked` exits 4 and
`ks lock` resolves against the new manifest. Both report changes to plugin
names and sources when the previous locked body is available. The first lock
for a marketplace reports the URL, checksum, and plugin count.

Windows cannot observe the executable bit on files in a path package. A path
package with executable files has a different checksum on Windows than on
macOS or Linux. If the lock was made on macOS or Linux for such a package,
`ks lock --locked` fails on Windows. Git packages keep the same checksum
across platforms because Git records file modes.

The offline check accepts the locked commits for branch and tag pins.
It cannot see new registry yanks or malware flags.
