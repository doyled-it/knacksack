# Registry client: quality gate transcript (issue #23)

Output of the real `ks` binary built from this branch, run with `NO_COLOR=1`,
`COLUMNS=80` and a scratch `HOME`, `KNACKSACK_CONFIG_DIR`,
`KNACKSACK_STATE_DIR` and `KNACKSACK_CACHE_DIR`. The test root key in the
configured case is the public key used by the unit tests. No secret is involved.

## Not recorded here

There is no running registry service yet, and the release binary only speaks
HTTPS (loopback HTTP is compiled in for unit tests only, by design). So these
cases are covered by unit and end-to-end tests but have no real terminal
transcript:

- `ks search` and `ks info` results
- `ks publish` past the dry run (device flow, held and published results)
- `ks yank` and `ks unyank` against a registry
- a malware-yanked package met by `ks lock`
- an ambiguous or still-cooling short name

## No registry configured (the default)

Every registry command fails closed before any network access.

```text
$ ks search example
error: no registry is configured
  cause: the built-in default is a placeholder until the registry service exists
  help: set url and root_keys (key_id and public) in
        <scratch>/cfg/registry.toml
[exit 1]

$ ks info example
error: no registry is configured
  cause: the built-in default is a placeholder until the registry service exists
  help: set url and root_keys (key_id and public) in
        <scratch>/cfg/registry.toml
[exit 1]

$ ks yank team/alpha 1.0.0 --reason test
error: no registry is configured
  cause: the built-in default is a placeholder until the registry service exists
  help: set url and root_keys (key_id and public) in
        <scratch>/cfg/registry.toml
[exit 1]

$ ks lock
error: no registry is configured
  cause: the built-in default is a placeholder until the registry service exists
  cause: `alpha` has no source
  help: set url and root_keys (key_id and public) in
        <scratch>/cfg/registry.toml
  help: add `git =` or `marketplace =` to use an explicit source
[exit 1]
```

## Publish dry run (offline)

Run in a Git package checkout whose `origin` is a GitHub repository and which has
the tag `v1.0.0`. No network or configuration is used.

```text
$ ks publish --dry-run
{"repo":"example-owner/alpha","tag":"v1.0.0","commit":"d51247f53defa3917c65e5c64e6b87338abc5683","subdir":null}
Would publish
[exit 0]

$ ks --json publish --dry-run
{"status":"ok","action":"dry_run","request":{"repo":"example-owner/alpha","tag":"v1.0.0","commit":"d51247f53defa3917c65e5c64e6b87338abc5683","subdir":null}}
[exit 0]
```

## URL override without root keys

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

## Registry unreachable

```text
$ KNACKSACK_REGISTRY_URL=https://127.0.0.1:1 ks search example
error: could not read the registry
  cause: could not fetch registry file v1/keys.json: the registry HTTP request
         failed
[exit 1]
```

## Things that read badly

- The unreachable-registry error has no `help:` line. It should say to check the
  registry URL in `registry.toml`, the network, and proxy settings.
- `no registry is configured` says "until the registry service exists". That is a
  statement about the project, not something a user can act on. It should drop the
  cause once a registry is the default.
- `ks lock` with an unresolvable short name prints the registry help first and the
  `git =` or `marketplace =` help second. The explicit-source help is the one most
  users need.
- `ks publish --dry-run` prints the raw request and then a bare "Would publish"
  status. The status should name the registry and the package it would publish to.
- Human output wraps the configuration path across two lines, which makes it hard
  to copy.
