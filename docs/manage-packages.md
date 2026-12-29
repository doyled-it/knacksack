<!-- diataxis: how-to -->

# Add, update and remove packages

Run from a project or use `-g` for the global installation. Changes apply in order: `ks.toml`, `ks.lock`, agents. See [all options](commands.md).

## Add a package

Pick the source that matches where the package lives.

```sh
# By name, with or without a version requirement
ks add superpowers
ks add superpowers@^7

# From Git, or a subdirectory in a Git repository
ks add example --git https://example.org/team/skills.git
ks add roadmap --git https://example.org/team/skills.git \
  --subdir plugins/roadmap

# From a declared marketplace or an exact registry entry
ks add example --marketplace tools
ks add example --registry team/example

# From a project folder
ks add local-skill --path skills/local-skill
```

- A bare name searches the registry and declared marketplaces. If multiple sources match, `ks` names them. Choose an explicit source. See [source resolution](resolution.md#package-sources-and-names).
- Pin Git with `--rev <commit>`, `--tag <tag>` or `--branch <branch>`. Select one agent with `--agent claude` or `--agent codex`.
- Use [`--without`](commands.md#excluding-parts) to exclude a part.

To declare a Git marketplace and add several packages from it in one edit:

```sh
ks add --marketplace team-skills=https://example.org/team/skills roadmap helper
```

This adds `team-skills` to `[marketplaces]`. To use an unpublished branch, push it first and use the repository's HTTPS URL.

Success looks like `Installed 1 package in 2.4s`. Check `Next` for restart instructions.

<a id="confirm-hooks-and-mcp-servers"></a>

## Confirm executable parts

`ks` reviews executable parts in one prompt when this machine needs confirmation, even with approvals in the lock. It shows each part's agent, reason and declared powers: hooks, MCP and language servers, monitors, modules and command settings. Use `-v` for every declared entry.

```text
? Let hooky run this code?
  y  yes, install everything
  n  no, install nothing (default, same as Enter)
  c  choose parts to leave out
```

| Key | Action |
| --- | --- |
| `y` | Approve and install. |
| `n` or Enter | Decline. Exits 1 and preserves the manifest, lock, approvals and agent settings. |
| `c` | Open the exclusion picker when offered. |

In the picker, move with arrows or `j` and `k`, toggle with Space and press Enter to review the selection. Esc or Ctrl-C returns to confirmation with your previous choices. Set `TERM=dumb` to answer one line per group. Press `y` at confirmation to install the rest. See [sync approvals](https://github.com/doyled-it/knacksack/blob/main/docs/sync.md#executable-part-approvals).

- Exclusions apply to all agents and stay in the manifest's `without` list on update.
- Excluding a loader hook event removes every hook for that event. Excluding a frontmatter hook removes its skill, command or agent definition. A hook without a skippable container stays.
- The picker can exclude parts of direct dependencies only. Add a transitive package directly with `ks add <package> --without <part>` to exclude a part.

> [!IMPORTANT]
> “The publisher says” introduces a claim. Treat a part with no declared powers as able to do anything. The review shows the limits this machine can apply.

Without a terminal the command refuses instead of asking:

```text
error: hooky's hook and MCP server need confirmation on this machine
  help: run `ks add hooky --git https://example.org/hooky.git` in a terminal,
        or run `ks add hooky --git https://example.org/hooky.git --trust`
```

In scripts, `--trust` accepts every listed part without a prompt or exclusions.

The lock records the declaration. macOS and Linux enforce it for wrapped commands. See [which parts run without enforcement](sandbox.md). `ks why` and `ks info` use the review's wording.

### When an update asks again

The lock records an approval for each executable part the installation uses. An update asks again only for the parts it affects:

- A change to a skill's Markdown body asks nothing when the package hashes only its frontmatter. A version bump alone asks nothing when it changes no shared code.
- A change to one loader hook's definition, such as its command in `hooks/hooks.json`, asks again for that hook only. A change inside hashed Markdown frontmatter also changes the shared code, so all executable parts in the package need a new approval.
- A change to a script or any other file the package ships asks again for every executable part in the package, because any of them could run it. The prompt says "code shipped with this package changed".
- A change to the powers a part declares asks again for that part, and the update preview says what the part now also does or no longer does.

[Executable part digests](executable-parts.md) lists exactly which files count.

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

```sh
ks update --dry-run
ks update
```

```text
hooky 1.0.0 -> 1.1.0
plain 1.0.0 -> 1.1.0
hooky's hook: session_start (hooks/hooks.json) (the definition changed since you approved 1.0.0)
```

- The preview lists parts that need approval. Add `-v` to show per-part lines when none need review.
- Use `ks update hooky` to update one package.
- Changed executable definitions or code can need two restarts because the old version can run at the first start. Skill- or text-only updates ask for one restart without that cause.

## Remove

Remove a direct dependency with `ks remove`.

```sh
ks remove plain
```

```text
Removed 1 dependency in 1.82s
```

A package that another dependency still needs stays installed.

## Start with an empty manifest

Create a manifest to commit or edit by hand.

```sh
ks init
# For the global manifest:
ks init -g
```

```toml
# Packages this project installs. Add one with `ks add <name>`.
[dependencies]
```

Run [`ks lock`](commands.md#ks-lock) after editing dependencies. For an orphan lock, restore `ks.toml` or delete the lock to start again.

## Install exactly what the lock says

On another machine, or in CI, check out `ks.toml` and `ks.lock` and run:

```sh
ks sync --locked
```

If the manifest and lock disagree the command prints `error: ks.lock is out of date`, exits with code 4 and changes nothing. If the lock needs a hook or MCP server confirmed on this machine, run `ks sync --locked --trust` once it has been reviewed.

## Work offline or when the registry is down

A sync that installs a registry package checks the registry for yanks first. If the registry cannot be reached, the sync stops before it changes anything and tells you how to continue:

```text
error: could not reach the registry
  cause: could not check the registry for yanks
  help: reconnect, or run `ks sync --skip-registry-check` to install from the
        lock without the check
```

`ks sync --skip-registry-check` installs from the lock, still verifies each tree's checksum, and prints one warning that lists the packages it did not check. Packages that came from Git or a marketplace are not registry-checked in the first place.

## Recover from a failed install

A failed fetch leaves the manifest, lock and installations unchanged.

> [!IMPORTANT]
> If installation fails after writing the lock, both files keep the change. Fix the cause and run `ks sync`.
