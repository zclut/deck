//! Deck as a desktop app. The window is one more client of `deck daemon`:
//! the same sessions, projects (`state.toml`) and agent hooks as the TUI.
//! The backend speaks the daemon protocol and git; the web view draws.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod branches;
mod commands;
mod models;
mod projects;
mod fileops;
mod editor;
mod chat;
mod notify;
mod images;
mod ports;
mod syntax;
mod typed;
mod scm_cmds;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::mpsc;
use std::thread;

use deck::client::Client;
use deck::i18n::tr;
use deck::model::{Activity, AgentKind, Project, Tab, TabKind, TabStatus, WorkspaceKind};
use deck::protocol::{AgentState, Event, Request};
use deck::side::{ChangeSection, GitMark};
use deck::{base64, config, files, git, hooks, scm, state, usage};
use serde::Serialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager, State};

mod settings;
mod automation;
mod integrations;

/// What the backend keeps between commands.
struct Backend {
    client: Mutex<Option<Client>>,
    socket: PathBuf,
    deck: PathBuf,
    config_dir: PathBuf,
    claude_settings: Option<PathBuf>,
    /// Sessions the daemon has: id → exit code (None: running).
    sessions: Mutex<HashMap<String, Option<i32>>>,
    agents: Mutex<HashMap<String, AgentState>>,
    talks: Mutex<HashMap<String, chat::Talk>>,
    /// Agents typed in a console, by tab.
    typed: Mutex<HashMap<String, typed::Typed>>,
}

type Res<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

enum Msg {
    Daemon(Event),
    Gone,
}

impl Backend {
    fn send(&self, req: &Request) -> Res<()> {
        let mut c = self.client.lock().unwrap();
        match c.as_mut() {
            Some(c) => c.send(req).map_err(err),
            None => Err(tr("no daemon", "sin daemon").into()),
        }
    }

    fn load(&self) -> Res<(Vec<Project>, usize)> {
        match state::load(&self.config_dir) {
            state::Loaded::Ok(p, a) => Ok((p, a)),
            state::Loaded::Fresh => {
                let cwd = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
                Ok((state::bootstrap(&cwd).map_err(err)?, 0))
            }
            state::Loaded::Broken(msg) => Err(msg),
        }
    }

    fn save(&self, projects: &[Project], active: usize) -> Res<()> {
        state::save(&self.config_dir, projects, active).map_err(err)
    }
}

// ── environment ──────────────────────────────────────────────────────────

/// An app opened from Finder gets a bare PATH and no locale, so `claude`
/// would not be found and shells would mangle UTF-8. Take PATH from the
/// user's login shell, as a terminal would have it.
fn fix_environment() {
    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(login_shell);
    let out = std::process::Command::new(&shell)
        .args(["-ilc", "printf '\\n__DECK_PATH__%s__DECK_END__' \"$PATH\""])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output();
    // SAFETY: called first thing in main, before any other thread exists.
    unsafe {
        std::env::set_var("SHELL", &shell);
        if let Ok(out) = out {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Some(path) = text.split("__DECK_PATH__").nth(1).and_then(|s| s.split("__DECK_END__").next())
                && !path.is_empty()
            {
                std::env::set_var("PATH", path);
            }
        }
        if std::env::var_os("LANG").is_none() {
            std::env::set_var("LANG", "en_US.UTF-8");
        }
    }
}

/// The user's shell from the directory service (`dscl`), when the app
/// was started without `$SHELL`.
fn login_shell() -> String {
    let user = std::env::var("USER").unwrap_or_default();
    std::process::Command::new("dscl")
        .args([".", "-read", &format!("/Users/{user}"), "UserShell"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.split_whitespace().nth(1).map(str::to_string))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/bin/zsh".into())
}

/// The `deck` command line binary: it runs the daemon and the agent hooks.
fn find_deck() -> Res<PathBuf> {
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from));
    lookup_deck(
        std::env::var_os("DECK_BIN"),
        exe_dir.as_deref(),
        std::env::var_os("PATH"),
        std::env::var_os("HOME").map(PathBuf::from),
    )
    .ok_or_else(|| tr("deck not found: reinstall Deck.app, install the deck CLI (curl …/install.sh | sh) or set DECK_BIN", "no se encuentra deck: reinstala Deck.app, instala el CLI deck (curl …/install.sh | sh) o define DECK_BIN").into())
}

/// Name of the bundled `deck` next to the app's executable
/// (Contents/MacOS/deck-desktop). Not `deck`: on a case-insensitive disk
/// that would clash with an executable named after the app (`Deck`).
const SIDECAR: &str = "deck-cli";

/// Where `deck` is, in order: `$DECK_BIN`; the copy bundled with the app
/// (`Contents/MacOS/deck-cli`, next to `target/debug/deck-desktop` in
/// development), so the app works without the CLI installed; then `deck`
/// on `PATH` and the usual install folders.
fn lookup_deck(env_bin: Option<std::ffi::OsString>, exe_dir: Option<&std::path::Path>, path: Option<std::ffi::OsString>, home: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(p) = env_bin.filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    if let Some(p) = exe_dir.map(|d| d.join(SIDECAR)).filter(|p| p.is_file()) {
        return Some(p);
    }
    let mut dirs: Vec<PathBuf> = vec![];
    if let Some(path) = path {
        dirs.extend(std::env::split_paths(&path));
    }
    if let Some(home) = home {
        dirs.push(home.join(".cargo/bin"));
        dirs.push(home.join(".local/bin"));
    }
    dirs.push("/opt/homebrew/bin".into());
    dirs.push("/usr/local/bin".into());
    // Never the app's own folder: there "deck" could be the app itself.
    dirs.into_iter()
        .filter(|d| Some(d.as_path()) != exe_dir)
        .map(|d| d.join("deck"))
        .find(|p| p.is_file())
}

// ── JSON for the web view ────────────────────────────────────────────────

fn kind_str(k: &TabKind) -> String {
    match k {
        TabKind::Agent(AgentKind::Claude) => "claude".into(),
        TabKind::Agent(AgentKind::Codex) => "codex".into(),
        TabKind::Agent(AgentKind::Gemini) => "gemini".into(),
        TabKind::Agent(AgentKind::Other(s)) => s.clone(),
        TabKind::Shell => "shell".into(),
        TabKind::Command => "command".into(),
        TabKind::Editor { .. } => "editor".into(),
        TabKind::Diff { .. } => "diff".into(),
    }
}

fn agent_str(s: AgentState) -> &'static str {
    match s {
        AgentState::Idle => "idle",
        AgentState::Working => "working",
        AgentState::Waiting => "waiting",
        AgentState::Done => "done",
    }
}

fn tab_json(t: &Tab, sessions: &HashMap<String, Option<i32>>, agents: &HashMap<String, AgentState>, typed: &HashMap<String, typed::Typed>) -> Value {
    let own = typed.get(&t.id).map(|x| x.agent.name());
    let (status, code) = match sessions.get(&t.id) {
        Some(None) => ("running", None),
        Some(Some(c)) => ("exited", Some(*c)),
        None => ("stopped", None),
    };
    json!({
        "id": t.id,
        "name": t.name,
        "kind": own.map_or_else(|| kind_str(&t.kind), Into::into),
        "status": status,
        "code": code,
        "agent": agents.get(&t.id).map(|s| agent_str(*s)),
        "chat": own.or_else(|| chat::chat_agent(t)),
        "typed": own.is_some(),
        "file": match &t.kind { TabKind::Editor { file } => Some(file), _ => None },
    })
}

fn mark_str(m: GitMark) -> &'static str {
    match m {
        GitMark::Modified => "M",
        GitMark::Added => "A",
        GitMark::Deleted => "D",
        GitMark::Renamed => "R",
        GitMark::Untracked => "U",
        GitMark::Ignored => "I",
        GitMark::Conflict => "C",
    }
}

fn section_str(s: ChangeSection) -> &'static str {
    match s {
        ChangeSection::Conflicts => "conflicts",
        ChangeSection::Staged => "staged",
        ChangeSection::Unstaged => "unstaged",
        ChangeSection::Untracked => "untracked",
    }
}

// ── commands ─────────────────────────────────────────────────────────────

/// Projects → folders → workspaces → tabs, with each tab's live state.
#[tauri::command]
fn tree(b: State<Backend>) -> Res<Value> {
    let (mut projects, active) = b.load()?;
    for p in &mut projects {
        for f in &mut p.folders {
            if let Ok(list) = git::worktrees(&f.repo_path) {
                state::sync_folder(f, &list);
            }
        }
    }
    let sessions = b.sessions.lock().unwrap().clone();
    let agents = b.agents.lock().unwrap().clone();
    let typed = b.typed.lock().unwrap().clone();
    let (cfg, _) = config::load(&b.config_dir);
    let templates: Vec<Value> = config::templates(&cfg, config::detected_templates())
        .iter()
        .map(|t| json!({ "label": t.label, "kind": kind_str(&t.kind) }))
        .collect();
    let projects: Vec<Value> = projects
        .iter()
        .map(|p| {
            json!({
                "name": p.name,
                "collapsed": p.collapsed,
                "icon": p.icon,
                "color": p.color,
                "group": p.group,
                "folders": p.folders.iter().map(|f| (f, branches::gaps(&f.repo_path, &f.workspaces))).map(|(f, gaps)| json!({
                    "name": f.name,
                    "path": f.repo_path,
                    "workspaces": f.workspaces.iter().map(|w| json!({
                        "name": w.name,
                        "branch": w.branch(),
                        "path": w.path,
                        "worktree": matches!(w.kind, WorkspaceKind::Worktree { .. }),
                        "base": match &w.kind { WorkspaceKind::Worktree { base, .. } if !base.is_empty() => Some(base), _ => None },
                        "gap": gaps.get(&w.path),
                        "missing": !state::expand_home(&w.path).is_dir(),
                        "activeTab": w.active_tab,
                        "tabs": w.tabs.iter().map(|t| tab_json(t, &sessions, &agents, &typed)).collect::<Vec<_>>(),
                    })).collect::<Vec<_>>(),
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(json!({ "projects": projects, "active": active, "templates": templates }))
}

/// Show a tab: attach to its process, or start it.
#[tauri::command]
fn open_tab(b: State<Backend>, id: String, rows: u16, cols: u16) -> Res<()> {
    let known = b.sessions.lock().unwrap().contains_key(&id);
    if known {
        return b.send(&Request::Attach { id });
    }
    start(&b, id, rows, cols)
}

/// Start (or start again) a tab's process.
#[tauri::command]
fn restart_tab(b: State<Backend>, id: String, rows: u16, cols: u16) -> Res<()> {
    start(&b, id, rows, cols)
}

fn start(b: &Backend, id: String, rows: u16, cols: u16) -> Res<()> {
    start_with(b, id, rows, cols, |_| Ok(()))
}

/// Start a tab, changed by `edit` only for this time.
pub(crate) fn start_with(b: &Backend, id: String, rows: u16, cols: u16, edit: impl FnOnce(&mut Tab) -> Res<()>) -> Res<()> {
    let (projects, _) = b.load()?;
    let (ws, tab) = projects
        .iter()
        .flat_map(|p| &p.folders)
        .flat_map(|f| &f.workspaces)
        .find_map(|w| w.tabs.iter().find(|t| t.id == id).map(|t| (w, t)))
        .ok_or(tr("tab not found", "pestaña no encontrada"))?;
    let mut tab = tab.clone();
    edit(&mut tab)?;
    if matches!(tab.kind, TabKind::Editor { .. }) {
        // Without it vim still opens, only plainer.
        if let Ok(l) = deck::vimrc::with_added(&tab.launch, &b.config_dir) {
            tab.launch = l;
        }
    }
    let (spec, _) = hooks::spawn_spec(ws, &tab, &b.socket, b.claude_settings.as_deref(), &b.deck);
    b.sessions.lock().unwrap().insert(id.clone(), None);
    let talk = chat::Talk { session: None, started: Some(std::time::SystemTime::now()) };
    b.talks.lock().unwrap().insert(id.clone(), talk);
    b.send(&Request::Spawn { id, spec, rows, cols })
}

#[tauri::command]
fn input(b: State<Backend>, id: String, data: String, binary: bool) -> Res<()> {
    let data = if binary { data.chars().map(|c| c as u32 as u8).collect() } else { data.into_bytes() };
    b.send(&Request::Input { id, data })
}

#[tauri::command]
fn resize(b: State<Backend>, id: String, rows: u16, cols: u16) -> Res<()> {
    b.send(&Request::Resize { id, rows, cols })
}

/// New tab in the workspace at `path`, from the template `label`.
#[tauri::command]
fn new_tab(b: State<Backend>, path: PathBuf, label: String) -> Res<String> {
    let (cfg, _) = config::load(&b.config_dir);
    let template = config::templates(&cfg, config::detected_templates())
        .into_iter()
        .find(|t| t.label == label)
        .ok_or(tr("unknown template", "plantilla desconocida"))?;
    push_tab(&b, &path, &template.label, template.kind, template.launch)
}

/// Add a tab named after `base` (made unique) to the workspace at `path`.
pub(crate) fn push_tab(b: &Backend, path: &std::path::Path, base: &str, kind: TabKind, launch: deck::model::Launch) -> Res<String> {
    let (mut projects, active) = b.load()?;
    let ws = projects
        .iter_mut()
        .flat_map(|p| &mut p.folders)
        .flat_map(|f| &mut f.workspaces)
        .find(|w| w.path.as_path() == path)
        .ok_or(tr("workspace not found", "workspace no encontrado"))?;
    let taken = |n: &str| ws.tabs.iter().any(|t| t.name == n);
    let name = if taken(base) {
        (2..).map(|i| format!("{base}·{i}")).find(|n| !taken(n)).unwrap_or_default()
    } else {
        base.to_string()
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_micros() as u64)
        .unwrap_or(0);
    let id = format!("{}#{}-{:x}", ws.path.display(), name, stamp);
    ws.tabs.push(Tab {
        id: id.clone(),
        name,
        kind,
        launch,
        status: TabStatus::NotStarted,
        activity: Activity::Idle,
        unseen: false,
        last_output: None,
        session: None,
        resumed: false,
    });
    ws.active_tab = ws.tabs.len() - 1;
    b.save(&projects, active)?;
    Ok(id)
}

/// Stop a tab's process, if it has one.
pub(crate) fn kill_tab(b: &Backend, id: &str) -> Res<()> {
    if b.sessions.lock().unwrap().remove(id).is_some() {
        b.send(&Request::Kill { id: id.to_string() })?;
    }
    Ok(())
}

/// Stop a tab's process and forget the tab.
#[tauri::command]
fn close_tab(b: State<Backend>, id: String) -> Res<()> {
    kill_tab(&b, &id)?;
    let (mut projects, active) = b.load()?;
    for w in projects.iter_mut().flat_map(|p| &mut p.folders).flat_map(|f| &mut f.workspaces) {
        if let Some(i) = w.tabs.iter().position(|t| t.id == id) {
            w.tabs.remove(i);
            w.active_tab = w.active_tab.min(w.tabs.len().saturating_sub(1));
        }
    }
    b.save(&projects, active)
}

/// A text file's contents, for the Markdown preview (up to 5 MB).
#[tauri::command]
fn read_text(path: PathBuf) -> Res<String> {
    let meta = std::fs::metadata(&path).map_err(err)?;
    if meta.len() > 5 * 1024 * 1024 {
        return Err(tr("the file is too big to preview", "el fichero es demasiado grande para la vista previa").into());
    }
    std::fs::read_to_string(&path).map_err(err)
}

/// Save `text` to the file at `path`, only if it still holds `base` (what
/// the page read): a file changed meanwhile (an agent, another editor) is
/// not overwritten.
#[tauri::command]
fn write_text(path: PathBuf, text: String, base: String) -> Res<()> {
    let now = std::fs::read_to_string(&path).map_err(err)?;
    if now != base {
        return Err(tr("the file changed outside Deck: reload it (↻) before saving", "el fichero cambió fuera de Deck: vuelve a leerlo (↻) antes de guardar").into());
    }
    let tmp = path.with_file_name(format!(".{}.deck-tmp", path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()));
    std::fs::write(&tmp, &text).map_err(err)?;
    if let Ok(meta) = std::fs::metadata(&path) {
        let _ = std::fs::set_permissions(&tmp, meta.permissions());
    }
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        err(e)
    })
}

/// Errors of the page, printed where `cargo tauri dev` runs (debug builds).
#[tauri::command]
fn dev_log(msg: String) {
    if cfg!(debug_assertions) {
        eprintln!("[page] {msg}");
    }
}

/// Move a tab to position `to` of its workspace (drag in the tab bar).
#[tauri::command]
fn move_tab(b: State<Backend>, id: String, to: usize) -> Res<()> {
    let (mut projects, active) = b.load()?;
    for w in projects.iter_mut().flat_map(|p| &mut p.folders).flat_map(|f| &mut f.workspaces) {
        if let Some(i) = w.tabs.iter().position(|t| t.id == id) {
            let shown = w.tabs.get(w.active_tab).map(|t| t.id.clone());
            let tab = w.tabs.remove(i);
            w.tabs.insert(to.min(w.tabs.len()), tab);
            if let Some(shown) = shown {
                w.active_tab = w.tabs.iter().position(|t| t.id == shown).unwrap_or(0);
            }
            return b.save(&projects, active);
        }
    }
    Err(tr("tab not found", "pestaña no encontrada").into())
}

/// Remember the tab shown last in a workspace.
#[tauri::command]
fn select_tab(b: State<Backend>, id: String) -> Res<()> {
    let (mut projects, active) = b.load()?;
    for w in projects.iter_mut().flat_map(|p| &mut p.folders).flat_map(|f| &mut f.workspaces) {
        if let Some(i) = w.tabs.iter().position(|t| t.id == id) {
            if w.active_tab == i {
                return Ok(());
            }
            w.active_tab = i;
        }
    }
    b.save(&projects, active)
}

/// Open a file of the workspace: text in an editor tab (reused if one is
/// already open on it), media and documents in their own app.
/// Returns the tab id, or null when it went to another app.
#[tauri::command]
fn open_path(b: State<Backend>, ws: PathBuf, rel: PathBuf, line: Option<u32>) -> Res<Option<String>> {
    let full = state::expand_home(&ws).join(&rel);
    if !matches!(files::media(&full), files::Media::Text) {
        files::open_default(&full).map_err(err)?;
        return Ok(None);
    }
    let (cfg, _) = config::load(&b.config_dir);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let vimrc = deck::vimrc::for_editor(&cfg.editor, &b.config_dir, home.as_deref()).ok().flatten();
    let launch = deck::app::editor_launch(&cfg.editor, vimrc.as_deref(), &rel, line);
    let (mut projects, active) = b.load()?;
    let w = projects
        .iter_mut()
        .flat_map(|p| &mut p.folders)
        .flat_map(|f| &mut f.workspaces)
        .find(|w| w.path == ws)
        .ok_or(tr("workspace not found", "workspace no encontrado"))?;
    let kind = TabKind::Editor { file: rel.clone() };
    if let Some(i) = w.tabs.iter().position(|t| t.kind == kind) {
        w.active_tab = i;
        let id = w.tabs[i].id.clone();
        let running = b.sessions.lock().unwrap().get(&id).is_some_and(Option::is_none);
        if let Some(n) = line
            && running
        {
            // Already open: jump there (vim-like editors).
            b.send(&Request::Input { id: id.clone(), data: format!("\x1b:{n}\r").into_bytes() })?;
        } else if !running {
            w.tabs[i].launch = launch;
        }
        b.save(&projects, active)?;
        return Ok(Some(id));
    }
    let name = rel.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_micros() as u64)
        .unwrap_or(0);
    let id = format!("{}#{}-{:x}", w.path.display(), name, stamp);
    w.tabs.push(Tab {
        id: id.clone(),
        name,
        kind,
        launch,
        status: TabStatus::NotStarted,
        activity: Activity::Idle,
        unseen: false,
        last_output: None,
        session: None,
        resumed: false,
    });
    w.active_tab = w.tabs.len() - 1;
    b.save(&projects, active)?;
    Ok(Some(id))
}

#[derive(Serialize)]
struct Hit {
    path: String,
    line: u32,
    text: String,
}

/// Most lines a search returns.
const MAX_HITS: usize = 2000;

/// Search the workspace's files (git's view: tracked and new, not
/// ignored), like VS Code's search. Falls back to grep outside git.
#[tauri::command]
async fn search(path: PathBuf, query: String, regex: bool, case: bool) -> Res<Vec<Hit>> {
    if query.is_empty() {
        return Ok(vec![]);
    }
    tauri::async_runtime::spawn_blocking(move || {
        let mode = if regex { "-E" } else { "-F" };
        let mut args = vec!["grep", "-z", "-n", "-I", "--untracked", "--no-color", mode];
        if !case {
            args.push("-i");
        }
        args.extend(["-e", query.as_str()]);
        let out = std::process::Command::new("git").args(&args).current_dir(&path).output().map_err(err)?;
        let out = if out.status.code() == Some(128) {
            // Not a repository.
            let mut g = vec!["-rnI", "--null", "--exclude-dir=.git", "--exclude-dir=node_modules", "--exclude-dir=target", mode];
            if !case {
                g.push("-i");
            }
            g.extend(["-e", query.as_str(), "."]);
            std::process::Command::new("grep").args(&g).current_dir(&path).output().map_err(err)?
        } else {
            out
        };
        Ok(parse_hits(&String::from_utf8_lossy(&out.stdout)))
    })
    .await
    .map_err(err)?
}

/// `git grep -z -n` lines (path\0line\0text) or `grep -Z -n` lines
/// (path\0line:text).
fn parse_hits(text: &str) -> Vec<Hit> {
    text.lines()
        .filter_map(|l| {
            let (file, rest) = l.split_once('\0')?;
            let (n, body) = rest.split_once('\0').or_else(|| rest.split_once(':'))?;
            Some(Hit {
                path: file.trim_start_matches("./").to_string(),
                line: n.parse().ok()?,
                text: body.chars().take(300).collect(),
            })
        })
        .take(MAX_HITS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_lines_from_git_and_grep() {
        let hits = parse_hits("src/a.rs\x0012\x00let x = a:b;\n./b c.txt\x003:hola: mundo\nbroken line\n");
        assert_eq!(hits.len(), 2);
        assert_eq!((hits[0].path.as_str(), hits[0].line, hits[0].text.as_str()), ("src/a.rs", 12, "let x = a:b;"));
        assert_eq!((hits[1].path.as_str(), hits[1].line, hits[1].text.as_str()), ("b c.txt", 3, "hola: mundo"));
    }

    #[test]
    fn deck_lookup_order() {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("deck-lookup-{}-{stamp}", std::process::id()));
        let (app, bin) = (root.join("Deck.app/Contents/MacOS"), root.join("bin"));
        std::fs::create_dir_all(&app).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("deck"), "").unwrap();
        // The app's own executable: "deck" there must never be taken.
        std::fs::write(app.join("Deck"), "").unwrap();
        let path = Some(std::env::join_paths([&app, &bin]).unwrap());
        let home = Some(root.join("home"));
        let find = |env: Option<&str>| lookup_deck(env.map(Into::into), Some(&app), path.clone(), home.clone());

        // No sidecar: deck on PATH, skipping the app's folder.
        assert_eq!(find(None), Some(bin.join("deck")));
        // The bundled sidecar wins over PATH.
        std::fs::write(app.join(SIDECAR), "").unwrap();
        assert_eq!(find(None), Some(app.join(SIDECAR)));
        // $DECK_BIN wins over everything; empty is unset.
        assert_eq!(find(Some("/x/deck")), Some(PathBuf::from("/x/deck")));
        assert_eq!(find(Some("")), Some(app.join(SIDECAR)));
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[derive(Serialize)]
struct Change {
    section: &'static str,
    path: String,
    mark: &'static str,
    added: Option<u32>,
    removed: Option<u32>,
}

#[tauri::command]
async fn git_status(path: PathBuf) -> Res<Value> {
    tauri::async_runtime::spawn_blocking(move || {
        let s = git::status(&path).map_err(err)?;
        let changes: Vec<Change> = s
            .changes
            .iter()
            .map(|c| Change {
                section: section_str(c.section),
                path: c.path.clone(),
                mark: mark_str(c.mark),
                added: c.added,
                removed: c.removed,
            })
            .collect();
        Ok(json!({ "branch": s.branch, "ahead": s.ahead, "behind": s.behind, "changes": changes }))
    })
    .await
    .map_err(err)?
}

#[tauri::command]
async fn stage(b: State<'_, Backend>, path: PathBuf, files: Vec<String>, on: bool) -> Res<String> {
    let trash = b.config_dir.join("trash");
    tauri::async_runtime::spawn_blocking(move || {
        let op = if on { scm::GitOp::Stage(files) } else { scm::GitOp::Unstage(files) };
        scm::run(&path, &trash, &op).map_err(err)
    })
    .await
    .map_err(err)?
}

#[tauri::command]
async fn commit(path: PathBuf, message: String, all: bool) -> Res<String> {
    tauri::async_runtime::spawn_blocking(move || git::commit(&path, &message, all).map_err(err)).await.map_err(err)?
}

#[tauri::command]
async fn list_files(path: PathBuf) -> Res<Vec<String>> {
    tauri::async_runtime::spawn_blocking(move || {
        git::list_files(&path).into_iter().map(|p| p.to_string_lossy().into_owned()).collect()
    })
    .await
    .map_err(err)
}

#[tauri::command]
fn reveal(path: PathBuf) -> Res<()> {
    files::reveal(&path).map_err(err)
}

#[tauri::command]
fn open_file(path: PathBuf) -> Res<()> {
    files::open_default(&path).map_err(err)
}

/// Plan usage of claude and codex (each signed-in one).
#[tauri::command]
async fn plan_usage(b: State<'_, Backend>) -> Res<Value> {
    if !config::load(&b.config_dir).0.usage {
        return Ok(json!([]));
    }
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else { return Ok(json!([])) };
    let list = tauri::async_runtime::spawn_blocking(move || usage::fetch_all(&home)).await.map_err(err)?;
    Ok(json!(list
        .iter()
        .map(|u| json!({
            "provider": match u.provider { usage::Provider::Claude => "claude", usage::Provider::Codex => "codex" },
            "error": u.error,
            "windows": u.windows.iter().map(|w| json!({ "label": w.label, "used": w.used, "resetsAt": w.resets_at })).collect::<Vec<_>>(),
        }))
        .collect::<Vec<_>>()))
}

// ── daemon events → web view ─────────────────────────────────────────────

fn connect(app: &AppHandle) -> Res<()> {
    let b = app.state::<Backend>();
    let (tx, rx) = mpsc::channel();
    let mut client = Client::connect_or_start_with(&b.socket, &b.deck, tx, Msg::Daemon, Msg::Gone).map_err(err)?;
    client.send(&Request::List).map_err(err)?;
    if client.has_agents() {
        client.send(&Request::Agents).map_err(err)?;
    }
    *b.client.lock().unwrap() = Some(client);
    let app = app.clone();
    thread::spawn(move || {
        for msg in rx {
            let b = app.state::<Backend>();
            match msg {
                Msg::Gone => {
                    *b.client.lock().unwrap() = None;
                    let _ = app.emit("gone", ());
                    return;
                }
                Msg::Daemon(ev) => forward(&app, &b, ev),
            }
        }
    });
    Ok(())
}

fn forward(app: &AppHandle, b: &Backend, ev: Event) {
    let _ = match ev {
        Event::Hello { .. } => Ok(()),
        Event::Sessions(list) => {
            *b.sessions.lock().unwrap() = list.into_iter().map(|s| (s.id, s.exited)).collect();
            app.emit("sessions", ())
        }
        Event::Snapshot { id, rows, cols, data } => {
            app.emit("snapshot", json!({ "id": id, "rows": rows, "cols": cols, "data": base64(&data) }))
        }
        Event::Output { id, data } => app.emit("output", json!({ "id": id, "data": base64(&data) })),
        Event::Exited { id, code } => {
            b.sessions.lock().unwrap().insert(id.clone(), Some(code));
            automation::exited(app, &id, code);
            app.emit("exited", json!({ "id": id, "code": code }))
        }
        Event::Error { msg } => app.emit("daemon-error", msg),
        Event::Agent { id, state, session } => {
            if session.is_some() {
                b.talks.lock().unwrap().entry(id.clone()).or_default().session = session;
            }
            b.agents.lock().unwrap().insert(id.clone(), state);
            app.emit("agent", json!({ "id": id, "state": agent_str(state) }))
        }
        Event::Agents(list) => {
            let mut agents = b.agents.lock().unwrap();
            for (id, state, session) in list {
                if session.is_some() {
                    b.talks.lock().unwrap().entry(id.clone()).or_default().session = session;
                }
                agents.insert(id, state);
            }
            app.emit("sessions", ())
        }
    };
}

/// Ask the daemon for its sessions again (they may change from the TUI).
#[tauri::command]
fn refresh(b: State<Backend>) -> Res<()> {
    b.send(&Request::List)
}

#[tauri::command]
fn reconnect(app: AppHandle) -> Res<()> {
    connect(&app)
}

/// The app menu, without "Close Window" so ⌘W reaches the page (it
/// closes a tab there). Edit keeps ⌘C/⌘V working in the web view.
fn menu(app: &AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{Menu, PredefinedMenuItem as P, Submenu};
    let deck = Submenu::with_items(
        app,
        "Deck",
        true,
        &[&P::about(app, None, None)?, &P::separator(app)?, &P::hide(app, None)?, &P::hide_others(app, None)?, &P::separator(app)?, &P::quit(app, None)?],
    )?;
    let edit = Submenu::with_items(
        app,
        "Edit",
        true,
        &[&P::undo(app, None)?, &P::redo(app, None)?, &P::separator(app)?, &P::cut(app, None)?, &P::copy(app, None)?, &P::paste(app, None)?, &P::select_all(app, None)?],
    )?;
    let window = Submenu::with_items(app, "Window", true, &[&P::minimize(app, None)?, &P::fullscreen(app, None)?])?;
    Menu::with_items(app, &[&deck, &edit, &window])
}

fn main() {
    fix_environment();
    let config_dir = config::config_dir();
    deck::i18n::set(config::language(&config_dir));
    let socket = deck::protocol::socket_path().expect("socket path");
    let deck = find_deck().unwrap_or_else(|_| PathBuf::from("deck"));
    let claude_settings = hooks::write_claude_settings(&config_dir, &deck).ok();
    let backend = Backend {
        client: Mutex::new(None),
        socket,
        deck,
        config_dir,
        claude_settings,
        sessions: Mutex::new(HashMap::new()),
        agents: Mutex::new(HashMap::new()),
        talks: Mutex::new(HashMap::new()),
        typed: Default::default(),
    };
    tauri::Builder::default()
        .manage(backend)
        .manage(automation::Automation::default())
        .setup(|app| {
            app.set_menu(menu(app.handle())?)?;
            if let Err(e) = connect(app.handle()) {
                eprintln!("deck: {e}");
            }
            automation::start(app.handle().clone());
            notify::start(app.handle());
            typed::start(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            tree, open_tab, restart_tab, input, resize, new_tab, close_tab, move_tab, dev_log, read_text, write_text, select_tab, git_status, stage, commit,
            list_files, reveal, open_file, open_path, search, plan_usage, refresh, reconnect,
            projects::pick_folder, projects::project_add, projects::folder_add, branches::workspace_create, branches::prepare_tab, projects::project_rename, projects::project_style, projects::project_remove, projects::projects_arrange,
            projects::folder_rename, projects::folder_remove,
            projects::workspace_check, projects::workspace_delete,
            models::agent_models,
            commands::commands_list, commands::command_add, commands::command_change, commands::command_tab,
            settings::get_settings, settings::language_get, settings::language_set, settings::set_settings,
            fileops::fs_create, fileops::fs_rename, fileops::fs_delete, fileops::fs_transfer, fileops::fs_empty_dirs, fileops::fs_left_out,
            editor::editor_unsaved, editor::editor_save, editor::editor_discard, editor::editor_left, editor::editor_recover, chat::chat_read, chat::chat_default_model, chat::chat_titles, ports::ports_list,
            images::image_save, syntax::syntax_list, syntax::syntax_add, syntax::themes,
            notify::notify_show, notify::notify_status, notify::notify_settings,
            chat::chat_send,
            integrations::integrations_list, integrations::integrations_presets, integrations::integrations_save,
            integrations::integration_tab, automation::bots_list, automation::bot_save, automation::bot_delete,
            automation::bot_run, automation::schedules_list, automation::schedule_save, automation::schedule_delete,
            automation::schedule_toggle, automation::schedule_run, automation::schedule_preview,
            scm_cmds::scm_status, scm_cmds::scm_stage, scm_cmds::scm_unstage, scm_cmds::scm_stage_all,
            scm_cmds::scm_unstage_all, scm_cmds::scm_discard, scm_cmds::scm_commit, scm_cmds::scm_models,
            scm_cmds::scm_generate, scm_cmds::scm_pull, scm_cmds::scm_push, scm_cmds::scm_sync, scm_cmds::scm_fetch,
            scm_cmds::scm_diff, scm_cmds::scm_branches, scm_cmds::scm_checkout, scm_cmds::scm_log, scm_cmds::scm_commit_files,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Deck");
}

