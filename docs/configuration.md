# Configuration

## Files

| File | Location | Holds |
|---|---|---|
| `config.toml` | `~/.config/caret/` (or `$XDG_CONFIG_HOME/caret/`) | Settings, scripts, SSH hosts |
| `history.db` | `~/Library/Application Support/caret/` | Command history (SQLite, not encrypted) |
| `zsh/` | `~/Library/Caches/caret/` | Generated shell integration |

## config.toml

Most values can be changed in **Settings**. Quit Caret before editing the file by hand, and keep a copy: [a file that does not parse is replaced by defaults](troubleshooting.md#my-settings-scripts-or-hosts-disappeared).

```toml
[font]
family = "Menlo"
size = 13.5
line_height = 1.35

[terminal]
# shell = "/bin/zsh"      # defaults to $SHELL
scrollback_lines = 10000
cursor_style = "beam"     # beam, block or underline

[window]
width = 1120.0
height = 720.0
padding_x = 12.0
padding_y = 10.0

[intel]
enable_history_suggestions = true
enable_ghost_text = true
max_suggestions = 8

[[scripts]]
name = "check"
command = "cargo fmt --check && cargo test"
description = "Before pushing"

[[ssh_hosts]]
name = "staging"
host = "staging.example.com"
user = "deploy"
port = 22
identity_file = ""
```

The `[theme]` table holds `background`, `foreground`, `cursor`, `selection`, `accent` and 16 `ansi` colours as `#RRGGBB`. Picking a theme in Settings overwrites it. `terminal.cursor_blink` and `window.opacity` are accepted but have no effect yet.

## What Caret writes to .zshrc

The file is `~/.zshrc`, or `$ZDOTDIR/.zshrc` if you set `ZDOTDIR`.

- Scripts and SSH hosts go between `# >>> caret managed commands >>>` and `# <<< caret managed commands <<<`. **This block is regenerated on every launch**, so edit scripts in Caret, not in the block.
- PATH entries added in Settings go in a second marked block.
- **Remove** on the PATH page can also delete a matching line you wrote yourself.

Consider keeping a backup of `.zshrc` before your first run.

## Shell integration

For zsh, Caret starts the shell with a temporary `ZDOTDIR` that loads your `.zprofile` and `.zshrc`, then adds its own hooks. The hooks report the folder (OSC 7) and command boundaries (OSC 133) and set the `❯` prompt, **replacing your prompt theme inside Caret**. `.zshenv` and `.zlogin` in your home folder are not sourced by this wrapper.

Caret sets `TERM=xterm-256color`, `COLORTERM=truecolor` and `TERM_PROGRAM=caret`.
