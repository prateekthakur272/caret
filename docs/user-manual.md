# User manual

Shortcuts are given for macOS.

1. [Tabs and panes](#1-tabs-and-panes)
2. [Reading output](#2-reading-output)
3. [Suggestions](#3-suggestions)
4. [History](#4-history)
5. [Scripts](#5-scripts)
6. [SSH hosts](#6-ssh-hosts)
7. [PATH entries](#7-path-entries)
8. [Appearance](#8-appearance)

## 1. Tabs and panes

- **⌘T** opens a tab in your home folder.
- **⌘D** splits right, **⌘⇧D** splits down. A split starts in the current pane's folder.
- **⌘W** closes the active pane; **⌘⇧W** closes the whole tab.
- **⌘1** to **⌘8** select a tab, **⌘9** the last one. **⌘[** and **⌘]** move between panes.
- **⌘⇧O** shows every tab with a preview.

![Tabs grid](screenshots/tabs-grid.png)

## 2. Reading output

The pane header shows the branch and any of these counts:

| Mark | Meaning |
|---|---|
| `↑` / `↓` | Commits ahead of / behind the upstream |
| `●` | Staged |
| `~` | Modified, not staged |
| `?` | Untracked |
| `!` | Conflicted |
| `✓` | Clean |

- **Copy** on a block copies that command's output. **⌘⇧C** copies the last output.
- **⌘↑** and **⌘↓** jump between commands.
- **⌘Home** and **⌘End** go to the top and bottom; **⇧PageUp** and **⇧PageDown** move a page.
- The wheel or trackpad scrolls the scrollback. In full-screen programs such as `less`, `man` or `vim` it scrolls the program instead; hold **⇧** to reach the scrollback.
- **⌘⇧L** turns line wrap off, so wide output scrolls sideways.
- Drag to select, **⌘A** to select all, **⌘C** to copy.
- **⌘K** clears the screen and the scrollback.

## 3. Suggestions

Suggestions appear once you have typed two characters.

![Suggestions](screenshots/autocomplete.png)

| Label | Source |
|---|---|
| `hist` | Your Caret history |
| `script`, `ssh` | Your saved scripts and hosts |
| `file` | Files and folders, for paths and commands such as `cd`, `cat`, `ls` |
| `cmd` | Programs on your `PATH` |
| `shell` | Common `git`, `cargo` and shell commands |

- **↑ ↓** choose, **Tab** accepts, **Esc** closes. While the list is open, ↑ and ↓ do not recall shell history.
- **→** accepts the grey inline text.
- **⌃Space** shows or hides the list.
- Turn suggestions or inline text off in **Settings ▸ Appearance**.

## 4. History

Press **⌘Y** or the clock in the toolbar.

![History panel](screenshots/history.png)

Type to search. **Return** runs the first result; each row also has **Run** and **Copy**. The panel lists up to 30 commands, newest first. **Esc** closes it.

Caret records what you type at its prompt. It does not import your shell's history, and some commands are recorded incompletely or not at all: see [history limits](troubleshooting.md#history-and-suggestions).

## 5. Scripts

Open **Settings** (**⌘,**) **▸ Reusable Scripts**.

![Reusable scripts](screenshots/settings-scripts.png)

1. Enter a **command name**: a letter or `_`, then letters, digits, `_` or `-`.
2. Optionally add a description.
3. Write the commands. **Return** adds a line, **Tab** indents.
4. Press **⌘Return** or **Save Script**.

Run a script from the sidebar, from this page, or by typing its name. Saved scripts are shell functions in `~/.zshrc`, so they also work by name in other terminals. A shell that was already open needs `source ~/.zshrc` first.

## 6. SSH hosts

Open **Settings ▸ SSH Hosts**.

![SSH hosts](screenshots/settings-ssh.png)

Give a label and a host; user, port and identity file are optional. Click the host in the sidebar to connect in a new tab. A label that is a valid command name also becomes a shell function.

Caret runs your system's `ssh`. It stores the path to an identity file, never the key or a password.

## 7. PATH entries

**Settings ▸ PATH Exports** lists the `export PATH=` lines in `~/.zshrc`.

![PATH exports](screenshots/settings-paths.png)

- **Export** adds a folder to the front of `PATH`.
- **Remove** deletes that line from `~/.zshrc`, **including lines you wrote yourself**.
- **Reload** reads the file again.

Open a new tab for changes to take effect.

## 8. Appearance

**Settings ▸ Appearance** has 16 themes (8 dark, 8 light), font size, line height, cursor style, and the suggestion switches. Changes are saved at once. **⌘+**, **⌘−** and **⌘0** change the text size from anywhere.

![Appearance settings](screenshots/settings-appearance.png)
