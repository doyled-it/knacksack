<!-- diataxis: reference -->

# Environment variables, folders and exit codes

## Folders

`ks` uses three folders. Each default can be replaced with an environment variable, whose value must be an absolute path.

### Config

Holds the global `ks.toml` and `ks.lock`, and `registry.toml`. Override with `KNACKSACK_CONFIG_DIR`.

- macOS and Linux: `~/.config/knacksack`
- Windows: `%APPDATA%\knacksack`

### Cache

Holds downloaded package trees, repositories and marketplace and registry downloads. It is safe to delete: `ks` fetches again what it needs, which takes the network and the package sources. [`ks cache clean`](commands.md#ks-cache-clean) removes it and says how much space it freed. Override with `KNACKSACK_CACHE_DIR`.

- Linux: `~/.cache/knacksack`
- macOS: `~/Library/Caches/knacksack`
- Windows: `%LOCALAPPDATA%\knacksack\cache`

### State

Holds the marketplaces `ks` generates for your agents, ownership markers, command locks, and the `version-warnings/` history. Do not delete it: Claude Code loads plugins from it. Override with `KNACKSACK_STATE_DIR`.

- Linux: `~/.local/share/knacksack`
- macOS: `~/Library/Application Support/knacksack`
- Windows: `%LOCALAPPDATA%\knacksack\data`

## Variables

| Variable | Effect |
| --- | --- |
| `KNACKSACK_CONFIG_DIR`, `KNACKSACK_CACHE_DIR`, `KNACKSACK_STATE_DIR` | Move the folders above. Useful for tests and for trying `ks` without touching your real setup. |
| `NO_COLOR` | A non-empty value turns colour off. |
| `FORCE_COLOR`, `CLICOLOR_FORCE` | Turn colour on when it would otherwise be off. |
| `COLUMNS` | The width used to wrap messages. Otherwise the terminal width, or 80. Wrapping stops at 100 columns. |
| `KNACKSACK_NO_FULLSCREEN` | Any non-empty value other than `0` turns full-screen reviews off. For example, set it to `1` to use plain reviews. |
| `HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY`, `NO_PROXY` | Proxy settings used by `ks self update`. |
| `GIT_SSH_COMMAND`, `GIT_SSH` | The SSH command `ks check --remote` uses. When neither is set it runs `ssh -o BatchMode=yes`. |

The `--color` flag wins over all colour variables. Then a non-empty `NO_COLOR` turns colour off, then `FORCE_COLOR` or `CLICOLOR_FORCE` turn it on, and otherwise colour follows whether the stream is a terminal and `TERM` is not `dumb`. Colours are the 16 ANSI colours, and every colour comes with a word.

Reviews use the plain layout when `CI` is nonempty, with `--quiet` or
`--json`, when `TERM` is unset, empty or `dumb`, or when the locale is
non-UTF-8. Full-screen reviews need terminals on standard input and standard
error and at least 10 rows when the prompt opens.

## Registry settings

`ks search`, `ks info`, `ks publish`, `ks yank` and `ks unyank` talk to a registry. Override its settings in `registry.toml` in the config folder. On macOS and Linux the file and its directory must be owned by the current user or root, with group and world write permissions disabled. Unknown keys are an error, and the file may not be larger than 64 KiB.

A config directory created with umask `002` may have mode `0775`. Run `chmod g-w <config-directory>` to remove group write permission before using `registry.toml`.

| Key | Meaning |
| --- | --- |
| `url` | The registry's address. |
| `root_keys` | The root keys you trust: an array of tables, each with `key_id` and `public` (base64). Every record the client reads is verified against them. |
| `oidc_audience` | The audience for GitHub sign-in when publishing. The built-in URL uses `knacksack-registry` by default. A different URL needs its own audience. |
| `oauth_client_id` | The OAuth app used for device sign-in. Optional. |
| `cooling_days` | How many days a new registry package must wait before a short name can select it. Defaults to 0. |

| Variable | Effect |
| --- | --- |
| `KNACKSACK_REGISTRY_URL` | Override the registry URL. |
| `KNACKSACK_REGISTRY_ROOT_KEYS` | The registry's root keys, as comma-separated `key_id:base64` pairs. |
| `KNACKSACK_REGISTRY_OIDC_AUDIENCE` | Override the audience for GitHub sign-in. |
| `KNACKSACK_REGISTRY_OAUTH_CLIENT_ID` | Override the OAuth app for device sign-in. |

### Built-in registry pins

The client supports a built-in registry URL, trusted root public keys, and
sign-in defaults. For each setting, the environment takes precedence over
`registry.toml`, which takes precedence over the built-in value. A file that
sets only `cooling_days` keeps all the built-in values. Omit `root_keys` to
inherit the built-in roots, or provide a replacement list. An empty file list
is refused when built-in roots are available.

Write commands require roots for the selected URL. Set
`KNACKSACK_REGISTRY_ROOT_KEYS` alongside an environment URL override to a
different registry. For a file URL override, supply roots in the file or the
environment. An empty environment root list disables registry access.

Sign-in settings in the file apply to its configured URL even when the
environment supplies the corresponding roots. If the environment changes that
URL, the file's sign-in settings are dropped. The built-in sign-in defaults
apply only to the built-in URL. For a different URL, set its OIDC audience in
the file or through `KNACKSACK_REGISTRY_OIDC_AUDIENCE` before using Actions
sign-in. Empty environment sign-in values leave the lower-priority setting in effect.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Success. A command that only found warnings also exits 0. |
| 1 | The command failed. |
| 2 | The command line was not valid. Usage errors go to stderr even with `--json`. |
| 3 | Reserved for a listed command that is not built yet. No command exits with it in this version. See [planned work](planned.md). |
| 4 | `--locked` was given and the command would change `ks.lock`. |
