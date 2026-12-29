<!-- diataxis: reference -->

# Environment variables, folders and exit codes

## Folders

Overrides require absolute paths. Use them for tests or an isolated setup.

| Folder and override | Contents and defaults |
| --- | --- |
| <a id="config"></a>Config (`KNACKSACK_CONFIG_DIR`) | Global `ks.toml`, `ks.lock`, `registry.toml`. macOS/Linux: `~/.config/knacksack`. Windows: `%APPDATA%\knacksack`. |
| <a id="cache"></a>Cache (`KNACKSACK_CACHE_DIR`) | Package trees, repos, marketplace and registry downloads. Linux: `~/.cache/knacksack`. macOS: `~/Library/Caches/knacksack`. Windows: `%LOCALAPPDATA%\knacksack\cache`. |
| <a id="state"></a>State (`KNACKSACK_STATE_DIR`) | Generated marketplaces, ownership markers, command locks, `version-warnings/`. Linux: `~/.local/share/knacksack`. macOS: `~/Library/Application Support/knacksack`. Windows: `%LOCALAPPDATA%\knacksack\data`. |

[`ks cache clean`](commands.md#ks-cache-clean) reports bytes freed. Refetching needs the network and sources.

> [!WARNING]
> Keep the state folder. Claude Code loads plugins from it.

## Variables

| Variable | Effect |
| --- | --- |
| `NO_COLOR` | Nonempty disables colour. |
| `FORCE_COLOR`, `CLICOLOR_FORCE` | Force colour. |
| `COLUMNS` | Wrap width, capped at 100. Default: terminal width or 80. |
| `KNACKSACK_NO_FULLSCREEN` | Nonempty except `0` forces plain reviews (e.g. `1`). |
| `HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY`, `NO_PROXY` | Proxy settings used by `ks self update`. |
| `GIT_SSH_COMMAND`, `GIT_SSH` | `ks check --remote` SSH override. Default: `ssh -o BatchMode=yes`. |

Colour precedence: `--color`, nonempty `NO_COLOR`, `FORCE_COLOR` or `CLICOLOR_FORCE`, then terminal with `TERM` other than `dumb`. Uses 16 ANSI colours with text labels.

Full-screen reviews need terminal stdin/stderr and at least 10 rows. Plain mode applies with nonempty `CI`, `--quiet`, `--json`, unset/empty/`dumb` `TERM` or non-UTF-8 locale.

## Registry settings

Configure registry commands (`search`, `info`, `publish`, `yank`, `unyank`) with `registry.toml` in config. Maximum 64 KiB. Unknown keys fail.

> [!IMPORTANT]
> On macOS and Linux the file and folder need current-user or root ownership and no group/world writes. Umask `002` can yield `0775`. Use `chmod g-w <config-directory>` before configuring.

| Key | Meaning |
| --- | --- |
| `url` | The registry's address. |
| `root_keys` | Array of `{key_id, public}` (base64 public keys) used to verify every record. |
| `oidc_audience` | The audience for GitHub sign-in when publishing. Built-in default: `knacksack-registry`. |
| `oauth_client_id` | The OAuth app used for device sign-in. Optional. |
| `cooling_days` | Days before a new package resolves by short name. Default: 0. |

| Variable | Effect |
| --- | --- |
| `KNACKSACK_REGISTRY_URL` | Override the registry URL. |
| `KNACKSACK_REGISTRY_ROOT_KEYS` | The registry's root keys, as comma-separated `key_id:base64` pairs. |
| `KNACKSACK_REGISTRY_OIDC_AUDIENCE` | Override the audience for GitHub sign-in. |
| `KNACKSACK_REGISTRY_OAUTH_CLIENT_ID` | Override the OAuth app for device sign-in. |

### Built-in registry pins

Settings resolve from environment, file, then built-ins (URL, roots and sign-in). A file with only `cooling_days` inherits all pins.

- **Roots:** omit `root_keys` to inherit or supply a replacement. An empty file list fails with built-in roots. An empty environment list disables access. Writes require roots for the selected URL. For an environment URL override, set `KNACKSACK_REGISTRY_ROOT_KEYS`. For a file URL override, use file or environment roots.
- **Sign-in:** file settings follow its URL even with environment roots. An environment URL change drops them. Built-in defaults apply only to the built-in URL. Set an audience for other URLs before Actions sign-in. Empty environment sign-in values inherit.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Success. A command that only found warnings also exits 0. |
| 1 | The command failed. |
| 2 | The command line was not valid. Usage errors go to stderr even with `--json`. |
| 3 | Reserved for a listed command that is not built yet. No command exits with it in this version. See [planned work](planned.md). |
| 4 | `--locked` was given and the command would change `ks.lock`. |
