<div align="center">

<img src="desktop/src-tauri/icons/128x128@2x.png" alt="Deck icon" width="112">

# Deck

**A home for your coding agents, in your terminal or in its own window.**

Run Claude Code, Codex and your shells side by side, organized by project and git worktree. See which agent is working, which one needs you, and what changed.

[![Build](https://github.com/zclut/deck/actions/workflows/release.yml/badge.svg?branch=main)](https://github.com/zclut/deck/actions/workflows/release.yml)
[![Release](https://img.shields.io/github/v/release/zclut/deck?color=3794ff)](https://github.com/zclut/deck/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/zclut/deck/total?color=3794ff)](https://github.com/zclut/deck/releases)
![Terminal: macOS and Linux](https://img.shields.io/badge/terminal-macOS%20%7C%20Linux-1d3f8f)
![Desktop: macOS](https://img.shields.io/badge/desktop-macOS-1d3f8f)

[Terminal app](#terminal-app) · [Desktop app](#desktop-app) · [Install](#install) · [Usage](#usage) · [Configuration](#configuration) · [Development](#development)

</div>

---

## Two apps, one Deck

Deck comes as two apps. Install either one or both: they share the same daemon, projects, sessions, bots and settings, so an agent started in one shows up in the other.

| | Terminal app (`deck`) | Desktop app (`Deck.app`) |
| --- | --- | --- |
| Runs on | macOS and Linux, in your terminal | macOS (Apple silicon and Intel) |
| Driven by | Keyboard first, mouse too | Mouse and VS Code–like shortcuts |
| Install | [One line](#install-the-terminal-app) or Cargo | [`.dmg`](#install-the-desktop-app) |
| Projects, worktrees, persistent sessions | ✅ | ✅ |
| Agent status, plan usage | ✅ | ✅ |
| Stage, commit, AI commit messages, history | ✅ | ✅ |
| Bots, automations, your own agents | ✅ | ✅ |
| Markdown, images and video | Inside the terminal | In a tab, with audio and PDF too |
| Diffs | In a terminal tab | Side-by-side or inline editor |
| Search inside files | — | ✅ |
| Notifications when an agent needs you | ✅ | — |

## Terminal app

<img src="docs/demo.gif" alt="Deck in the terminal: switching workspaces, answering an agent, the palette, a commit, the history, a Markdown preview, bots and automations" width="100%">

- 📝 **Changes panel.** Stage, unstage and discard per file or per section, and write the commit message yourself or have an AI write it. `H` shows the commit history and each commit's files.
- ⌘ **Command palette** (`Cmd+P` / `Ctrl+P`): files, tabs, workspaces, saved commands and actions, all fuzzy searchable.
- 🗂️ **File browser.** Open files in your editor, read Markdown rendered, and play images, GIFs and videos right in the terminal (videos need `ffmpeg`; no sound). Drop files on the window, or `⌘C` one and `⌘V`, to copy them in.
- 🔔 **Notifications** (OSC 9, shown by Ghostty and iTerm2) when an agent finishes or asks for permission and you're not looking at it.
- 🖱️ **Mouse support** and zen mode (`z`).

<table>
<tr>
<td width="50%"><img src="docs/palette.png" alt="Command palette"></td>
<td width="50%"><img src="docs/automations.png" alt="Scheduled tasks in the terminal"></td>
</tr>
<tr>
<td align="center"><sub>Palette: jump to any file, tab or workspace</sub></td>
<td align="center"><sub>Automations: bots and commands on a schedule</sub></td>
</tr>
</table>

## Desktop app

<img src="docs/desktop.gif" alt="Deck's desktop app: switching workspaces, reviewing a diff, a commit message, the history, a Markdown preview and automations" width="100%">

- 🪟 **A real window.** Projects on the left, tabs you can drag on top, real terminals in the middle.
- 🔀 **Source Control like VS Code's**: stage, commit, sync, branch picker, a diff editor and the commit history below.
- 🔎 **Explorer and search.** File tree that follows the disk, with git colors, hidden and ignored files, drag and drop, quick open (`⌘P`) and search inside files (`⌘⇧F`).
- 🖼️ **Previews in a tab**: images, GIFs, video, audio, PDF, and Markdown with a Preview / Code switch (`⌘S` saves). From your projects, or from anywhere with `⌘O`, Finder's "Open With" or `open -a Deck notes.md`.
- 💬 **Claude and Codex as a chat**, if you prefer it to their terminal: the same session, switched from the tab (⌘⇧J) or in Settings, with a menu for the model and effort, how full the context window is, and buttons to answer what it asks.
- 📥 **Agents page** (`⌘⇧A`): every open agent by group of projects, the ones that need you first. Answer what they ask or send the next message from there. `claude` or `codex` typed in a console counts too.
- 🔔 **macOS notifications** when an agent finishes or needs you, with their own settings.
- 🗃️ **Groups of projects** (Work, Personal…) that you name, fold and drag.
- 🔌 **Ports by branch**: which workspace has a server listening.
- 🧹 **Every console in one page** (`⌘⇧C`), with when each was last used, and the ones not used for days together to close them.
- 💾 **Autosave** if you want it (Settings → Editor), in vim, Neovim and Markdown, and **vim colors for more languages**: Svelte, MDX, Prisma, Elixir, WGSL, and any other you add.
- 🖌️ **Themes for vim** (One Dark Pro Darker, Dracula, Tokyo Night, Catppuccin…) and the [Symbols](https://github.com/miguelsolorio/vscode-symbols) file icons, by Miguel Solorio (MIT). One Dark Pro's colors are from [Binaryify](https://github.com/Binaryify/OneDark-Pro) (MIT).
- 🔗 **Clickable links** in the consoles, opened in your browser.
- 🎨 **An icon and a color for each project** (right-click it).
- ⌨️ **Your shortcuts.** Change any of them in Settings (`⌘,`).

<table>
<tr>
<td width="50%"><img src="docs/desktop-diff.png" alt="Diff editor in the desktop app"></td>
<td width="50%"><img src="docs/desktop-automations.png" alt="Automations in the desktop app"></td>
</tr>
<tr>
<td align="center"><sub>Review what an agent changed</sub></td>
<td align="center"><sub>Automations, with their next and last runs</sub></td>
</tr>
</table>

## In both

- 🌳 **Projects → folders → workspaces → tabs.** A project groups repos (say `backend` and `frontend`). Each repo has workspaces: the main checkout plus one git worktree per branch.
- 🌿 **Git worktrees built in.** A new workspace gets its branch in its own worktree at `<repo>-wt/<branch>`. Deleting one is refused while it has uncommitted changes. In the desktop app, *New branch from here…* starts one from any branch (with its `.env`, `node_modules` and, if you want, its uncommitted changes) while the original goes on working.
- 🤖 **Agent aware.** Claude Code and Codex report *working / waiting / done* through hooks. Deck passes them at launch, so your own config is never touched. Claude conversations come back with `claude --resume` when a tab restarts.
- ♻️ **Agents stay alive.** A small daemon owns every process. Close Deck, reopen it later, and your agents are where you left them.
- 🧩 **Your own agents.** Add any agent CLI: name, command, arguments and how it takes the prompt.
- 🦾 **Bots.** An agent plus a prompt (and model) that you run with one key or click.
- ⏰ **Automations.** Run a bot or a shell command every N minutes or hours, daily, on weekdays or by cron. They run while Deck is open, and only one open Deck runs the schedule.
- 📊 **Plan usage** of Claude and Codex: how much of the 5-hour and weekly limits is used and when each resets. Read with the agents' own logins.
- 💾 **Saved commands**, the first one a click away in the tab bar, for everything, a project or a folder, or per repo with `.deck.toml`.
- 🌍 **English or Spanish**, following your system unless you choose.

## Install

### Install the terminal app

On macOS or Linux, one line:

```bash
curl -fsSL https://raw.githubusercontent.com/zclut/deck/main/install.sh | sh
```

It downloads the binary for your system from the latest release, checks its checksum and puts it in `~/.local/bin`. Set `DECK_INSTALL_DIR` to install elsewhere or `DECK_VERSION=v0.1.0` for a specific release. Run the same line again to update, then restart the daemon with `deck kill-server`.

Or build it with Cargo (Rust 1.88+):

```bash
cargo install --git https://github.com/zclut/deck
```

Then run it from anywhere:

```bash
deck
```

For the best result use [Ghostty](https://ghostty.org) (or any terminal with the kitty keyboard protocol) and a [Nerd Font](https://www.nerdfonts.com). Without one, set `icons = "ascii"`.

To uninstall:

```bash
deck kill-server        # stops the daemon and every process it runs
rm ~/.local/bin/deck    # or: cargo uninstall deck
rm -rf ~/.config/deck   # optional: your projects and settings
```

### Install the desktop app

Download [`Deck-macos-universal.dmg`](https://github.com/zclut/deck/releases/latest/download/Deck-macos-universal.dmg) from the latest release (v0.2.0 or later; Apple silicon and Intel), open it and drag Deck to Applications. It brings its own copy of `deck` (`Deck.app/Contents/MacOS/deck-cli`), so it does not need the terminal app installed.

The app is not signed yet, so macOS blocks the first open. Right-click Deck in Applications → **Open** → **Open**, once. Or remove the quarantine flag:

```bash
xattr -dr com.apple.quarantine /Applications/Deck.app
```

To update, install the new .dmg over the old app, then restart the daemon so it runs the new version: `deck kill-server`, or without the terminal app `/Applications/Deck.app/Contents/MacOS/deck-cli kill-server` (this stops every running console). To uninstall, delete `/Applications/Deck.app`.

## Usage

### Terminal app keys

Deck has two modes:

- **Navigation**: move around projects, tabs and panels.
- **Terminal**: your keys go to the program in the tab.

Press `⏎` to enter a tab and `Esc` to come back. In full-screen programs like vim, `Esc` goes to the program; use `Ctrl+a Esc` to leave.

| Key | Action |
| --- | --- |
| `↑↓` `j k` | Move between workspaces and projects |
| `⏎` · `← →` | Enter a tab · switch tabs (on a project header: fold / unfold) |
| `Cmd+P` · `Ctrl+P` | Command palette |
| `n` · `x` · `r` | New · close · rename tab (on a project header, `r` renames the project) |
| `R` | Rename the folder (only the name shown in deck) |
| `c` · `s` | Run · save a command |
| `w` · `X` | New workspace (git worktree; pick the base from the branch list) · delete workspace or remove project |
| `p` · `a` | New project · add a folder to it |
| `K` `J` · `⇧↑↓` | Move the project up / down |
| `f` · `g` · `H` · `Tab` | Files panel · changes panel · commit history · cycle focus |
| `e` · `Del` | Open in editor · move to Trash |
| `⏎` on a `.md` | Rendered preview: `↑↓` `PgUp PgDn` `g G` scroll, `c` raw code, `e` edit, `Esc` close |
| `+` `-` `space` · `d` · `S` | Stage · unstage · toggle · discard · stage all |
| `C` | Commit (`Ctrl+G` generates the message with AI, `m` picks the model) |
| `b` · `z` | Toggle right panel · zen mode |
| `PgUp` | Scrollback of the tab |
| `B` · `A` | Bots · automations (scheduled tasks); agent CLIs from the palette |
| `Ctrl+Tab` · `⌥← →` · `Ctrl+a 1-9` | Switch tabs from inside a tab |
| `q` | Quit: detach (keep processes) or kill everything |
| `?` | Help |

### Desktop app shortcuts

These are the defaults; change them in Settings (`⌘,`).

| Shortcut | Action |
| --- | --- |
| `⌘P` | Open a file by name (`name:42` goes to a line) |
| `⌘O` | Open any Markdown, image, video, audio or PDF, also outside your projects |
| `⌘K` | Go to a workspace or tab |
| `⌘⇧A` · `⌘⇧C` | Agents · every console |
| `⌘N` | New workspace (branch) |
| `⌘T` · `⌘W` | New tab · close tab |
| `⌘1…9` · `⌘⇧[` `⌘⇧]` | Go to a tab · previous / next tab |
| `⌘⇧E` · `⌘⇧F` · `⌘⇧G` | Explorer · search in files · Source Control |
| `⌘+` · `⌘-` · `⌘0` · `⌘` + scroll | Bigger, smaller or normal text in the consoles |
| `⌘B` · `⌘L` | Show or hide the right panel · the projects |

Drop a folder on Deck's icon in the Dock to add it as a project.

Right-click a project, folder, workspace or file (or use its `⋯`) for the rest: rename, delete, reveal in Finder…

## Configuration

Both apps read the same file. Deck writes a commented `~/.config/deck/config.toml` on first run. The most useful options:

```toml
language = "auto"      # "auto" (the system's), "en" or "es"
prefix   = "ctrl+a"    # terminal-mode prefix
icons    = "nerd"      # or "ascii"
esc      = "auto"      # "auto", "exit" or "program"
editor   = "nvim"      # defaults to $VISUAL, $EDITOR, then vim
notify   = true        # macOS notifications from agents
usage    = true        # Claude / Codex plan usage in the header

# Models that write commit messages: the diff goes to stdin,
# the message comes from stdout.
[[commit_model]]
name = "ollama"
run  = "ollama run qwen2.5-coder"

# Saved commands; put repo-specific ones in <repo>/.deck.toml
[[command]]
name = "db"
run  = "docker compose up db"
env  = { POSTGRES_PASSWORD = "dev" }
```

Your projects and tabs are saved to `~/.config/deck/state.toml`. Deck saves your tab definitions, not the processes themselves.

## How it works

```
┌──────────┐   unix socket   ┌──────────────────────────────┐
│ deck TUI │ ◀─────────────▶ │ deck daemon                  │
│ Deck.app │                 │                              │
└──────────┘                 │   ├─ pty: claude  (worktree) │
     deck hook ────────────▶ │   ├─ pty: shell              │
  (from agent hooks)         │   └─ pty: cargo watch        │
                             └──────────────────────────────┘
```

- **The TUI** is built with [ratatui](https://ratatui.rs). It draws the screen and holds no processes.
- **The desktop app** is built with [Tauri](https://tauri.app) and [xterm.js](https://xtermjs.org). It is one more client of the same daemon, and shares the TUI's Rust code.
- **The daemon** owns every PTY. It keeps a [vt100](https://crates.io/crates/vt100) screen per tab, so reattaching restores the exact screen and its history.
- **`deck hook`** is what agents call on their events: Claude Code through a `--settings` file that Deck generates, Codex through `notify`. It tells the daemon the agent's state, and the daemon tells every connected TUI.

Some useful commands:

```bash
deck kill-server   # stop the daemon and all processes
deck keys          # show the raw bytes your terminal sends per key
```

### The `deck` binary of the desktop app

It runs the daemon and the agent hooks with a `deck` binary, looked up in this order: `$DECK_BIN`; the copy bundled with the app (`Contents/MacOS/deck-cli`, a Tauri sidecar); then `deck` in `$PATH`, `~/.cargo/bin`, `~/.local/bin`, `/opt/homebrew/bin` or `/usr/local/bin`. If a daemon is already running, the app connects to it, whichever binary started it.

### Known limitation

While the TUI is open, tabs created from the app are not in its memory, and the TUI's next save of `state.toml` drops them (their processes keep running).

## Development

```bash
# terminal app
cargo test
cargo clippy --all-targets

# desktop app
cd desktop && npm install
npx tauri dev      # development
npx tauri build    # → src-tauri/target/release/bundle/macos/Deck.app
```

`tauri dev` and `tauri build` first run `scripts/sidecar.sh`, which builds the root `deck` crate and copies it to `src-tauri/binaries/deck-cli-<target>` (git-ignored). Plain `cargo test` or `cargo clippy` in `src-tauri` need that file too: run `sh scripts/sidecar.sh` once (a debug build for this machine).

### GitHub Actions

[`release.yml`](.github/workflows/release.yml) does everything:

| When | Job | What it does |
| --- | --- | --- |
| Push to `main` | `build` | Tests and builds `deck` for macOS and Linux, on ARM and x86-64 |
| Push to `main` | `desktop` | Tests the desktop app and builds a universal `.dmg` |
| Tag `v*` | `release` | Runs both, then publishes a [release](https://github.com/zclut/deck/releases) with every binary, the `.dmg` and their checksums |

The files of each run are also kept as artifacts on its [Actions page](https://github.com/zclut/deck/actions/workflows/release.yml). To publish a release:

```bash
git tag v0.2.0 && git push origin v0.2.0
```

### README images

Both GIFs are recorded from the real interfaces with made-up projects:

```bash
# terminal: needs Pillow and JetBrainsMono Nerd Font
DECK_SHOTS=docs/frames cargo test shots -- --ignored
python3 docs/render.py docs/frames docs

# desktop: needs Node 22+, Google Chrome and ffmpeg
node docs/desktop-demo.mjs docs
```
