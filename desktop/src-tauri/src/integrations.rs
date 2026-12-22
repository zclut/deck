//! Agent CLIs added by hand (`agents.json`): name, command, default
//! arguments, icon, how the first prompt reaches the agent and extra
//! environment. They join the "new tab" menu next to the detected agents,
//! and bots and scheduled tasks start them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use deck::git::shell_quote;
use deck::i18n::tr;
use deck::model::{Activity, AgentKind, Launch, Tab, TabKind, TabStatus};
use deck::protocol::Request;
use deck::trf;
use deck::{hooks, state};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::{Backend, Res, err};

pub const FILE: &str = "agents.json";

/// How the first prompt reaches the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PromptMode {
    /// Last positional argument: `claude "prompt"`.
    #[default]
    Arg,
    /// After a flag: `gemini -i "prompt"`.
    Flag,
    /// Typed into the tab once it started, then Enter.
    Type,
    /// The agent takes no prompt.
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Integration {
    pub id: String,
    pub name: String,
    /// Binary on PATH or a path to it. Empty: not set up yet.
    pub command: String,
    /// Default arguments, as a shell would split them.
    pub args: String,
    pub icon: String,
    pub color: String,
    pub prompt: PromptMode,
    /// For `PromptMode::Flag`.
    pub prompt_flag: String,
    /// For `PromptMode::Type`: wait this long after start before typing.
    pub type_delay_ms: u64,
    pub env: BTreeMap<String, String>,
    /// Shown to the user (presets with no known command).
    pub note: String,
}

impl Default for Integration {
    fn default() -> Self {
        Integration {
            id: String::new(),
            name: String::new(),
            command: String::new(),
            args: String::new(),
            icon: "•".into(),
            color: String::new(),
            prompt: PromptMode::Arg,
            prompt_flag: String::new(),
            type_delay_ms: 2500,
            env: BTreeMap::new(),
            note: String::new(),
        }
    }
}

fn preset(id: &str, name: &str, command: &str, icon: &str, color: &str, prompt: PromptMode, flag: &str) -> Integration {
    Integration {
        id: id.into(),
        name: name.into(),
        command: command.into(),
        icon: icon.into(),
        color: color.into(),
        prompt,
        prompt_flag: flag.into(),
        ..Integration::default()
    }
}

/// Presets shipped with the app.
pub fn presets() -> Vec<Integration> {
    vec![
        preset("claude", "Claude Code", "claude", "✻", "#d97757", PromptMode::Arg, ""),
        preset("codex", "Codex", "codex", "✻", "#a1a1a6", PromptMode::Arg, ""),
        preset("copilot", "GitHub Copilot CLI", "copilot", "◎", "#8b949e", PromptMode::Flag, "-i"),
        preset("gemini", "Gemini", "gemini", "✦", "#4f8ff7", PromptMode::Flag, "-i"),
        Integration {
            note: tr("No known CLI: type here the command that opens Antigravity on your computer.", "Sin CLI conocida: escribe aquí el comando que abre Antigravity en tu equipo.").into(),
            ..preset("antigravity", "Google Antigravity", "", "◭", "#34a853", PromptMode::Type, "")
        },
    ]
}

/// `agents.json` in `dir`; the presets if it does not exist yet.
pub fn load(dir: &Path) -> Result<Vec<Integration>, String> {
    match std::fs::read_to_string(dir.join(FILE)) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| trf!("invalid {FILE}: {e}", "{FILE} inválido: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(presets()),
        Err(e) => Err(trf!("couldn't read {FILE}: {e}", "no pude leer {FILE}: {e}")),
    }
}

/// Write a JSON file atomically (temp file + rename).
pub fn write_json<T: Serialize>(dir: &Path, name: &str, value: &T) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(err)?;
    let text = serde_json::to_string_pretty(value).map_err(err)?;
    let tmp = dir.join(format!(".{name}.tmp"));
    std::fs::write(&tmp, text).map_err(err)?;
    std::fs::rename(&tmp, dir.join(name)).map_err(err)
}

pub fn save(dir: &Path, list: &[Integration]) -> Result<(), String> {
    write_json(dir, FILE, &list)
}

/// Lowercase letters, digits and dashes from a name.
pub fn slug(name: &str) -> String {
    let mut s = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c);
        } else if !s.ends_with('-') && !s.is_empty() {
            s.push('-');
        }
    }
    s.trim_end_matches('-').to_string()
}

/// Split arguments like a POSIX shell would (quotes and backslashes; no
/// expansion).
pub fn split_args(s: &str) -> Result<Vec<String>, String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut has = false;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                has = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(c) => cur.push(c),
                        None => return Err(tr("unclosed single quote", "comilla simple sin cerrar").into()),
                    }
                }
            }
            '"' => {
                has = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(c @ ('"' | '\\' | '$' | '`')) => cur.push(c),
                            Some(c) => {
                                cur.push('\\');
                                cur.push(c);
                            }
                            None => return Err(tr("unclosed double quote", "comilla doble sin cerrar").into()),
                        },
                        Some(c) => cur.push(c),
                        None => return Err(tr("unclosed double quote", "comilla doble sin cerrar").into()),
                    }
                }
            }
            '\\' => {
                has = true;
                if let Some(c) = chars.next() {
                    cur.push(c);
                }
            }
            c if c.is_whitespace() => {
                if has {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            c => {
                has = true;
                cur.push(c);
            }
        }
    }
    if has {
        out.push(cur);
    }
    Ok(out)
}

/// Where `command` resolves: a path (with `~`) or a binary on `path_var`.
pub fn resolve(command: &str, path_var: &str) -> Option<PathBuf> {
    let command = command.trim();
    if command.is_empty() {
        return None;
    }
    if command.contains('/') {
        let p = state::expand_home(Path::new(command));
        return is_executable(&p).then_some(p);
    }
    std::env::split_paths(path_var)
        .filter(|d| !d.as_os_str().is_empty())
        .map(|d| d.join(command))
        .find(|p| is_executable(p))
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Tab kind: the agents deck knows by their binary (so their hooks work),
/// any other as `agent:<id>`.
pub fn kind(i: &Integration) -> TabKind {
    let bin = Path::new(i.command.trim()).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    TabKind::Agent(match bin.as_str() {
        "claude" => AgentKind::Claude,
        "codex" => AgentKind::Codex,
        "gemini" => AgentKind::Gemini,
        _ => AgentKind::Other(i.id.clone()),
    })
}

/// What to start for an integration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    pub kind: TabKind,
    /// The first start (with the prompt, when passed as an argument).
    pub launch: Launch,
    /// What the tab keeps for later restarts (no prompt).
    pub keep: Launch,
    /// Text to type once started.
    pub typed: Option<String>,
    pub type_delay_ms: u64,
}

/// The process for `i` with `extra` arguments and an optional prompt.
/// `hook_args` gives the hooks' extra arguments (before, after) for a
/// program launch; they are spelled out when the launch must go through
/// the shell (to set environment variables).
pub fn start(
    i: &Integration,
    extra: &str,
    prompt: Option<&str>,
    hook_args: impl Fn(&TabKind, &Launch) -> (Vec<String>, Vec<String>),
) -> Result<Start, String> {
    let command = i.command.trim();
    if command.is_empty() {
        return Err(trf!("“{}” has no command: set it in Agents", "«{}» no tiene comando: configúralo en Agentes", i.name));
    }
    let mut args = split_args(&i.args)?;
    args.extend(split_args(extra)?);
    let prompt = prompt.map(str::trim).filter(|p| !p.is_empty());
    let mut with_prompt = args.clone();
    let mut typed = None;
    if let Some(p) = prompt {
        match i.prompt {
            PromptMode::Arg => with_prompt.push(p.into()),
            PromptMode::Flag => {
                if !i.prompt_flag.trim().is_empty() {
                    with_prompt.push(i.prompt_flag.trim().into());
                }
                with_prompt.push(p.into());
            }
            PromptMode::Type => typed = Some(p.to_string()),
            PromptMode::None => {}
        }
    }
    let kind = kind(i);
    let program = |args: Vec<String>| Launch::Program { command: command.into(), args };
    let (launch, keep) = if i.env.is_empty() {
        (program(with_prompt), program(args))
    } else {
        let line = |args: Vec<String>| {
            let (before, after) = hook_args(&kind, &program(vec![]));
            let words: Vec<String> = std::iter::once(command.to_string()).chain(before).chain(args).chain(after).collect();
            let mut line = words.iter().map(|w| shell_quote(w)).collect::<Vec<_>>().join(" ");
            line.insert_str(0, "exec ");
            Launch::ShellCommand { line, env: i.env.iter().map(|(k, v)| (k.clone(), v.clone())).collect() }
        };
        (line(with_prompt), line(args))
    };
    Ok(Start { kind, launch, keep, typed, type_delay_ms: i.type_delay_ms })
}

// ── tabs ─────────────────────────────────────────────────────────────────

fn stamp() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_micros() as u64).unwrap_or(0)
}

/// How a new tab gets its name.
pub enum Naming {
    /// `name`, or `name·2`… if taken.
    Fresh,
    /// The tab called `name` if there is one (started again).
    Reuse,
}

/// Put a tab in the workspace at `ws` and, with `run`, start it now
/// (`rows`×`cols`; the window resizes it when shown). Returns the tab id.
pub fn open(b: &Backend, ws_path: &Path, name: &str, naming: Naming, s: &Start, run: Option<(u16, u16)>) -> Res<String> {
    let (mut projects, active) = b.load()?;
    let w = projects
        .iter_mut()
        .flat_map(|p| &mut p.folders)
        .flat_map(|f| &mut f.workspaces)
        .find(|w| w.path == ws_path || state::expand_home(&w.path) == state::expand_home(ws_path))
        .ok_or_else(|| trf!("workspace {} doesn't exist", "no existe el workspace {}", ws_path.display()))?;
    let existing = match naming {
        Naming::Reuse => w.tabs.iter().position(|t| t.name == name),
        Naming::Fresh => None,
    };
    let i = match existing {
        Some(i) => {
            let id = &w.tabs[i].id;
            if b.sessions.lock().unwrap().get(id).is_some_and(Option::is_none) {
                return Err(trf!("“{name}” is still running", "«{name}» sigue en marcha"));
            }
            w.tabs[i].kind = s.kind.clone();
            w.tabs[i].session = None;
            i
        }
        None => {
            let taken = |n: &str| w.tabs.iter().any(|t| t.name == n);
            let name = if taken(name) {
                (2..).map(|i| format!("{name}·{i}")).find(|n| !taken(n)).unwrap_or_default()
            } else {
                name.to_string()
            };
            let id = format!("{}#{}-{:x}", w.path.display(), name, stamp());
            w.tabs.push(Tab {
                id,
                name,
                kind: s.kind.clone(),
                launch: s.keep.clone(),
                status: TabStatus::NotStarted,
                activity: Activity::Idle,
                unseen: false,
                last_output: None,
                session: None,
                resumed: false,
            });
            w.tabs.len() - 1
        }
    };
    w.active_tab = i;
    let id = w.tabs[i].id.clone();
    if let Some((rows, cols)) = run {
        w.tabs[i].launch = s.launch.clone();
        let (spec, _) = hooks::spawn_spec(w, &w.tabs[i], &b.socket, b.claude_settings.as_deref(), &b.deck);
        w.tabs[i].launch = s.keep.clone();
        b.sessions.lock().unwrap().insert(id.clone(), None);
        if let Err(e) = b.send(&Request::Spawn { id: id.clone(), spec, rows, cols }) {
            b.sessions.lock().unwrap().remove(&id);
            return Err(e);
        }
    } else {
        w.tabs[i].launch = s.keep.clone();
    }
    b.save(&projects, active)?;
    Ok(id)
}

/// Type the prompt into a started tab after a while.
pub fn type_later(app: &AppHandle, id: String, text: String, delay_ms: u64) {
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(delay_ms));
        let b = app.state::<Backend>();
        let _ = b.send(&Request::Input { id: id.clone(), data: text.into_bytes() });
        std::thread::sleep(std::time::Duration::from_millis(200));
        let _ = b.send(&Request::Input { id, data: b"\r".to_vec() });
    });
}

/// Hook arguments for a launch (claude's `--settings`, codex's notify).
pub fn hook_args(b: &Backend) -> impl Fn(&TabKind, &Launch) -> (Vec<String>, Vec<String>) + '_ {
    move |kind, launch| {
        let tab = Tab {
            id: String::new(),
            name: String::new(),
            kind: kind.clone(),
            launch: launch.clone(),
            status: TabStatus::NotStarted,
            activity: Activity::Idle,
            unseen: false,
            last_output: None,
            session: None,
            resumed: false,
        };
        let (before, after, _) = hooks::agent_args(&tab, b.claude_settings.as_deref(), &b.deck);
        (before, after)
    }
}

/// Find an integration by id.
pub fn find(b: &Backend, id: &str) -> Res<Integration> {
    load(&b.config_dir)?.into_iter().find(|i| i.id == id).ok_or_else(|| trf!("agent “{id}” doesn't exist", "no existe el agente «{id}»"))
}

// ── commands ─────────────────────────────────────────────────────────────

fn with_status(i: &Integration, path_var: &str) -> Value {
    let found = resolve(&i.command, path_var);
    let mut v = serde_json::to_value(i).unwrap_or_default();
    v["found"] = json!(found.is_some());
    v["resolved"] = json!(found.map(|p| p.to_string_lossy().into_owned()));
    v["kind"] = json!(match kind(i) {
        TabKind::Agent(AgentKind::Claude) => "claude".to_string(),
        TabKind::Agent(AgentKind::Codex) => "codex".to_string(),
        TabKind::Agent(AgentKind::Gemini) => "gemini".to_string(),
        TabKind::Agent(AgentKind::Other(s)) => s,
        _ => String::new(),
    });
    v
}

/// The integrations, each with whether its command is found.
#[tauri::command]
pub fn integrations_list(b: State<Backend>) -> Res<Value> {
    let path = std::env::var("PATH").unwrap_or_default();
    let list = load(&b.config_dir)?;
    Ok(json!(list.iter().map(|i| with_status(i, &path)).collect::<Vec<_>>()))
}

/// The shipped presets, each with whether its command is found.
#[tauri::command]
pub fn integrations_presets() -> Value {
    let path = std::env::var("PATH").unwrap_or_default();
    json!(presets().iter().map(|i| with_status(i, &path)).collect::<Vec<_>>())
}

/// Replace the list (checked: names and ids unique, arguments parse).
#[tauri::command]
pub fn integrations_save(app: AppHandle, b: State<Backend>, list: Vec<Integration>) -> Res<()> {
    let mut seen = std::collections::HashSet::new();
    let mut list = list;
    for i in &mut list {
        i.name = i.name.trim().to_string();
        if i.name.is_empty() {
            return Err(tr("every agent needs a name", "cada agente necesita un nombre").into());
        }
        if i.id.trim().is_empty() {
            i.id = slug(&i.name);
        }
        if i.id.is_empty() {
            i.id = format!("agente-{}", stamp());
        }
        if !seen.insert(i.id.clone()) {
            return Err(trf!("two agents with the id “{}”", "dos agentes con el id «{}»", i.id));
        }
        split_args(&i.args).map_err(|e| format!("{}: {e}", i.name))?;
        if i.prompt == PromptMode::Flag && i.prompt_flag.trim().is_empty() {
            return Err(trf!("{}: missing the prompt flag (e.g. -p)", "{}: falta el flag del prompt (p. ej. -p)", i.name));
        }
        if let Some(k) = i.env.keys().find(|k| k.is_empty() || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')) {
            return Err(trf!("{}: invalid environment variable “{k}”", "{}: variable de entorno inválida «{k}»", i.name));
        }
    }
    save(&b.config_dir, &list)?;
    let _ = app.emit("integrations", ());
    Ok(())
}

/// New tab in the workspace at `path` running integration `id` (not
/// started: the window starts it when it shows it).
#[tauri::command]
pub fn integration_tab(b: State<Backend>, path: PathBuf, id: String) -> Res<String> {
    let i = find(&b, &id)?;
    let s = start(&i, "", None, hook_args(&b))?;
    open(&b, &path, &i.name, Naming::Fresh, &s, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_like_a_shell() {
        assert_eq!(split_args("").unwrap(), Vec::<String>::new());
        assert_eq!(split_args("  --model  o3 ").unwrap(), ["--model", "o3"]);
        assert_eq!(split_args(r#"-m "a b" 'c "d"' e\ f """#).unwrap(), ["-m", "a b", "c \"d\"", "e f", ""]);
        assert_eq!(split_args(r#""x\"y\n""#).unwrap(), ["x\"y\\n"]);
        assert!(split_args("'abierta").is_err());
        assert!(split_args("\"abierta").is_err());
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("GitHub Copilot CLI"), "github-copilot-cli");
        assert_eq!(slug("  ¡Mi bot! 2 "), "mi-bot-2");
    }

    fn no_hooks(_: &TabKind, _: &Launch) -> (Vec<String>, Vec<String>) {
        (vec![], vec![])
    }

    #[test]
    fn prompt_modes() {
        let mut i = preset("x", "X", "claude", "", "", PromptMode::Arg, "");
        i.args = "--model sonnet".into();
        let s = start(&i, "--verbose", Some(" hola "), no_hooks).unwrap();
        assert_eq!(s.kind, TabKind::Agent(AgentKind::Claude));
        assert_eq!(s.launch, Launch::Program { command: "claude".into(), args: vec!["--model".into(), "sonnet".into(), "--verbose".into(), "hola".into()] });
        assert_eq!(s.keep, Launch::Program { command: "claude".into(), args: vec!["--model".into(), "sonnet".into(), "--verbose".into()] });
        assert_eq!(s.typed, None);

        i.prompt = PromptMode::Flag;
        i.prompt_flag = "-p".into();
        i.args.clear();
        let s = start(&i, "", Some("hola"), no_hooks).unwrap();
        assert_eq!(s.launch, Launch::Program { command: "claude".into(), args: vec!["-p".into(), "hola".into()] });

        i.prompt = PromptMode::Type;
        let s = start(&i, "", Some("hola"), no_hooks).unwrap();
        assert_eq!((s.launch.clone(), s.typed.as_deref()), (s.keep.clone(), Some("hola")));

        // No prompt: nothing added.
        i.prompt = PromptMode::Arg;
        assert_eq!(start(&i, "", Some("  "), no_hooks).unwrap().launch, Launch::Program { command: "claude".into(), args: vec![] });

        i.command = " ".into();
        assert!(start(&i, "", None, no_hooks).is_err());
    }

    #[test]
    fn env_goes_through_the_shell_with_hook_args() {
        let mut i = preset("mio", "Mío", "/opt/bin/codex", "", "", PromptMode::Arg, "");
        i.env.insert("OPENAI_BASE_URL".into(), "http://x".into());
        let hooks = |_: &TabKind, _: &Launch| (vec!["-c".to_string(), "notify=[\"d\"]".to_string()], vec![]);
        let s = start(&i, "", Some("it's"), hooks).unwrap();
        assert_eq!(s.kind, TabKind::Agent(AgentKind::Codex));
        match s.launch {
            Launch::ShellCommand { line, env } => {
                assert_eq!(line, r#"exec '/opt/bin/codex' '-c' 'notify=["d"]' 'it'\''s'"#);
                assert_eq!(env, vec![("OPENAI_BASE_URL".to_string(), "http://x".to_string())]);
            }
            other => panic!("{other:?}"),
        }
        let other = preset("aa", "AA", "aa-cli", "", "", PromptMode::Arg, "");
        assert_eq!(kind(&other), TabKind::Agent(AgentKind::Other("aa".into())));
    }

    #[test]
    fn file_round_trip_and_presets() {
        let dir = std::env::temp_dir().join(format!("deck-integ-{}", stamp()));
        assert_eq!(load(&dir).unwrap(), presets());
        let mut list = presets();
        list[0].env.insert("A".into(), "1".into());
        list.push(Integration { id: "x".into(), name: "X".into(), command: "x".into(), prompt: PromptMode::None, ..Integration::default() });
        save(&dir, &list).unwrap();
        assert_eq!(load(&dir).unwrap(), list);
        // Missing fields take their defaults.
        std::fs::write(dir.join(FILE), r#"[{"id":"y","name":"Y","command":"y"}]"#).unwrap();
        let l = load(&dir).unwrap();
        assert_eq!((l[0].prompt, l[0].type_delay_ms), (PromptMode::Arg, 2500));
        std::fs::write(dir.join(FILE), "nope").unwrap();
        assert!(load(&dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolves_commands() {
        let dir = std::env::temp_dir().join(format!("deck-path-{}", stamp()));
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("fakeagent");
        std::fs::write(&bin, "#!/bin/sh\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!("/nonexistent:{}", dir.display());
        assert_eq!(resolve("fakeagent", &path), Some(bin.clone()));
        assert_eq!(resolve(&bin.to_string_lossy(), ""), Some(bin.clone()));
        assert_eq!(resolve("nothere", &path), None);
        assert_eq!(resolve("", &path), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
