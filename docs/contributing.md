# Contributing

1. Read [Architecture](ARCHITECTURE.md) and [Project structure](project-structure.md).
2. Make your change and add a test where the logic can be tested without a window.
3. Run `cargo test`.
4. Open a pull request against `main`.

## Conventions

- Keep `src/engine/` free of `gpui`.
- Build UI from `src/ui/components/` and the tokens in `src/ui/theme.rs`; avoid one-off colours.
- When you add a shortcut, update the command palette and [Keyboard shortcuts](keyboard-shortcuts.md).
- When the UI changes, [regenerate the screenshots](building-and-releasing.md#screenshots).
