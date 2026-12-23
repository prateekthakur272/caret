# Project structure

```
src/
  main.rs            app entry, window, menus, global key bindings
  engine/            headless: no gpui
    core.rs          terminal grid, scrolling, selection, prompt jumping
    git.rs           git status for the pane header
    intel.rs         suggestions and syntax highlighting
    shell.rs         OSC 7 / OSC 133 parsing
    storage.rs       config, history, .zshrc editing
    transport.rs     PTY and shell launch
  ui/
    workspace.rs     layout, tabs, splits, toolbar, palette
    session.rs       one terminal: input, suggestions, mouse
    element.rs       grid painting
    popover.rs       suggestion list
    settings.rs      settings dialog
    theme.rs         colour tokens
    icons.rs         embedded SVG icons
    components/      button, field, list row, panel, toggle and friends
    screenshots.rs   regenerates docs/screenshots (test only)
shells/              shell integration scripts
assets/              app icon and toolbar icons
scripts/             macOS bundling
.github/workflows/   CI and release
docs/                this documentation
design/              component catalogue (HTML, may lag behind the app)
```
