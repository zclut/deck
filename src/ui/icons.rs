//! Glyphs. Nerd Font by default (Ghostty ships the symbols built in);
//! `DECK_ICONS=ascii` falls back to plain characters. Milestone 4 moves the
//! choice to `config.toml`.

use std::sync::OnceLock;

use ratatui::style::Color;

use super::theme;
use crate::model::{AgentKind, Lang, TabKind};
use crate::side::GitMark;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconSet {
    Nerd,
    Ascii,
}

static SET: OnceLock<IconSet> = OnceLock::new();

/// Choose the icon set once at startup (from config.toml). `DECK_ICONS`
/// in the environment wins, so a quick `DECK_ICONS=ascii deck` works.
pub fn init(ascii: bool) {
    let set = match std::env::var("DECK_ICONS").as_deref() {
        Ok("ascii") => IconSet::Ascii,
        Ok("nerd") => IconSet::Nerd,
        _ if ascii => IconSet::Ascii,
        _ => IconSet::Nerd,
    };
    let _ = SET.set(set);
}

pub fn set() -> IconSet {
    *SET.get_or_init(|| match std::env::var("DECK_ICONS").as_deref() {
        Ok("ascii") => IconSet::Ascii,
        _ => IconSet::Nerd,
    })
}

fn pick(nerd: &'static str, ascii: &'static str) -> &'static str {
    match set() {
        IconSet::Nerd => nerd,
        IconSet::Ascii => ascii,
    }
}

pub fn logo() -> &'static str {
    "◈"
}
pub fn project() -> &'static str {
    pick("\u{f401}", "#")
}
pub fn branch() -> &'static str {
    pick("\u{e725}", "*")
}
pub fn folder(open: bool) -> &'static str {
    if open { pick("\u{f07c}", "/") } else { pick("\u{f07b}", "/") }
}
pub fn files() -> &'static str {
    pick("\u{f0c5}", "")
}
pub fn changes() -> &'static str {
    pick("\u{f1d3}", "")
}
pub fn history() -> &'static str {
    pick("\u{f1da}", "")
}
pub fn waiting() -> &'static str {
    pick("\u{f256}", "?")
}
pub fn done() -> &'static str {
    pick("\u{f00c}", "v")
}
pub fn failed() -> &'static str {
    "✕"
}
pub fn unseen() -> &'static str {
    "◆"
}

/// Rounded pill caps (powerline half circles).
pub fn pill_caps() -> (&'static str, &'static str) {
    match set() {
        IconSet::Nerd => ("\u{e0b6}", "\u{e0b4}"),
        IconSet::Ascii => ("", ""),
    }
}

/// Powerline arrow between status bar segments.
pub fn segment_sep() -> &'static str {
    pick("\u{e0b0}", "")
}

pub fn lang(l: Lang) -> (&'static str, Color) {
    match l {
        Lang::Rust => (pick("\u{e7a8}", "rs"), theme::CLAUDE),
        Lang::TypeScript => (pick("\u{e628}", "ts"), theme::ACCENT),
        Lang::Infra => (pick("\u{f233}", "~"), theme::INFO),
        Lang::Other => (folder(false), theme::ACCENT),
    }
}

pub fn tab(kind: &TabKind) -> (&'static str, Color) {
    match kind {
        TabKind::Agent(AgentKind::Claude) => ("✻", theme::CLAUDE),
        TabKind::Agent(AgentKind::Codex) => (pick("\u{f1b2}", "@"), Color::Reset),
        TabKind::Agent(AgentKind::Gemini) => ("✦", theme::ACCENT),
        TabKind::Agent(AgentKind::Other(_)) => (pick("\u{f544}", "@"), theme::INFO),
        TabKind::Shell => (pick("\u{f489}", "$"), theme::OK),
        TabKind::Command => (pick("\u{f04b}", ">"), theme::OK),
        TabKind::Editor { .. } => (pick("\u{e62b}", "v"), theme::OK),
        TabKind::Diff { .. } => (pick("\u{f440}", "~"), theme::WARN),
    }
}

pub fn file(name: &str, is_dir: bool, expanded: bool) -> (&'static str, Color) {
    if is_dir {
        return (folder(expanded), theme::ACCENT);
    }
    let (icon, color) = file_nerd(name);
    (pick(icon, "-"), color)
}

/// Nerd Font glyph and color for a file, by full name first, then extension.
fn file_nerd(name: &str) -> (&'static str, Color) {
    use theme::{ACCENT, BRANCH, CLAUDE, DIM, ERR, INFO, OK, WARN};
    let lower = name.to_ascii_lowercase();
    let by_name = match lower.as_str() {
        "cargo.toml" | "cargo.lock" => Some(("\u{e7a8}", CLAUDE)),
        "package.json" | "package-lock.json" => Some(("\u{e71e}", ERR)),
        "pnpm-lock.yaml" | "yarn.lock" | "bun.lockb" => Some(("\u{e71e}", DIM)),
        "dockerfile" | "containerfile" | "docker-compose.yml" | "docker-compose.yaml" | "compose.yml" | "compose.yaml" => {
            Some(("\u{f308}", INFO))
        }
        "makefile" | "justfile" | "cmakelists.txt" => Some(("\u{e779}", DIM)),
        ".gitignore" | ".gitattributes" | ".gitmodules" | ".gitkeep" => Some(("\u{e702}", ERR)),
        "license" | "license.md" | "license.txt" | "copying" => Some(("\u{f0219}", WARN)),
        "readme" | "readme.md" | "readme.txt" => Some(("\u{f48a}", INFO)),
        "claude.md" | "agents.md" => Some(("✻", CLAUDE)),
        ".env" | ".envrc" => Some(("\u{f462}", WARN)),
        "go.mod" | "go.sum" => Some(("\u{e627}", INFO)),
        "gemfile" | "gemfile.lock" | "rakefile" => Some(("\u{e791}", ERR)),
        "tsconfig.json" => Some(("\u{e628}", ACCENT)),
        ".editorconfig" => Some(("\u{e652}", DIM)),
        _ if lower.starts_with(".env.") => Some(("\u{f462}", WARN)),
        _ if lower.starts_with("vite.config.") => Some(("\u{f0e7}", BRANCH)),
        _ if lower.starts_with("tailwind.config.") => Some(("\u{f13dc}", INFO)),
        _ => None,
    };
    if let Some(found) = by_name {
        return found;
    }
    let ext = lower.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    match ext {
        "rs" => ("\u{e7a8}", CLAUDE),
        "ts" | "mts" | "cts" => ("\u{e628}", ACCENT),
        "tsx" | "jsx" => ("\u{e7ba}", INFO),
        "js" | "mjs" | "cjs" => ("\u{e74e}", WARN),
        "py" | "pyi" => ("\u{e73c}", WARN),
        "go" => ("\u{e627}", INFO),
        "rb" => ("\u{e791}", ERR),
        "java" | "jar" => ("\u{e738}", ERR),
        "kt" | "kts" => ("\u{e634}", BRANCH),
        "swift" => ("\u{e755}", CLAUDE),
        "c" | "h" => ("\u{e61e}", ACCENT),
        "cpp" | "cc" | "cxx" | "hpp" | "hh" => ("\u{e61d}", ACCENT),
        "cs" => ("\u{f031b}", BRANCH),
        "php" => ("\u{e73d}", BRANCH),
        "lua" => ("\u{e620}", ACCENT),
        "ex" | "exs" => ("\u{e62d}", BRANCH),
        "zig" => ("\u{e6a9}", WARN),
        "dart" => ("\u{e798}", INFO),
        "vue" => ("\u{e6a0}", OK),
        "svelte" => ("\u{e697}", CLAUDE),
        "html" | "htm" => ("\u{e736}", CLAUDE),
        "css" => ("\u{e749}", ACCENT),
        "scss" | "sass" => ("\u{e74b}", BRANCH),
        "md" | "mdx" => ("\u{e73e}", INFO),
        "txt" | "log" => ("\u{f15c}", DIM),
        "json" | "jsonc" | "json5" => ("\u{e60b}", WARN),
        "toml" => ("\u{e6b2}", DIM),
        "yaml" | "yml" => ("\u{e6a8}", BRANCH),
        "xml" => ("\u{f05c0}", CLAUDE),
        "ini" | "conf" | "cfg" => ("\u{e615}", DIM),
        "sql" | "db" | "sqlite" => ("\u{e706}", WARN),
        "graphql" | "gql" => ("\u{e662}", BRANCH),
        "proto" => ("\u{e60b}", DIM),
        "sh" | "bash" | "zsh" | "fish" => ("\u{f489}", OK),
        "vim" => ("\u{e62b}", OK),
        "nix" => ("\u{f313}", ACCENT),
        "tf" | "tfvars" | "hcl" => ("\u{e69a}", BRANCH),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" => ("\u{f1c5}", BRANCH),
        "svg" => ("\u{f0721}", WARN),
        "pdf" => ("\u{f1c1}", ERR),
        "zip" | "tar" | "gz" | "tgz" | "xz" | "7z" | "rar" => ("\u{f410}", WARN),
        "mp3" | "wav" | "flac" | "ogg" => ("\u{f1c7}", INFO),
        "mp4" | "mov" | "mkv" | "webm" => ("\u{f1c8}", INFO),
        "ttf" | "otf" | "woff" | "woff2" => ("\u{f031}", DIM),
        "lock" => ("\u{f023}", DIM),
        "env" => ("\u{f462}", WARN),
        "csv" | "tsv" => ("\u{f1c3}", OK),
        "ipynb" => ("\u{e678}", CLAUDE),
        "diff" | "patch" => ("\u{f440}", WARN),
        _ => ("\u{f15b}", DIM),
    }
}

pub fn git_mark(m: GitMark) -> (&'static str, Color) {
    match m {
        GitMark::Modified => ("M", theme::WARN),
        GitMark::Added => ("A", theme::OK),
        GitMark::Deleted => ("D", theme::ERR),
        GitMark::Renamed => ("R", theme::INFO),
        GitMark::Conflict => ("!", theme::ERR),
        GitMark::Untracked => ("U", theme::OK),
        GitMark::Ignored => ("!", theme::DIM),
    }
}

#[cfg(test)]
mod file_tests {
    use super::*;

    #[test]
    fn names_win_over_extensions() {
        assert_eq!(file_nerd("Cargo.toml").0, "\u{e7a8}");
        assert_eq!(file_nerd("x.toml").0, "\u{e6b2}");
        assert_eq!(file_nerd(".env.local").1, theme::WARN);
        assert_eq!(file_nerd("App.TSX").0, "\u{e7ba}");
        assert_eq!(file_nerd("Makefile").0, "\u{e779}");
        assert_eq!(file_nerd("sin-extension").0, "\u{f15b}");
    }
}
