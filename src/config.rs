//! `~/.config/deck/config.toml` (edited by the user) and per-repo
//! `.deck.toml` (saved commands shared with a team).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use ratatui::crossterm::event::{KeyCode, KeyModifiers};
use serde::Deserialize;

use crate::agents::{self, Template};
use crate::i18n::{Lang, tr};
use crate::input::{EscMode, Prefix};
use crate::model::{AgentKind, Launch, TabKind};

pub const DEFAULT_CONFIG: &str = r#"# deck: configuration. Read at startup.

# Interface language.
language = "auto"   # "auto" the system's, "en" English, "es" Español

# Terminal mode prefix: ctrl+<letter> or ctrl+space.
prefix = "ctrl+a"

# Icons: "nerd" (Ghostty ships the symbols) or "ascii".
icons = "nerd"

# Esc in a tab:
#   "auto"     goes back to navigation in shells, commands and agents
#              (claude, codex…); in vim, less, htop (full screen) it goes
#              to the program.
#   "exit"     always goes back to navigation.
#   "program"  always goes to the program.
# Prefix + Esc always does the opposite.
esc = "auto"

# Editor for opening files from the right panel (e / ⏎). Defaults to
# $VISUAL, then $EDITOR, then vim.
# editor = "nvim"

# Mouse: click cards, tabs and panel, wheel for scrollback. To select
# text with the mouse enabled, drag while holding Shift.
mouse = true

# Look in $PATH for claude, codex, gemini, opencode, aider…
detect_agents = true

# Extra templates for "new tab" (n). agent = true marks it as an agent.
# [[template]]
# name = "aider-sonnet"
# command = "aider"
# args = ["--model", "sonnet"]
# agent = true

# macOS notification (via Ghostty) when an agent finishes or needs you
# and you are not looking at it.
notify = true

# Claude and Codex plan usage (5-hour and weekly limits, and when they
# reset) in the header. Read with the agents' own logins.
usage = true

# Models that write the commit message (C in changes, then Ctrl+G).
# `run` gets the instructions and the diff on stdin; whatever it prints
# is the message. With none, claude haiku/sonnet/opus and codex are used
# if installed.
# [[commit_model]]
# name = "claude haiku"
# run = "claude -p --model haiku"
#
# [[commit_model]]
# name = "ollama"
# run = "ollama run qwen2.5-coder"

# Saved commands (c). Without `project` or `folder` they apply to every project.
# Commands for one repo go in <repo>/.deck.toml with the same format.
# [[command]]
# name = "lazygit"
# run = "lazygit"
# key = "4"
#
# [[command]]
# name = "db"
# run = "docker compose up db"
# project = "shop"
# env = { POSTGRES_PASSWORD = "dev" }
"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub prefix: Prefix,
    pub ascii_icons: bool,
    pub esc: EscMode,
    pub editor: String,
    pub mouse: bool,
    pub detect_agents: bool,
    pub templates: Vec<Template>,
    pub commands: Vec<CommandCfg>,
    pub commit_models: Vec<CommitModel>,
    pub notify: bool,
    pub usage: bool,
    pub language: Lang,
}

/// A command that writes a commit message from a diff on stdin.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommitModel {
    pub name: String,
    pub run: String,
}

/// The configured commit models, or the usual ones whose program is
/// installed (`installed` says whether a binary is on `$PATH`).
pub fn commit_models(cfg: &Config, installed: impl Fn(&str) -> bool) -> Vec<CommitModel> {
    if !cfg.commit_models.is_empty() {
        return cfg.commit_models.clone();
    }
    let m = |name: &str, run: &str| CommitModel { name: name.into(), run: run.into() };
    let mut out = Vec::new();
    if installed("claude") {
        out.push(m("claude haiku", "claude -p --model haiku"));
        out.push(m("claude sonnet", "claude -p --model sonnet"));
        out.push(m("claude opus", "claude -p --model opus"));
    }
    if installed("codex") {
        out.push(m("codex", "codex exec --skip-git-repo-check -"));
    }
    out
}

impl Default for Config {
    fn default() -> Self {
        parse(DEFAULT_CONFIG).expect("default config parses")
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    prefix: Option<String>,
    icons: Option<String>,
    esc: Option<String>,
    editor: Option<String>,
    mouse: Option<bool>,
    detect_agents: Option<bool>,
    #[serde(default, rename = "template")]
    templates: Vec<RawTemplate>,
    #[serde(default, rename = "command")]
    commands: Vec<CommandCfg>,
    #[serde(default, rename = "commit_model")]
    commit_models: Vec<CommitModel>,
    notify: Option<bool>,
    usage: Option<bool>,
    language: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTemplate {
    name: String,
    command: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    agent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandCfg {
    pub name: String,
    pub run: String,
    /// Only for the project with this name.
    pub project: Option<String>,
    /// Only for this folder of a project (its repository) and its branches.
    pub folder: Option<PathBuf>,
    pub key: Option<char>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

impl CommandCfg {
    pub fn scope(&self) -> Scope {
        match (&self.folder, &self.project) {
            (Some(f), _) => Scope::Folder(f.clone()),
            (None, Some(p)) => Scope::Project(p.clone()),
            (None, None) => Scope::All,
        }
    }
}

/// Where a command of config.toml can be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    All,
    Project(String),
    Folder(PathBuf),
}

impl Scope {
    /// Its line in the `[[command]]`.
    fn line(&self) -> String {
        match self {
            Scope::All => String::new(),
            Scope::Project(p) => format!("project = {}\n", quoted(p)),
            Scope::Folder(f) => format!("folder = {}\n", quoted(&f.to_string_lossy())),
        }
    }
}

fn quoted(s: &str) -> String {
    toml::Value::String(s.to_string()).to_string()
}

/// What to do with a saved command.
pub enum Change {
    Keep,
    Remove,
    Move(Scope),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RepoFile {
    #[serde(default, rename = "command")]
    commands: Vec<CommandCfg>,
}

/// Where a saved command comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Global,
    Project,
    Folder,
    Repo,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedCommand {
    pub name: String,
    pub run: String,
    pub key: Option<char>,
    pub env: Vec<(String, String)>,
    pub origin: Origin,
}

impl SavedCommand {
    pub fn launch(&self) -> Launch {
        Launch::ShellCommand { line: self.run.clone(), env: self.env.clone() }
    }
}

pub fn parse_prefix(s: &str) -> Result<Prefix> {
    let lower = s.trim().to_lowercase();
    let Some(rest) = lower.strip_prefix("ctrl+") else {
        bail!(trf!("prefix must be ctrl+<letter> or ctrl+space, not {s:?}", "prefix debe ser ctrl+<letra> o ctrl+space, no {s:?}"));
    };
    let code = match rest {
        "space" => KeyCode::Char(' '),
        r if r.chars().count() == 1 && r.chars().all(|c| c.is_ascii_lowercase()) => {
            KeyCode::Char(r.chars().next().expect("one char"))
        }
        _ => bail!(trf!("prefix must be ctrl+<letter> or ctrl+space, not {s:?}", "prefix debe ser ctrl+<letra> o ctrl+space, no {s:?}")),
    };
    Ok(Prefix { code, mods: KeyModifiers::CONTROL })
}

fn template(t: RawTemplate) -> Template {
    let kind = if t.agent {
        TabKind::Agent(match t.command.as_str() {
            "claude" => AgentKind::Claude,
            "codex" => AgentKind::Codex,
            "gemini" => AgentKind::Gemini,
            _ => AgentKind::Other(t.name.clone()),
        })
    } else {
        TabKind::Command
    };
    Template { label: t.name, kind, launch: Launch::Program { command: t.command, args: t.args } }
}

pub fn parse(text: &str) -> Result<Config> {
    let raw: RawConfig = toml::from_str(text)?;
    let prefix = match raw.prefix {
        Some(p) => parse_prefix(&p)?,
        None => Prefix::default(),
    };
    let ascii_icons = match raw.icons.as_deref() {
        None | Some("nerd") => false,
        Some("ascii") => true,
        Some(other) => bail!(trf!("icons must be \"nerd\" or \"ascii\", not {other:?}", "icons debe ser \"nerd\" o \"ascii\", no {other:?}")),
    };
    let esc = match raw.esc.as_deref() {
        None | Some("auto") => EscMode::Auto,
        Some("exit" | "salir") => EscMode::Exit,
        Some("program" | "programa") => EscMode::Program,
        Some(other) => bail!(trf!(
            "esc must be \"auto\", \"exit\" or \"program\", not {other:?}",
            "esc debe ser \"auto\", \"salir\" o \"programa\", no {other:?}"
        )),
    };
    let language = match raw.language.as_deref() {
        None => Lang::system(),
        Some(l) if l.trim().eq_ignore_ascii_case("auto") => Lang::system(),
        Some(l) => match Lang::parse(l) {
            Some(l) => l,
            None => bail!(trf!(
                "language must be \"en\", \"es\" or \"auto\", not {l:?}",
                "language debe ser \"en\", \"es\" o \"auto\", no {l:?}"
            )),
        },
    };
    Ok(Config {
        prefix,
        ascii_icons,
        esc,
        mouse: raw.mouse.unwrap_or(true),
        editor: raw
            .editor
            .filter(|e| !e.trim().is_empty())
            .or_else(|| std::env::var("VISUAL").ok().filter(|e| !e.trim().is_empty()))
            .or_else(|| std::env::var("EDITOR").ok().filter(|e| !e.trim().is_empty()))
            .unwrap_or_else(|| "vim".into()),
        detect_agents: raw.detect_agents.unwrap_or(true),
        templates: raw.templates.into_iter().map(template).collect(),
        commands: raw.commands,
        commit_models: raw.commit_models,
        notify: raw.notify.unwrap_or(true),
        usage: raw.usage.unwrap_or(true),
        language,
    })
}

/// `$DECK_CONFIG_DIR`, `$XDG_CONFIG_HOME/deck` or `~/.config/deck`.
pub fn config_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("DECK_CONFIG_DIR") {
        return PathBuf::from(d);
    }
    if let Some(d) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(d).join("deck");
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    home.join(".config").join("deck")
}

/// Load `config.toml` from `dir`, writing the commented default if missing.
/// A broken file gives the defaults plus a message for the user.
pub fn load(dir: &Path) -> (Config, Option<String>) {
    let path = dir.join("config.toml");
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let _ = std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&path, DEFAULT_CONFIG));
            return (Config::default(), None);
        }
        Err(e) => return (Config::default(), Some(trf!("could not read {}: {e}", "no pude leer {}: {e}", path.display()))),
    };
    match parse(&text) {
        Ok(c) => (c, None),
        Err(e) => (Config::default(), Some(trf!("invalid config.toml, using defaults: {e}", "config.toml inválido, uso valores por defecto: {e}"))),
    }
}

/// Just `language` from `config.toml` in `dir`, read before anything else
/// so even early messages use it. The system's language if missing,
/// `"auto"` or unreadable.
pub fn language(dir: &Path) -> Lang {
    match language_setting(dir).as_str() {
        "auto" => Lang::system(),
        l => Lang::parse(l).unwrap_or_else(Lang::system),
    }
}

/// `language` as written in `config.toml`: "en", "es" or "auto" (also
/// when missing).
pub fn language_setting(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("config.toml"))
        .ok()
        .and_then(|t| toml::from_str::<toml::Table>(&t).ok())
        .and_then(|t| t.get("language")?.as_str().map(str::to_string))
        .and_then(|l| if l.trim().eq_ignore_ascii_case("auto") { Some("auto".into()) } else { Lang::parse(&l).map(|l| crate::i18n::pick(l, "en", "es").into()) })
        .unwrap_or_else(|| "auto".into())
}

/// Write `language = "<value>"` ("en", "es" or "auto") into `config.toml`
/// in `dir`, keeping the rest of the file as it is.
pub fn set_language(dir: &Path, value: &str) -> Result<()> {
    if value != "auto" && Lang::parse(value).is_none() {
        bail!(trf!("unknown language {value:?}", "idioma desconocido {value:?}"));
    }
    let path = dir.join("config.toml");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|_| DEFAULT_CONFIG.to_string());
    let line = format!("language = \"{value}\"");
    let mut out = Vec::new();
    let mut done = false;
    let mut top = true;
    for l in text.lines() {
        let t = l.trim_start();
        if t.starts_with('[') {
            if top && !done {
                out.push(line.clone());
                out.push(String::new());
                done = true;
            }
            top = false;
        }
        if top && !done && t.starts_with("language") && t["language".len()..].trim_start().starts_with('=') {
            out.push(line.clone());
            done = true;
            continue;
        }
        out.push(l.to_string());
    }
    if !done {
        out.push(line);
    }
    let mut text = out.join("\n");
    text.push('\n');
    parse(&text).context(tr("the resulting config is not valid", "el config resultante no es válido"))?;
    std::fs::create_dir_all(dir)?;
    std::fs::write(&path, text)?;
    Ok(())
}

/// Templates for "new tab": shell, detected agents, then config templates
/// (a config template replaces a detected one with the same name).
pub fn templates(cfg: &Config, detected: Vec<Template>) -> Vec<Template> {
    let mut out: Vec<Template> = if cfg.detect_agents {
        detected
    } else {
        detected.into_iter().filter(|t| t.kind == TabKind::Shell).collect()
    };
    for t in &cfg.templates {
        match out.iter_mut().find(|o| o.label == t.label) {
            Some(o) => *o = t.clone(),
            None => out.push(t.clone()),
        }
    }
    out
}

pub fn detected_templates() -> Vec<Template> {
    agents::templates()
}

/// Commands visible for a workspace: the ones of config.toml, then the
/// repo's `.deck.toml`. Problems reading `.deck.toml` come back as a message.
pub fn commands_for(cfg: &Config, project: &str, repo: &Path) -> (Vec<SavedCommand>, Option<String>) {
    let conv = |c: &CommandCfg, origin| SavedCommand {
        name: c.name.clone(),
        run: c.run.clone(),
        key: c.key,
        env: c.env.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        origin,
    };
    let mut out: Vec<SavedCommand> = cfg
        .commands
        .iter()
        .filter_map(|c| match c.scope() {
            Scope::All => Some(conv(c, Origin::Global)),
            Scope::Project(p) => (p == project).then(|| conv(c, Origin::Project)),
            Scope::Folder(f) => (crate::state::expand_home(&f) == crate::state::expand_home(repo)).then(|| conv(c, Origin::Folder)),
        })
        .collect();
    let mut warning = None;
    let file = repo.join(".deck.toml");
    match std::fs::read_to_string(&file) {
        Ok(text) => match toml::from_str::<RepoFile>(&text) {
            Ok(r) => out.extend(r.commands.iter().map(|c| conv(c, Origin::Repo))),
            Err(e) => warning = Some(trf!("invalid {}: {e}", "{} inválido: {e}", file.display())),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => warning = Some(trf!("could not read {}: {e}", "no pude leer {}: {e}", file.display())),
    }
    (out, warning)
}

/// Append a `[[command]]` to `config.toml`, keeping the user's text intact.
pub fn append_command(dir: &Path, name: &str, run: &str, scope: &Scope) -> Result<PathBuf> {
    let path = dir.join("config.toml");
    let mut text = std::fs::read_to_string(&path).unwrap_or_else(|_| DEFAULT_CONFIG.to_string());
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&format!("\n[[command]]\nname = {}\nrun = {}\n{}", quoted(name), quoted(run), scope.line()));
    parse(&text).context(tr("the resulting config is not valid", "el config resultante no es válido"))?;
    std::fs::create_dir_all(dir)?;
    std::fs::write(&path, text)?;
    Ok(path)
}

/// Remove commands of `config.toml` or change where they apply, leaving the
/// rest of the user's text as it is. Nothing is written unless the result
/// reads exactly as wanted.
pub fn change_commands(dir: &Path, change: impl Fn(&CommandCfg) -> Change) -> Result<()> {
    let path = dir.join("config.toml");
    let text = std::fs::read_to_string(&path)?;
    let old = parse(&text)?;
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let starts: Vec<usize> = (0..lines.len()).filter(|i| lines[*i].trim_start().starts_with("[[command]]")).collect();
    let by_hand = || tr("config.toml can't be changed from here: edit it by hand", "config.toml no se puede cambiar desde aquí: edítalo a mano");
    if starts.len() != old.commands.len() {
        bail!(by_hand());
    }
    let (mut out, mut want, mut from) = (String::new(), vec![], 0);
    for (c, &start) in old.commands.iter().zip(&starts) {
        let next = |l: &str| l.trim_start().starts_with('[') && !l.trim_start().starts_with("[command.");
        let mut end = (start + 1..lines.len()).find(|i| next(lines[*i])).unwrap_or(lines.len());
        // The comments before the next entry are about that one.
        while end > start + 1 && (lines[end - 1].trim().is_empty() || lines[end - 1].trim_start().starts_with('#')) {
            end -= 1;
        }
        match change(c) {
            Change::Keep => {
                want.push(c.clone());
                continue;
            }
            Change::Remove => out.extend(lines[from..start].iter().copied()),
            Change::Move(scope) => {
                out.extend(lines[from..=start].iter().copied());
                out.push_str(&scope.line());
                let mut own = true;
                for l in &lines[start + 1..end] {
                    own &= !l.trim_start().starts_with('[');
                    let key = l.split('=').next().unwrap_or_default().trim();
                    if !(own && (key == "project" || key == "folder")) {
                        out.push_str(l);
                    }
                }
                let (project, folder) = match scope {
                    Scope::All => (None, None),
                    Scope::Project(p) => (Some(p), None),
                    Scope::Folder(f) => (None, Some(f)),
                };
                want.push(CommandCfg { project, folder, ..c.clone() });
            }
        }
        from = end;
    }
    out.extend(lines[from..].iter().copied());
    if parse(&out).ok() != Some(Config { commands: want, ..old }) {
        bail!(by_hand());
    }
    let tmp = dir.join("config.toml.tmp");
    std::fs::write(&tmp, out)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn default_config_is_valid_and_has_ctrl_a() {
        let c = Config::default();
        assert_eq!(c.prefix, Prefix::default());
        assert!(!c.ascii_icons);
        assert!(c.detect_agents);
        assert_eq!(c.esc, EscMode::Auto);
        assert!(c.mouse);
        assert!(!parse("mouse = false").unwrap().mouse);
        assert_eq!(parse("editor = \"code -w\"").unwrap().editor, "code -w");
        assert_eq!(parse("esc = \"programa\"").unwrap().esc, EscMode::Program);
        assert_eq!(parse("esc = \"exit\"").unwrap().esc, EscMode::Exit);
        assert_eq!(parse("esc = \"salir\"").unwrap().esc, EscMode::Exit);
        assert!(parse("esc = \"nunca\"").is_err());
        assert_eq!(c.language, Lang::system(), "the default is the system's");
        assert_eq!(parse("prefix = \"ctrl+a\"").unwrap().language, Lang::system(), "missing language is the system's");
        assert_eq!(parse("language = \"es\"").unwrap().language, Lang::Es);
        assert!(parse("language = \"fr\"").is_err());
        assert!(c.templates.is_empty() && c.commands.is_empty());
    }

    #[test]
    fn parses_prefix_variants() {
        assert_eq!(parse_prefix("Ctrl+B").unwrap().code, KeyCode::Char('b'));
        assert_eq!(parse_prefix("ctrl+space").unwrap().code, KeyCode::Char(' '));
        assert!(parse_prefix("alt+a").is_err());
        assert!(parse_prefix("ctrl+ab").is_err());
        assert!(parse_prefix("ctrl+1").is_err());
    }

    #[test]
    fn parses_templates_and_commands() {
        let c = parse(
            r#"
            prefix = "ctrl+b"
            icons = "ascii"
            [[template]]
            name = "claude-opus"
            command = "claude"
            args = ["--model", "opus"]
            agent = true
            [[template]]
            name = "dev"
            command = "pnpm"
            args = ["dev"]
            [[command]]
            name = "db"
            run = "docker compose up db"
            project = "tienda"
            key = "3"
            env = { A = "1" }
            "#,
        )
        .unwrap();
        assert!(c.ascii_icons);
        assert_eq!(c.templates[0].kind, TabKind::Agent(AgentKind::Claude));
        assert_eq!(
            c.templates[0].launch,
            Launch::Program { command: "claude".into(), args: vec!["--model".into(), "opus".into()] }
        );
        assert_eq!(c.templates[1].kind, TabKind::Command);
        assert_eq!(c.commands[0].key, Some('3'));
        assert_eq!(c.commands[0].env.get("A").map(String::as_str), Some("1"));
    }

    #[test]
    fn rejects_bad_values_and_typos() {
        assert!(parse("icons = \"emoji\"").is_err());
        assert!(parse("prefx = \"ctrl+a\"").is_err());
        assert!(parse("[[command]]\nname = \"x\"").is_err(), "run is required");
    }

    #[test]
    fn load_writes_default_when_missing_and_reports_broken_file() {
        let d = TempDir::new();
        let (c, warn) = load(&d.0);
        assert_eq!(c, Config::default());
        assert!(warn.is_none());
        assert_eq!(std::fs::read_to_string(d.0.join("config.toml")).unwrap(), DEFAULT_CONFIG);

        std::fs::write(d.0.join("config.toml"), "prefix = 3").unwrap();
        let (c, warn) = load(&d.0);
        assert_eq!(c, Config::default());
        assert!(warn.unwrap().contains("invalid"));
        assert_eq!(std::fs::read_to_string(d.0.join("config.toml")).unwrap(), "prefix = 3", "never overwritten");
    }

    #[test]
    fn templates_merge_detected_and_config() {
        let detected = agents::templates_from("/bin", |p| p.ends_with("claude") || p.ends_with("codex"));
        let mut cfg = parse("[[template]]\nname = \"codex\"\ncommand = \"codex\"\nargs = [\"--full-auto\"]\nagent = true\n[[template]]\nname = \"dev\"\ncommand = \"pnpm\"").unwrap();
        let t = templates(&cfg, detected.clone());
        let labels: Vec<_> = t.iter().map(|t| t.label.as_str()).collect();
        assert_eq!(labels, ["shell", "claude", "codex", "dev"]);
        assert_eq!(t[2].launch, Launch::Program { command: "codex".into(), args: vec!["--full-auto".into()] });
        cfg.detect_agents = false;
        let labels: Vec<_> = templates(&cfg, detected).iter().map(|t| t.label.clone()).collect();
        assert_eq!(labels, ["shell", "codex", "dev"]);
    }

    #[test]
    fn commands_filter_by_project_and_read_repo_file() {
        let cfg = parse(
            "[[command]]\nname = \"g\"\nrun = \"lazygit\"\n[[command]]\nname = \"db\"\nrun = \"db\"\nproject = \"tienda\"\n[[command]]\nname = \"other\"\nrun = \"x\"\nproject = \"blog\"",
        )
        .unwrap();
        let repo = TempDir::new();
        std::fs::write(repo.0.join(".deck.toml"), "[[command]]\nname = \"migrar\"\nrun = \"sqlx migrate run\"\nenv = { DATABASE_URL = \"postgres://x\" }").unwrap();
        let (cmds, warn) = commands_for(&cfg, "tienda", &repo.0);
        assert!(warn.is_none());
        let names: Vec<_> = cmds.iter().map(|c| (c.name.as_str(), c.origin)).collect();
        assert_eq!(names, [("g", Origin::Global), ("db", Origin::Project), ("migrar", Origin::Repo)]);
        assert_eq!(
            cmds[2].launch(),
            Launch::ShellCommand { line: "sqlx migrate run".into(), env: vec![("DATABASE_URL".into(), "postgres://x".into())] }
        );

        std::fs::write(repo.0.join(".deck.toml"), "nope").unwrap();
        let (cmds, warn) = commands_for(&cfg, "blog", &repo.0);
        assert_eq!(cmds.len(), 2);
        assert!(warn.is_some());
    }

    #[test]
    fn commands_by_folder_and_changes() {
        let d = TempDir::new();
        let file = d.0.join("config.toml");
        let text = "mouse = false # mine\n\n# first\n[[command]]\nname = \"a\"\nrun = \"x\"\nproject = \"shop\"\n[command.env]\nproject = \"kept\"\n\n# second\n[[command]]\nname = \"b\"\nrun = \"y\"\n\n[[template]]\nname = \"t\"\ncommand = \"t\"\n";
        std::fs::write(&file, text).unwrap();
        append_command(&d.0, "c", "z", &Scope::Folder("/r/web".into())).unwrap();
        let names = |project: &str, repo: &str| {
            let cfg = load(&d.0).0;
            commands_for(&cfg, project, Path::new(repo)).0.into_iter().map(|c| (c.name, c.origin)).collect::<Vec<_>>()
        };
        assert_eq!(names("shop", "/r/web"), [("a".into(), Origin::Project), ("b".into(), Origin::Global), ("c".into(), Origin::Folder)]);
        assert_eq!(names("blog", "/r/api"), [("b".to_string(), Origin::Global)]);
        // To a folder: its environment and every comment stay.
        change_commands(&d.0, |c| if c.name == "a" { Change::Move(Scope::Folder("/r/api".into())) } else { Change::Keep }).unwrap();
        let now = std::fs::read_to_string(&file).unwrap();
        assert!(now.contains("# first\n[[command]]\nfolder = \"/r/api\"\nname = \"a\"\nrun = \"x\"\n[command.env]\nproject = \"kept\"\n\n# second\n"), "{now}");
        change_commands(&d.0, |c| if c.name == "a" { Change::Remove } else { Change::Move(Scope::Project("p".into())) }).unwrap();
        assert_eq!(names("p", "/r/web"), [("b".to_string(), Origin::Project), ("c".into(), Origin::Project)]);
        let now = std::fs::read_to_string(&file).unwrap();
        assert!(now.starts_with("mouse = false # mine\n") && now.contains("# second\n") && now.contains("[[template]]"), "{now}");
        // What looks like an entry inside a text is not one.
        let odd = "[[command]]\nname = \"a\"\nrun = \"\"\"\n[[command]]\n\"\"\"\n";
        std::fs::write(&file, odd).unwrap();
        assert!(change_commands(&d.0, |_| Change::Remove).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), odd);
    }

    #[test]
    fn append_command_keeps_text_and_escapes() {
        let d = TempDir::new();
        std::fs::write(d.0.join("config.toml"), "# mío\nprefix = \"ctrl+b\"").unwrap();
        append_command(&d.0, "dev \"web\"", "pnpm dev --port 3000", &Scope::All).unwrap();
        let text = std::fs::read_to_string(d.0.join("config.toml")).unwrap();
        assert!(text.starts_with("# mío\nprefix = \"ctrl+b\"\n"));
        let c = parse(&text).unwrap();
        assert_eq!(c.commands[0].name, "dev \"web\"");
        assert_eq!(c.commands[0].run, "pnpm dev --port 3000");
    }

    #[test]
    fn commit_models_configured_or_detected() {
        let c = Config::default();
        let names = |v: Vec<CommitModel>| v.into_iter().map(|m| m.name).collect::<Vec<_>>();
        assert_eq!(names(commit_models(&c, |b| b == "claude")), ["claude haiku", "claude sonnet", "claude opus"]);
        assert!(commit_models(&c, |_| false).is_empty());
        let c = parse("[[commit_model]]\nname = \"local\"\nrun = \"ollama run x\"\n").unwrap();
        assert_eq!(commit_models(&c, |_| true), [CommitModel { name: "local".into(), run: "ollama run x".into() }]);
    }

    #[test]
    fn set_language_keeps_the_rest() {
        let d = TempDir::new();
        std::fs::write(d.0.join("config.toml"), "# mine\nmouse = false\nlanguage = \"en\"   # x\n\n[[command]]\nname = \"a\"\nrun = \"ls\"\n").unwrap();
        set_language(&d.0, "es").unwrap();
        let t = std::fs::read_to_string(d.0.join("config.toml")).unwrap();
        assert_eq!(t, "# mine\nmouse = false\nlanguage = \"es\"\n\n[[command]]\nname = \"a\"\nrun = \"ls\"\n");
        assert_eq!(language_setting(&d.0), "es");
        // No language line: it goes before the first table.
        std::fs::write(d.0.join("config.toml"), "mouse = false\n[[command]]\nname = \"a\"\nrun = \"ls\"\n").unwrap();
        set_language(&d.0, "auto").unwrap();
        let t = std::fs::read_to_string(d.0.join("config.toml")).unwrap();
        assert_eq!(t, "mouse = false\nlanguage = \"auto\"\n\n[[command]]\nname = \"a\"\nrun = \"ls\"\n");
        assert!(parse(&t).is_ok());
        assert!(set_language(&d.0, "fr").is_err());
    }

}
