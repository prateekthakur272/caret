# Troubleshooting

## My settings, scripts or hosts disappeared

If `config.toml` cannot be parsed, Caret starts with defaults without saying so. It then removes the managed commands block from `.zshrc`, and the next save overwrites your file. Quit at once, fix the TOML from your copy, and start again.

## No dividers, Copy buttons or git header

- Check that the shell is zsh: `echo $SHELL`.
- A prompt theme that redraws itself after Caret's hooks can override the `❯` prompt. Load it only outside Caret:

  ```zsh
  [[ "$TERM_PROGRAM" != caret ]] && source ~/my-prompt.zsh
  ```

- The git summary needs `git` on the `PATH` Caret was started with.

## History and suggestions

Caret builds history from the keys you type, not from the shell's final command line. So:

- A command recalled with **↑** or **⌃R** and run unchanged is not recorded.
- A command completed with the shell's **Tab**, or edited mid-line, can be recorded incompletely.
- Commands started from the sidebar, the history panel or a script's **Run** button are not recorded again.
- Input at recognised password prompts, in full-screen programs and while a command runs is skipped. **A secret typed as part of a command is recorded.**

To erase all history, quit Caret and delete `history.db` and its `-wal` and `-shm` files ([location](configuration.md#files)).

## A new script is "command not found"

Open a new tab, or run `source ~/.zshrc`. Check that the name starts with a letter or `_`.

## PATH changes have no effect

Open a new tab.
