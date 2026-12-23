# Architecture

Caret is a Rust application with two layers.

| Layer | Owns | Rule |
|---|---|---|
| `src/engine/` | PTY, terminal state, shell events, git, suggestions, storage | **No `gpui` imports.** CI fails the build otherwise |
| `src/ui/` | Window, panes, rendering, settings, components | May use the engine |

## From keystroke to screen

1. `ui/workspace.rs` handles workspace shortcuts and forwards other keys to the active `TerminalSession`.
2. `ui/session.rs` turns keys into bytes and writes them to the `Transport`.
3. `engine/transport.rs` runs the shell in a PTY with separate reader and writer threads.
4. `engine/core.rs` feeds output to `alacritty_terminal`, and `engine/shell.rs` picks out OSC 7 and OSC 133.
5. `ui/element.rs` paints a snapshot of the grid, the block dividers and the Copy buttons.

## Command blocks

`shells/caret.zsh` is compiled into the binary and written to the cache folder at launch. Dividers, command jumping and output copying find rows that start with `❯`, so they depend on that prompt.

## Background work

Suggestions run on a Tokio runtime owned by `IntelEngine` and come back over a channel. Git status is read off the UI thread with `--no-optional-locks`, so it never takes the index lock from your own command.

## Storage

`engine/storage.rs` owns `config.toml`, the SQLite history (with an FTS5 index) and the edits to `.zshrc`.
