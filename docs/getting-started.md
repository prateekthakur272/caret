# Getting started

## Requirements

- macOS 13 or later.
- A stable [Rust toolchain](https://rustup.rs) to build from source.
- **zsh** for command blocks, the pane header and command jumping. Other shells run, without those features.
- `git` on your `PATH` for the git summary.

## Install

**From source**

```bash
cargo run --release
```

**As a macOS app**

```bash
./scripts/bundle-macos.sh
open target/release/Caret.app
```

Drag `Caret.app` to Applications to keep it.

**From a release**, when one is published. Pick arm64 for Apple silicon or x86_64 for Intel:

- **`.dmg`**: open it and drag **Caret** to Applications.
- **`.pkg`**: run the installer; it puts Caret in Applications.

Check the download against `SHA256SUMS.txt`. The builds are not notarised, so macOS blocks them the first time. Try to open the file, then choose **Open Anyway** in **System Settings ▸ Privacy & Security**.

## First run

Caret opens one terminal in your home folder, using the shell in `$SHELL`. Your own `~/.zshrc` and `~/.zprofile` are loaded first, then Caret replaces the prompt with a minimal `❯`.

![Main window](screenshots/main-window.png)

| Area | What it is |
|---|---|
| Sidebar (left) | Tabs, saved scripts, SSH hosts, **New tab** and **Settings** |
| Pane header | Working directory and git state |
| Terminal | Your shell, one block per command |
| Toolbar (right) | Layout, view, output, text size, history and palette |
| Status bar | `ready` or `running`, hints and the grid size |

## Your first minute

1. Run `ls`. Each command gets its own block with a **Copy** button.
2. Run `cat missing.txt`. The next prompt's `❯` is red because the command failed.
3. Type the first letters of a command you have run before. Press **→** to accept the grey suggestion.
4. Press **⌘D** to split the pane.
5. Press **⌘⇧P** and type "font" to find the text size commands.

## Next steps

- [User manual](user-manual.md)
- [Keyboard shortcuts](keyboard-shortcuts.md)
