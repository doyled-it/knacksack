<!-- diataxis: how-to -->

# Add, update and remove packages

Run these commands from your project. Use `-g` for the global installation.

Changes apply in this order:

1. `ks.toml`
2. `ks.lock`
3. Agent installations

See the [command reference](commands.md) for options.

## Add a package

Choose the command for your source:

```console
$ # By name
$ ks add superpowers
$ ks add superpowers@^7

$ # From Git
$ ks add example --git https://example.org/team/skills.git
$ ks add roadmap --git https://example.org/team/skills.git --subdir plugins/roadmap

$ # From a known marketplace or registry entry
$ ks add example --marketplace tools
$ ks add example --registry team/example

$ # From a local folder
$ ks add example-skill --path skills/example-skill
```

**More than one short-name match.** `ks` lists every match. Choose an explicit source ([resolution](resolution.md#package-sources-and-names)).

| Option | Effect |
| --- | --- |
| `--rev <commit>` | Pin Git to a commit. |
| `--tag <tag>` | Pin Git to a tag. |
| `--branch <branch>` | Pin Git to a branch. |
| `--agent <agent>` | Target `claude` or `codex`. All present agents are the default. |
| [`--without <part>`](commands.md#excluding-parts) | Exclude a part. |

Declare a Git marketplace and add both packages in one edit:

```console
$ ks add --marketplace team-skills=https://example.org/team/skills roadmap helper
```

- The command writes `team-skills` to `[marketplaces]`.
- **Unpublished branch.** Push it, then use the HTTPS repository URL.
- **After install.** Check `Next` for restarts.

<a id="confirm-hooks-and-mcp-servers"></a>

## Confirm executable parts

Review parts that need approval on this machine. A lock approval can still require local confirmation.

Executable parts include:

- Hooks.
- MCP servers.
- Language servers.
- Monitors.
- Modules.
- Command settings.

The prompt shows:

- Which agent runs each part.
- Why approval is needed.
- What powers the publisher declares.

Use `-v` to see every declared entry.

| Key | Action |
| --- | --- |
| `y` | Approve and install. |
| `n` or Enter, or Esc or Ctrl-C in full-screen review | Decline and exit 1. The manifest, lock, approvals and agent settings stay unchanged. |
| `c` | Open the exclusion picker when offered. |

| In the picker | Action |
| --- | --- |
| Arrow keys or `j` and `k` | Move. |
| Space | Toggle a group. |
| Enter | Review the selection. |
| Esc | Go back to the question with previous choices. |
| Ctrl-C | Decline full-screen review. The plain picker returns to the question with previous choices. |
| `y` at confirmation | Install the remaining parts. |

- With `TERM=dumb`, answer one line per group.
- Exclusions stay in `without` on update and apply to every agent.
- The picker works on direct dependencies only.
- **Transitive dependency.** Add it directly to exclude a part:

  ```console
  $ ks add <package> --without <part>
  ```

- A loader event removes all its hooks.
- A frontmatter hook needs a skippable skill, command or agent.
- See [hook and container selectors](commands.md#excluding-parts).
- **No terminal and installation needs approval.** The command refuses and exits 1.
- After review, [`--trust`](commands.md#ks-sync) accepts every listed part without exclusions.

> [!WARNING]
> “The publisher says” signals a claim. Treat undeclared parts as able to do anything.

- See [what the sandbox enforces](sandbox.md).

<a id="when-an-update-asks-again"></a>

### Review changed approvals

The lock records declarations and approvals per part. See [when a change requires approval](commands.md#when-approvals-carry-over).

## See what is outdated

Compare locked versions with available releases:

```console
$ ks outdated
Package  Current  Compatible  Latest  Registry
hooky    1.0.0    1.1.0       1.1.0   -
plain    1.0.0    1.1.0       1.1.0   -
```

| Column | Meaning |
| --- | --- |
| Compatible | Newest version your requirement allows. |
| Latest | Newest available version. |

## Update

Preview the changes, then apply them:

```console
$ ks update --dry-run
$ ks update
```

- The preview lists parts that need approval.
- Use `-v` for per-part lines even without new approvals.

Update only one package:

```console
$ ks update hooky
```

| Change | Restart |
| --- | --- |
| Executable code or definition | You may need two restarts. The old version may run at the first start. |
| Skill or text only | Restart once. No executable warning appears. |

## Remove

Remove a direct dependency:

```console
$ ks remove plain
Removed 1 dependency in 1.82s
```

**Another dependency needs it.** The package stays installed.

## Start with an empty manifest

Create a manifest to edit or commit:

```console
$ ks init
$ # Global manifest
$ ks init -g
```

Open the generated manifest to add dependencies:

```toml
# Packages this project installs. Add one with `ks add <name>`.
[dependencies]
```

- Run [`ks lock`](commands.md#ks-lock) after edits.
- **Orphan lock.** Restore `ks.toml` or delete the lock to start again.

<a id="install-exactly-what-the-lock-says"></a>

## Reproduce an installation from the lock

Check out the manifest and lock on another machine or in CI.

Install without updating the lock:

```console
$ ks sync --locked
```

- **Manifest and lock disagree.** Prints `error: ks.lock is out of date` and exits 4 without changes.
- **A locked hook or MCP server needs local approval.** Review it before running:

  ```console
  $ ks sync --locked --trust
  ```

## Work offline or when the registry is down

**`ks` cannot check a registry install for yanks.** Sync stops before making changes.

Reconnect or install from the lock without the registry check:

```console
$ ks sync --skip-registry-check
```

- Sync still verifies tree checksums.
- The command [warns once](commands.md#ks-sync) with the unchecked package names.
- Git and marketplace packages skip registry checks.

## Recover from a failed install

| Failure | Result |
| --- | --- |
| Fetch fails | The manifest, lock and installations stay unchanged. |
| Install fails after writing the lock | Both files keep the change. Fix the cause, then run `ks sync`. |
