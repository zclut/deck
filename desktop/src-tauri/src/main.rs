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
mod used;
mod watch;
mod scm_cmds;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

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
    /// The window can't be seen.
    asleep: AtomicBool,
    /// When something was last written in a console.
    typed_at: Mutex<Option<Instant>>,
    seen: Mutex<Seen>,
    /// To the thread that gives the page what the daemon says.
    nudge: Mutex<Option<mpsc::Sender<Msg>>>,
}

type Res<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

enum Msg {
    Daemon(Event),
    Gone,
    /// The page looks at other consoles.
    Looked,
}

/// Consoles being looked at; None: not told, any of them.
type Seen = Option<HashSet<String>>;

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

    fn awake(&self) -> bool {
        !self.asleep.load(Ordering::Relaxed)
    }

    /// How often consoles are drawn: every frame for who is using them, less
    /// while an agent works on its own.
    fn pace(&self) -> Duration {
        let using = self.typed_at.lock().unwrap().is_some_and(|t| t.elapsed() < Duration::from_secs(2));
        Duration::from_millis(match (self.awake(), using) {
            (true, true) => 16,
            (true, false) => 66,
            (false, _) => 400,
        })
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

type Gaps = HashMap<PathBuf, (u32, u32)>;

/// Projects with the worktrees git has, and how far each branch is from its
/// base, folder by folder. Every repository is asked at the same time.
fn synced(mut projects: Vec<Project>) -> (Vec<Project>, VecDeque<Gaps>) {
    let gaps = thread::scope(|s| {
        let all: Vec<_> = projects
            .iter_mut()
            .flat_map(|p| &mut p.folders)
            .map(|f| {
                s.spawn(move || {
                    if let Ok(list) = git::worktrees(&f.repo_path) {
                        state::sync_folder(f, &list);
                    }
                    branches::gaps(&f.repo_path, &f.workspaces)
                })
            })
            .collect();
        all.into_iter().map(|t| t.join().unwrap_or_default()).collect()
    });
    (projects, gaps)
}

/// Save the worktrees `synced` found that were made outside deck: until they
/// are in the state nothing can be opened or closed in them. They start
/// without consoles. `synced` took a while, so the state is read again.
fn adopt(config_dir: &std::path::Path, found: &mut [Project]) -> Res<()> {
    let state::Loaded::Ok(mut saved, active) = state::load(config_dir) else { return Ok(()) };
    let mut added = false;
    for f in found.iter_mut().flat_map(|p| &mut p.folders) {
        // The same repository may be in several projects.
        for mine in saved.iter_mut().flat_map(|p| &mut p.folders).filter(|x| x.repo_path == f.repo_path) {
            for w in &mut f.workspaces {
                let new = matches!(w.kind, WorkspaceKind::Worktree { .. }) && !mine.workspaces.iter().any(|x| x.path == w.path);
                // Deleted meanwhile: it must not come back.
                if new && w.path.is_dir() {
                    w.tabs.clear();
                    mine.workspaces.push(w.clone());
                    added = true;
                }
            }
        }
    }
    if added { state::save(config_dir, &saved, active).map_err(err) } else { Ok(()) }
}

/// Projects → folders → workspaces → tabs, with each tab's live state.
#[tauri::command]
async fn tree(b: State<'_, Backend>) -> Res<Value> {
    let (projects, active) = b.load()?;
    // Out of the window's thread: git would freeze it.
    let (mut projects, mut gaps) = tauri::async_runtime::spawn_blocking(move || synced(projects)).await.map_err(err)?;
    adopt(&b.config_dir, &mut projects)?;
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
                "folders": p.folders.iter().map(|f| (f, gaps.pop_front().unwrap_or_default())).map(|(f, gaps)| json!({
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

/// What a console says by itself to its program (where the cursor is, its
/// colours, that it has the focus), not something typed.
fn is_answer(data: &str) -> bool {
    let Some(rest) = data.strip_prefix('\x1b') else { return false };
    rest.starts_with([']', 'P'])
        || rest.starts_with("[?")
        || matches!(rest, "[I" | "[O")
        || rest.strip_prefix('[').is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()) && r.ends_with(['R', 'n', 'c']))
}

#[tauri::command]
fn input(b: State<Backend>, id: String, data: String, binary: bool) -> Res<()> {
    if !is_answer(&data) {
        *b.typed_at.lock().unwrap() = Some(Instant::now());
    }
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

/// Files and folders opened with Deck from Finder, dropped on its icon in
/// the Dock or with `open -a Deck file`, until the
/// page takes them: at start it isn't there yet.
#[derive(Default)]
struct Opened(Mutex<Vec<PathBuf>>);

#[tauri::command(async)]
fn opened_files(o: State<Opened>) -> Vec<Value> {
    let list = std::mem::take(&mut *o.0.lock().unwrap());
    // As projects keep them: without links in between.
    let real = list.into_iter().map(|p| p.canonicalize().unwrap_or(p));
    real.map(|p| json!({ "path": p.to_string_lossy(), "dir": p.is_dir() })).collect()
}

/// A text file's contents, for the Markdown preview (up to 5 MB). Not on the
/// main thread: macOS may ask the user first (Downloads, Documents…).
#[tauri::command(async)]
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
    fn worktrees_made_outside_are_saved_without_consoles() {
        let d = std::env::temp_dir().join(format!("deck-adopt-{}", std::process::id()));
        let (repo, wt, conf) = (d.join("r"), d.join("wt"), d.join("conf"));
        std::fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str]| {
            let id = ["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"];
            assert!(std::process::Command::new("git").arg("-C").arg(&repo).args(id).args(args).output().unwrap().status.success());
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["commit", "-q", "--allow-empty", "-m", "x"]);
        let projects = state::bootstrap(&repo).unwrap();
        state::save(&conf, &projects, 0).unwrap();
        git(&["worktree", "add", "-q", "-b", "side", wt.to_str().unwrap()]);

        let saved = || match state::load(&conf) {
            state::Loaded::Ok(p, _) => p[0].folders[0].workspaces.clone(),
            _ => panic!("no state"),
        };
        let (mut found, _) = synced(projects.clone());
        adopt(&conf, &mut found).unwrap();
        let ws = saved();
        assert_eq!((ws.len(), ws[1].branch(), ws[1].tabs.len()), (2, "side", 0));
        assert_eq!(ws[0].tabs.len(), 1, "the others keep theirs");
        assert!(found[0].folders[0].workspaces[1].tabs.is_empty());
        // Once only.
        adopt(&conf, &mut found).unwrap();
        assert_eq!(saved().len(), 2);

        // Deleted while it was being read: it doesn't come back.
        state::save(&conf, &projects, 0).unwrap();
        let (mut found, _) = synced(projects);
        git(&["worktree", "remove", wt.to_str().unwrap()]);
        adopt(&conf, &mut found).unwrap();
        assert_eq!(saved().len(), 1);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn answers_are_not_typing() {
        for a in ["\x1b[20;5R", "\x1b[?1;2c", "\x1b[0n", "\x1b]11;rgb:1/1/1\x07", "\x1b[I"] {
            assert!(is_answer(a), "{a:?}");
        }
        for t in ["a", "\r", "\x1b", "\x1b[A", "\x1b[200~hi\x1b[201~", "\x1b[<0;1;1M", "\x1bb"] {
            assert!(!is_answer(t), "{t:?}");
        }
    }

    #[test]
    fn output_is_gathered() {
        const PACE: Duration = Duration::from_millis(400);
        let all = |l: Vec<Waiting>| l.into_iter().map(|w| (w.id, String::from_utf8(w.data).unwrap())).collect::<Vec<_>>();
        let is = |l: &[(&str, &str)]| l.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        let mut h = Held::default();
        assert!(h.due(PACE, &None).is_none());
        h.add("a".into(), b"1".to_vec());
        // The first after a pause goes at once.
        assert_eq!(h.due(PACE, &None), Some(Duration::ZERO));
        assert_eq!(all(h.take(PACE, &None)), is(&[("a", "1")]));
        h.add("b".into(), b"x".to_vec());
        h.add("a".into(), b"2".to_vec());
        h.add("a".into(), b"3".to_vec());
        let d = h.due(PACE, &None).unwrap();
        assert!(d > Duration::from_millis(200) && d <= PACE);
        assert!(h.take(PACE, &None).is_empty());
        assert_eq!(all(h.take(Duration::ZERO, &None)), is(&[("b", "x"), ("a", "23")]));

        // Only "a" is looked at: "b" waits, until it is or it asks.
        let seen: Seen = Some(["a".to_string()].into());
        h.add("b".into(), b"y".to_vec());
        h.add("a".into(), b"4".to_vec());
        assert_eq!(all(h.take(Duration::ZERO, &seen)), is(&[("a", "4")]));
        assert!(h.due(Duration::ZERO, &seen).unwrap() > Duration::from_secs(4));
        h.add("b".into(), b"z\x1b[".to_vec());
        assert!(h.take(Duration::ZERO, &seen).is_empty());
        h.add("b".into(), b"6n".to_vec());
        assert_eq!(all(h.take(Duration::ZERO, &seen)), is(&[("b", "yz\x1b[6n")]));
        h.add("b".into(), b"w".to_vec());
        assert_eq!(all(h.take(Duration::ZERO, &Some(["b".to_string()].into()))), is(&[("b", "w")]));
        h.add("b".into(), vec![b'.'; Held::MOST + 1]);
        assert_eq!(h.take(Duration::ZERO, &seen).len(), 1);
        h.add("b".into(), b"q".to_vec());
        assert_eq!(all(h.take_of("b")), is(&[("b", "q")]));
        assert!(h.due(PACE, &seen).is_none());
    }

    #[test]
    fn programs_that_ask() {
        for q in ["\x1b[6n", "\x1b[c", "\x1b[>0c", "\x1b[?2026$p", "\x1b[>q", "\x1b[?u", "\x1b]11;?\x07", "\x1b]4;1;?\x1b\\", "\x1bP$qm\x1b\\", "a\x1b[31mb\x1b[6n"] {
            assert!(asks(q.as_bytes()), "{q:?}");
        }
        for n in ["hi?", "\x1b[31m", "\x1b[2;3H", "\x1b[2 q", "\x1b[!p", "\x1b]0;what?\x07", "\x1b]8;;http://a/?b\x07", "\x1b[>1u", "\x1b["] {
            assert!(!asks(n.as_bytes()), "{n:?}");
        }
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

/// Whether the window can be seen: hidden, consoles are told of their
/// output less often.
#[tauri::command]
fn awake(b: State<Backend>, on: bool) {
    b.asleep.store(!on, Ordering::Relaxed);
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
    let nudge = tx.clone();
    let mut client = Client::connect_or_start_with(&b.socket, &b.deck, tx, Msg::Daemon, Msg::Gone).map_err(err)?;
    client.send(&Request::List).map_err(err)?;
    if client.has_agents() {
        client.send(&Request::Agents).map_err(err)?;
    }
    *b.client.lock().unwrap() = Some(client);
    *b.nudge.lock().unwrap() = Some(nudge);
    let app = app.clone();
    thread::spawn(move || {
        let b = app.state::<Backend>();
        let mut held = Held::default();
        loop {
            let (pace, seen) = (b.pace(), b.seen.lock().unwrap().clone());
            let msg = match held.due(pace, &seen) {
                None => rx.recv().ok(),
                Some(Duration::ZERO) => {
                    tell(&app, held.take(pace, &seen));
                    continue;
                }
                Some(wait) => match rx.recv_timeout(wait) {
                    Ok(m) => Some(m),
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(_) => None,
                },
            };
            match msg {
                None => return,
                Some(Msg::Looked) => {}
                Some(Msg::Daemon(Event::Output { id, data })) => held.add(id, data),
                Some(Msg::Daemon(ev)) => {
                    if let Event::Snapshot { id, .. } | Event::Exited { id, .. } = &ev {
                        tell(&app, held.take_of(id));
                    }
                    forward(&app, &b, ev);
                }
                Some(Msg::Gone) => {
                    tell(&app, std::mem::take(&mut held.list));
                    *b.client.lock().unwrap() = None;
                    let _ = app.emit("gone", ());
                    return;
                }
            }
        }
    });
    Ok(())
}

/// Output not given to the page yet. An agent at work redraws its console
/// many times a second, each one waking up the page: what comes right after
/// something else is given together. The first after a pause is not held,
/// so typing feels the same. What no one is looking at waits longer, whole,
/// until its console is shown.
#[derive(Default)]
struct Held {
    list: Vec<Waiting>,
    last: Option<Instant>,
}

struct Waiting {
    id: String,
    data: Vec<u8>,
    since: Instant,
    /// Its program asked the console something and may be waiting for it.
    asks: bool,
}

impl Held {
    const MOST: usize = 256 * 1024;
    const UNSEEN: Duration = Duration::from_secs(5);

    fn add(&mut self, id: String, data: Vec<u8>) {
        let w = match self.list.iter_mut().position(|w| w.id == id) {
            Some(i) => &mut self.list[i],
            None => {
                self.list.push(Waiting { id, data: vec![], since: Instant::now(), asks: false });
                self.list.last_mut().unwrap()
            }
        };
        // A question may come in two pieces.
        let from = w.data.len().saturating_sub(16);
        w.data.extend(data);
        w.asks |= asks(&w.data[from..]);
    }

    fn wait(&self, w: &Waiting, pace: Duration, seen: &Seen) -> Duration {
        if w.data.len() > Self::MOST {
            return Duration::ZERO;
        }
        if w.asks || seen.as_ref().is_none_or(|s| s.contains(&w.id)) {
            return self.last.map_or(Duration::ZERO, |l| pace.saturating_sub(l.elapsed()));
        }
        Self::UNSEEN.saturating_sub(w.since.elapsed())
    }

    /// How long until some has to be given; None: there is nothing.
    fn due(&self, pace: Duration, seen: &Seen) -> Option<Duration> {
        self.list.iter().map(|w| self.wait(w, pace, seen)).min()
    }

    /// What has to be given by now.
    fn take(&mut self, pace: Duration, seen: &Seen) -> Vec<Waiting> {
        let now: Vec<bool> = self.list.iter().map(|w| self.wait(w, pace, seen).is_zero()).collect();
        let mut now = now.into_iter();
        let out: Vec<Waiting> = self.list.extract_if(.., |_| now.next().unwrap()).collect();
        if out.iter().any(|w| w.asks || seen.as_ref().is_none_or(|s| s.contains(&w.id))) {
            self.last = Some(Instant::now());
        }
        out
    }

    /// What there is of console `id`, before something else about it.
    fn take_of(&mut self, id: &str) -> Vec<Waiting> {
        self.list.extract_if(.., |w| w.id == id).collect()
    }
}

/// Whether some program asks the console something in `data`: where the
/// cursor is, its colours, what it can do.
fn asks(data: &[u8]) -> bool {
    data.iter().enumerate().filter(|(_, b)| **b == 0x1b).any(|(i, _)| {
        let rest = &data[i + 1..];
        match rest.first() {
            Some(b'[') => {
                let args = &rest[1..];
                let n = args.iter().take_while(|b| (0x20..0x40).contains(*b)).count();
                let has = |c: u8| args[..n].contains(&c);
                match args.get(n) {
                    Some(b'n' | b'c' | b't') => true,
                    Some(b'p') => has(b'$'),
                    Some(b'q') => has(b'>'),
                    Some(b'u') => has(b'?'),
                    _ => false,
                }
            }
            Some(b']') => {
                let n = rest.iter().take(64).take_while(|b| !matches!(b, 0x07 | 0x1b)).count();
                rest[..n].ends_with(b";?")
            }
            Some(b'P') => rest[1..].starts_with(b"$q") || rest[1..].starts_with(b"+q"),
            _ => false,
        }
    })
}

fn tell(app: &AppHandle, list: Vec<Waiting>) {
    for w in list {
        let _ = app.emit("output", json!({ "id": w.id, "data": base64(&w.data) }));
    }
}

/// The consoles the page shows or reads, told by it.
#[tauri::command]
fn looking_at(b: State<Backend>, ids: Vec<String>) {
    *b.seen.lock().unwrap() = Some(ids.into_iter().collect());
    // What they have waiting is given now.
    if let Some(tx) = &*b.nudge.lock().unwrap() {
        let _ = tx.send(Msg::Looked);
    }
}

fn forward(app: &AppHandle, b: &Backend, ev: Event) {
    let _ = match ev {
        Event::Hello { .. } => Ok(()),
        Event::Sessions(list) => {
            let list = list.into_iter().map(|s| (s.id, s.exited)).collect();
            let before = std::mem::replace(&mut *b.sessions.lock().unwrap(), list);
            // Asked every few seconds: only told if it changed.
            if before == *b.sessions.lock().unwrap() { Ok(()) } else { app.emit("sessions", ()) }
        }
        Event::Snapshot { id, rows, cols, data } => {
            app.emit("snapshot", json!({ "id": id, "rows": rows, "cols": cols, "data": base64(&data) }))
        }
        // `Held` gives it.
        Event::Output { .. } => Ok(()),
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
        asleep: AtomicBool::new(false),
        typed_at: Mutex::new(None),
        seen: Mutex::new(None),
        nudge: Mutex::new(None),
    };
    tauri::Builder::default()
        .manage(backend)
        .manage(automation::Automation::default())
        .manage(watch::Watcher::default())
        .manage(Opened::default())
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
            watch::watch, used::consoles_used, awake, looking_at, reveal, open_file, open_path, search, plan_usage, refresh, reconnect,
            projects::pick_folder, projects::pick_files, opened_files, projects::project_add, projects::folder_add, branches::workspace_create, branches::prepare_tab, projects::project_rename, projects::project_style, projects::project_remove, projects::projects_arrange,
            projects::folder_rename, projects::folder_remove,
            projects::workspace_check, projects::workspace_delete,
            models::agent_models,
            commands::commands_list, commands::command_add, commands::command_change, commands::command_tab,
            settings::get_settings, settings::language_get, settings::language_set, settings::set_settings,
            fileops::fs_create, fileops::fs_rename, fileops::fs_delete, fileops::fs_transfer, fileops::fs_look,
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
        .build(tauri::generate_context!())
        .expect("error while running Deck")
        .run(|app, ev| {
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Opened { urls } = ev {
                let files = urls.iter().filter_map(|u| u.to_file_path().ok());
                app.state::<Opened>().0.lock().unwrap().extend(files);
                let _ = app.emit("opened", ());
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.unminimize();
                    let _ = w.set_focus();
                }
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (app, ev);
        });
}

