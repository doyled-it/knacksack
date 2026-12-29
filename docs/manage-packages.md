<!-- diataxis: how-to -->

# Add, update and remove packages

Run from a project or use `-g` for the global installation. Changes apply in order: `ks.toml`, `ks.lock`, agents. See [all options](commands.md).

## Add a package

Pick the source that matches where the package lives.

```console
$ # By name
$ ks add superpowers
$ ks add superpowers@^7

$ # Git source
$ ks add example --git https://example.org/team/skills.git
$ ks add roadmap --git https://example.org/team/skills.git --subdir plugins/roadmap

$ # Explicit source
$ ks add example --marketplace tools
$ ks add example --registry team/example

$ # Local folder
$ ks add example-skill --path skills/example-skill
```

- [Short-name resolution](resolution.md#package-sources-and-names) lists all matches on ambiguity. Choose an explicit source.
- Pin Git with `--rev <commit>`, `--tag <tag>` or `--branch <branch>`. Target one agent with `--agent claude` or `--agent codex`. Exclude parts with [`--without`](commands.md#excluding-parts).

Declare a Git marketplace and add both packages in one edit:

```console
$ ks add --marketplace team-skills=https://example.org/team/skills roadmap helper
```

This writes `team-skills` in `[marketplaces]`. For an unpublished branch, push it first and use the HTTPS repository URL. After `Installed 1 package in 2.4s`, check `Next` for restarts.

<a id="confirm-hooks-and-mcp-servers"></a>

## Confirm executable parts

When this machine needs confirmation, even with lock approvals, one prompt shows each part’s agent, reason and declared powers. This includes hooks, MCP and language servers, monitors, modules and command settings. Use `-v` for all declared entries.

| Key | Action |
| --- | --- |
| `y` | Approve and install. |
| `n` or Enter | Decline. Exit 1, keeping manifest, lock, approvals and settings. |
| `c` | Open the exclusion picker when offered. |

Use arrows or `j`/`k` to move, Space to toggle and Enter to review. Esc or Ctrl-C restores previous choices. Use `TERM=dumb` for one line per group. Confirm with `y`.

Exclusions stay in `without` on update and apply to every agent. A loader event removes all its hooks. A frontmatter hook needs a skippable skill, command or agent. The picker works on direct dependencies only. For a transitive exclusion, use `ks add <package> --without <part>`.

> [!IMPORTANT]
> “The publisher says” signals a claim. Treat undeclared parts as able to do anything. The review shows [actual limits](sandbox.md).

Without a terminal, the command refuses. Review first, then use `--trust` to accept all listed parts without exclusions. The lock records declarations. `ks why` and `ks info` use the same wording.

### When an update asks again

The lock records approvals per executable part. Updates ask again for affected parts.

| Change | Approval |
| --- | --- |
| Markdown body with frontmatter-only hashing, or a version bump without code changes | None. |
| One loader hook definition | That hook only. |
| Hashed frontmatter, script or other shared package file | All executable parts. Look for “code shipped with this package changed”. |
| Declared powers | That part. The preview shows powers gained or lost. |

See [digest inputs](executable-parts.md).

## See what is outdated

Use `ks outdated` to compare locked versions with compatible and latest releases.

```console
$ ks outdated
Package  Current  Compatible  Latest  Registry
hooky    1.0.0    1.1.0       1.1.0   -
plain    1.0.0    1.1.0       1.1.0   -
```

*Compatible* is the newest version your requirement allows. *Latest* is the newest available version.

## Update

Preview first, then apply.

```console
$ ks update --dry-run
$ ks update
```

The preview lists parts needing approval. Use `-v` for per-part lines even without new approvals. Use `ks update hooky` for one package.

- Changed executable code or definitions can need two restarts. The old version may run at the first start.
- Skill- or text-only changes ask for one restart without that executable warning.

## Remove

Remove a direct dependency with `ks remove`.

```console
$ ks remove plain
```

```text
Removed 1 dependency in 1.82s
```

A package that another dependency still needs stays installed.

## Start with an empty manifest

Create a manifest to commit or edit by hand.

```console
$ ks init
$ # Global manifest
$ ks init -g
```

```toml
# Packages this project installs. Add one with `ks add <name>`.
[dependencies]
```

Run [`ks lock`](commands.md#ks-lock) after editing dependencies. For an orphan lock, restore `ks.toml` or delete the lock to start again.

## Install exactly what the lock says

On another machine, or in CI, check out `ks.toml` and `ks.lock` and run:

```console
$ ks sync --locked
```

If the manifest and lock disagree the command prints `error: ks.lock is out of date`, exits with code 4 and changes nothing. If the lock needs a hook or MCP server confirmed on this machine, run `ks sync --locked --trust` once it has been reviewed.

## Work offline or when the registry is down

Sync stops before changes if it cannot check a registry install for yanks. Reconnect, or install from the lock without that check:

```console
$ ks sync --skip-registry-check
```

Sync still verifies tree checksums and warns once with unchecked package names. Git and marketplace packages skip registry checks.

## Recover from a failed install

A failed fetch leaves the manifest, lock and installations unchanged.

> [!IMPORTANT]
> If installation fails after writing the lock, both files keep the change. Fix the cause and run `ks sync`.
