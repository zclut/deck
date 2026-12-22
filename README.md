<div align="center">

# ◈ Deck

**A terminal home for your coding agents.**

Run Claude Code, Codex and your shells side by side, organized by project and git worktree. Deck shows which agent is working, which one needs you, and what changed, all in one keyboard-driven TUI.

<img src="docs/demo.gif" alt="Deck demo: moving between workspaces, answering an agent, searching and committing" width="100%">

</div>

---

## Why

Running several agents at once usually means a dozen terminal tabs, a few worktrees you have to keep track of, and constantly checking which agent has finished. Deck puts all of that in one place:

- **Projects → folders → workspaces → tabs.** A project groups repos (say `backend` and `frontend`). Each repo has workspaces: the main checkout plus one git worktree per branch. Each workspace has its own tabs.
- **Agents stay alive.** A small daemon owns every process. Close Deck, reopen it later, and your agents are where you left them.
- **You know who needs you.** Agents report their state through hooks: working, waiting for you, or done. Deck shows it in the sidebar and sends a macOS notification when you're looking elsewhere.

## Features

<img src="docs/hero.png" alt="Deck main view" width="100%">

- 🌳 **Foldable project tree** with every project visible at once and per-workspace activity badges.
- 🌿 **Git worktrees built in.** `w` creates a branch in its own worktree at `<repo>-wt/<branch>`. `X` removes it, and refuses while it has uncommitted changes.
- 🤖 **Agent aware.** Detects `claude`, `codex`, `gemini`, `opencode`, `aider`… in your `$PATH`.
  - Claude Code and Codex report *working / waiting / done* through hooks. Deck passes them with `--settings`, so your own config is never touched.
  - Claude conversations come back with `claude --resume` when a tab restarts.
- 📊 **Plan usage** of Claude and Codex in the header: how much of the 5-hour and weekly limits is used and when each resets (`deck usage` prints it). Read with the agents' own logins.
- 🔔 **Notifications** (OSC 9, shown by Ghostty and iTerm2) when an agent finishes or asks for permission and you're not looking at it.
- ♻️ **Persistent sessions.** Processes live in a daemon, so detaching keeps them running and the scrollback (5000 lines) survives.
- ⌘ **Command palette** (`Cmd+P` / `Ctrl+P`): files, tabs, workspaces, saved commands and actions, all fuzzy searchable.
- 📝 **VS Code–style changes panel.** Stage, unstage and discard per file or per section, and write the commit message yourself or have an AI write it.
- 🕘 **Commit history** (`H`): commits newest first with branches and tags; `⏎` lists a commit's files and opens the diff of any of them.
- 🧩 **Your own agents.** Add any agent CLI (name, command, arguments, how it takes the prompt) from the palette; installed ones join the new-tab menu.
- 🤖 **Bots and automations.** A bot is an agent plus a prompt (and model) you run with one key (`B`). Automations (`A`) run a bot or a shell command every N minutes or hours, daily, on weekdays or by cron, with a preview of the next runs and a history of results. Bots and tasks are shared with the desktop app, and only one open deck runs the schedule.
- 🗂️ **File browser** with Nerd Font icons. Open files in your editor, or move them to the Trash with `Del`.
  - Images, GIFs and videos play right inside the terminal (videos need `ffmpeg`; no sound). Audio and PDFs open in their default app (`Space` for any file).
  - `o` or the **↗ Finder** button shows the file in Finder (the file manager on Linux).
  - Drop files on the window, or `⌘C` one and `⌘V`, to copy them into the selected folder.
- 💾 **Saved commands** (`c`), globally or per repo with `.deck.toml`.
- 🖱️ **Mouse support**, zen mode (`z`), and English or Spanish UI.

<table>
<tr>
<td width="50%"><img src="docs/palette.png" alt="Command palette"></td>
<td width="50%"><img src="docs/commit.png" alt="Commit from the changes panel"></td>
</tr>
<tr>
<td align="center"><sub>Palette: jump to any file, tab or workspace</sub></td>
<td align="center"><sub>Commit straight from the changes panel</sub></td>
</tr>
</table>

## Install

Deck comes as two apps, each installable on its own. Both share the same daemon, projects and sessions, so you can use either or both.

### Terminal app (`deck`)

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

### Desktop app (`Deck.app`, macOS)

Download [`Deck-macos-universal.dmg`](https://github.com/zclut/deck/releases/latest/download/Deck-macos-universal.dmg) from the latest release (Apple silicon and Intel), open it and drag Deck to Applications. It brings its own copy of `deck` (`Deck.app/Contents/MacOS/deck-cli`), so it does not need the terminal app installed.

The app is not signed yet, so macOS blocks the first open. Right-click Deck in Applications → **Open** → **Open**, once. Or remove the quarantine flag:

```bash
xattr -dr com.apple.quarantine /Applications/Deck.app
```

To update, install the new .dmg over the old app, then restart the daemon so it runs the new version: `deck kill-server`, or without the terminal app `/Applications/Deck.app/Contents/MacOS/deck-cli kill-server` (this stops every running console). To uninstall, delete `/Applications/Deck.app`.

## Usage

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

## Configuration

Deck writes a commented `~/.config/deck/config.toml` on first run. The most useful options:

```toml
language = "en"        # "en" or "es"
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

## Desktop app (preview)

`desktop/` is Deck as a macOS window (Tauri + xterm.js). It is one more client of the same `deck daemon`: same projects (`state.toml`), same sessions and agent hooks, so the TUI and the app show the same consoles.

- **Workspace view**: projects → folders → branches in the sidebar, tabs on top, real terminal in the middle. On the right, like VS Code: Explorer (file tree with git colors), Search in files and Changes (stage, commit).
- **Board view** (`⌘E`): every open console as a live card; the ones waiting for you go first.
- `⌘P` open a file by name (`name:42` goes to a line) · `⌘⇧F` search in files · `⌘⇧E` explorer · `⌘⇧G` changes · `⌘T` new tab · `⌘W` close · `⌘1…9` switch tab · `⌘K` go to a workspace or tab · `⌘\` toggle the right panel.

It runs the daemon and the agent hooks with a `deck` binary, looked up in this order: `$DECK_BIN`; the copy bundled with the app (`Contents/MacOS/deck-cli`, a Tauri sidecar); then `deck` in `$PATH`, `~/.cargo/bin`, `~/.local/bin`, `/opt/homebrew/bin` or `/usr/local/bin`. If a daemon is already running, the app connects to it, whichever binary started it.

Build it with:

```sh
cd desktop && npm install
npx tauri dev                                          # development
npx tauri build                                        # → src-tauri/target/release/bundle/macos/Deck.app
npx tauri build --target universal-apple-darwin --bundles dmg   # what CI releases (needs both Mac Rust targets)
```

`tauri dev` and `tauri build` first run `scripts/sidecar.sh`, which builds the root `deck` crate and copies it to `src-tauri/binaries/deck-cli-<target>` (git-ignored). Plain `cargo test` or `cargo clippy` in `src-tauri` need that file too: run `sh scripts/sidecar.sh` once (a debug build for this machine).

While the TUI is open, tabs created from the app are not in its memory, and the TUI's next save of `state.toml` drops them (their processes keep running).

## How it works

```
┌──────────┐   unix socket   ┌──────────────────────────────┐
│ deck TUI │ ◀─────────────▶ │ deck daemon                  │
└──────────┘                 │   ├─ pty: claude  (worktree) │
     deck hook ────────────▶ │   ├─ pty: shell              │
  (from agent hooks)         │   └─ pty: cargo watch        │
                             └──────────────────────────────┘
```

- **The TUI** is built with [ratatui](https://ratatui.rs). It draws the screen and holds no processes.
- **The daemon** owns every PTY. It keeps a [vt100](https://crates.io/crates/vt100) screen per tab, so reattaching restores the exact screen and its history.
- **`deck hook`** is what agents call on their events: Claude Code through a `--settings` file that Deck generates, Codex through `notify`. It tells the daemon the agent's state, and the daemon tells every connected TUI.

Some useful commands:

```bash
deck kill-server   # stop the daemon and all processes
deck keys          # show the raw bytes your terminal sends per key
```

## Development

```bash
cargo test                    # unit tests (git, worktrees, palette, UI hit map…)
cargo clippy --all-targets

# releases: push a tag and GitHub Actions publishes the binaries and Deck.app's .dmg
git tag v0.1.0 && git push origin v0.1.0

# regenerate the README screenshots and GIF (needs Pillow + JetBrainsMono Nerd Font)
DECK_SHOTS=docs/frames cargo test shots -- --ignored
python3 docs/render.py docs/frames docs
```
