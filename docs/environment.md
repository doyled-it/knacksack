<!-- diataxis: reference -->

# Environment variables, folders, and exit codes

## Folders

Set folder overrides to absolute paths for tests or isolated setups.

| Folder | Override | Contents |
| --- | --- | --- |
| <a id="config"></a>Config | `KNACKSACK_CONFIG_DIR` | Global `ks.toml`, `ks.lock`, and `registry.toml`. |
| <a id="cache"></a>Cache | `KNACKSACK_CACHE_DIR` | Package trees, repositories, marketplace downloads, and registry downloads. |
| <a id="state"></a>State | `KNACKSACK_STATE_DIR` | Generated marketplaces, ownership markers, command locks, and `version-warnings/`. |

### Default paths

| Folder | Platform | Path |
| --- | --- | --- |
| Config | Linux and macOS | `~/.config/knacksack` |
| Config | Windows | `%APPDATA%\knacksack` |
| Cache | Linux | `~/.cache/knacksack` |
| Cache | macOS | `~/Library/Caches/knacksack` |
| Cache | Windows | `%LOCALAPPDATA%\knacksack\cache` |
| State | Linux | `~/.local/share/knacksack` |
| State | macOS | `~/Library/Application Support/knacksack` |
| State | Windows | `%LOCALAPPDATA%\knacksack\data` |

- See [cache cleanup and refetching](commands.md#ks-cache-clean).

> [!WARNING]
> Keep the state folder. Claude Code loads plugins from it.

## Variables

| Variable | Default | Effect |
| --- | --- | --- |
| `NO_COLOR` | Unset | A nonempty value disables colour in auto mode. |
| `FORCE_COLOR` | Unset | A nonempty value other than `0` forces colour in auto mode. |
| `CLICOLOR_FORCE` | Unset | A nonempty value other than `0` forces colour in auto mode. |
| `COLUMNS` | Terminal width or 80 | Set the wrap width. The maximum is 100. |
| `KNACKSACK_NO_FULLSCREEN` | Unset | A nonempty value other than `0` forces plain reviews. |
| `HTTPS_PROXY` | Unset | HTTPS proxy setting used by `ks self update`. |
| `HTTP_PROXY` | Unset | HTTP proxy setting used by `ks self update`. |
| `ALL_PROXY` | Unset | Fallback proxy setting used by `ks self update`. |
| `NO_PROXY` | Unset | Proxy bypass setting used by `ks self update`. |
| `GIT_SSH_COMMAND` | `ssh -o BatchMode=yes` if neither SSH override is set | Override the SSH command for `ks check --remote`. |
| `GIT_SSH` | Unset | Override the SSH executable for `ks check --remote`. |

### Colour precedence

The first matching case controls colour.

| Case | Result |
| --- | --- |
| `--color always` or `--color never` | Follow the flag. |
| Auto mode and nonempty `NO_COLOR` | Disable colour. |
| Auto mode and effective `FORCE_COLOR` or `CLICOLOR_FORCE` | Force colour. |
| Auto mode and terminal with `TERM` other than `dumb` | Use terminal colour. |
| Other cases | Disable colour. |

- Colour output uses 16 ANSI colours with text labels.

### Full-screen reviews

Full-screen reviews need terminal stdin, terminal stderr, and at least 10 rows.

- A nonempty `CI` selects plain mode.
- `--quiet` selects plain mode.
- `--json` selects plain mode.
- An unset, empty, or `dumb` `TERM` selects plain mode.
- A non-UTF-8 locale selects plain mode.

## Registry settings

Registry commands read `registry.toml` from the [config folder](#config).

- These settings apply to `search`, `info`, `publish`, `yank`, and `unyank`.
- The file can be up to 64 KiB.
- Unknown keys fail validation.

> [!WARNING]
> On macOS and Linux, the file and directory must belong to your user or root.
> Neither can be group- or world-writable.

- Umask `002` can yield directory mode `0775`.

To remove group write permission before configuring:

```console
$ chmod g-w ~/.config/knacksack
```

| Key | Default | Meaning |
| --- | --- | --- |
| `url` | Built-in URL | Registry address. |
| `root_keys` | Built-in roots | Array of root key records used to verify registry records. See [pin selection](#built-in-registry-pins). |
| `root_keys[].key_id` | Required in each entry | Root key identifier. |
| `root_keys[].public` | Required in each entry | Base64 public key. |
| `oidc_audience` | `knacksack-registry` for the built-in URL | Audience for GitHub sign-in when publishing. |
| `oauth_client_id` | Built-in app for the built-in URL if supplied | Optional OAuth app for device sign-in. |
| `cooling_days` | `0` | Days before a new package resolves by short name. |

| Variable | Default | Effect |
| --- | --- | --- |
| `KNACKSACK_REGISTRY_URL` | File or built-in URL | Override the registry URL. |
| `KNACKSACK_REGISTRY_ROOT_KEYS` | File or built-in roots | Override roots with comma-separated `key_id:base64` pairs. |
| `KNACKSACK_REGISTRY_OIDC_AUDIENCE` | File or built-in audience for the selected URL | Override the GitHub sign-in audience. |
| `KNACKSACK_REGISTRY_OAUTH_CLIENT_ID` | File or built-in app for the selected URL | Override the device sign-in OAuth app. |

### Built-in registry pins

Settings resolve from environment, file, then built-ins.

- A file with only `cooling_days` inherits the built-in URL, roots, and sign-in settings.
- Registry writes require roots for the selected URL.

| Root case | Result |
| --- | --- |
| Omitted file `root_keys` | Inherit the built-in roots unless the environment supplies a replacement. |
| Empty file `root_keys` with built-in roots | Fail validation. |
| Empty `KNACKSACK_REGISTRY_ROOT_KEYS` | Disable registry access. |
| Environment URL override | Set `KNACKSACK_REGISTRY_ROOT_KEYS` for writes. |
| File URL override | Supply file or environment roots for writes. |

| Sign-in case | Result |
| --- | --- |
| File settings and environment roots | File sign-in settings still apply to the file's URL. |
| Environment changes the URL | Drop file sign-in settings. |
| Built-in URL | Built-in sign-in defaults apply only to this URL, unless overridden. |
| Other URL with Actions sign-in | Set an audience before signing in. |
| Empty environment sign-in values | Inherit applicable file or built-in values. |

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Success. A command that only found warnings also exits 0. |
| 1 | The command failed. |
| 2 | Invalid command line. Usage errors go to stderr even with `--json`. |
| 3 | Reserved for a listed command that is still unimplemented. No command uses it in this version. See [planned work](planned.md). |
| 4 | `--locked` was given and the command would change `ks.lock`. |
