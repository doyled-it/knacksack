# Registry client: quality gate transcript (issue #23)

Two kinds of output are recorded here.

- Shipped binary: the first four sections come from the real `ks` binary built from
  this branch.
- Test harness, not the shipped binary: the remaining sections come from
  `registry_client::proof_tests`, an ignored test that serves a signed sample registry
  over loopback HTTP (the release binary speaks HTTPS only) and runs the real command
  code in process. GitHub's device endpoints are a fake that always approves.

Both run with `NO_COLOR=1`, `COLUMNS=80` and a scratch `HOME`, config, state and cache
folder. No real credential, token or secret key appears. The sample registry holds:
`team/example` (versions 1.0.0 to 1.2.0, 1.1.0 yanked, 1.2.0 has a hook), `other/example`
(a second owner of the short name `example`, created two days before the snapshot),
`team/risky` (1.0.0 yanked as malware, with a hook), `team/legacy` (delisted) and `other/fresh`
(created two days before the snapshot, with a hook that declares broad access), and
`team/undeclared` (a server whose files have no declared table, so it is flagged, with the content digest flag the service records; `ks info` shows that flag only with `-v`) and
`team/tampered` (a table that does not match its digest). Hooks and MCP servers carry
declared powers tables whose digests are real.

To regenerate the harness output:

```text
KNACKSACK_CONFIG_DIR=<dir> KNACKSACK_STATE_DIR=<dir> KNACKSACK_CACHE_DIR=<dir> HOME=<dir> \
NO_COLOR=1 COLUMNS=80 cargo test -p knacksack --lib --locked -- --ignored --nocapture \
--test-threads=1 registry_client::proof_tests
```

## Shipped binary: no registry configured (the default)

```text
$ ks search example
error: no registry is configured
  cause: registry.toml sets no URL or root keys
  help: set url and root_keys (key_id and public) in
        <scratch>/cfg/registry.toml
[exit 1]

$ ks lock
error: no registry is configured
  cause: registry.toml sets no URL or root keys
  cause: `alpha` has no source
  help: add `git =` or `marketplace =` to use an explicit source
  help: set url and root_keys (key_id and public) in
        <scratch>/cfg/registry.toml
[exit 1]
```

## Shipped binary: URL override without root keys

`registry.toml` configures a registry with root keys. Setting only
`KNACKSACK_REGISTRY_URL` is refused before any request or token.

```text
$ KNACKSACK_REGISTRY_URL=https://other.example.test/index ks yank example-owner/alpha 1.0.0 --reason test
error: the registry URL override has no root keys of its own
  cause: KNACKSACK_REGISTRY_URL replaces the URL in
         <scratch>/cfg/registry.toml,
         whose root keys belong to the configured registry
  help: set KNACKSACK_REGISTRY_ROOT_KEYS (key_id:base64 pairs) together with
        KNACKSACK_REGISTRY_URL, or unset KNACKSACK_REGISTRY_URL
[exit 1]
```

## Shipped binary: registry unreachable

```text
$ KNACKSACK_REGISTRY_URL=https://127.0.0.1:1 KNACKSACK_REGISTRY_ROOT_KEYS=<test key> ks search example
error: could not reach the registry
  cause: could not fetch registry file v1/keys.json: the registry HTTP request
         failed
  help: check the registry URL in registry.toml, your network and proxy
        settings, then retry
[exit 1]
```

## Shipped binary: publish dry run (offline)

The human line goes to stderr and nothing is printed to stdout. `--json` prints one
document to stdout and no status line.

```text
$ ks publish --dry-run
Would publish example-owner/alpha v1.0.0 at commit d51247f
[exit 0]

$ ks --json publish --dry-run
{"status":"ok","action":"dry_run","request":{"repo":"example-owner/alpha","tag":"v1.0.0","commit":"d51247f53defa3917c65e5c64e6b87338abc5683","subdir":null}}
[exit 0]
```

## Harness: search

```text
$ ks search example
other/example 1.0.0 [in cooling]  Another example
team/example 1.2.0 [hook] [mcp]  Example skill pack
[exit 0]

$ ks search risky
team/risky 0.9.0 [malware]  Risky tools
[exit 0]

$ ks search no-such-package
No matching registry packages
[exit 0]
```

## Harness: info

`ks info example` lists every candidate for the short name and marks it ambiguous. The
default view shows a short commit and plain executable lines. Under the newest
resolvable version, each hook or MCP server lists what the publisher declared, in plain
words, with the note that it is not enforced. A broad grant such as `~` or `*` is marked
`(broad)`. Older versions show only the executable line. `-v` adds the full commit,
numeric owner and repository IDs, raw executable IDs, digests, and the tables of every
version. `--json` keeps all of it and adds `declared`.

`ks search` marks a package `[hook]` or `[mcp]` when any version a resolution could pick
has one. `team/tampered` is a package whose declared table was changed after its digest
was made: the client refuses the whole file and says which line.

```text
$ ks info team/example
team/example
  Latest version: 1.2.0
  Source: git+https://github.com/team/repo
  Commit: aaaaaaa
  Created: 2026-10-01T00:00:00Z
  1.0.0
    Example skill pack
  1.1.0 [yank]  broken release
    Example skill pack
  1.2.0
    Example skill pack
    hook: pre_tool_use (hooks/hooks.json)
      reads `~/.config/example`, writes nothing, connects to `api.example.test`, reads no environment variables, starts only `git`
      declares (set by the publisher, not enforced):
        reads `~/.config/example`
        connects to `api.example.test`
        runs `git`
    MCP server: notes
      reads `~/Documents/notes`, writes `~/Documents/notes`, reaches no servers, reads environment variables `HOME`, does not name a program it starts
      declares (set by the publisher, not enforced):
        reads `~/Documents/notes`
        writes `~/Documents/notes`
        reads environment variable `HOME`
[exit 0]

$ ks info team/risky
team/risky [malware]
  Latest version: 1.0.0
  Source: git+https://github.com/team/repo
  Commit: aaaaaaa
  Created: 2026-09-01T00:00:00Z
  0.9.0
    Risky tools
  1.0.0 [malware]  contains a credential stealer
    Risky tools
    hook: pre_tool_use (hooks/hooks.json)
    Flag: hook runs a network command
[exit 0]

$ ks info example
Registry candidates for example (ambiguous)
other/example [in cooling]
  Latest version: 1.0.0
  Source: git+https://github.com/other/repo
  Commit: aaaaaaa
  Created: 2026-12-09T00:00:00Z
  1.0.0
    Another example
team/example
  Latest version: 1.2.0
  Source: git+https://github.com/team/repo
  Commit: aaaaaaa
  Created: 2026-10-01T00:00:00Z
  1.0.0
    Example skill pack
  1.1.0 [yank]  broken release
    Example skill pack
  1.2.0
    Example skill pack
    hook: pre_tool_use (hooks/hooks.json)
      reads `~/.config/example`, writes nothing, connects to `api.example.test`, reads no environment variables, starts only `git`
      declares (set by the publisher, not enforced):
        reads `~/.config/example`
        connects to `api.example.test`
        runs `git`
    MCP server: notes
      reads `~/Documents/notes`, writes `~/Documents/notes`, reaches no servers, reads environment variables `HOME`, does not name a program it starts
      declares (set by the publisher, not enforced):
        reads `~/Documents/notes`
        writes `~/Documents/notes`
        reads environment variable `HOME`
[exit 0]

$ ks info -v team/example
team/example
  Latest version: 1.2.0
  Source: git+https://github.com/team/repo
  Commit: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
  Created: 2026-10-01T00:00:00Z
  Owner ID: 11
  Repository ID: 22
  1.0.0
    Example skill pack
  1.1.0 [yank]  broken release
    Example skill pack
  1.2.0
    Example skill pack
    hook hooks/hooks.json:pre_tool_use:0:0
      Digest: sha256:1111111111111111111111111111111111111111111111111111111111111111
      Powers digest: sha256:885a2efef88fbcdaf1310285b83e98978750534c07974622a952d13b731c46ab
      reads `~/.config/example`, writes nothing, connects to `api.example.test`, reads no environment variables, starts only `git`
      declares (set by the publisher, not enforced):
        reads `~/.config/example`
        connects to `api.example.test`
        runs `git`
    mcp notes
      Digest: sha256:1111111111111111111111111111111111111111111111111111111111111111
      Powers digest: sha256:490b4d05a3ea2896b31f649fd727c4416761a186fc8bb54e7b9a774276afb276
      reads `~/Documents/notes`, writes `~/Documents/notes`, reaches no servers, reads environment variables `HOME`, does not name a program it starts
      declares (set by the publisher, not enforced):
        reads `~/Documents/notes`
        writes `~/Documents/notes`
        reads environment variable `HOME`
[exit 0]

$ ks info fresh
Registry candidates for fresh
other/fresh [in cooling]
  Latest version: 1.0.0
  Source: git+https://github.com/other/repo
  Commit: aaaaaaa
  Created: 2026-12-09T00:00:00Z
  1.0.0
    A new package
    hook: session_start (hooks/hooks.json)
      reads `~` (broad), writes `/tmp`, connects to `*` (broad), reads environment variables `HOME` and `PATH`, starts only `curl` and `sh`
      declares (set by the publisher, not enforced):
        reads `~` (broad)
        writes `/tmp`
        connects to `*` (broad)
        reads environment variable `HOME`
        reads environment variable `PATH`
        runs `curl`
        runs `sh`
    Flag: network: hooks/run.sh:3
[exit 0]

$ ks info team/undeclared
team/undeclared
  Latest version: 1.0.0
  Source: git+https://github.com/team/repo
  Commit: aaaaaaa
  Created: 2026-09-01T00:00:00Z
  1.0.0
    Ships a server without declaring its powers
    Flag: undeclared mcp: notes
      does not say what it may do: assume it can read and write anything and reach any server
[exit 0]

$ ks info -v team/undeclared
team/undeclared
  Latest version: 1.0.0
  Source: git+https://github.com/team/repo
  Commit: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
  Created: 2026-09-01T00:00:00Z
  Owner ID: 81
  Repository ID: 82
  1.0.0
    Ships a server without declaring its powers
    Flag: undeclared content: sha256:5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c5c
    Flag: undeclared mcp: notes
      does not say what it may do: assume it can read and write anything and reach any server
[exit 0]

$ ks info team/tampered
error: could not read the registry
  cause: v1/p/team/tampered.jsonl: line 2: declared powers of hook
         "hooks/hooks.json:pre_tool_use:0:0" do not match its powers digest
  help: retry in a few minutes, and report it to the registry operator if it
        persists
[exit 1]
```

## Harness: yank and unyank

```text
$ ks yank team/example 1.0.0 --reason superseded by 1.2.0
Enter code ABCD-1234 at https://github.com/login/device to authorize this registry command.
Yanked
[exit 0]

$ ks unyank team/example 1.1.0
Enter code ABCD-1234 at https://github.com/login/device to authorize this registry command.
Unyanked
[exit 0]

$ ks yank team/example 1.0.0
Enter code ABCD-1234 at https://github.com/login/device to authorize this registry command.
error: you need admin access to this repository
  help: authorize with a GitHub account that is an admin of the package's
        repository
[exit 1]

$ ks yank team/example 9.9.9
error: registry version was not found
  cause: team/example 9.9.9
  help: run `ks info team/example` to list its versions
[exit 1]
```

## Harness: publish (device flow)

The sign-in prompt appears before the first request that needs a token. The real device
flow waits here for a person to approve in the browser.

```text
$ ks publish --dry-run
Would publish team/example v1.3.0 at commit 251de03
[exit 0]

$ ks publish
Enter code ABCD-1234 at https://github.com/login/device to authorize this registry command.
Published team/example 1.3.0
[exit 0]

$ ks publish
Enter code ABCD-1234 at https://github.com/login/device to authorize this registry command.
Held team/example v1.3.0
  Release scheduled for 2026-12-15T12:00:00Z
[exit 0]

$ ks publish
Enter code ABCD-1234 at https://github.com/login/device to authorize this registry command.
error: the repository owner is too new to publish
  help: retry after the registry's minimum account age
[exit 1]
```

## Harness: short names, delisted packages and a malware yank in the lock

```text
$ ks lock
error: cannot resolve registry short name `example`
  cause: registry candidate team/example
  cause: registry candidate other/example
  cause: more than one candidate matches this short name
  help: pin this source with `registry = "team/example"`
  help: pin this source with `registry = "other/example"`
[exit 1]

$ ks lock
error: cannot resolve registry short name `fresh`
  cause: registry candidate other/fresh
  cause: the package is still in its 7-day cooling period as of registry
         snapshot 2026-12-11T12:00:00Z
  help: pin this source with `registry = "other/fresh"`
[exit 1]

$ ks lock
error: cannot resolve registry short name `legacy`
  cause: registry candidate team/legacy (delisted)
  cause: the only candidate is delisted
  help: pin this source with `registry = "team/legacy"`
[exit 1]

$ ks lock
error: locked version 1.0.0 of github.com/team/repo is flagged as malware
  cause: the registry yanked this version as malware
  help: run `ks update <name>` once the owner publishes a clean version
  help: or remove the dependency, or pin another source
[exit 1]
```

## What read badly, and what changed in this PR

- Fixed: an unreachable registry printed no `help:`. It now says to check the URL in
  `registry.toml`, the network and proxy settings. `ks lock` showed the generic
  "check the dependency declarations" line instead, and now shows the same help.
- Fixed: "no registry is configured" blamed a placeholder default the user cannot act
  on. The cause now says `registry.toml` sets no URL or root keys.
- Fixed: `ks lock` with an unresolvable short name put the registry setup help before
  the `git =` or `marketplace =` advice that most users need. The explicit source
  advice now comes first.
- Fixed: a refused publish, yank or unyank said only "HTTP 403". Admin, credential,
  unknown package or version, already published, owner mismatch, name, unreachable
  commit, text and size refusals now each say what to do. An unknown error kind is
  printed in the cause.
- Fixed: "registry package was not found" and "registry version was not found" had no
  `help:`. They now point at `ks search` and `ks info`.
- Fixed: the malware refusal read "your lock contains malware" with a help line that
  did not say what to do. It now states the version and source, says the registry
  yanked it as malware, and gives the two ways out.
- Fixed: a parse error in a package file named only a line. It now names the file.
- Fixed: `ks publish --dry-run` and a held publish ended in a bare status word. They
  now name the package, tag and commit.
- Fixed: `ks publish --dry-run` printed a raw JSON line before the human line. The human
  line is now the only output. `--json` is unchanged.
- Fixed: `ks info` showed 40-character commits, numeric owner and repository IDs, raw
  hook IDs and digests by default. The default is now a 7-character commit and lines such
  as `hook: pre_tool_use (hooks/hooks.json)` or `MCP server: <name>`, with the static
  scan flags kept. `-v` shows the full detail and `--json` is unchanged.
- Fixed: a backticked command in a `cause:` or `help:` line could split across two lines.
  A backticked span is now one unbreakable word, and a word longer than the width sits on
  its own line, whole. A path with no backticks is a single word and was never split. The
  scratch paths in this transcript are shortened to `<scratch>`, so they do not show it.
- Not changed: the device-flow prompt prints the code and URL but not how long the
  code stays valid.
- Added: declared powers appear in the index and in `ks info`, and `ks search` marks
  packages with hooks or MCP servers. The wording says the table is set by the publisher
  and not enforced, because nothing enforces it until the sandbox exists.
- Added: a data failure from the registry (for example a table that does not match its
  digest) now has a help line.
- Not changed: a package that ships hook or MCP files but declares no `[hooks.*]` or
  `[mcp.*]` table has no executable record, so `ks info` shows nothing for it. The
  service flags it as `undeclared hooks: <files>` or `undeclared mcp: <files>`, and
  `ks info` prints that flag. The service also records an `undeclared content` digest
  flag, which `ks info` hides unless `-v` is given; `--json` keeps it.
