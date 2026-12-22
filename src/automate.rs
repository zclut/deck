//! Hand-added agents, bots and scheduled tasks in the TUI: one screen with
//! three lists (Agents · Bots · Tasks) and their forms, plus running bots
//! and due tasks as tabs. What they are and their files live in
//! `crate::integrations` and `crate::automation`, shared with the desktop
//! app; this module only puts them on screen and starts their tabs.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use ratatui::crossterm::event::{KeyCode, KeyEvent};

use crate::agents::Template;
use crate::app::{App, Effect, Mode, Overlay};
use crate::autoform::{Field, Form, FormKey};
use crate::automation::{self as auto, Action as Act, Bot, Run, Schedule};
use crate::cron::{When, now};
use crate::i18n::tr;
use crate::integrations::{self as integ, Integration, Naming, PromptMode, Start};
use crate::model::{Launch, TabKind, TabStatus, WsRef};
use crate::state::expand_home;

/// What the TUI keeps for this: where the files are, how hooks are
/// passed, and what is pending for tabs it started.
#[derive(Debug, Clone, Default)]
pub struct Auto {
    /// deck's config dir; None (tests) touches no files.
    pub dir: Option<PathBuf>,
    pub claude_settings: Option<PathBuf>,
    pub deck: PathBuf,
    /// Templates before the integrations were added (shell, detected, config).
    pub base_templates: Vec<Template>,
    /// First start of a tab with something else than what it keeps (the
    /// prompt as an argument); main takes it when it spawns the tab.
    pub first_launch: HashMap<String, Launch>,
    /// Text to type into a tab once it runs: (tab, text, not before tick).
    pub typing: Vec<(String, String, u64)>,
    /// Models of each agent program, once read (see `models_want`).
    pub models: HashMap<String, Vec<(String, String)>>,
    /// Agents whose models main should read now.
    pub models_want: Vec<String>,
    models_asked: HashSet<String>,
    /// The scheduler already ran once as the lock holder (missed runs are
    /// decided then).
    pub started: bool,
}

/// The three lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Agents,
    Bots,
    Tasks,
}

impl Pane {
    const ALL: [Pane; 3] = [Pane::Agents, Pane::Bots, Pane::Tasks];

    pub fn title(self) -> &'static str {
        match self {
            Pane::Agents => tr("Agents", "Agentes"),
            Pane::Bots => "Bots",
            Pane::Tasks => tr("Automations", "Automatizaciones"),
        }
    }

    fn index(self) -> usize {
        Pane::ALL.iter().position(|p| *p == self).unwrap_or(0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lists {
    pub pane: Pane,
    pub sel: [usize; 3],
    pub agents: Vec<Integration>,
    /// For each agent: found on PATH.
    pub found: Vec<bool>,
    pub bots: Vec<Bot>,
    pub tasks: Vec<Schedule>,
    /// Problem reading a file.
    pub error: Option<String>,
}

impl Lists {
    pub fn len(&self) -> usize {
        match self.pane {
            Pane::Agents => self.agents.len(),
            Pane::Bots => self.bots.len(),
            Pane::Tasks => self.tasks.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn sel(&self) -> usize {
        self.sel[self.pane.index()]
    }

    fn set_sel(&mut self, i: usize) {
        let n = self.len();
        self.sel[self.pane.index()] = i.min(n.saturating_sub(1));
    }

    /// A bot's name by id.
    pub fn bot_name(&self, id: &str) -> Option<&str> {
        self.bots.iter().find(|b| b.id == id).map(|b| b.name.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum View {
    List,
    /// Editing agent `index` (None: a new one).
    Agent { index: Option<usize>, form: Form },
    Bot { id: String, form: Form },
    Task { id: String, enabled: bool, form: Form, preview: Result<Vec<i64>, String> },
    /// Recent runs of task `task`.
    Runs { task: usize, sel: usize },
    /// Delete the selected item of the pane?
    Confirm { name: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    pub lists: Lists,
    pub view: View,
}

// ── models for the bot form ──────────────────────────────────────────────

/// The flag that picks the model, for agents that have one here.
fn model_flag(program: &str) -> Option<&'static str> {
    match program {
        "claude" => Some("--model"),
        "codex" => Some("-m"),
        _ => None,
    }
}

/// Program name of an integration's command (`/opt/bin/codex` → codex).
fn program(i: &Integration) -> String {
    Path::new(i.command.trim()).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Shown until (or if never) the agent's own list arrives.
fn fallback_models(program: &str) -> Vec<(String, String)> {
    let l: &[(&str, &str)] = match program {
        "claude" => &[
            ("claude-opus-5-6", "Opus 5.6"),
            ("claude-sonnet-5-6", "Sonnet 5.6"),
            ("claude-haiku-5-5", "Haiku 5.5"),
            ("claude-fable-5-2", "Fable 5.2"),
        ],
        "codex" => &[("gpt-5-codex", "GPT-5 Codex"), ("gpt-5", "GPT-5")],
        _ => &[],
    };
    l.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

/// The model picker's options for `program`: default, the agent's list (or
/// the fixed one), Claude's "latest" aliases, and `current` if unknown.
pub fn model_options(program: &str, live: Option<&Vec<(String, String)>>, current: &str) -> Vec<(String, String)> {
    let mut out = vec![(String::new(), tr("default", "por defecto").to_string())];
    match live.filter(|l| !l.is_empty()) {
        Some(l) => out.extend(l.iter().cloned()),
        None => out.extend(fallback_models(program)),
    }
    if program == "claude" {
        for a in ["opus", "sonnet", "haiku"] {
            out.push((a.into(), trf!("{a} (always the latest)", "{a} (siempre la última)")));
        }
    }
    if !current.is_empty() && !out.iter().any(|(v, _)| v == current) {
        out.push((current.into(), current.into()));
    }
    out
}

/// Take `--model X` / `--model=X` (or `-m`) out of `args`: (model, rest).
pub fn split_model(flag: &str, args: &str) -> (String, String) {
    let Ok(mut list) = integ::split_args(args) else { return (String::new(), args.to_string()) };
    let model;
    if let Some(i) = list.iter().position(|a| a == flag)
        && i + 1 < list.len()
    {
        model = list.remove(i + 1);
        list.remove(i);
    } else if let Some(i) = list.iter().position(|a| a.starts_with(&format!("{flag}="))) {
        model = list.remove(i)[flag.len() + 1..].to_string();
    } else {
        return (String::new(), args.trim().to_string());
    }
    (model, list.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" "))
}

/// `flag model` in front of `rest` (nothing for the default model).
pub fn join_model(flag: &str, model: &str, rest: &str) -> String {
    let model = model.trim();
    let head = if model.is_empty() { String::new() } else { format!("{flag} {}", quote(model)) };
    [head, rest.trim().to_string()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
}

fn quote(a: &str) -> String {
    if !a.is_empty() && a.chars().all(|c| c.is_ascii_alphanumeric() || "@%+=:,./-_".contains(c)) {
        a.to_string()
    } else {
        crate::git::shell_quote(a)
    }
}

// ── forms ────────────────────────────────────────────────────────────────

fn prompt_modes() -> Vec<(String, String)> {
    vec![
        ("arg".into(), tr("as the last argument", "como último argumento").into()),
        ("flag".into(), tr("after a flag", "tras un flag").into()),
        ("type".into(), tr("typed once it starts", "tecleado al arrancar").into()),
        ("none".into(), tr("takes no prompt", "no recibe prompt").into()),
    ]
}

fn mode_value(m: PromptMode) -> &'static str {
    match m {
        PromptMode::Arg => "arg",
        PromptMode::Flag => "flag",
        PromptMode::Type => "type",
        PromptMode::None => "none",
    }
}

pub fn agent_form(i: &Integration) -> Form {
    let mut f = Form::new(vec![
        Field::text("name", tr("Name", "Nombre"), &i.name),
        Field::text("command", tr("Command", "Comando"), &i.command),
        Field::text("args", tr("Arguments", "Argumentos"), &i.args),
        Field::pick("prompt", tr("Prompt", "Prompt"), prompt_modes(), mode_value(i.prompt)),
        Field::text("flag", tr("Prompt flag", "Flag del prompt"), &i.prompt_flag),
    ]);
    sync_agent_form(&mut f);
    f
}

fn sync_agent_form(f: &mut Form) {
    let flag = f.value("prompt") == "flag";
    f.show("flag", flag);
    f.fix_focus();
}

/// The agent being edited, from the form (on top of `base`).
pub fn agent_from_form(f: &Form, base: &Integration) -> Integration {
    Integration {
        name: f.value("name").trim().to_string(),
        command: f.value("command").trim().to_string(),
        args: f.value("args").trim().to_string(),
        prompt: match f.value("prompt").as_str() {
            "flag" => PromptMode::Flag,
            "type" => PromptMode::Type,
            "none" => PromptMode::None,
            _ => PromptMode::Arg,
        },
        prompt_flag: f.value("flag").trim().to_string(),
        ..base.clone()
    }
}

/// Every workspace: (path, "project › branch").
fn workspace_options(app: &App) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (pi, p) in app.projects.iter().enumerate() {
        for r in p.workspaces(pi) {
            let w = app.workspace(r);
            let folder = &p.folders[r.folder].name;
            let place = if *folder == p.name { format!("{} › {}", p.name, w.branch()) } else { format!("{} › {folder} › {}", p.name, w.branch()) };
            out.push((w.path.to_string_lossy().into_owned(), place));
        }
    }
    out
}

/// A path we have no workspace for still shows (and stays chosen).
fn with_path(mut list: Vec<(String, String)>, path: &str) -> Vec<(String, String)> {
    if !path.is_empty() && !list.iter().any(|(v, _)| v == path) {
        list.push((path.into(), trf!("{path} (not in deck)", "{path} (no está en deck)")));
    }
    list
}

impl App {
    /// The agents a bot can use: installed ones and the bot's own.
    fn bot_agents(&self, lists: &Lists, current: &str) -> Vec<(String, String)> {
        lists
            .agents
            .iter()
            .zip(&lists.found)
            .filter(|(i, found)| **found || i.id == current)
            .map(|(i, _)| (i.id.clone(), i.name.clone()))
            .collect()
    }

    pub(crate) fn bot_form(&mut self, lists: &Lists, b: &Bot) -> Form {
        let agents = self.bot_agents(lists, &b.agent);
        let agent = if b.agent.is_empty() { agents.first().map(|a| a.0.clone()).unwrap_or_default() } else { b.agent.clone() };
        let mut ws = vec![(String::new(), tr("the workspace in view", "el workspace a la vista").to_string())];
        let path = b.workspace.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        ws.extend(workspace_options(self));
        let mut f = Form::new(vec![
            Field::text("name", tr("Name", "Nombre"), &b.name),
            Field::pick("agent", tr("Agent", "Agente"), agents, &agent),
            Field::pick("model", tr("Model", "Modelo"), vec![], ""),
            Field::pick("ws", "Workspace", with_path(ws, &path), &path),
            Field::multi("prompt", "Prompt", &b.prompt),
            Field::text("args", tr("Arguments", "Argumentos"), &b.args),
        ]);
        // The model lives in the arguments; the form shows it apart.
        let prog = lists.agents.iter().find(|i| i.id == agent).map(program).unwrap_or_default();
        if let Some(flag) = model_flag(&prog) {
            let (model, rest) = split_model(flag, &b.args);
            f.set_value("args", &rest);
            f.set_options("model", model_options(&prog, self.auto.models.get(&prog), &model));
            f.set_value("model", &model);
        }
        self.sync_bot_form(lists, &mut f, None);
        f
    }

    /// After a change: the model picker follows the agent. `before`: the
    /// agent it had (its model moves back into the arguments if the new
    /// one has no picker).
    fn sync_bot_form(&mut self, lists: &Lists, f: &mut Form, before: Option<&str>) {
        let prog_of = |id: &str| lists.agents.iter().find(|i| i.id == id).map(program).unwrap_or_default();
        let prog = prog_of(&f.value("agent"));
        if let Some(old) = before.map(prog_of)
            && old != prog
        {
            let model = f.value("model");
            if let Some(flag) = model_flag(&old) {
                let args = join_model(flag, &model, &f.value("args"));
                f.set_value("args", &args);
            }
            f.set_options("model", vec![]);
            if let Some(flag) = model_flag(&prog) {
                let (model, rest) = split_model(flag, &f.value("args"));
                f.set_value("args", &rest);
                f.set_options("model", model_options(&prog, self.auto.models.get(&prog), &model));
                f.set_value("model", &model);
            }
        }
        let has = model_flag(&prog).is_some();
        if has {
            self.want_models(&prog);
            let cur = f.value("model");
            f.set_options("model", model_options(&prog, self.auto.models.get(&prog), &cur));
        }
        f.show("model", has);
        f.fix_focus();
    }

    /// Ask main to read an agent's models, once per run.
    fn want_models(&mut self, prog: &str) {
        if self.auto.dir.is_some() && self.auto.models_asked.insert(prog.to_string()) {
            self.auto.models_want.push(prog.to_string());
        }
    }

    /// An agent's models arrived (empty or failed: the fixed list stays,
    /// and they are asked again next time).
    pub fn models_arrived(&mut self, prog: &str, list: Result<Vec<(String, String)>, String>) {
        match list {
            Ok(l) if !l.is_empty() => {
                self.auto.models.insert(prog.to_string(), l);
            }
            _ => {
                self.auto.models_asked.remove(prog);
                return;
            }
        }
        if let Overlay::Auto(s) = &mut self.overlay
            && let View::Bot { form, .. } = &mut s.view
        {
            let lists = s.lists.clone();
            let mut f = form.clone();
            self.sync_bot_form(&lists, &mut f, None);
            if let Overlay::Auto(s) = &mut self.overlay
                && let View::Bot { form, .. } = &mut s.view
            {
                *form = f;
            }
        }
    }
}

/// The bot from the form (on top of `base`).
pub fn bot_from_form(lists: &Lists, f: &Form, base: &Bot) -> Bot {
    let agent = f.value("agent");
    let prog = lists.agents.iter().find(|i| i.id == agent).map(program).unwrap_or_default();
    let args = match model_flag(&prog) {
        Some(flag) => join_model(flag, &f.value("model"), &f.value("args")),
        None => f.value("args").trim().to_string(),
    };
    let ws = f.value("ws");
    Bot {
        name: f.value("name"),
        agent,
        prompt: f.value("prompt"),
        args,
        workspace: (!ws.is_empty()).then(|| PathBuf::from(ws)),
        ..base.clone()
    }
}

fn schedule_kinds() -> Vec<(String, String)> {
    vec![
        ("minutes".into(), tr("every N minutes", "cada N minutos").into()),
        ("hours".into(), tr("every N hours", "cada N horas").into()),
        ("daily".into(), tr("every day at", "cada día a las").into()),
        ("weekdays".into(), tr("Mon–Fri at", "L-V a las").into()),
        ("cron".into(), "cron".into()),
    ]
}

fn yes_no() -> Vec<(String, String)> {
    vec![("no".into(), tr("no", "no").into()), ("yes".into(), tr("yes", "sí").into())]
}

impl App {
    pub(crate) fn task_form(&self, lists: &Lists, s: &Schedule) -> Form {
        let (kind, bot, command) = match &s.action {
            Act::Bot { bot } => ("bot", bot.clone(), String::new()),
            Act::Command { command } => ("command", String::new(), command.clone()),
        };
        let bot = if bot.is_empty() { lists.bots.first().map(|b| b.id.clone()).unwrap_or_default() } else { bot };
        let (when, n, at, expr) = match &s.when {
            When::Every { minutes } if minutes % 60 == 0 => ("hours", (minutes / 60).to_string(), "09:00".to_string(), "0 9 * * 1-5".to_string()),
            When::Every { minutes } => ("minutes", minutes.to_string(), "09:00".into(), "0 9 * * 1-5".into()),
            When::Daily { at } => ("daily", "30".into(), at.clone(), "0 9 * * 1-5".into()),
            When::Weekdays { at } => ("weekdays", "30".into(), at.clone(), "0 9 * * 1-5".into()),
            When::Cron { expr } => ("cron", "30".into(), "09:00".into(), expr.clone()),
        };
        let path = s.workspace.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let mut f = Form::new(vec![
            Field::text("name", tr("Name (also the tab's)", "Nombre (también el de la tab)"), &s.name),
            Field::pick(
                "kind",
                tr("Runs", "Ejecuta"),
                vec![("bot".into(), tr("a bot", "un bot").into()), ("command".into(), tr("a command", "un comando").into())],
                kind,
            ),
            Field::pick("bot", "Bot", lists.bots.iter().map(|b| (b.id.clone(), b.name.clone())).collect(), &bot),
            Field::text("command", tr("Command", "Comando"), &command),
            Field::pick("ws", "Workspace", vec![], &path),
            Field::pick("when", tr("When", "Cuándo"), schedule_kinds(), when),
            Field::text("n", "N", &n),
            Field::text("at", tr("Time (HH:MM)", "Hora (HH:MM)"), &at),
            Field::text("expr", tr("Cron (min hour day month weekday)", "Cron (min hora día mes díasemana)"), &expr),
            Field::pick("reuse", tr("Reuse its tab", "Reusar su tab"), yes_no(), if s.reuse_tab { "yes" } else { "no" }),
            Field::pick("catch_up", tr("Run if missed while closed", "Ejecutar si se perdió estando cerrado"), yes_no(), if s.catch_up { "yes" } else { "no" }),
        ]);
        let mut ws = workspace_options(self);
        if kind == "bot" {
            ws.insert(0, (String::new(), tr("the bot's own", "el del bot").into()));
        }
        f.set_options("ws", with_path(ws, &path));
        f.set_value("ws", &path);
        self.sync_task_form(&mut f);
        f
    }

    fn sync_task_form(&self, f: &mut Form) {
        let bot = f.value("kind") == "bot";
        f.show("bot", bot);
        f.show("command", !bot);
        // "The bot's own" workspace only makes sense for a bot.
        let mut ws = workspace_options(self);
        if bot {
            ws.insert(0, (String::new(), tr("the bot's own", "el del bot").into()));
        }
        let cur = f.value("ws");
        f.set_options("ws", with_path(ws, &cur));
        let when = f.value("when");
        f.show("n", when == "minutes" || when == "hours");
        f.show("at", when == "daily" || when == "weekdays");
        f.show("expr", when == "cron");
        f.fix_focus();
    }
}

/// The schedule in the form, or what is wrong with it.
pub fn when_from_form(f: &Form) -> Result<When, String> {
    let n = || -> Result<u32, String> {
        f.value("n").trim().parse::<u32>().ok().filter(|n| *n > 0).ok_or_else(|| tr("N must be a whole number above 0", "N debe ser un número entero mayor que 0").into())
    };
    let when = match f.value("when").as_str() {
        "minutes" => When::Every { minutes: n()? },
        "hours" => When::Every { minutes: n()?.saturating_mul(60) },
        "daily" => When::Daily { at: f.value("at").trim().to_string() },
        "weekdays" => When::Weekdays { at: f.value("at").trim().to_string() },
        _ => When::Cron { expr: f.value("expr").trim().to_string() },
    };
    when.validate()?;
    Ok(when)
}

/// The task from the form (on top of `base`).
pub fn task_from_form(f: &Form, base: &Schedule) -> Result<Schedule, String> {
    let action = if f.value("kind") == "bot" { Act::Bot { bot: f.value("bot") } } else { Act::Command { command: f.value("command").trim().to_string() } };
    let ws = f.value("ws");
    Ok(Schedule {
        name: f.value("name"),
        action,
        workspace: (!ws.is_empty()).then(|| PathBuf::from(ws)),
        when: when_from_form(f)?,
        reuse_tab: f.value("reuse") == "yes",
        catch_up: f.value("catch_up") == "yes",
        ..base.clone()
    })
}

fn preview_of(f: &Form) -> Result<Vec<i64>, String> {
    when_from_form(f).and_then(|w| auto::preview(&w, 3))
}

/// How a schedule reads in a list.
pub fn describe(w: &When) -> String {
    match w {
        When::Every { minutes } if minutes % 60 == 0 => trf!("every {} h", "cada {} h", minutes / 60),
        When::Every { minutes } => trf!("every {minutes} min", "cada {minutes} min"),
        When::Daily { at } => trf!("daily at {at}", "cada día a las {at}"),
        When::Weekdays { at } => trf!("Mon–Fri at {at}", "L-V a las {at}"),
        When::Cron { expr } => format!("cron {expr}"),
    }
}

/// A time as "14:05", "tomorrow 09:00" or "24/12 09:00".
pub fn when_text(t: i64, now: i64) -> String {
    let (c, today) = (crate::cron::local(t), crate::cron::local(now));
    let tomorrow = crate::cron::local(now + 86_400);
    let hm = format!("{:02}:{:02}", c.hour, c.minute);
    let day = |x: &crate::cron::Civil| (x.year, x.month, x.day);
    if day(&c) == day(&today) {
        hm
    } else if day(&c) == day(&tomorrow) {
        trf!("tomorrow {hm}", "mañana {hm}")
    } else {
        format!("{:02}/{:02} {hm}", c.day, c.month)
    }
}

/// A run's result: (ok, text). None while it runs.
pub fn run_result(r: &Run) -> (Option<bool>, String) {
    match (&r.error, r.code) {
        (Some(e), _) => (Some(false), e.clone()),
        (None, None) => (None, tr("running", "en curso").into()),
        (None, Some(0)) => (Some(true), tr("exit 0", "código 0").into()),
        (None, Some(c)) => (Some(false), trf!("exit {c}", "código {c}")),
    }
}

// ── the screen ───────────────────────────────────────────────────────────

impl App {
    fn load_lists(&self, pane: Pane) -> Lists {
        let path = std::env::var("PATH").unwrap_or_default();
        let mut lists = Lists { pane, sel: [0; 3], agents: vec![], found: vec![], bots: vec![], tasks: vec![], error: None };
        let Some(dir) = &self.auto.dir else { return lists };
        match integ::load(dir) {
            Ok(a) => lists.agents = a,
            Err(e) => lists.error = Some(e),
        }
        lists.found = lists.agents.iter().map(|i| integ::resolve(&i.command, &path).is_some()).collect();
        match auto::load_bots(dir) {
            Ok(b) => lists.bots = b,
            Err(e) => lists.error = Some(e),
        }
        match auto::load_schedules(dir) {
            Ok(t) => lists.tasks = t,
            Err(e) => lists.error = Some(e),
        }
        lists
    }

    /// Open the screen on `pane`.
    pub fn open_automation(&mut self, pane: Pane) {
        let lists = self.load_lists(pane);
        self.keys.pending = false;
        self.overlay = Overlay::Auto(Box::new(Screen { lists, view: View::List }));
    }

    /// Re-read the files, keeping the pane and cursors.
    fn reload(&self, old: &Lists) -> Lists {
        let mut l = self.load_lists(old.pane);
        l.sel = old.sel;
        for p in Pane::ALL {
            let pane = l.pane;
            l.pane = p;
            let s = l.sel();
            l.set_sel(s);
            l.pane = pane;
        }
        l
    }

    pub(crate) fn auto_key(&mut self, mut s: Box<Screen>, key: KeyEvent) {
        let view = std::mem::replace(&mut s.view, View::List);
        s.view = match view {
            View::List => match self.list_key(&mut s, key) {
                Some(v) => v,
                None => return, // closed
            },
            View::Agent { index, mut form } => match form.handle(&key) {
                FormKey::Cancel => View::List,
                FormKey::Submit => match self.save_agent(&mut s.lists, index, &form) {
                    Ok(()) => View::List,
                    Err(e) => {
                        form.error = Some(e);
                        View::Agent { index, form }
                    }
                },
                FormKey::Changed => {
                    sync_agent_form(&mut form);
                    View::Agent { index, form }
                }
                FormKey::Moved => View::Agent { index, form },
            },
            View::Bot { id, mut form } => {
                let before = form.value("agent");
                match form.handle(&key) {
                    FormKey::Cancel => View::List,
                    FormKey::Submit => {
                        let base = s.lists.bots.iter().find(|b| b.id == id).cloned().unwrap_or_default();
                        let bot = bot_from_form(&s.lists, &form, &base);
                        match self.auto.dir.clone().ok_or_else(String::new).and_then(|d| auto::save_bot(&d, bot)) {
                            Ok(saved) => {
                                s.lists = self.reload(&s.lists);
                                if let Some(i) = s.lists.bots.iter().position(|b| b.id == saved.id) {
                                    s.lists.sel[Pane::Bots.index()] = i;
                                }
                                View::List
                            }
                            Err(e) => {
                                form.error = Some(e);
                                View::Bot { id, form }
                            }
                        }
                    }
                    FormKey::Changed => {
                        let lists = s.lists.clone();
                        self.sync_bot_form(&lists, &mut form, Some(&before));
                        View::Bot { id, form }
                    }
                    FormKey::Moved => View::Bot { id, form },
                }
            }
            View::Task { id, enabled, mut form, preview } => match form.handle(&key) {
                FormKey::Cancel => View::List,
                FormKey::Submit => {
                    let base = s.lists.tasks.iter().find(|t| t.id == id).cloned().unwrap_or_else(|| blank_task(enabled));
                    let saved = task_from_form(&form, &base)
                        .and_then(|t| self.auto.dir.clone().ok_or_else(String::new).and_then(|d| auto::save_schedule(&d, t)));
                    match saved {
                        Ok(saved) => {
                            s.lists = self.reload(&s.lists);
                            if let Some(i) = s.lists.tasks.iter().position(|t| t.id == saved.id) {
                                s.lists.sel[Pane::Tasks.index()] = i;
                            }
                            View::List
                        }
                        Err(e) => {
                            form.error = Some(e);
                            View::Task { id, enabled, form, preview }
                        }
                    }
                }
                FormKey::Changed => {
                    self.sync_task_form(&mut form);
                    let preview = preview_of(&form);
                    View::Task { id, enabled, form, preview }
                }
                FormKey::Moved => View::Task { id, enabled, form, preview },
            },
            View::Runs { task, mut sel } => {
                let n = s.lists.tasks.get(task).map_or(0, |t| t.history.len());
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => View::List,
                    KeyCode::Up | KeyCode::Char('k') => {
                        sel = sel.saturating_sub(1);
                        View::Runs { task, sel }
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        sel = (sel + 1).min(n.saturating_sub(1));
                        View::Runs { task, sel }
                    }
                    KeyCode::Enter => {
                        // Newest first: go to the run's tab.
                        let tab = s.lists.tasks.get(task).and_then(|t| t.history.iter().rev().nth(sel)).and_then(|r| r.tab.clone());
                        match tab {
                            Some(id) if self.go_to_tab(&id) => return,
                            Some(_) => self.say(tr("that tab is closed", "esa tab ya está cerrada")),
                            None => {}
                        }
                        View::Runs { task, sel }
                    }
                    _ => View::Runs { task, sel },
                }
            }
            View::Confirm { name } => match key.code {
                KeyCode::Char('y') | KeyCode::Enter => {
                    if let Err(e) = self.delete_selected(&s.lists) {
                        self.say(e);
                    }
                    s.lists = self.reload(&s.lists);
                    View::List
                }
                KeyCode::Char('n') | KeyCode::Esc => View::List,
                _ => View::Confirm { name },
            },
        };
        self.overlay = Overlay::Auto(s);
    }

    /// A key on the lists; None closes the screen.
    fn list_key(&mut self, s: &mut Screen, key: KeyEvent) -> Option<View> {
        let l = &mut s.lists;
        let i = l.sel();
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => return None,
            KeyCode::Tab | KeyCode::Right | KeyCode::Char('l') => l.pane = Pane::ALL[(l.pane.index() + 1) % 3],
            KeyCode::BackTab | KeyCode::Left | KeyCode::Char('h') => l.pane = Pane::ALL[(l.pane.index() + 2) % 3],
            KeyCode::Char(c @ '1'..='3') => l.pane = Pane::ALL[c as usize - '1' as usize],
            KeyCode::Up | KeyCode::Char('k') => l.set_sel(i.saturating_sub(1)),
            KeyCode::Down | KeyCode::Char('j') => l.set_sel(i + 1),
            KeyCode::Char('n') => return Some(self.new_item(s)),
            KeyCode::Enter | KeyCode::Char('e') if !l.is_empty() => return Some(self.edit_item(s)),
            KeyCode::Char('d') | KeyCode::Delete if !l.is_empty() => {
                let name = match l.pane {
                    Pane::Agents => l.agents[i].name.clone(),
                    Pane::Bots => l.bots[i].name.clone(),
                    Pane::Tasks => l.tasks[i].name.clone(),
                };
                return Some(View::Confirm { name });
            }
            KeyCode::Char('r') if !l.is_empty() => match l.pane {
                Pane::Agents => {
                    let a = l.agents[i].clone();
                    self.agent_tab(&a);
                    return None;
                }
                Pane::Bots => {
                    let id = l.bots[i].id.clone();
                    return if self.run_bot_now(&id) { None } else { Some(View::List) };
                }
                Pane::Tasks => {
                    let id = l.tasks[i].id.clone();
                    let ok = self.run_task_now(&id);
                    s.lists = self.reload(&s.lists);
                    return if ok { None } else { Some(View::List) };
                }
            },
            KeyCode::Char(' ') if l.pane == Pane::Tasks && !l.is_empty() => {
                let t = &l.tasks[i];
                let (id, on) = (t.id.clone(), !t.enabled);
                if let Some(dir) = &self.auto.dir
                    && let Err(e) = auto::toggle_schedule(dir, &id, on)
                {
                    self.say(e);
                }
                s.lists = self.reload(&s.lists);
            }
            KeyCode::Char('H') if l.pane == Pane::Tasks && !l.is_empty() => return Some(View::Runs { task: i, sel: 0 }),
            _ => {}
        }
        Some(View::List)
    }

    fn new_item(&mut self, s: &Screen) -> View {
        match s.lists.pane {
            Pane::Agents => View::Agent { index: None, form: agent_form(&Integration::default()) },
            Pane::Bots => {
                let bot = Bot::default();
                View::Bot { id: String::new(), form: self.bot_form(&s.lists, &bot) }
            }
            Pane::Tasks => {
                let mut t = blank_task(true);
                t.action = match s.lists.bots.first() {
                    Some(b) => Act::Bot { bot: b.id.clone() },
                    None => Act::Command { command: String::new() },
                };
                t.workspace = match t.action {
                    Act::Command { .. } => Some(self.active_ws().path.clone()),
                    Act::Bot { .. } => None,
                };
                let form = self.task_form(&s.lists, &t);
                let preview = preview_of(&form);
                View::Task { id: String::new(), enabled: true, form, preview }
            }
        }
    }

    fn edit_item(&mut self, s: &Screen) -> View {
        let i = s.lists.sel();
        match s.lists.pane {
            Pane::Agents => View::Agent { index: Some(i), form: agent_form(&s.lists.agents[i]) },
            Pane::Bots => {
                let bot = s.lists.bots[i].clone();
                View::Bot { id: bot.id.clone(), form: self.bot_form(&s.lists, &bot) }
            }
            Pane::Tasks => {
                let t = &s.lists.tasks[i];
                let form = self.task_form(&s.lists, t);
                let preview = preview_of(&form);
                View::Task { id: t.id.clone(), enabled: t.enabled, form, preview }
            }
        }
    }

    fn save_agent(&mut self, lists: &mut Lists, index: Option<usize>, form: &Form) -> Result<(), String> {
        let dir = self.auto.dir.clone().ok_or_else(String::new)?;
        let mut list = lists.agents.clone();
        let base = index.and_then(|i| list.get(i).cloned()).unwrap_or_default();
        let a = agent_from_form(form, &base);
        if a.command.is_empty() {
            return Err(tr("type the command that starts it", "escribe el comando que lo arranca").into());
        }
        match index {
            Some(i) if i < list.len() => list[i] = a,
            _ => list.push(a),
        }
        integ::check(&mut list)?;
        integ::save(&dir, &list)?;
        *lists = self.reload(lists);
        if index.is_none() {
            lists.sel[Pane::Agents.index()] = lists.agents.len().saturating_sub(1);
        }
        self.refresh_templates();
        Ok(())
    }

    fn delete_selected(&mut self, l: &Lists) -> Result<(), String> {
        let dir = self.auto.dir.clone().ok_or_else(String::new)?;
        let i = l.sel();
        match l.pane {
            Pane::Agents => {
                let mut list = l.agents.clone();
                if i < list.len() {
                    list.remove(i);
                }
                integ::save(&dir, &list)?;
                self.refresh_templates();
                Ok(())
            }
            Pane::Bots => auto::delete_bot(&dir, &l.bots[i].id),
            Pane::Tasks => auto::delete_schedule(&dir, &l.tasks[i].id),
        }
    }

    // ── templates ────────────────────────────────────────────────────────

    /// Hook arguments for a launch (claude's `--settings`, codex's notify).
    fn hook_args(&self) -> impl Fn(&TabKind, &Launch) -> (Vec<String>, Vec<String>) + '_ {
        move |kind, launch| {
            let tab = integ::blank_tab(String::new(), String::new(), kind.clone(), launch.clone());
            let (before, after, _) = crate::hooks::agent_args(&tab, self.auto.claude_settings.as_deref(), &self.auto.deck);
            (before, after)
        }
    }

    /// The "new tab" templates: the base ones plus every installed agent
    /// from `agents.json` that isn't already one of them.
    pub fn refresh_templates(&mut self) {
        let mut out = self.auto.base_templates.clone();
        if let Some(dir) = &self.auto.dir {
            let path = std::env::var("PATH").unwrap_or_default();
            for i in integ::load(dir).unwrap_or_default() {
                if integ::resolve(&i.command, &path).is_none() {
                    continue;
                }
                let Ok(s) = integ::start(&i, "", None, self.hook_args()) else { continue };
                if out.iter().any(|t| t.launch == s.launch) {
                    continue;
                }
                out.push(Template { label: i.name.clone(), kind: s.kind, launch: s.launch });
            }
        }
        self.templates = out;
    }

    // ── running ──────────────────────────────────────────────────────────

    fn ws_ref(&self, path: &Path) -> Option<WsRef> {
        let want = expand_home(path);
        self.projects.iter().enumerate().find_map(|(pi, p)| {
            p.workspaces(pi).into_iter().find(|r| {
                let w = &self.workspace(*r).path;
                w == path || expand_home(w) == want
            })
        })
    }

    /// Put a tab for `s` in the workspace at `ws_path` and start it. With
    /// `show` it becomes the visible tab (and starts when drawn); without,
    /// it starts in the background. Returns the tab id.
    pub(crate) fn open_started(&mut self, ws_path: &Path, name: &str, naming: Naming, s: &Start, show: bool) -> Result<String, String> {
        let r = self.ws_ref(ws_path).ok_or_else(|| trf!("workspace {} isn't in deck", "el workspace {} no está en deck", ws_path.display()))?;
        let w = &mut self.projects[r.project].folders[r.folder].workspaces[r.workspace];
        let existing = match naming {
            Naming::Reuse => w.tabs.iter().position(|t| t.name == name),
            Naming::Fresh => None,
        };
        let i = match existing {
            Some(i) => {
                let t = &mut w.tabs[i];
                if t.status == TabStatus::Running {
                    return Err(trf!("“{name}” is still running", "«{name}» sigue en marcha"));
                }
                t.kind = s.kind.clone();
                t.launch = s.keep.clone();
                t.session = None;
                t.status = TabStatus::NotStarted;
                self.effects.push(Effect::Respawn { id: t.id.clone() });
                i
            }
            None => {
                let tab = integ::new_tab(&w.path, &w.tabs, name, s);
                w.tabs.push(tab);
                w.tabs.len() - 1
            }
        };
        let id = w.tabs[i].id.clone();
        if w.tabs.len() == 1 {
            w.active_tab = 0;
        }
        if s.launch != s.keep {
            self.auto.first_launch.insert(id.clone(), s.launch.clone());
        }
        if let Some(text) = &s.typed {
            self.auto.typing.push((id.clone(), text.clone(), self.tick + s.type_delay_ms.div_ceil(100)));
        }
        if show {
            if self.mode == Mode::Scroll {
                self.mode = Mode::Navigation;
            }
            self.select_ws(r);
            let w = &mut self.projects[r.project].folders[r.folder].workspaces[r.workspace];
            w.active_tab = i;
            self.focus = crate::app::Focus::Tree;
            self.mode = Mode::Terminal;
        } else {
            self.effects.push(Effect::Start { id: id.clone() });
        }
        Ok(id)
    }

    /// Show the tab `id` (wherever it is). False if there's no such tab.
    fn go_to_tab(&mut self, id: &str) -> bool {
        let found = self.projects.iter().enumerate().find_map(|(pi, p)| {
            p.workspaces(pi).into_iter().find_map(|r| self.workspace(r).tabs.iter().position(|t| t.id == id).map(|i| (r, i)))
        });
        let Some((r, i)) = found else { return false };
        self.overlay = Overlay::None;
        self.mode = Mode::Navigation;
        self.select_ws(r);
        self.projects[r.project].folders[r.folder].workspaces[r.workspace].active_tab = i;
        true
    }

    fn bot_start(&self, bot: &Bot) -> Result<Start, String> {
        let dir = self.auto.dir.as_deref().ok_or_else(String::new)?;
        let i = integ::find(dir, &bot.agent)?;
        integ::start(&i, &bot.args, Some(&bot.prompt), self.hook_args())
    }

    /// A new tab of an agent in the workspace in view.
    fn agent_tab(&mut self, a: &Integration) {
        let path = self.active_ws().path.clone();
        let r = integ::start(a, "", None, self.hook_args()).and_then(|s| self.open_started(&path, &a.name, Naming::Fresh, &s, true));
        match r {
            Ok(_) => self.overlay = Overlay::None,
            Err(e) => self.say(e),
        }
    }

    /// Run a bot by hand: a new tab in its workspace (or the one in view),
    /// shown. False (and a message) if it could not start.
    pub fn run_bot_now(&mut self, id: &str) -> bool {
        let r = (|| -> Result<String, String> {
            let dir = self.auto.dir.clone().ok_or_else(String::new)?;
            let bot = auto::find_bot(&dir, id)?;
            let ws = bot.workspace.clone().unwrap_or_else(|| self.active_ws().path.clone());
            let s = self.bot_start(&bot)?;
            self.open_started(&ws, &bot.name, Naming::Fresh, &s, true)
        })();
        match r {
            Ok(_) => {
                self.overlay = Overlay::None;
                true
            }
            Err(e) => {
                self.say(e);
                false
            }
        }
    }

    /// Start a task's tab; the run says how it went.
    fn run_schedule(&mut self, s: &Schedule, manual: bool) -> Run {
        let mut run = Run { at: now(), manual, tab: None, code: None, error: None };
        let naming = if s.reuse_tab { Naming::Reuse } else { Naming::Fresh };
        let result = (|| -> Result<String, String> {
            let dir = self.auto.dir.clone().ok_or_else(String::new)?;
            let no_ws = || tr("the task has no workspace", "la tarea no tiene workspace").to_string();
            match &s.action {
                Act::Bot { bot } => {
                    let bot = auto::find_bot(&dir, bot)?;
                    let ws = s.workspace.clone().or(bot.workspace.clone()).ok_or_else(no_ws)?;
                    let st = self.bot_start(&bot)?;
                    self.open_started(&ws, &s.name, naming, &st, manual)
                }
                Act::Command { command } => {
                    let ws = s.workspace.clone().ok_or_else(no_ws)?;
                    self.open_started(&ws, &s.name, naming, &auto::command_start(command), manual)
                }
            }
        })();
        match result {
            Ok(tab) => run.tab = Some(tab),
            Err(e) => run.error = Some(e),
        }
        run
    }

    /// Run a task by hand (its schedule doesn't move).
    pub fn run_task_now(&mut self, id: &str) -> bool {
        let Some(dir) = self.auto.dir.clone() else { return false };
        let mut list = match auto::load_schedules(&dir) {
            Ok(l) => l,
            Err(e) => {
                self.say(e);
                return false;
            }
        };
        let Some(i) = list.iter().position(|x| x.id == id) else { return false };
        let run = self.run_schedule(&list[i].clone(), true);
        let error = run.error.clone();
        auto::record(&mut list[i], run, false);
        if let Err(e) = auto::save_schedules(&dir, &list) {
            self.say(e);
        }
        match error {
            Some(e) => {
                self.say(e);
                false
            }
            None => {
                self.overlay = Overlay::None;
                true
            }
        }
    }

    /// Run the tasks due at `t` (called while this instance holds the
    /// scheduler lock). Their tabs start in the background.
    pub fn run_due(&mut self, t: i64) {
        let Some(dir) = self.auto.dir.clone() else { return };
        let Ok(mut list) = auto::load_schedules(&dir) else { return };
        let before = list.clone();
        let start = !std::mem::replace(&mut self.auto.started, true);
        for i in auto::due(&mut list, t, start) {
            let run = self.run_schedule(&list[i].clone(), false);
            auto::record(&mut list[i], run, true);
        }
        if list != before {
            if let Err(e) = auto::save_schedules(&dir, &list) {
                self.say(e);
            }
            self.refresh_open_lists();
        }
    }

    /// A tab's process ended: its exit code goes to the run that started it.
    pub(crate) fn auto_exited(&mut self, id: &str, code: i32) {
        self.auto.first_launch.remove(id);
        self.auto.typing.retain(|(t, _, _)| t != id);
        let Some(dir) = self.auto.dir.clone() else { return };
        let Ok(mut list) = auto::load_schedules(&dir) else { return };
        if auto::record_exit(&mut list, id, code) {
            let _ = auto::save_schedules(&dir, &list);
            self.refresh_open_lists();
        }
    }

    fn refresh_open_lists(&mut self) {
        if let Overlay::Auto(s) = &self.overlay {
            let lists = self.reload(&s.lists);
            if let Overlay::Auto(s) = &mut self.overlay {
                s.lists = lists;
            }
        }
    }

    /// Every tick: type pending prompts into tabs that are running.
    pub(crate) fn auto_tick(&mut self) {
        if self.auto.typing.is_empty() {
            return;
        }
        let tick = self.tick;
        let mut keep = Vec::new();
        for (id, text, at) in std::mem::take(&mut self.auto.typing) {
            let status = self.find_tab(&id).map(|(_, t)| t.status);
            match status {
                None | Some(TabStatus::Exited(_)) => {}
                Some(TabStatus::Running) if tick >= at => {
                    let enter = text == "\r";
                    self.effects.push(Effect::Write { id: id.clone(), data: text.into_bytes() });
                    // Enter a moment later, as its own key.
                    if !enter {
                        keep.push((id, "\r".to_string(), tick + 2));
                    }
                }
                _ => keep.push((id, text, at)),
            }
        }
        self.auto.typing = keep;
    }

    /// Palette entries: run each bot.
    pub(crate) fn bot_entries(&self) -> Vec<crate::palette::Entry> {
        let Some(dir) = &self.auto.dir else { return vec![] };
        auto::load_bots(dir)
            .unwrap_or_default()
            .into_iter()
            .map(|b| crate::palette::Entry {
                label: trf!("run bot: {}", "ejecutar bot: {}", b.name),
                detail: b.agent.clone(),
                kind: crate::palette::Kind::Action,
                item: crate::palette::Item::Action(crate::input::Action::RunBot(b.id)),
            })
            .collect()
    }
}

fn blank_task(enabled: bool) -> Schedule {
    Schedule {
        id: String::new(),
        name: String::new(),
        enabled,
        when: When::Daily { at: "09:00".into() },
        action: Act::Command { command: String::new() },
        workspace: None,
        reuse_tab: false,
        catch_up: false,
        last_run: None,
        next_run: None,
        history: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake;
    use crate::testutil::TempDir;
    use ratatui::crossterm::event::KeyModifiers;

    fn app(dir: &Path) -> App {
        let mut a = App::new(fake::projects(), fake::side_panel(), crate::agents::templates_from("", |_| false));
        a.auto.dir = Some(dir.to_path_buf());
        a.auto.deck = PathBuf::from("/bin/deck");
        a.auto.base_templates = a.templates.clone();
        a
    }

    fn key(a: &mut App, code: KeyCode) {
        a.on_key(KeyEvent::new(code, KeyModifiers::NONE), false);
    }

    fn typ(a: &mut App, s: &str) {
        for c in s.chars() {
            key(a, KeyCode::Char(c));
        }
    }

    fn screen(a: &App) -> &Screen {
        match &a.overlay {
            Overlay::Auto(s) => s,
            o => panic!("not the automation screen: {o:?}"),
        }
    }

    fn form(a: &App) -> &Form {
        match &screen(a).view {
            View::Agent { form, .. } | View::Bot { form, .. } | View::Task { form, .. } => form,
            v => panic!("no form: {v:?}"),
        }
    }

    /// An executable `name` in `dir`, and PATH pointing there.
    fn fake_bin(dir: &Path, name: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let p = bin.join(name);
        std::fs::write(&p, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[test]
    fn models_live_in_the_arguments() {
        assert_eq!(split_model("--model", "--model opus --verbose"), ("opus".into(), "--verbose".into()));
        assert_eq!(split_model("-m", "-x -m=gpt-5 'a b'"), ("gpt-5".into(), "-x 'a b'".into()));
        assert_eq!(split_model("--model", "--verbose"), ("".into(), "--verbose".into()));
        assert_eq!(join_model("--model", "sonnet", "--verbose"), "--model sonnet --verbose");
        assert_eq!(join_model("-m", "", " -x "), "-x");
        let opts = model_options("claude", None, "claude-old-1");
        assert_eq!(opts[0].0, "");
        assert!(opts.iter().any(|o| o.0 == "claude-opus-5-6"), "fixed list without the live one");
        assert!(opts.iter().any(|o| o.0 == "opus"), "latest aliases");
        assert_eq!(opts.last().unwrap().0, "claude-old-1", "an unknown model stays");
        let live = vec![("gpt-9".to_string(), "GPT 9".to_string())];
        assert_eq!(model_options("codex", Some(&live), "").iter().map(|o| o.0.as_str()).collect::<Vec<_>>(), ["", "gpt-9"]);
    }

    #[test]
    fn schedules_from_the_form() {
        let d = TempDir::new();
        let a = app(&d.0);
        let lists = a.load_lists(Pane::Tasks);
        let mut t = blank_task(true);
        t.when = When::Every { minutes: 120 };
        let mut f = a.task_form(&lists, &t);
        assert_eq!((f.value("when"), f.value("n")), ("hours".into(), "2".into()));
        assert!(f.fields.iter().find(|x| x.key == "at").unwrap().hidden);
        assert_eq!(when_from_form(&f), Ok(When::Every { minutes: 120 }));
        f.set_value("when", "minutes");
        f.set_value("n", "0");
        assert!(when_from_form(&f).is_err());
        f.set_value("when", "weekdays");
        f.set_value("at", "8:30");
        assert_eq!(when_from_form(&f), Ok(When::Weekdays { at: "8:30".into() }));
        assert_eq!(preview_of(&f).unwrap().len(), 3);
        f.set_value("when", "cron");
        f.set_value("expr", "61 * * * *");
        assert!(preview_of(&f).is_err());
        assert_eq!(describe(&When::Every { minutes: 90 }), "every 90 min");
        assert_eq!(describe(&When::Every { minutes: 60 }), "every 1 h");
    }

    #[test]
    fn agents_editor_and_new_tab_menu() {
        let d = TempDir::new();
        let bin = fake_bin(&d.0, "miagente");
        let mut a = app(&d.0);
        a.open_automation(Pane::Agents);
        assert_eq!(screen(&a).lists.agents.len(), integ::presets().len());
        key(&mut a, KeyCode::Char('n'));
        typ(&mut a, "Mi agente");
        key(&mut a, KeyCode::Tab);
        typ(&mut a, &bin.to_string_lossy());
        key(&mut a, KeyCode::Tab);
        typ(&mut a, "--rapido");
        key(&mut a, KeyCode::Tab);
        key(&mut a, KeyCode::Right); // after a flag
        assert!(!form(&a).fields.iter().find(|f| f.key == "flag").unwrap().hidden);
        key(&mut a, KeyCode::Enter);
        assert!(form(&a).error.is_some(), "a flag mode needs the flag");
        key(&mut a, KeyCode::Tab);
        typ(&mut a, "-p");
        key(&mut a, KeyCode::Enter);
        assert_eq!(screen(&a).view, View::List);
        let saved = integ::load(&d.0).unwrap();
        let mine = saved.last().unwrap();
        assert_eq!((mine.id.as_str(), mine.args.as_str(), mine.prompt, mine.prompt_flag.as_str()), ("mi-agente", "--rapido", PromptMode::Flag, "-p"));
        // Found (by its path): offered as a new-tab template.
        let t = a.templates.iter().find(|t| t.label == "Mi agente").expect("in the new tab menu");
        assert_eq!(t.launch, Launch::Program { command: bin.to_string_lossy().into(), args: vec!["--rapido".into()] });
        assert_eq!(t.kind, TabKind::Agent(crate::model::AgentKind::Other("mi-agente".into())));
        // Delete asks first.
        key(&mut a, KeyCode::Char('d'));
        assert!(matches!(screen(&a).view, View::Confirm { .. }));
        key(&mut a, KeyCode::Char('y'));
        assert_eq!(integ::load(&d.0).unwrap().len(), saved.len() - 1);
        assert!(!a.templates.iter().any(|t| t.label == "Mi agente"));
    }

    fn write_agent(dir: &Path, bin: &Path, prompt: PromptMode) {
        let i = Integration { id: "fake".into(), name: "Fake".into(), command: bin.to_string_lossy().into(), prompt, ..Integration::default() };
        integ::save(dir, &[i]).unwrap();
    }

    #[test]
    fn bots_create_run_and_delete() {
        let d = TempDir::new();
        let bin = fake_bin(&d.0, "claude");
        write_agent(&d.0, &bin, PromptMode::Arg);
        let mut a = app(&d.0);
        a.open_automation(Pane::Bots);
        key(&mut a, KeyCode::Char('n'));
        typ(&mut a, "Revisor");
        key(&mut a, KeyCode::Tab); // agent (the only installed one)
        assert_eq!(form(&a).value("agent"), "fake");
        key(&mut a, KeyCode::Tab); // model: claude has one
        assert_eq!(form(&a).focused().unwrap().key, "model");
        key(&mut a, KeyCode::Right);
        assert_eq!(form(&a).value("model"), "claude-opus-5-6");
        key(&mut a, KeyCode::Tab); // workspace: the one in view
        key(&mut a, KeyCode::Tab);
        typ(&mut a, "Revisa");
        a.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT), false);
        typ(&mut a, "el diff");
        key(&mut a, KeyCode::Tab);
        typ(&mut a, "--verbose");
        key(&mut a, KeyCode::Enter);
        let bots = auto::load_bots(&d.0).unwrap();
        assert_eq!(bots.len(), 1);
        let b = &bots[0];
        assert_eq!((b.name.as_str(), b.agent.as_str(), b.prompt.as_str(), b.args.as_str(), b.workspace.clone()), ("Revisor", "fake", "Revisa\nel diff", "--model claude-opus-5-6 --verbose", None));
        // Edit shows the model apart again.
        key(&mut a, KeyCode::Enter);
        assert_eq!((form(&a).value("model"), form(&a).value("args")), ("claude-opus-5-6".into(), "--verbose".into()));
        key(&mut a, KeyCode::Esc);

        // Run: a tab in the workspace in view, shown, with the prompt as
        // its first argument only.
        let before = a.active_ws().tabs.len();
        key(&mut a, KeyCode::Char('r'));
        assert_eq!(a.overlay, Overlay::None);
        assert_eq!(a.active_ws().tabs.len(), before + 1);
        let t = a.active_tab().unwrap().clone();
        assert_eq!((t.name.as_str(), a.mode), ("Revisor", Mode::Terminal));
        let cmd = bin.to_string_lossy().to_string();
        assert_eq!(t.launch, Launch::Program { command: cmd.clone(), args: vec!["--model".into(), "claude-opus-5-6".into(), "--verbose".into()] });
        assert_eq!(
            a.auto.first_launch.get(&t.id),
            Some(&Launch::Program { command: cmd, args: vec!["--model".into(), "claude-opus-5-6".into(), "--verbose".into(), "Revisa\nel diff".into()] })
        );

        // Delete, after asking.
        a.open_automation(Pane::Bots);
        key(&mut a, KeyCode::Char('d'));
        key(&mut a, KeyCode::Char('n'));
        assert_eq!(auto::load_bots(&d.0).unwrap().len(), 1);
        key(&mut a, KeyCode::Char('d'));
        key(&mut a, KeyCode::Char('y'));
        assert!(auto::load_bots(&d.0).unwrap().is_empty());
    }

    #[test]
    fn typed_prompts_wait_for_the_process() {
        let d = TempDir::new();
        let bin = fake_bin(&d.0, "otro");
        write_agent(&d.0, &bin, PromptMode::Type);
        auto::save_bot(&d.0, Bot { name: "B".into(), agent: "fake".into(), prompt: "hola".into(), ..Bot::default() }).unwrap();
        let mut a = app(&d.0);
        let id = auto::load_bots(&d.0).unwrap()[0].id.clone();
        a.apply(crate::input::Action::RunBot(id));
        let tab = a.active_tab().unwrap().id.clone();
        assert!(!a.auto.first_launch.contains_key(&tab), "nothing in the arguments");
        a.effects.clear();
        for _ in 0..40 {
            a.on_tick();
        }
        assert!(a.effects.is_empty(), "not running yet");
        a.on_attached(&tab);
        a.on_tick();
        assert_eq!(a.effects, [Effect::Write { id: tab.clone(), data: b"hola".to_vec() }]);
        a.effects.clear();
        a.on_tick();
        a.on_tick();
        assert_eq!(a.effects, [Effect::Write { id: tab, data: b"\r".to_vec() }]);
        assert!(a.auto.typing.is_empty());
    }

    #[test]
    fn due_tasks_open_tabs_and_record_their_exit() {
        let d = TempDir::new();
        let mut a = app(&d.0);
        let ws = PathBuf::from("~/github/tienda/infra");
        let mut t = blank_task(true);
        t.name = "tests".into();
        t.when = When::Every { minutes: 10 };
        t.action = Act::Command { command: "cargo test".into() };
        t.workspace = Some(ws.clone());
        let t = auto::save_schedule(&d.0, t).unwrap();
        let next = t.next_run.unwrap();

        // First pass: nothing due yet.
        a.run_due(next - 1);
        assert!(a.effects.is_empty());
        // Due: a tab in that workspace, started in the background.
        let shown = a.active_tab().map(|t| t.id.clone());
        a.run_due(next);
        let r = a.ws_ref(&ws).unwrap();
        let tab = a.workspace(r).tabs.last().unwrap().clone();
        assert_eq!((tab.name.as_str(), &tab.kind), ("tests", &TabKind::Command));
        assert_eq!(tab.launch, Launch::ShellCommand { line: "cargo test".into(), env: vec![] });
        assert_eq!(a.effects, [Effect::Start { id: tab.id.clone() }]);
        assert_eq!(a.active_tab().map(|t| t.id.clone()), shown, "the view doesn't move");
        let saved = &auto::load_schedules(&d.0).unwrap()[0];
        assert_eq!(saved.history.len(), 1);
        assert_eq!((saved.history[0].tab.as_deref(), saved.history[0].manual), (Some(tab.id.as_str()), false));
        assert!(saved.last_run.is_some() && saved.next_run.unwrap() >= next);

        // Its exit is recorded.
        a.on_exited(&tab.id, 3);
        assert_eq!(auto::load_schedules(&d.0).unwrap()[0].history[0].code, Some(3));

        // A task for a workspace deck doesn't have records the error.
        let mut bad = blank_task(true);
        bad.name = "fuera".into();
        bad.when = When::Every { minutes: 1 };
        bad.action = Act::Command { command: "ls".into() };
        bad.workspace = Some("/no/existe".into());
        let bad = auto::save_schedule(&d.0, bad).unwrap();
        a.run_due(bad.next_run.unwrap());
        let l = auto::load_schedules(&d.0).unwrap();
        assert!(l[1].history[0].error.as_deref().unwrap().contains("/no/existe"));
    }

    #[test]
    fn tasks_screen_create_toggle_run_and_history() {
        let d = TempDir::new();
        let mut a = app(&d.0);
        a.open_automation(Pane::Tasks);
        key(&mut a, KeyCode::Char('n'));
        typ(&mut a, "lint");
        // No bots: it runs a command, in the workspace in view.
        assert_eq!(form(&a).value("kind"), "command");
        assert_eq!(form(&a).value("ws"), a.active_ws().path.to_string_lossy());
        key(&mut a, KeyCode::Tab);
        key(&mut a, KeyCode::Tab);
        assert_eq!(form(&a).focused().unwrap().key, "command");
        typ(&mut a, "make lint");
        key(&mut a, KeyCode::Tab); // ws
        key(&mut a, KeyCode::Tab); // when: daily → every N minutes
        key(&mut a, KeyCode::Left);
        key(&mut a, KeyCode::Left);
        assert_eq!(form(&a).value("when"), "minutes");
        key(&mut a, KeyCode::Tab);
        key(&mut a, KeyCode::Backspace);
        key(&mut a, KeyCode::Backspace);
        typ(&mut a, "15");
        match &screen(&a).view {
            View::Task { preview: Ok(p), .. } => assert_eq!(p[1] - p[0], 15 * 60),
            v => panic!("{v:?}"),
        }
        key(&mut a, KeyCode::Enter);
        let t = auto::load_schedules(&d.0).unwrap().remove(0);
        assert_eq!((t.name.as_str(), &t.when, &t.action), ("lint", &When::Every { minutes: 15 }, &Act::Command { command: "make lint".into() }));
        // Space turns it off and on.
        key(&mut a, KeyCode::Char(' '));
        assert!(!auto::load_schedules(&d.0).unwrap()[0].enabled);
        key(&mut a, KeyCode::Char(' '));
        assert!(auto::load_schedules(&d.0).unwrap()[0].enabled);
        // Run now: shown, recorded as manual, schedule unchanged.
        let next = auto::load_schedules(&d.0).unwrap()[0].next_run;
        key(&mut a, KeyCode::Char('r'));
        assert_eq!(a.overlay, Overlay::None);
        assert_eq!((a.active_tab().unwrap().name.as_str(), a.mode), ("lint", Mode::Terminal));
        let t = auto::load_schedules(&d.0).unwrap().remove(0);
        assert_eq!((t.history.len(), t.history[0].manual, t.next_run), (1, true, next));
        // Its history; Enter goes to the run's tab.
        let tab = a.active_tab().unwrap().id.clone();
        a.apply(crate::input::Action::GoTab(0));
        a.open_automation(Pane::Tasks);
        key(&mut a, KeyCode::Char('H'));
        assert!(matches!(screen(&a).view, View::Runs { .. }));
        key(&mut a, KeyCode::Enter);
        assert_eq!(a.overlay, Overlay::None);
        assert_eq!(a.active_tab().unwrap().id, tab);
    }
}
