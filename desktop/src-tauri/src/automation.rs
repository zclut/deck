//! Bots and scheduled tasks: the Tauri side. What they are, their files
//! and when a task is due live in `deck::automation`; here they start tabs
//! through the daemon, and a thread looks every 30 seconds while the app
//! is open.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use deck::automation::{
    self as auto, Action, Bot, Run, SIZE, Schedule, command_start, due, find_bot, load_bots, load_schedules, record, record_exit,
    save_schedules,
};
use deck::cron::{When, now};
use deck::i18n::tr;
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::integrations::{self as integ, Naming};
use deck::integrations::Start;
use crate::{Backend, Res};

// ── running ──────────────────────────────────────────────────────────────

/// Serializes changes to `schedules.json` (the thread and the commands).
#[derive(Default)]
pub struct Automation {
    lock: Mutex<()>,
    /// The scheduler lock, once this app holds it: only its holder (this
    /// app or a deck TUI) runs due tasks.
    runner: Mutex<Option<auto::SchedulerLock>>,
}

fn bot_start(b: &Backend, bot: &Bot) -> Res<Start> {
    let i = integ::find(b, &bot.agent)?;
    integ::start(&i, &bot.args, Some(&bot.prompt), integ::hook_args(b))
}

/// Start a bot in `ws`: returns the tab id.
fn run_bot(app: &AppHandle, bot: &Bot, ws: &Path, name: &str, naming: Naming, size: (u16, u16)) -> Res<String> {
    let b = app.state::<Backend>();
    let s = bot_start(&b, bot)?;
    let id = integ::open(&b, ws, name, naming, &s, Some(size))?;
    if let Some(text) = s.typed.clone() {
        integ::type_later(app, id.clone(), text, s.type_delay_ms);
    }
    Ok(id)
}

/// Run a task now; returns the run (its error, if it did not start).
fn run_schedule(app: &AppHandle, s: &Schedule, manual: bool) -> Run {
    let b = app.state::<Backend>();
    let mut run = Run { at: now(), manual, tab: None, code: None, error: None };
    let naming = || if s.reuse_tab { Naming::Reuse } else { Naming::Fresh };
    let result = (|| -> Res<String> {
        match &s.action {
            Action::Bot { bot } => {
                let bot = find_bot(&b.config_dir, bot)?;
                let ws = s.workspace.clone().or(bot.workspace.clone()).ok_or(tr("the task has no workspace", "la tarea no tiene workspace"))?;
                run_bot(app, &bot, &ws, &s.name, naming(), SIZE)
            }
            Action::Command { command } => {
                let ws = s.workspace.clone().ok_or(tr("the task has no workspace", "la tarea no tiene workspace"))?;
                let st = command_start(command);
                integ::open(&b, &ws, &s.name, naming(), &st, Some(SIZE))
            }
        }
    })();
    match result {
        Ok(tab) => run.tab = Some(tab),
        Err(e) => run.error = Some(e),
    }
    run
}

/// Run what is due, if this app holds the scheduler lock. Returns whether
/// it does; `start`: first look since it took the lock.
fn tick(app: &AppHandle, start: bool) -> bool {
    let b = app.state::<Backend>();
    let a = app.state::<Automation>();
    if !auto::hold_lock(&b.config_dir, &mut a.runner.lock().unwrap()) {
        return false;
    }
    let _g = a.lock.lock().unwrap();
    let Ok(mut list) = load_schedules(&b.config_dir) else { return true };
    let before = list.clone();
    let t = now();
    for i in due(&mut list, t, start) {
        let run = run_schedule(app, &list[i], false);
        record(&mut list[i], run, true);
    }
    if list != before {
        let _ = save_schedules(&b.config_dir, &list);
        let _ = app.emit("schedules", ());
        let _ = app.emit("sessions", ());
    }
    true
}

/// The scheduler thread.
pub fn start(app: AppHandle) {
    std::thread::spawn(move || {
        // Let the daemon connection settle first.
        std::thread::sleep(Duration::from_secs(3));
        // Missed runs are handled on the first look as the holder.
        let mut held = tick(&app, true);
        loop {
            std::thread::sleep(Duration::from_secs(30));
            held |= tick(&app, !held);
        }
    });
}

/// A tab's process ended (from the daemon).
pub fn exited(app: &AppHandle, tab: &str, code: i32) {
    let b = app.state::<Backend>();
    let a = app.state::<Automation>();
    let _g = a.lock.lock().unwrap();
    let Ok(mut list) = load_schedules(&b.config_dir) else { return };
    if record_exit(&mut list, tab, code) {
        let _ = save_schedules(&b.config_dir, &list);
        let _ = app.emit("schedules", ());
    }
}

// ── commands ─────────────────────────────────────────────────────────────

#[tauri::command]
pub fn bots_list(b: State<Backend>) -> Res<Vec<Bot>> {
    load_bots(&b.config_dir)
}

/// Add or replace a bot (by id; empty id: new). Returns it.
#[tauri::command]
pub fn bot_save(b: State<Backend>, bot: Bot) -> Res<Bot> {
    auto::save_bot(&b.config_dir, bot)
}

#[tauri::command]
pub fn bot_delete(b: State<Backend>, id: String) -> Res<()> {
    auto::delete_bot(&b.config_dir, &id)
}

/// Run a bot: a new tab in its workspace (or `ws`, the one in view).
#[tauri::command]
pub fn bot_run(app: AppHandle, b: State<Backend>, id: String, ws: Option<PathBuf>, rows: u16, cols: u16) -> Res<Value> {
    let bot = find_bot(&b.config_dir, &id)?;
    let ws = bot.workspace.clone().or(ws).ok_or(tr("no workspace", "no hay workspace"))?;
    let tab = run_bot(&app, &bot, &ws, &bot.name, Naming::Fresh, (rows.max(5), cols.max(20)))?;
    Ok(json!({ "tab": tab, "ws": ws }))
}

#[tauri::command]
pub fn schedules_list(b: State<Backend>) -> Res<Vec<Schedule>> {
    load_schedules(&b.config_dir)
}

/// Add or replace a task (by id; empty id: new). Its next run is computed
/// again from now.
#[tauri::command]
pub fn schedule_save(b: State<Backend>, a: State<Automation>, schedule: Schedule) -> Res<Schedule> {
    let _g = a.lock.lock().unwrap();
    auto::save_schedule(&b.config_dir, schedule)
}

#[tauri::command]
pub fn schedule_delete(b: State<Backend>, a: State<Automation>, id: String) -> Res<()> {
    let _g = a.lock.lock().unwrap();
    auto::delete_schedule(&b.config_dir, &id)
}

#[tauri::command]
pub fn schedule_toggle(b: State<Backend>, a: State<Automation>, id: String, enabled: bool) -> Res<()> {
    let _g = a.lock.lock().unwrap();
    auto::toggle_schedule(&b.config_dir, &id, enabled)
}

/// Run a task now (its schedule does not move). Returns the run.
#[tauri::command]
pub fn schedule_run(app: AppHandle, b: State<Backend>, a: State<Automation>, id: String) -> Res<Run> {
    let _g = a.lock.lock().unwrap();
    let mut list = load_schedules(&b.config_dir)?;
    let i = list.iter().position(|x| x.id == id).ok_or(tr("the task no longer exists", "la tarea ya no existe"))?;
    let run = run_schedule(&app, &list[i], true);
    record(&mut list[i], run.clone(), false);
    save_schedules(&b.config_dir, &list)?;
    let _ = app.emit("sessions", ());
    match &run.error {
        Some(e) => Err(e.clone()),
        None => Ok(run),
    }
}

/// Preview: the next `n` runs of a schedule (Unix seconds), or why not.
#[tauri::command]
pub fn schedule_preview(when: When, n: usize) -> Res<Vec<i64>> {
    auto::preview(&when, n)
}
