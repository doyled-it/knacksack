<!-- diataxis: how-to -->

# Install knacksack

- `ks` needs Git 2.30 or newer.
- Install Claude Code or Codex before installing packages.

> [!NOTE]
> Prebuilt packages become available with the first release.

## Build from source

Use Rust 1.89 or newer. [rustup](https://rustup.rs/) can install it.

1. Get the source:

   ```console
   $ git clone https://github.com/doyled-it/knacksack.git
   $ cd knacksack
   ```

2. Install both commands:

   ```console
   $ cargo install --path crates/knacksack --locked
   ```

   Cargo installs `ks` and `knacksack` in its bin folder, usually `~/.cargo/bin`.

3. Check the version:

   ```console
   $ ks --version
   ```

   The output shows `knacksack` and a version number.

<a id="prebuilt-packages-not-available-yet"></a>

## Choose a prebuilt package after release

| Channel | Command |
| --- | --- |
| crates.io | `cargo install knacksack --locked` |
| Homebrew | `brew install doyled-it/knacksack/knacksack` |
| macOS and Linux script | `sh install.sh` |
| Windows script | `install.ps1` |

<a id="script-install-defaults"></a>

| Script | Default |
| --- | --- |
| macOS and Linux | Installs `ks` and `knacksack` in `~/.local/bin`. |
| Windows | Installs both commands in `%LOCALAPPDATA%\knacksack\bin` and adds that folder to your user `PATH`. |

| Setting | Effect |
| --- | --- |
| `KS_INSTALL_DIR` | Set a different install folder for either script. See the [defaults](#script-install-defaults). |
| `KS_VERSION` | Pick a version for either script. Default: the latest release. |
| `-NoModifyPath` | Leave Windows `PATH` alone. |

Each GitHub release will include archives for macOS, Linux and Windows, plus `SHA256SUMS`.

<a id="shell-completions"></a>

## Enable shell completions

`ks completions <shell>` prints completions for both `ks` and `knacksack`.

Add the line to your shell’s startup file. It runs `ks` at each shell start.

| Shell | Where to add it | Command |
| --- | --- | --- |
| bash | `~/.bashrc` | `eval "$(ks completions bash)"` |
| zsh | `~/.zshrc`, after `autoload -Uz compinit && compinit` | `eval "$(ks completions zsh)"` |
| fish | `~/.config/fish/config.fish`, inside `if status is-interactive` | `ks completions fish \| source` |
| PowerShell | `$PROFILE` | `ks completions powershell \| Out-String \| Invoke-Expression` |
| Elvish | `~/.config/elvish/rc.elv` | `eval (ks completions elvish \| slurp)` |

- **macOS system bash (3.2).** It needs `eval` because it cannot use `source <(...)`.
- To check completions, open a new shell, type `ks ` and press Tab.

<a id="update"></a>

## Update knacksack

| Installation | How to update |
| --- | --- |
| Script or release archive | Run `ks self update`. |
| Cargo | `ks self update` prints the Cargo upgrade command. |
| Homebrew | `ks self update` prints the Homebrew upgrade command. |

Add `--check` to check whether an update is available without installing it.

Next, follow the [tutorial](getting-started.md).
