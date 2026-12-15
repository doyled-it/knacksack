<!-- diataxis: reference -->

# Environment variables, folders and exit codes

## Folders

| Folder | Holds | Default | Override |
| --- | --- | --- | --- |
| Config | The global `ks.toml` and `ks.lock`, and `registry.toml` | `~/.config/knacksack` on macOS and Linux, `%APPDATA%\knacksack` on Windows | `KNACKSACK_CONFIG_DIR` |
| Cache | Downloaded package trees and repositories. Safe to delete. | `~/.cache/knacksack` on Linux, `~/Library/Caches/knacksack` on macOS, `%LOCALAPPDATA%\knacksack\cache` on Windows | `KNACKSACK_CACHE_DIR` |
| State | The marketplaces `ks` generates for your agents, ownership markers and command locks. Do not delete it: Claude Code loads plugins from it. | `~/.local/share/knacksack` on Linux, `~/Library/Application Support/knacksack` on macOS, `%LOCALAPPDATA%\knacksack\data` on Windows | `KNACKSACK_STATE_DIR` |

An override must be an absolute path.

## Variables

| Variable | Effect |
| --- | --- |
| `KNACKSACK_CONFIG_DIR`, `KNACKSACK_CACHE_DIR`, `KNACKSACK_STATE_DIR` | Move the folders above. Useful for tests and for trying `ks` without touching your real setup. |
| `NO_COLOR` | A non-empty value turns colour off. |
| `FORCE_COLOR`, `CLICOLOR_FORCE` | Turn colour on when it would otherwise be off. |
| `COLUMNS` | The width used to wrap messages. Otherwise the terminal width, or 80. Wrapping stops at 100 columns. |
| `HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY`, `NO_PROXY` | Proxy settings used by `ks self update`. |
| `GIT_SSH_COMMAND`, `GIT_SSH` | The SSH command `ks check --remote` uses. When neither is set it runs `ssh -o BatchMode=yes`. |

The `--color` flag wins over all colour variables. Then a non-empty `NO_COLOR` turns colour off, then `FORCE_COLOR` or `CLICOLOR_FORCE` turn it on, and otherwise colour follows whether the stream is a terminal and `TERM` is not `dumb`. Colours are the 16 ANSI colours, and every colour comes with a word.

## Registry settings

`ks search`, `ks info`, `ks publish`, `ks yank` and `ks unyank` talk to a registry. Its settings live in `registry.toml` in the config folder. On macOS and Linux `ks` refuses a `registry.toml` that other users can write to. Unknown keys are an error, and the file may not be larger than 64 KiB.

| Key | Meaning |
| --- | --- |
| `url` | The registry's address. |
| `root_keys` | The root keys you trust: an array of tables, each with `key_id` and `public` (base64). Every record the client reads is verified against them. |
| `oidc_audience` | The audience for GitHub sign-in when publishing. Defaults to `knacksack-registry`. |
| `oauth_client_id` | The OAuth app used for device sign-in. Unset by default. |
| `cooling_days` | How many days a new registry package must wait before a short name can select it. Defaults to 0. |

| Variable | Effect |
| --- | --- |
| `KNACKSACK_REGISTRY_URL` | Use this registry URL instead of the one in `registry.toml`. |
| `KNACKSACK_REGISTRY_ROOT_KEYS` | The registry's root keys, as comma-separated `key_id:base64` pairs. |

Replacing the URL without also setting the root keys makes the write commands refuse to run, because the pinned keys belong to the configured registry. An overridden URL also drops the configured sign-in settings, which belong to the configured registry.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Success. A command that only found warnings also exits 0. |
| 1 | The command failed. |
| 2 | The command line was not valid. Usage errors go to stderr even with `--json`. |
| 3 | The command is not implemented yet. See [planned commands](planned.md). |
| 4 | `--locked` was given and the command would change `ks.lock`. |
