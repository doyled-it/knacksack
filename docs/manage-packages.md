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

<a id="confirm-hooks-and-mcp-servers"></a>

## Confirm executable parts

`ks` asks in one prompt before it installs executable parts that need confirmation on this machine, even when the lock already holds an approval. Along with hooks and MCP servers, the prompt can list language servers, monitors, modules and command settings for the agent that uses them. The prompt numbers each part and shows why it asks and what the publisher says the part needs. `-v` adds the full list of declared entries:

```text
hooky 1.0.0, for Claude Code and Codex:
  1. hook: session_start (hooks/hooks.json) runs `"${PLUGIN_ROOT}/bin/demo-hook.sh"`
    new
    The publisher says it only connects to `example.org` and runs `git`. Nothing enforces this yet.
  2. MCP server: demo-mcp runs `python3 ${CLAUDE_PLUGIN_ROOT}/bin/mcp-server.py`
    new
    does not say what it may do: assume it can read and write anything and reach any server
Enter s to skip selected hooks or MCP servers.
Install these? [y/N/s]
```

Answer `y` to install. Answer `s` to skip some parts: `ks` asks which numbers to leave out and installs the rest without a second prompt. A skip removes the part for every agent, and skips every loader hook for the chosen event. Skipping a skill or command frontmatter hook leaves out the whole skill or command. A frontmatter hook without a skippable container cannot be skipped on its own. `ks` records it as a `without` entry on the dependency in `ks.toml`, so it holds on later updates. You can skip parts only of packages you added yourself; a package that another package pulls in is all or nothing, and the error names the `ks add` command that adds it directly with `--without`. Any other answer changes nothing: the manifest, lock, approvals and agent settings stay as they were, and the command exits 1.

Every sentence about powers starts with "The publisher says" because a declaration is a claim, and nothing checks it yet. A part whose publisher declared nothing reads as able to do anything. Treat it that way.

Without a terminal the command refuses instead of asking:

```text
error: hooky's hook and MCP server need confirmation on this machine
  help: run `ks add hooky --git https://example.org/hooky.git` in a terminal,
        or run `ks add hooky --git https://example.org/hooky.git --trust`
```

Add `--trust` to accept every listed part without a prompt, for example in a script. `--trust` never skips a part.

A declared power is a statement from the publisher. `ks` shows it and records it, and does not enforce it. `ks why` and `ks info` word it the same way. See [planned work](planned.md#powers-and-the-confirmation-prompt) for the sandbox that will.

### When an update asks again

The lock records an approval for each executable part the installation uses. An update asks again only for the parts it affects:

- A change to a skill's Markdown body asks nothing when the package hashes only its frontmatter. A version bump alone asks nothing when it changes no shared code.
- A change to one loader hook's definition, such as its command in `hooks/hooks.json`, asks again for that hook only. A change inside hashed Markdown frontmatter also changes the shared code, so all executable parts in the package need a new approval.
- A change to a script or any other file the package ships asks again for every executable part in the package, because any of them could run it. The prompt says "code shipped with this package changed".
- A change to the powers a part declares asks again for that part, and the update preview says what the part now also does or no longer does.

[Executable part digests](executable-parts.md) lists exactly which files count.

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
hooky's hook: session_start (hooks/hooks.json) (the definition changed since you approved 1.0.0)
```

The preview also lists the executable parts that need a new confirmation. When nothing asks, it prints no per-part lines (`-v` shows them). `ks update hooky` updates one package. After an update that changes the definition or code of an installed executable part, each agent may need two restarts, because the previous version can run once more on the first start. An update that changes only skills or text asks for one restart and gives no such cause.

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
