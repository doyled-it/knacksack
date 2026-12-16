<!-- diataxis: how-to -->

# Install knacksack

knacksack has not had a release yet, so the prebuilt packages below are not live. Building from source works today. This page will lose the notice when the first release is published.

You need Git 2.30 or newer on your machine, and at least one of Claude Code or Codex if you want to install anything for an agent.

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

These are the channels the first release will use. None of them works until that release is out.

| Channel | Command |
| --- | --- |
| crates.io | `cargo install knacksack --locked` |
| Homebrew | `brew install doyled-it/knacksack/knacksack` |
| Install script (macOS and Linux) | `sh install.sh`, which puts `ks` and `knacksack` in `~/.local/bin`. Set `KS_INSTALL_DIR` to choose another folder and `KS_VERSION` to choose a version. |
| Install script (Windows) | `install.ps1`, which puts `ks` and `knacksack` in `%LOCALAPPDATA%\knacksack\bin` and adds that folder to your user `PATH`. Set `KS_INSTALL_DIR` to choose another folder, `KS_VERSION` to choose a version, and pass `-NoModifyPath` to leave `PATH` alone. |

Release archives for macOS, Linux and Windows will also be attached to each GitHub release, with a `SHA256SUMS` file.

## Shell completions

`ks completions <shell>` prints a completion script for bash, zsh, fish, PowerShell or Elvish, covering both `ks` and `knacksack`. The [command reference](commands.md#ks-completions) gives the line to add to your shell's startup file.

## Update

An installation made by the install script or a release archive updates itself with `ks self update`. `ks self update --check` only reports whether an update exists. Installs made with Cargo or Homebrew print the upgrade command for that tool instead.

Next, follow the [tutorial](getting-started.md).
