<!-- diataxis: how-to -->

# Add, update and remove packages

Run these commands in a project, or add `-g` to act on the global installation. Every command that changes anything edits `ks.toml`, then `ks.lock`, then your agents, in that order. The [command reference](commands.md) lists every option.

## Add a package

Pick the source that matches where the package lives.

```sh
ks add superpowers                              # a name: looked up in the registry and your marketplaces
ks add superpowers@^7                           # with a version requirement
ks add example --git https://example.org/team/skills.git
ks add roadmap --git https://example.org/team/skills.git --subdir plugins/roadmap
ks add example --marketplace tools              # a marketplace declared in ks.toml
ks add example --registry team/example          # an exact registry package
ks add local-skill --path skills/local-skill    # a folder inside the project
```

A name with no source is looked up in the registry and in every marketplace you declare. If more than one source matches, `ks add` stops and names them. Pick one with an explicit source. See [dependency resolution](resolution.md#package-sources-and-names).

To pin a Git source, add `--rev <commit>`, `--tag <tag>` or `--branch <branch>`. To leave part of a package out, add `--without <part>`. To install for one agent only, add `--agent claude` or `--agent codex`.

Success looks like `Installed 1 package in 2.4s`, followed by one warning for each agent you now need to restart.

## Confirm hooks and MCP servers

Hooks and MCP servers run programs on your machine, so `ks` asks before it installs them. The first time a machine would install a package's hooks or MCP servers it asks once, even when the lock already holds an approval. The prompt shows one header per package, one line per part, why it asks, and what the publisher declared the part may do:

```text
hooky 1.0.0, for Claude Code and Codex:
  hook: session_start (hooks/hooks.json) runs `"${PLUGIN_ROOT}/bin/demo-hook.sh"`
    new
    declares no powers (set by the publisher, not enforced)
  MCP server: demo-mcp runs `python3 ${CLAUDE_PLUGIN_ROOT}/bin/mcp-server.py`
    new
    declares no powers (set by the publisher, not enforced)
Install these? [y/N]
```

Answer `y` to install. Any other answer changes nothing: the manifest, lock, approvals and agent settings stay as they were, and the command exits 1.

Without a terminal the command refuses instead of asking:

```text
error: hooky's hook and MCP server need confirmation on this machine
  help: run `ks add hooky --git https://example.org/hooky.git` in a terminal,
        or run `ks add hooky --git https://example.org/hooky.git --trust`
```

Add `--trust` to accept every listed part without a prompt, for example in a script. To skip a part for good, list it under `without` in the dependency's entry in `ks.toml`.

A declared power is a statement from the publisher. `ks` shows it and records it, and does not enforce it. The prompt wording is still changing; see [planned commands](planned.md#powers-and-the-confirmation-prompt).

## See what is outdated

```sh
ks outdated
```

```text
Package  Current  Compatible  Latest  Registry
hooky    1.0.0    1.1.0       1.1.0   -
plain    1.0.0    1.1.0       1.1.0   -
```

*Compatible* is the newest version your requirement allows. *Latest* is the newest that exists.

## Update

Preview first, then apply.

```sh
ks update --dry-run
ks update
```

```text
hooky 1.0.0 -> 1.1.0
plain 1.0.0 -> 1.1.0
hooky's hook: session_start (hooks/hooks.json) changed since you approved 1.0.0
```

The preview also lists the hooks and MCP servers that need a new confirmation. `ks update hooky` updates one package. After an update that changes a hook or MCP server, each agent may need two restarts, because the previous version can run once more on the first start.

## Remove

```sh
ks remove plain
```

```text
Removed 1 dependency in 1.82s
```

A package that another dependency still needs stays installed.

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

A failed fetch leaves the manifest, lock and installations unchanged. If the install step fails after the lock is written, both files keep the change. Fix the cause and run `ks sync`.
