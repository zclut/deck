//! Agent CLIs added by hand (`agents.json`): the Tauri side. The list,
//! its file and how an integration starts live in `deck::integrations`;
//! here a tab is put in a workspace and started through the daemon.

use std::path::{Path, PathBuf};

use deck::integrations::{self as integ, Integration, Start, load, presets, save, with_status};
use deck::model::{Launch, TabKind};
use deck::protocol::Request;
use deck::trf;
use deck::{hooks, state};
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::{Backend, Res};

pub use deck::integrations::{Naming, start};

// ── tabs ─────────────────────────────────────────────────────────────────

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
            let tab = integ::new_tab(&w.path, &w.tabs, name, s);
            w.tabs.push(tab);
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
        let tab = integ::blank_tab(String::new(), String::new(), kind.clone(), launch.clone());
        let (before, after, _) = hooks::agent_args(&tab, b.claude_settings.as_deref(), &b.deck);
        (before, after)
    }
}

/// Find an integration by id.
pub fn find(b: &Backend, id: &str) -> Res<Integration> {
    integ::find(&b.config_dir, id)
}

// ── commands ─────────────────────────────────────────────────────────────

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
    let mut list = list;
    integ::check(&mut list)?;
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
