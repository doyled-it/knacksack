<!-- diataxis: how-to -->

# Install knacksack

Build `ks` with Git 2.30 or newer. Installing packages also needs Claude Code or Codex.

> [!NOTE]
> Prebuilt packages become available with the first release.

## Build from source

You need a Rust toolchain at version 1.89 or newer ([rustup](https://rustup.rs/) installs one).

1. Get the source.

   ```sh
   git clone https://github.com/doyled-it/knacksack.git
   cd knacksack
   ```

2. Install both commands.

   ```sh
   cargo install --path crates/knacksack --locked
   ```

   Cargo puts `ks` and `knacksack` in its bin folder, usually `~/.cargo/bin`.

3. Check the install.

   ```sh
   ks --version
   ```

   The output is `knacksack` and a version number.

## Prebuilt packages (not available yet)



| Channel | Command |
| --- | --- |
| crates.io | `cargo install knacksack --locked` |
| Homebrew | `brew install doyled-it/knacksack/knacksack` |
| Install script (macOS and Linux) | `sh install.sh`, which puts `ks` and `knacksack` in `~/.local/bin`. Set `KS_INSTALL_DIR` to choose another folder and `KS_VERSION` to choose a version. |
| Install script (Windows) | `install.ps1`, which puts `ks` and `knacksack` in `%LOCALAPPDATA%\knacksack\bin` and adds that folder to your user `PATH`. Set `KS_INSTALL_DIR` to choose another folder, `KS_VERSION` to choose a version, and pass `-NoModifyPath` to leave `PATH` alone. |

Release archives for macOS, Linux and Windows will also be attached to each GitHub release, with a `SHA256SUMS` file.

## Shell completions

`ks completions <shell>` prints completions for both `ks` and `knacksack`.

Add the line for your shell to its startup file. It runs `ks` when the shell starts.

| Shell | File | Line |
| --- | --- | --- |
| bash | `~/.bashrc` | `eval "$(ks completions bash)"` |
| zsh | `~/.zshrc`, after `autoload -Uz compinit && compinit` | `eval "$(ks completions zsh)"` |
| fish | `~/.config/fish/config.fish`, inside `if status is-interactive` | `ks completions fish \| source` |
| PowerShell | the file named by `$PROFILE` | `ks completions powershell \| Out-String \| Invoke-Expression` |
| Elvish | `~/.config/elvish/rc.elv` | `eval (ks completions elvish \| slurp)` |

The macOS system bash (3.2) needs `eval` because it cannot use `source <(...)`. Open a new shell, type `ks ` and press Tab to verify completions.

## Update

Use `ks self update` for installs from the script or release archive. Add `--check` to check availability only. Cargo and Homebrew installs print their upgrade command.

Next, follow the [tutorial](getting-started.md).
