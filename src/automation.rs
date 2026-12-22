//! Bots (an agent + a prompt, saved in `bots.json`) and scheduled tasks
//! (a bot or a shell command on a schedule, saved in `schedules.json`).
//! Whoever runs the tasks (the desktop app's timer thread) looks at
//! [`due`] every 30 seconds and records each run with [`record`].

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::cron::{When, now};
use crate::i18n::tr;
use crate::integrations::{Start, write_json};
use crate::model::{Launch, TabKind};

pub const BOTS: &str = "bots.json";
pub const SCHEDULES: &str = "schedules.json";
/// Runs kept per task.
pub const HISTORY: usize = 30;
/// Size a tab started in the background gets until it is shown.
pub const SIZE: (u16, u16) = (40, 120);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Bot {
    pub id: String,
    pub name: String,
    /// Integration id.
    pub agent: String,
    pub prompt: String,
    /// Extra arguments (e.g. `--model o3`).
    pub args: String,
    /// Fixed workspace; None: the one in view.
    pub workspace: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Action {
    Bot { bot: String },
    Command { command: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub at: i64,
    /// Started by hand ("Ejecutar ahora") or by the schedule.
    #[serde(default)]
    pub manual: bool,
    #[serde(default)]
    pub tab: Option<String>,
    /// Exit code, once the process ended.
    #[serde(default)]
    pub code: Option<i32>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    pub id: String,
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    pub when: When,
    pub action: Action,
    /// Where it runs; None: the bot's fixed workspace.
    #[serde(default)]
    pub workspace: Option<PathBuf>,
    /// Start again the tab named after the task instead of a new one.
    #[serde(default)]
    pub reuse_tab: bool,
    /// A run missed while the app was closed runs once at start.
    #[serde(default)]
    pub catch_up: bool,
    #[serde(default)]
    pub last_run: Option<i64>,
    #[serde(default)]
    pub next_run: Option<i64>,
    #[serde(default)]
    pub history: Vec<Run>,
}

fn yes() -> bool {
    true
}

fn read<T: for<'de> Deserialize<'de>>(dir: &Path, name: &str) -> Result<Vec<T>, String> {
    match std::fs::read_to_string(dir.join(name)) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| trf!("invalid {name}: {e}", "{name} inválido: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(trf!("couldn't read {name}: {e}", "no pude leer {name}: {e}")),
    }
}

pub fn load_bots(dir: &Path) -> Result<Vec<Bot>, String> {
    read(dir, BOTS)
}
pub fn save_bots(dir: &Path, list: &[Bot]) -> Result<(), String> {
    write_json(dir, BOTS, &list)
}
pub fn load_schedules(dir: &Path) -> Result<Vec<Schedule>, String> {
    read(dir, SCHEDULES)
}
pub fn save_schedules(dir: &Path, list: &[Schedule]) -> Result<(), String> {
    write_json(dir, SCHEDULES, &list)
}

pub fn new_id(prefix: &str) -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_micros()).unwrap_or(0);
    format!("{prefix}-{t:x}")
}

/// Which schedules are due at `t`, and what to do with the rest on start.
/// On `start`, a missed run (next_run in the past) runs only with
/// `catch_up`; otherwise it is skipped to the next time.
pub fn due(list: &mut [Schedule], t: i64, start: bool) -> Vec<usize> {
    let mut out = vec![];
    for (i, s) in list.iter_mut().enumerate() {
        if !s.enabled {
            continue;
        }
        match s.next_run {
            None => s.next_run = s.when.next_after(t),
            Some(n) if n <= t => {
                if start && !s.catch_up {
                    s.next_run = s.when.next_after(t);
                } else {
                    out.push(i);
                }
            }
            Some(_) => {}
        }
    }
    out
}

/// Record a run's start.
pub fn record(s: &mut Schedule, run: Run, scheduled: bool) {
    if scheduled {
        s.last_run = Some(run.at);
        s.next_run = s.when.next_after(run.at);
    } else {
        s.last_run = Some(run.at);
    }
    s.history.push(run);
    if s.history.len() > HISTORY {
        s.history.drain(..s.history.len() - HISTORY);
    }
}

/// A tab ended: its exit code goes to the run that started it.
pub fn record_exit(list: &mut [Schedule], tab: &str, code: i32) -> bool {
    for s in list {
        if let Some(r) = s.history.iter_mut().rev().find(|r| r.tab.as_deref() == Some(tab)) {
            if r.code.is_none() && r.error.is_none() {
                r.code = Some(code);
                return true;
            }
            return false;
        }
    }
    false
}

/// A bot by id.
pub fn find_bot(dir: &Path, id: &str) -> Result<Bot, String> {
    load_bots(dir)?.into_iter().find(|x| x.id == id).ok_or_else(|| tr("the bot no longer exists", "el bot ya no existe").into())
}

/// Add or replace a bot (by id; empty id: new). Returns it.
pub fn save_bot(dir: &Path, bot: Bot) -> Result<Bot, String> {
    let mut bot = bot;
    bot.name = bot.name.trim().to_string();
    if bot.name.is_empty() {
        return Err(tr("the bot needs a name", "el bot necesita un nombre").into());
    }
    if bot.agent.is_empty() {
        return Err(tr("choose an agent", "elige un agente").into());
    }
    crate::integrations::split_args(&bot.args)?;
    let mut list = load_bots(dir)?;
    if bot.id.is_empty() {
        bot.id = new_id("bot");
        list.push(bot.clone());
    } else if let Some(x) = list.iter_mut().find(|x| x.id == bot.id) {
        *x = bot.clone();
    } else {
        list.push(bot.clone());
    }
    save_bots(dir, &list)?;
    Ok(bot)
}

pub fn delete_bot(dir: &Path, id: &str) -> Result<(), String> {
    let mut list = load_bots(dir)?;
    list.retain(|x| x.id != id);
    save_bots(dir, &list)
}

/// Add or replace a task (by id; empty id: new). Its next run is computed
/// again from now. Callers that also run tasks serialize this with them.
pub fn save_schedule(dir: &Path, schedule: Schedule) -> Result<Schedule, String> {
    let mut s = schedule;
    s.name = s.name.trim().to_string();
    if s.name.is_empty() {
        return Err(tr("the task needs a name", "la tarea necesita un nombre").into());
    }
    s.when.validate()?;
    match &s.action {
        Action::Bot { bot } if bot.is_empty() => return Err(tr("choose a bot", "elige un bot").into()),
        Action::Command { command } if command.trim().is_empty() => return Err(tr("type a command", "escribe un comando").into()),
        Action::Command { .. } if s.workspace.is_none() => return Err(tr("choose a workspace", "elige un workspace").into()),
        _ => {}
    }
    let mut list = load_schedules(dir)?;
    s.next_run = if s.enabled { s.when.next_after(now()) } else { None };
    if s.id.is_empty() {
        s.id = new_id("task");
        s.history.clear();
        s.last_run = None;
        list.push(s.clone());
    } else if let Some(x) = list.iter_mut().find(|x| x.id == s.id) {
        // History stays with the task.
        s.history = std::mem::take(&mut x.history);
        s.last_run = x.last_run;
        *x = s.clone();
    } else {
        list.push(s.clone());
    }
    save_schedules(dir, &list)?;
    Ok(s)
}

pub fn delete_schedule(dir: &Path, id: &str) -> Result<(), String> {
    let mut list = load_schedules(dir)?;
    list.retain(|x| x.id != id);
    save_schedules(dir, &list)
}

/// Turn a task on (next run from now) or off.
pub fn toggle_schedule(dir: &Path, id: &str, enabled: bool) -> Result<(), String> {
    let mut list = load_schedules(dir)?;
    let s = list.iter_mut().find(|x| x.id == id).ok_or(tr("the task no longer exists", "la tarea ya no existe"))?;
    s.enabled = enabled;
    s.next_run = if enabled { s.when.next_after(now()) } else { None };
    save_schedules(dir, &list)
}

/// What a task with a shell command starts.
pub fn command_start(command: &str) -> Start {
    let launch = Launch::ShellCommand { line: command.to_string(), env: vec![] };
    Start { kind: TabKind::Command, launch: launch.clone(), keep: launch, typed: None, type_delay_ms: 0 }
}

/// The next `n` runs of a schedule (Unix seconds, at most 10), or why not.
pub fn preview(when: &When, n: usize) -> Result<Vec<i64>, String> {
    when.validate()?;
    let mut out = vec![];
    let mut t = now();
    for _ in 0..n.min(10) {
        match when.next_after(t) {
            Some(x) => {
                out.push(x);
                t = x;
            }
            None => break,
        }
    }
    Ok(out)
}

// ── who runs the tasks ──────────────────────────────────────────────────

pub const LOCK: &str = "scheduler.lock";

/// Held by the one app instance (TUI or desktop) that runs due tasks: an
/// `flock` on `scheduler.lock` in deck's config dir. The kernel drops it
/// when the file closes, so a crash or exit frees it.
#[derive(Debug)]
pub struct SchedulerLock {
    _file: std::fs::File,
}

impl SchedulerLock {
    /// Take the lock if nobody holds it; None if another instance does (or
    /// the file can't be opened).
    pub fn try_acquire(dir: &Path) -> Option<SchedulerLock> {
        use std::os::fd::AsRawFd;
        std::fs::create_dir_all(dir).ok()?;
        let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join(LOCK)).ok()?;
        // SAFETY: flock on a descriptor we own; no memory is passed.
        let r = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        (r == 0).then_some(SchedulerLock { _file: file })
    }
}

/// Keep the lock if held, else try to take it; true if this instance runs
/// the tasks now.
pub fn hold_lock(dir: &Path, lock: &mut Option<SchedulerLock>) -> bool {
    if lock.is_none() {
        *lock = SchedulerLock::try_acquire(dir);
    }
    lock.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(when: When) -> Schedule {
        Schedule {
            id: "t1".into(),
            name: "Revisión".into(),
            enabled: true,
            when,
            action: Action::Command { command: "echo hola".into() },
            workspace: Some("/tmp".into()),
            reuse_tab: false,
            catch_up: false,
            last_run: None,
            next_run: None,
            history: vec![],
        }
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("deck-auto-{name}-{}", new_id("x")));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn round_trips() {
        let dir = tmp("rt");
        assert_eq!(load_bots(&dir).unwrap(), vec![]);
        assert_eq!(load_schedules(&dir).unwrap(), vec![]);
        let bots = vec![Bot {
            id: "b1".into(),
            name: "Revisor".into(),
            agent: "claude".into(),
            prompt: "Revisa el diff\ny comenta".into(),
            args: "--model sonnet".into(),
            workspace: Some("/w".into()),
        }];
        save_bots(&dir, &bots).unwrap();
        assert_eq!(load_bots(&dir).unwrap(), bots);
        let mut s = task(When::Cron { expr: "0 9 * * 1-5".into() });
        s.action = Action::Bot { bot: "b1".into() };
        s.history.push(Run { at: 5, manual: true, tab: Some("tab".into()), code: Some(0), error: None });
        let mut s2 = task(When::Every { minutes: 30 });
        s2.id = "t2".into();
        s2.history.push(Run { at: 6, manual: false, tab: None, code: None, error: Some("no daemon".into()) });
        let list = vec![s, s2];
        save_schedules(&dir, &list).unwrap();
        assert_eq!(load_schedules(&dir).unwrap(), list);
        // Old or hand-written files: missing fields take defaults.
        std::fs::write(dir.join(SCHEDULES), r#"[{"id":"a","name":"A","when":{"kind":"daily","at":"08:00"},"action":{"kind":"command","command":"ls"}}]"#).unwrap();
        let l = load_schedules(&dir).unwrap();
        assert!(l[0].enabled && !l[0].catch_up && l[0].history.is_empty());
        std::fs::write(dir.join(BOTS), "[").unwrap();
        assert!(load_bots(&dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn due_and_missed_runs() {
        let t = 1_800_000_000;
        let mut list = vec![task(When::Every { minutes: 10 })];
        // No next run yet: computed, not run.
        assert!(due(&mut list, t, false).is_empty());
        assert_eq!(list[0].next_run, Some(t + 600));
        assert!(due(&mut list, t + 599, false).is_empty());
        assert_eq!(due(&mut list, t + 600, false), [0]);
        record(&mut list[0], Run { at: t + 600, manual: false, tab: Some("x".into()), code: None, error: None }, true);
        assert_eq!((list[0].last_run, list[0].next_run), (Some(t + 600), Some(t + 1200)));

        // Missed while closed: skipped without catch_up…
        list[0].next_run = Some(t - 3600);
        assert!(due(&mut list, t, true).is_empty());
        assert_eq!(list[0].next_run, Some(t + 600));
        // …run once with it.
        list[0].catch_up = true;
        list[0].next_run = Some(t - 3600);
        assert_eq!(due(&mut list, t, true), [0]);

        // Disabled: never.
        list[0].enabled = false;
        assert!(due(&mut list, t + 10_000, false).is_empty());
    }

    #[test]
    fn manual_runs_keep_the_schedule_and_history_is_capped() {
        let mut s = task(When::Every { minutes: 10 });
        s.next_run = Some(123);
        for i in 0..40 {
            record(&mut s, Run { at: i, manual: true, tab: None, code: None, error: None }, false);
        }
        assert_eq!(s.next_run, Some(123));
        assert_eq!(s.history.len(), HISTORY);
        assert_eq!(s.history[0].at, 10);
        assert_eq!(s.last_run, Some(39));
    }

    #[test]
    fn exit_codes_go_to_the_last_run_of_the_tab() {
        let mut a = task(When::Every { minutes: 1 });
        let mut b = task(When::Every { minutes: 1 });
        b.id = "t2".into();
        a.history.push(Run { at: 1, manual: false, tab: Some("tab-a".into()), code: Some(0), error: None });
        a.history.push(Run { at: 2, manual: false, tab: Some("tab-a".into()), code: None, error: None });
        b.history.push(Run { at: 3, manual: false, tab: Some("tab-b".into()), code: None, error: None });
        let mut list = vec![a, b];
        assert!(record_exit(&mut list, "tab-b", 2));
        assert_eq!(list[1].history[0].code, Some(2));
        assert!(record_exit(&mut list, "tab-a", 1));
        assert_eq!((list[0].history[0].code, list[0].history[1].code), (Some(0), Some(1)));
        // Already recorded, or unknown tab: nothing changes.
        assert!(!record_exit(&mut list, "tab-a", 9));
        assert!(!record_exit(&mut list, "otra", 9));
    }

    #[test]
    fn only_one_holder_of_the_scheduler_lock() {
        let dir = tmp("lock");
        let first = SchedulerLock::try_acquire(&dir);
        assert!(first.is_some());
        // A second open of the file (another app) can't take it…
        assert!(SchedulerLock::try_acquire(&dir).is_none());
        let mut other = None;
        assert!(!hold_lock(&dir, &mut other));
        // …until the holder goes away (exit or crash closes the file).
        drop(first);
        assert!(hold_lock(&dir, &mut other));
        assert!(hold_lock(&dir, &mut other), "kept once held");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
