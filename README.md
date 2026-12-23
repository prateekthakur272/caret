<h1 align="center">Caret</h1>

<p align="center">
  A GPU-accelerated terminal with command blocks, local history suggestions and saved scripts.<br>
  Written in Rust with GPUI, for macOS.
</p>

<p align="center">
  <img src="docs/screenshots/main-window.png" alt="Caret showing command blocks, the sidebar and the toolbar" width="900">
</p>

## Why Caret

- **Output you can scan.** A divider between commands, a `Copy` button on each block, and a prompt that turns red after a failure.
- **Context without prompt clutter.** The working directory and git state sit in a bar above each pane; the prompt is just `❯`.
- **Suggestions from your own history.** Kept in a local SQLite file. No account, no telemetry.
- **Your scripts and hosts, one click away.** Save shell snippets and SSH connections; run them from the sidebar or by name.
- **Keyboard first.** A command palette, splits, tabs and line-editing keys.

## Screenshots

| | |
|---|---|
| ![Autocomplete](docs/screenshots/autocomplete.png) | ![Split panes](docs/screenshots/split-panes.png) |
| **Suggestions** from history and common commands | **Split panes** |
| ![Command palette](docs/screenshots/command-palette.png) | ![Light theme](docs/screenshots/light-theme.png) |
| **Command palette** (⌘⇧P) | **Light theme** |

## Quick start

```bash
cargo run --release              # run from source
./scripts/bundle-macos.sh        # build target/release/Caret.app
```

> **Caret edits `~/.zshrc`.** Saved scripts, SSH hosts and PATH entries are written into clearly marked blocks in that file, which is rewritten on each launch. See [what Caret writes](docs/configuration.md#what-caret-writes-to-zshrc).

## Documentation

| Guide | What it covers |
|---|---|
| [Getting started](docs/getting-started.md) | Build, install, first run |
| [User manual](docs/user-manual.md) | Everyday tasks |
| [Features](docs/features.md) | A tour with screenshots |
| [Keyboard shortcuts](docs/keyboard-shortcuts.md) | Every shortcut |
| [Configuration](docs/configuration.md) | `config.toml`, files on disk, `.zshrc` |
| [Troubleshooting](docs/troubleshooting.md) | Common problems and limitations |
| [Contributing](docs/contributing.md) | Working on the code |

## License

[MIT](LICENSE).
