//! The agents / bots / automations screen.

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;

use super::dialogs::{frame, scroll_view, set_cursor};
use super::panels::ellipsize;
use super::{centered, theme};
use crate::app::App;
use crate::autoform::{Form, Input};
use crate::automate::{Lists, Pane, Screen, View, describe, run_result, when_text};
use crate::automation::Action as Act;
use crate::cron::now;
use crate::i18n::tr;

/// Width of a form's labels.
const LABEL_W: usize = 28;
/// Lines a multi-line field shows.
const MULTI_ROWS: usize = 5;

pub fn draw(f: &mut Frame, app: &App, s: &Screen) {
    let area = centered(f.area(), 90, 28);
    f.render_widget(Clear, area);
    let block = frame(tr("agents · bots · automations", "agentes · bots · automatizaciones"), theme::ACCENT);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let w = inner.width as usize;
    let mut lines = vec![tabs_line(&s.lists), Line::raw("")];
    let mut cursor = None;
    match &s.view {
        View::List => list_lines(app, &s.lists, w, inner.height as usize, &mut lines),
        View::Agent { index, form } => {
            let title = if index.is_some() { tr("Edit agent", "Editar agente") } else { tr("New agent", "Nuevo agente") };
            lines.push(Line::styled(title, theme::bold(theme::ACCENT)));
            lines.push(Line::raw(""));
            cursor = form_lines(form, w, &mut lines);
            lines.push(Line::raw(""));
            lines.push(Line::styled(
                tr("The command runs in the workspace; Arguments go first, then the prompt.", "El comando corre en el workspace; primero los Argumentos y luego el prompt."),
                theme::dim(),
            ));
        }
        View::Bot { id, form } => {
            let title = if id.is_empty() { tr("New bot", "Nuevo bot") } else { tr("Edit bot", "Editar bot") };
            lines.push(Line::styled(title, theme::bold(theme::ACCENT)));
            lines.push(Line::raw(""));
            if s.lists.found.iter().all(|f| !f) {
                lines.push(Line::styled(tr("No agent installed: add one in Agents (1).", "No hay agentes instalados: añade uno en Agentes (1)."), theme::fg(theme::WARN)));
            }
            cursor = form_lines(form, w, &mut lines);
        }
        View::Task { id, form, preview, .. } => {
            let title = if id.is_empty() { tr("New task", "Nueva tarea") } else { tr("Edit task", "Editar tarea") };
            lines.push(Line::styled(title, theme::bold(theme::ACCENT)));
            lines.push(Line::raw(""));
            cursor = form_lines(form, w, &mut lines);
            lines.push(Line::raw(""));
            let t = now();
            lines.push(match preview {
                Ok(list) if list.is_empty() => Line::styled(tr("never runs", "nunca se ejecuta"), theme::fg(theme::WARN)),
                Ok(list) => Line::from(vec![
                    Span::styled(tr("next: ", "próximas: "), theme::dim()),
                    Span::styled(list.iter().map(|x| when_text(*x, t)).collect::<Vec<_>>().join(" · "), theme::fg(theme::INFO)),
                ]),
                Err(e) => Line::styled(e.clone(), theme::fg(theme::ERR)),
            });
            lines.push(Line::styled(
                tr("Tasks run while deck (this TUI or the app) is open; one of them runs them.", "Las tareas corren mientras deck (esta TUI o la app) esté abierto; solo uno las ejecuta."),
                theme::dim(),
            ));
        }
        View::Runs { task, sel } => runs_lines(&s.lists, *task, *sel, &mut lines),
        View::Confirm { name } => {
            let what = match s.lists.pane {
                Pane::Agents => tr("agent", "agente"),
                Pane::Bots => "bot",
                Pane::Tasks => tr("task", "tarea"),
            };
            lines.push(Line::from(vec![
                Span::raw(trf!("Delete the {what} ", "¿Borrar el {what} ")),
                Span::styled(format!("«{name}»"), theme::bold(theme::WARN)),
                Span::raw(tr("?", "?")),
            ]));
            lines.push(Line::raw(""));
            lines.push(Line::from(vec![
                Span::styled("y", theme::fg(theme::INFO)),
                Span::styled(tr(" delete   ", " borrar   "), theme::dim()),
                Span::styled("n", theme::fg(theme::INFO)),
                Span::styled(tr(" cancel", " cancelar"), theme::dim()),
            ]));
        }
    }
    let lines: Vec<Line> = lines.into_iter().map(|l| ellipsize(l, w)).collect();
    f.render_widget(Paragraph::new(lines), inner);
    set_cursor(f, inner, cursor);
}

fn tabs_line(l: &Lists) -> Line<'static> {
    let mut spans = vec![];
    for (i, p) in [Pane::Agents, Pane::Bots, Pane::Tasks].into_iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled("  │  ", theme::dim()));
        }
        let n = match p {
            Pane::Agents => l.agents.len(),
            Pane::Bots => l.bots.len(),
            Pane::Tasks => l.tasks.len(),
        };
        let style = if p == l.pane { theme::bold(theme::ACCENT).add_modifier(Modifier::UNDERLINED) } else { theme::dim() };
        spans.push(Span::styled(format!("{} {} ({n})", i + 1, p.title()), style));
    }
    Line::from(spans)
}

/// Rows of a list with the selected one highlighted, scrolled to it.
fn rows(sel: usize, room: usize, rows: Vec<Line<'static>>, lines: &mut Vec<Line<'static>>) {
    let room = room.max(1);
    let first = sel.saturating_sub(room - 1);
    for (i, l) in rows.into_iter().enumerate().skip(first).take(room) {
        lines.push(if i == sel { theme::highlight(l) } else { l });
    }
}

fn cell(s: &str, w: usize) -> String {
    let n = s.chars().count();
    if n > w {
        s.chars().take(w.saturating_sub(1)).collect::<String>() + "…"
    } else {
        format!("{s}{}", " ".repeat(w - n))
    }
}

fn list_lines(app: &App, l: &Lists, w: usize, height: usize, lines: &mut Vec<Line<'static>>) {
    if let Some(e) = &l.error {
        lines.push(Line::styled(e.clone(), theme::fg(theme::ERR)));
    }
    let room = height.saturating_sub(lines.len() + 3);
    let t = now();
    let ws_name = |p: &std::path::Path| {
        app.projects
            .iter()
            .flat_map(|p| &p.folders)
            .flat_map(|f| &f.workspaces)
            .find(|x| x.path == p)
            .map(|x| x.branch().to_string())
            .unwrap_or_else(|| p.display().to_string())
    };
    let (body, empty): (Vec<Line<'static>>, &str) = match l.pane {
        Pane::Agents => (
            l.agents
                .iter()
                .zip(&l.found)
                .map(|(a, found)| {
                    let (mark, style) = if *found { ("✓", theme::fg(theme::OK)) } else { ("✗", theme::dim()) };
                    let cmd = if a.command.is_empty() { tr("(no command)", "(sin comando)").to_string() } else { format!("{} {}", a.command, a.args) };
                    Line::from(vec![
                        Span::styled(format!("{mark} "), style),
                        Span::styled(cell(&a.name, 22), if *found { Style::new() } else { theme::dim() }),
                        Span::styled(cell(cmd.trim(), w.saturating_sub(26)), theme::dim()),
                    ])
                })
                .collect(),
            tr("No agents.", "No hay agentes."),
        ),
        Pane::Bots => (
            l.bots
                .iter()
                .map(|b| {
                    let agent = l.agents.iter().find(|a| a.id == b.agent).map(|a| a.name.clone()).unwrap_or_else(|| b.agent.clone());
                    let ws = b.workspace.as_deref().map(ws_name).unwrap_or_else(|| tr("in view", "a la vista").into());
                    let prompt = b.prompt.lines().next().unwrap_or("").to_string();
                    Line::from(vec![
                        Span::styled(cell(&b.name, 20), theme::bold(theme::ACCENT)),
                        Span::raw(cell(&agent, 16)),
                        Span::styled(cell(&ws, 18), theme::fg(theme::BRANCH)),
                        Span::styled(prompt, theme::dim()),
                    ])
                })
                .collect(),
            tr("No bots yet. n creates one: an agent with a prompt, run with r.", "Aún no hay bots. n crea uno: un agente con un prompt, se ejecuta con r."),
        ),
        Pane::Tasks => (
            l.tasks
                .iter()
                .map(|s| {
                    let (on, style) = if s.enabled { ("●", theme::fg(theme::OK)) } else { ("○", theme::dim()) };
                    let what = match &s.action {
                        Act::Bot { bot } => format!("bot {}", l.bot_name(bot).unwrap_or(tr("(deleted)", "(eliminado)"))),
                        Act::Command { command } => format!("$ {command}"),
                    };
                    let next = match s.next_run.filter(|_| s.enabled) {
                        Some(n) => trf!("next {}", "próx. {}", when_text(n, t)),
                        None => String::new(),
                    };
                    let mut spans = vec![
                        Span::styled(format!("{on} "), style),
                        Span::styled(cell(&s.name, 16), if s.enabled { theme::bold(theme::ACCENT) } else { theme::dim() }),
                        Span::styled(cell(&describe(&s.when), 20), theme::fg(theme::INFO)),
                        Span::styled(cell(&next, 18), theme::dim()),
                    ];
                    if let Some(r) = s.history.last() {
                        let (ok, text) = run_result(r);
                        let c = match ok {
                            Some(true) => theme::OK,
                            Some(false) => theme::ERR,
                            None => theme::WARN,
                        };
                        spans.push(Span::styled(cell(&text, 12), theme::fg(c)));
                    }
                    spans.push(Span::styled(what, theme::dim()));
                    Line::from(spans)
                })
                .collect(),
            tr("No tasks yet. n creates one: a bot or a command on a schedule.", "Aún no hay tareas. n crea una: un bot o un comando con horario."),
        ),
    };
    if body.is_empty() {
        lines.push(Line::styled(empty, theme::dim()));
    } else {
        rows(l.sel(), room, body, lines);
    }
}

fn runs_lines(l: &Lists, task: usize, sel: usize, lines: &mut Vec<Line<'static>>) {
    let Some(s) = l.tasks.get(task) else { return };
    lines.push(Line::from(vec![
        Span::styled(s.name.clone(), theme::bold(theme::ACCENT)),
        Span::styled(trf!(" · recent runs", " · ejecuciones recientes"), theme::dim()),
    ]));
    lines.push(Line::raw(""));
    if s.history.is_empty() {
        lines.push(Line::styled(tr("It hasn't run yet.", "Aún no se ha ejecutado."), theme::dim()));
        return;
    }
    let t = now();
    let body = s
        .history
        .iter()
        .rev()
        .map(|r| {
            let (ok, text) = run_result(r);
            let c = match ok {
                Some(true) => theme::OK,
                Some(false) => theme::ERR,
                None => theme::WARN,
            };
            Line::from(vec![
                Span::raw(cell(&when_text(r.at, t), 14)),
                Span::styled(cell(if r.manual { tr("by hand", "a mano") } else { tr("scheduled", "programada") }, 12), theme::dim()),
                Span::styled(text, theme::fg(c)),
            ])
        })
        .collect();
    rows(sel, 18, body, lines);
}

/// The form's visible fields; returns where the text cursor goes.
fn form_lines(form: &Form, w: usize, lines: &mut Vec<Line<'static>>) -> Option<(u16, u16)> {
    let mut cursor = None;
    let room = w.saturating_sub(LABEL_W + 2);
    for (i, field) in form.fields.iter().enumerate() {
        if field.hidden {
            continue;
        }
        let focused = i == form.focus;
        let label_style = if focused { theme::bold(theme::ACCENT) } else { theme::dim() };
        let label = Span::styled(cell(&field.label, LABEL_W), label_style);
        let bar = Span::styled("▏ ", if focused { theme::fg(theme::ACCENT) } else { theme::dim() });
        match &field.input {
            Input::Text(t) => {
                let (shown, col) = scroll_view(&t.value, t.cursor, room);
                if focused {
                    cursor = Some(((LABEL_W + 2 + col) as u16, lines.len() as u16));
                }
                lines.push(Line::from(vec![label, bar, Span::raw(shown)]));
            }
            Input::Multi(t) => {
                let rows: Vec<&str> = t.value.split('\n').collect();
                let (cl, cc) = t.line_col();
                let first = if focused { cl.saturating_sub(MULTI_ROWS - 1) } else { 0 };
                let shown_rows = if focused { MULTI_ROWS } else { MULTI_ROWS.min(rows.len()) };
                for k in 0..shown_rows {
                    let r = first + k;
                    let head = if k == 0 { label.clone() } else { Span::raw(" ".repeat(LABEL_W)) };
                    let text = rows.get(r).copied().unwrap_or("");
                    let (shown, col) = if focused && r == cl { scroll_view(text, cc, room) } else { scroll_view(text, 0, room) };
                    if focused && r == cl {
                        cursor = Some(((LABEL_W + 2 + col) as u16, lines.len() as u16));
                    }
                    lines.push(Line::from(vec![head, bar.clone(), Span::raw(shown)]));
                }
                if !focused && rows.len() > MULTI_ROWS {
                    lines.push(Line::styled(format!("{}  …", " ".repeat(LABEL_W)), theme::dim()));
                }
            }
            Input::Pick { options, sel } => {
                let text = options.get(*sel).map(|o| o.1.clone()).unwrap_or_else(|| tr("(none)", "(ninguno)").into());
                let style = if focused { theme::bold(theme::INFO) } else { Style::new() };
                let mut spans = vec![label, bar];
                if focused && options.len() > 1 {
                    spans.push(Span::styled("‹ ", theme::fg(theme::ACCENT)));
                    spans.push(Span::styled(text, style));
                    spans.push(Span::styled(" ›", theme::fg(theme::ACCENT)));
                } else {
                    spans.push(Span::styled(text, style));
                }
                lines.push(Line::from(spans));
            }
        }
    }
    if let Some(e) = &form.error {
        lines.push(Line::raw(""));
        lines.push(Line::styled(e.clone(), theme::fg(theme::ERR)));
    }
    // `lines` already holds the header lines, so rows are indexes as is.
    cursor
}

/// Status bar hints.
pub fn hints(s: &Screen) -> Vec<(&'static str, &'static str)> {
    match &s.view {
        View::List => {
            let mut h = vec![("Tab 1-3", tr("list", "lista")), ("n", tr("new", "nuevo")), ("⏎", tr("edit", "editar"))];
            match s.lists.pane {
                Pane::Agents => h.push(("r", tr("open a tab", "abrir tab"))),
                Pane::Bots => h.push(("r", tr("run", "ejecutar"))),
                Pane::Tasks => {
                    h.push(("r", tr("run now", "ejecutar ya")));
                    h.push(("␣", tr("on/off", "on/off")));
                    h.push(("H", tr("runs", "ejecuciones")));
                }
            }
            h.push(("d", tr("delete", "borrar")));
            h.push(("Esc", tr("close", "cerrar")));
            h
        }
        View::Agent { .. } | View::Bot { .. } | View::Task { .. } => vec![
            ("Tab ↑↓", tr("field", "campo")),
            ("← →", tr("choose", "elegir")),
            ("⇧⏎", tr("new line", "nueva línea")),
            ("⏎", tr("save", "guardar")),
            ("Esc", tr("cancel", "cancelar")),
        ],
        View::Runs { .. } => vec![("↑↓", tr("move", "mover")), ("⏎", tr("go to its tab", "ir a su tab")), ("Esc", tr("back", "volver"))],
        View::Confirm { .. } => vec![("y", tr("delete", "borrar")), ("n", tr("cancel", "cancelar"))],
    }
}
