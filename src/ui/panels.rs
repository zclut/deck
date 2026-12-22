//! The four panels: workspace cards, tab bar, terminal and right panel.

use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Padding, Paragraph};
use ratatui::Frame;

use super::{icons, pill, screen, theme};
use crate::app::{App, FileAct, Focus, Hits, Mode, Overlay, Row, Target};
use crate::model::{Activity, Tab, TabStatus, Workspace, WorkspaceKind, WorkspaceSummary, WsRef};
use crate::side::{ChangeSection, GitMark, SideView};
use crate::term::Terminals;

fn panel<'a>(title: Line<'a>, focused: bool, color: Color) -> Block<'a> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(theme::border(focused, color))
        .title(title)
}

/// Scroll offset that keeps `sel` inside a viewport of `height` lines.
fn scroll_for(sel: usize, height: u16) -> u16 {
    let h = height.max(1) as usize;
    sel.saturating_sub(h - 1) as u16
}

/// Record one hit area per visible line of a scrolled list.
fn list_hits(hits: &mut Hits, inner: Rect, scroll: u16, targets: &[Option<Target>]) {
    for (i, t) in targets.iter().enumerate() {
        let Some(t) = t else { continue };
        let Some(row) = (i as u16).checked_sub(scroll).filter(|r| *r < inner.height) else { continue };
        hits.push(Rect::new(inner.x, inner.y + row, inner.width, 1), *t);
    }
}

/// `left` and `right` on one line, `right` flush to `width`.
fn spread<'a>(mut left: Vec<Span<'a>>, right: Vec<Span<'a>>, width: u16) -> Line<'a> {
    let lw: usize = left.iter().map(|s| s.width()).sum();
    let rw: usize = right.iter().map(|s| s.width()).sum();
    let gap = (width as usize).saturating_sub(lw + rw).max(1);
    left.push(Span::raw(" ".repeat(gap)));
    left.extend(right);
    Line::from(left)
}

pub(super) fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(max.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

// ── sidebar ──────────────────────────────────────────────────────────────

fn summary_spans(s: WorkspaceSummary, tick: u64) -> Vec<Span<'static>> {
    if s.waiting {
        vec![Span::styled(icons::waiting(), theme::fg(theme::WARN))]
    } else if s.working > 0 {
        vec![Span::styled(format!("{}{}", theme::spinner(tick), s.working), theme::fg(theme::OK))]
    } else if s.unseen {
        vec![Span::styled(icons::unseen(), theme::fg(theme::WARN))]
    } else if s.failed {
        vec![Span::styled(icons::failed(), theme::fg(theme::ERR))]
    } else if s.running > 0 {
        vec![Span::styled(format!("●{}", s.running), theme::dim())]
    } else {
        vec![]
    }
}

/// "ahora", "3m", "2h" since `then` (ticks of 100 ms).
fn age(now: u64, then: u64) -> String {
    let secs = now.saturating_sub(then) / 10;
    match secs {
        0..60 => crate::i18n::tr("now", "ahora").into(),
        60..3600 => format!("{}m", secs / 60),
        _ => format!("{}h", secs / 3600),
    }
}

/// Second line of a workspace card: one icon per tab, then what happened last.
/// Cut a line to `width` columns, ending in `…` when something was cut.
pub fn ellipsize(line: Line<'static>, width: usize) -> Line<'static> {
    if line.width() <= width || width == 0 {
        return line;
    }
    let mut out = Vec::new();
    let mut used = 0;
    for span in line.spans {
        let w = span.width();
        if used + w < width {
            used += w;
            out.push(span);
            continue;
        }
        let mut text = String::new();
        for c in span.content.chars() {
            let cw = Span::raw(c.to_string()).width();
            if used + cw + 1 > width {
                break;
            }
            used += cw;
            text.push(c);
        }
        text.push('…');
        out.push(Span::styled(text, span.style));
        break;
    }
    Line::from(out)
}

fn card_detail(ws: &Workspace, tick: u64) -> Vec<Span<'static>> {
    if !ws.path.exists() {
        return vec![Span::styled(crate::i18n::tr("missing · X removes it", "no existe · X la quita"), theme::fg(theme::ERR))];
    }
    if ws.tabs.is_empty() {
        return vec![Span::styled(crate::i18n::tr("no tabs · ⏎ creates one", "sin tabs · ⏎ crea una"), theme::dim())];
    }
    let mut spans = Vec::new();
    for t in ws.tabs.iter().take(6) {
        let (icon, color) = icons::tab(&t.kind);
        let style = if t.status == TabStatus::Running { theme::fg(color) } else { theme::dim() };
        spans.push(Span::styled(icon, style));
        spans.push(Span::raw(" "));
    }
    if ws.tabs.len() > 6 {
        spans.push(Span::styled(format!("+{} ", ws.tabs.len() - 6), theme::dim()));
    }
    let failed = ws.tabs.iter().find_map(|t| match t.status {
        TabStatus::Exited(c) if c != 0 => Some((t.name.clone(), c)),
        _ => None,
    });
    let last = ws.tabs.iter().filter_map(|t| t.last_output).max();
    if let Some((name, code)) = failed {
        spans.push(Span::styled(trf!("· {name} exited {code}", "· {name} salió {code}"), theme::fg(theme::ERR)));
    } else if let Some(at) = last {
        spans.push(Span::styled(format!("· {}", age(tick, at)), theme::dim()));
    }
    spans
}

pub fn sidebar(f: &mut Frame, area: Rect, app: &App, hits: &mut Hits) {
    let focused = app.focus == Focus::Tree && app.mode == Mode::Navigation;
    hits.push(area, Target::Sidebar);
    let cursor = app.sidebar_row();

    let title = Line::from(vec![
        Span::raw(" "),
        Span::styled(format!("{} ", icons::project()), theme::fg(theme::BRANCH)),
        Span::styled(crate::i18n::tr("Projects ", "Proyectos "), Style::new().add_modifier(Modifier::BOLD)),
    ]);
    let block = panel(title, focused, theme::ACCENT).padding(Padding::horizontal(1));
    let inner = block.inner(area);
    let width = inner.width;

    let mut lines: Vec<Line> = Vec::new();
    let mut targets: Vec<Option<Target>> = Vec::new();
    let mut selected_line = 0;
    let mut buttons: Vec<(usize, u16, u16, Target)> = Vec::new();
    for (pi, project) in app.projects.iter().enumerate() {
        let list = project.workspaces(pi);
        let here = cursor == Row::Project(pi);
        // A blank line between projects.
        if pi > 0 {
            targets.resize(lines.len(), None);
            targets.push(None);
            lines.push(Line::raw(""));
        }
        if here {
            selected_line = lines.len();
        }
        let arrow = if project.collapsed { "▸" } else { "▾" };
        let mut right = vec![Span::styled(format!("{} ws", list.len()), theme::dim())];
        let remove_x = (here && focused).then_some(());
        if project.collapsed {
            let mut sum = WorkspaceSummary::default();
            for r in &list {
                let s = app.workspace(*r).summary();
                sum.running += s.running;
                sum.working += s.working;
                sum.waiting |= s.waiting;
                sum.unseen |= s.unseen;
                sum.failed |= s.failed;
            }
            let extra = summary_spans(sum, app.tick);
            if !extra.is_empty() {
                right.push(Span::raw(" "));
                right.extend(extra);
            }
        }
        let name_style = if app.active.project == pi {
            theme::bold(theme::ACCENT)
        } else {
            Style::new().add_modifier(Modifier::BOLD)
        };
        let head = spread(
            vec![
                Span::styled(format!("{arrow} "), theme::fg(theme::ACCENT)),
                Span::styled(truncate(&project.name, (width as usize).saturating_sub(10)), name_style),
            ],
            right,
            if remove_x.is_some() { width.saturating_sub(2) } else { width },
        );
        // The selected header gets a × to take the project out.
        let head = if remove_x.is_some() {
            let mut spans = head.spans;
            spans.push(Span::styled(" ×", theme::bold(theme::ERR)));
            Line::from(spans)
        } else {
            head
        };
        if remove_x.is_some() {
            buttons.push((lines.len(), width.saturating_sub(2), 2, Target::ProjectRemove(pi)));
        }
        targets.resize(lines.len(), None);
        targets.push(Some(Target::Project(pi)));
        lines.push(if here && focused { theme::highlight(head) } else { head });
        if project.collapsed {
            continue;
        }
        if project.folders.is_empty() {
            targets.push(Some(Target::Project(pi)));
            lines.push(Line::styled(crate::i18n::tr("  no folders · a adds one", "  sin carpetas · a añade una"), theme::dim()));
        }
        // Folder labels only when there is more than one.
        let labels = project.folders.len() > 1;
        let indent = if labels { "   " } else { "  " };
        for (fi, fo) in project.folders.iter().enumerate() {
            if labels {
                let (icon, color) = icons::lang(fo.lang);
                targets.push(None);
                lines.push(Line::from(vec![
                    Span::raw("  "),
                    Span::styled(format!("{icon} "), theme::fg(color)),
                    Span::styled(fo.name.clone(), theme::dim()),
                ]));
            }
            for (wi, ws) in fo.workspaces.iter().enumerate() {
                let r = WsRef { project: pi, folder: fi, workspace: wi };
                let is_active = r == app.active;
                let name_style = if is_active {
                    theme::bold(theme::ACCENT)
                } else if ws.kind == WorkspaceKind::Main {
                    Style::new()
                } else {
                    Style::new().fg(Color::Gray)
                };
                // indent + icon (2) + gap and summary (4)
                let room = (width as usize).saturating_sub(indent.len() + 6);
                let head = spread(
                    vec![
                        Span::raw(indent),
                        Span::styled(format!("{} ", icons::branch()), theme::fg(theme::BRANCH)),
                        Span::styled(truncate(&ws.name, room), name_style),
                    ],
                    summary_spans(ws.summary(), app.tick),
                    width,
                );
                let sel = cursor == Row::Workspace(r);
                if sel {
                    selected_line = lines.len();
                }
                targets.push(Some(Target::Workspace(r)));
                lines.push(if sel && focused { theme::highlight(head) } else { head });
                // Its tabs / state: always for the active workspace, and for
                // any other with a console open.
                if is_active || ws.summary().running > 0 {
                    let mut detail = vec![Span::raw(format!("{indent}  "))];
                    detail.extend(card_detail(ws, app.tick));
                    let detail = ellipsize(Line::from(detail), width as usize);
                    targets.push(Some(Target::Workspace(r)));
                    lines.push(if sel && focused { theme::highlight(detail) } else { detail });
                }
            }
        }
    }

    let scroll = scroll_for(selected_line, inner.height);
    list_hits(hits, inner, scroll, &targets);
    for (line, x, w, t) in buttons {
        if let Some(row) = (line as u16).checked_sub(scroll).filter(|r| *r < inner.height) {
            hits.push(Rect::new(inner.x + x, inner.y + row, w, 1), t);
        }
    }
    f.render_widget(Paragraph::new(lines).block(block).scroll((scroll, 0)), area);
}

// ── tab bar ──────────────────────────────────────────────────────────────

fn tab_state(t: &Tab, tick: u64) -> Option<Span<'static>> {
    match (t.status, t.activity) {
        (_, Activity::WaitingInput) => Some(Span::styled(icons::waiting(), theme::fg(theme::WARN))),
        (_, Activity::Working) => Some(Span::styled(theme::spinner(tick), theme::fg(theme::OK))),
        (TabStatus::Exited(0), _) => Some(Span::styled(format!("{} 0", icons::done()), theme::fg(theme::OK))),
        (TabStatus::Exited(c), _) => Some(Span::styled(format!("{} {c}", icons::failed()), theme::fg(theme::ERR))),
        (_, Activity::Done) => Some(Span::styled(icons::done(), theme::fg(theme::OK))),
        _ if t.unseen => Some(Span::styled(icons::unseen(), theme::fg(theme::WARN))),
        _ => None,
    }
}

pub fn tabs(f: &mut Frame, area: Rect, app: &App, hits: &mut Hits) {
    let ws = app.active_ws();
    let mut spans = vec![Span::raw(" ")];
    if ws.tabs.is_empty() {
        spans.push(Span::styled(crate::i18n::tr("no tabs · n to create one", "sin tabs · n para crear una"), theme::dim()));
    }
    for (i, t) in ws.tabs.iter().enumerate() {
        let start: usize = spans.iter().map(|s| s.width()).sum();
        let (icon, icolor) = icons::tab(&t.kind);
        let state = tab_state(t, app.tick);
        if i == ws.active_tab {
            let mut label = format!(" {icon} {}", t.name);
            if let Some(s) = &state {
                label.push(' ');
                label.push_str(&s.content);
            }
            label.push(' ');
            let color = if app.mode == Mode::Terminal { theme::OK } else { theme::ACCENT };
            spans.extend(pill(&label, color));
        } else {
            spans.push(Span::styled(format!(" {icon} "), theme::fg(icolor)));
            spans.push(Span::styled(t.name.clone(), Style::new().fg(Color::Gray)));
            if let Some(s) = state {
                spans.push(Span::raw(" "));
                spans.push(s);
            }
            spans.push(Span::raw(" "));
        }
        let end: usize = spans.iter().map(|s| s.width()).sum();
        let x = area.x + start as u16;
        if x < area.right() {
            let w = (end - start) as u16;
            hits.push(Rect::new(x, area.y, w.min(area.right() - x), area.height), Target::Tab(i));
        }
        spans.push(Span::styled(" ", theme::dim()));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

// ── terminal ─────────────────────────────────────────────────────────────

/// Block around the terminal. Shared with `terminal_size` so the PTY gets
/// exactly the inner area.
pub fn terminal_block(app: &App, bordered: bool) -> Block<'static> {
    if !bordered {
        return Block::new().padding(Padding::horizontal(2));
    }
    let ws = app.active_ws();
    let focused = matches!(app.mode, Mode::Terminal | Mode::Scroll);
    let color = if app.mode == Mode::Scroll { theme::WARN } else { theme::OK };
    let mut block = panel(Line::raw(""), focused, color).padding(Padding::horizontal(1));
    if let Some(tab) = ws.active() {
        let (icon, color) = icons::tab(&tab.kind);
        block = block.title(Line::from(vec![
            Span::raw(" "),
            Span::styled(icon, theme::fg(color)),
            Span::raw(format!(" {} ", tab.name)),
            Span::styled(format!("· {} ", ws.path.display()), theme::dim()),
        ]));
        if let TabStatus::Exited(code) = tab.status {
            let color = if code == 0 { theme::OK } else { theme::ERR };
            block = block.title_bottom(Line::from(vec![
                Span::styled(trf!(" exited with code {code} ", " terminó con código {code} "), theme::fg(color)),
                Span::styled(crate::i18n::tr("· ⏎ relaunch ", "· ⏎ relanzar "), theme::dim()),
            ]));
        }
    }
    block
}

pub fn terminal(f: &mut Frame, area: Rect, app: &App, terms: &Terminals, bordered: bool, hits: &mut Hits) {
    let block = terminal_block(app, bordered);
    let inner = block.inner(area);
    hits.push(inner, Target::Terminal);
    f.render_widget(block, area);

    let Some(tab) = app.active_tab() else {
        let msg = vec![
            Line::raw(""),
            Line::styled(crate::i18n::tr("This workspace has no tabs.", "Este workspace no tiene tabs."), theme::dim()),
            Line::from(vec![
                Span::styled("n", theme::fg(theme::INFO)),
                Span::styled(crate::i18n::tr(" creates one with claude, codex, shell or a command.", " crea una con claude, codex, shell o un comando."), theme::dim()),
            ]),
        ];
        f.render_widget(Paragraph::new(msg), inner);
        return;
    };

    match terms.screen(&tab.id) {
        Some(scr) => {
            screen::render(scr, inner, f.buffer_mut());
            if let Some(sel) = app.selection.as_ref().filter(|s| s.tab == tab.id && !s.is_empty()) {
                let buf = f.buffer_mut();
                for r in 0..inner.height {
                    for c in 0..inner.width {
                        if sel.contains(r, c) {
                            buf[(inner.x + c, inner.y + r)].set_style(Style::new().bg(theme::ACCENT).fg(Color::Black));
                        }
                    }
                }
            }
            let offset = scr.scrollback();
            if offset > 0 || app.mode == Mode::Scroll {
                let badge = format!(" ↑ {offset} / {} ", scr.scrollback_len());
                let w = (badge.chars().count() as u16).min(inner.width);
                let at = Rect::new(inner.right().saturating_sub(w), inner.y, w, 1);
                f.render_widget(Paragraph::new(Span::styled(badge, Style::new().bg(theme::WARN).fg(theme::ON_PILL))), at);
            }
            if app.mode == Mode::Terminal
                && app.overlay == Overlay::None
                && let Some((x, y)) = screen::cursor(scr, inner)
            {
                f.set_cursor_position((x, y));
            }
        }
        None => {
            let msg = match tab.status {
                TabStatus::NotStarted => crate::i18n::tr("starting…", "arrancando…"),
                _ => crate::i18n::tr("connecting…", "conectando…"),
            };
            f.render_widget(Paragraph::new(Line::styled(msg, theme::dim())), inner);
        }
    }
}

// ── right panel ──────────────────────────────────────────────────────────

pub fn side(f: &mut Frame, area: Rect, app: &App, hits: &mut Hits) {
    hits.push(area, Target::SidePanel);
    let focused = app.focus == Focus::Side && app.mode == Mode::Navigation;
    let s = &app.side;
    let tab_style = |active: bool| {
        if active { theme::bold(theme::ACCENT) } else { theme::dim() }
    };
    // Each view's name; when they don't all fit (History shown), the
    // others shrink to their icon (with ASCII icons the names stay).
    let names = [
        (SideView::Files, icons::files(), crate::i18n::tr("Files", "Archivos"), String::new()),
        (SideView::Changes, icons::changes(), crate::i18n::tr("Changes", "Cambios"), format!(" {}", s.changes().len())),
        (SideView::History, icons::history(), crate::i18n::tr("History", "Historial"), String::new()),
    ];
    let label = |compact: bool, (view, icon, name, extra): &(SideView, &str, &str, String)| {
        let text = if *view != s.view && *view == SideView::History {
            // Not shown: just its icon (the title is narrow).
            if icon.is_empty() { "Log".to_string() } else { icon.to_string() }
        } else if compact && *view != s.view && !icon.is_empty() {
            format!("{icon}{extra}")
        } else {
            format!("{icon} {name}{extra}").trim_start().to_string()
        };
        Span::styled(text, tab_style(*view == s.view))
    };
    let full: usize = names.iter().map(|n| label(false, n).width() + 3).sum();
    let compact = full > area.width.saturating_sub(2) as usize;
    let [files, changes, history] = [0, 1, 2].map(|i| label(compact, &names[i]));
    let (fw, cw, lw) = (files.width() as u16, changes.width() as u16, history.width() as u16);
    let fx = area.x + 2;
    let cx = fx + fw + 3;
    let lx = cx + cw + 3;
    let right = area.right().saturating_sub(1);
    if fx < right {
        hits.push(Rect::new(fx, area.y, fw.min(right - fx), 1), Target::SideView(SideView::Files));
    }
    if cx < right {
        hits.push(Rect::new(cx, area.y, cw.min(right - cx), 1), Target::SideView(SideView::Changes));
    }
    if lx < right {
        hits.push(Rect::new(lx, area.y, lw.min(right - lx), 1), Target::SideView(SideView::History));
    }
    let title = Line::from(vec![
        Span::raw(" "),
        files,
        Span::styled(" │ ", theme::dim()),
        changes,
        Span::styled(" │ ", theme::dim()),
        history,
        Span::raw(" "),
    ]);
    let mut block = panel(title, focused, theme::ACCENT).padding(Padding::horizontal(1));
    // Files: a button on the bottom edge that shows the folder in Finder
    // (Linux: the file manager).
    if s.view == SideView::Files {
        let label = format!(" {} ", if cfg!(target_os = "macos") { "↗ Finder" } else { crate::i18n::tr("↗ Open", "↗ Abrir") });
        let w = Span::raw(&label).width() as u16;
        if area.width > w + 4 && area.height > 2 {
            hits.push(Rect::new(right - w, area.bottom() - 1, w, 1), Target::RevealFiles);
            block = block.title_bottom(Line::styled(label, theme::fg(theme::INFO)).right_aligned());
        }
    }
    let inner = block.inner(area);
    let width = inner.width;

    let view = match s.view {
        SideView::Files => {
            let (lines, sel, targets) = files_lines(app, width);
            PanelView { lines, sel, targets, buttons: vec![], cursor: None }
        }
        SideView::Changes => changes_lines(app, width),
        SideView::History => {
            let (lines, sel, targets) = super::history::lines(app, width);
            PanelView { lines, sel, targets, buttons: vec![], cursor: None }
        }
    };
    let sel_line = view.sel;
    let lines: Vec<Line> = view
        .lines
        .into_iter()
        .enumerate()
        .map(|(i, l)| if focused && Some(i) == sel_line { theme::highlight(l) } else { l })
        .collect();
    let scroll = scroll_for(view.cursor.map(|c| c.0).or(sel_line).unwrap_or(0), inner.height);
    list_hits(hits, inner, scroll, &view.targets);
    for (line, x, w, t) in view.buttons {
        if let Some(row) = (line as u16).checked_sub(scroll).filter(|r| *r < inner.height) {
            hits.push(Rect::new(inner.x + x, inner.y + row, w.min(inner.width.saturating_sub(x)), 1), t);
        }
    }
    f.render_widget(Paragraph::new(lines).block(block).scroll((scroll, 0)), area);
    if let Some((line, col)) = view.cursor
        && let Some(row) = (line as u16).checked_sub(scroll).filter(|r| *r < inner.height)
    {
        f.set_cursor_position((inner.x + col, inner.y + row));
    }
}

/// What the right panel shows: lines, the selected one, what each line is
/// on click, smaller buttons on top (line, x, width, target) and where the
/// text cursor goes (line, column) when typing.
struct PanelView {
    lines: Vec<Line<'static>>,
    sel: Option<usize>,
    targets: Vec<Option<Target>>,
    buttons: Vec<(usize, u16, u16, Target)>,
    cursor: Option<(usize, u16)>,
}

fn files_lines(app: &App, width: u16) -> (Vec<Line<'static>>, Option<usize>, Vec<Option<Target>>) {
    let lines = app
        .side
        .files
        .iter()
        .map(|e| {
            let (icon, icolor) = icons::file(&e.name, e.is_dir, e.expanded);
            let name_style = match e.git {
                Some(m) => theme::fg(icons::git_mark(m).1),
                None => Style::new(),
            };
            let left = vec![
                Span::raw("  ".repeat(e.depth)),
                Span::styled(format!("{icon} "), theme::fg(icolor)),
                Span::styled(e.name.clone(), name_style),
            ];
            let right = match e.git {
                Some(m) if !e.is_dir => {
                    let (mark, c) = icons::git_mark(m);
                    vec![Span::styled(mark, theme::fg(c))]
                }
                _ => vec![],
            };
            spread(left, right, width)
        })
        .collect();
    let targets = (0..app.side.files.len()).map(|i| Some(Target::SideEntry(i))).collect();
    (lines, Some(app.side.files_cursor), targets)
}

/// Rows of the commit message box while typing.
const MESSAGE_ROWS: usize = 4;

fn changes_lines(app: &App, width: u16) -> PanelView {
    let mut v = PanelView { lines: vec![], sel: None, targets: vec![], buttons: vec![], cursor: None };
    let status = match &app.side.git {
        None => {
            v.lines.push(Line::styled(crate::i18n::tr("reading git…", "leyendo git…"), theme::dim()));
            return v;
        }
        Some(Err(e)) => {
            v.lines.push(Line::styled(crate::i18n::tr("no git here", "sin git aquí"), theme::dim()));
            v.lines.push(Line::styled(e.clone(), theme::dim()));
            return v;
        }
        Some(Ok(s)) => s,
    };
    let w = width as usize;
    let mut head = vec![Span::styled(format!("{} {}", icons::branch(), status.branch), theme::fg(theme::BRANCH))];
    if status.upstream.is_some() {
        let style = if status.ahead + status.behind > 0 { theme::fg(theme::INFO) } else { theme::dim() };
        head.push(Span::styled(format!("  ↑{} ↓{}", status.ahead, status.behind), style));
    }
    v.lines.push(Line::from(head));
    v.targets.push(None);

    // ── message box ──
    let form = match &app.overlay {
        Overlay::Commit(f) => Some(f.as_ref()),
        Overlay::ModelPick { form, .. } => form.as_deref(),
        _ => None,
    };
    let editing = matches!(app.overlay, Overlay::Commit(_));
    let msg = form.map(|f| &f.message).unwrap_or(&app.commit_draft);
    let border = if editing { theme::fg(theme::ACCENT) } else { theme::dim() };
    let inner_w = w.saturating_sub(2);
    let push = |v: &mut PanelView, line: Line<'static>, t: Option<Target>| {
        v.targets.push(t);
        v.lines.push(line);
    };
    push(&mut v, Line::styled(format!("╭{}╮", "─".repeat(inner_w)), border), Some(Target::CommitBox));
    let rows: Vec<&str> = msg.value.split('\n').collect();
    let (cl, cc) = msg.line_col();
    let busy = form.and_then(|f| f.busy);
    if busy == Some(crate::dialog::Busy::Generating) {
        let model = app.commit_models.get(app.commit_model).map(|m| m.name.as_str()).unwrap_or("");
        let text = ellipsize(Line::from(format!("{} {model}…", theme::spinner(app.tick))), inner_w);
        let pad = inner_w.saturating_sub(text.width());
        let mut spans = vec![Span::styled("│", border)];
        spans.extend(text.spans.into_iter().map(|s| s.style(theme::fg(theme::OK))));
        spans.push(Span::raw(" ".repeat(pad)));
        spans.push(Span::styled("│", border));
        push(&mut v, Line::from(spans), Some(Target::CommitBox));
    } else if msg.value.is_empty() {
        let hint = if editing {
            crate::i18n::tr("message · C-g generates it", "mensaje · C-g lo genera")
        } else {
            crate::i18n::tr("message (C)", "mensaje (C)")
        };
        let text: String = hint.chars().take(inner_w).collect();
        let pad = inner_w.saturating_sub(text.chars().count());
        if editing {
            v.cursor = Some((v.lines.len(), 1));
        }
        push(
            &mut v,
            Line::from(vec![
                Span::styled("│", border),
                Span::styled(text, theme::dim()),
                Span::raw(" ".repeat(pad)),
                Span::styled("│", border),
            ]),
            Some(Target::CommitBox),
        );
    } else {
        let shown = if editing { MESSAGE_ROWS } else { 2 };
        let first = if editing { cl.saturating_sub(shown - 1) } else { 0 };
        for (i, row) in rows.iter().enumerate().skip(first).take(shown) {
            let chars: Vec<char> = row.chars().collect();
            let skip = if editing && i == cl { cc.saturating_sub(inner_w.saturating_sub(1)) } else { 0 };
            let mut text: String = chars.iter().skip(skip).take(inner_w).collect();
            if !editing && chars.len() > inner_w {
                text = chars.iter().take(inner_w.saturating_sub(1)).collect::<String>() + "…";
            }
            if editing && i == cl {
                v.cursor = Some((v.lines.len(), 1 + (cc - skip) as u16));
            }
            let pad = inner_w.saturating_sub(text.chars().count());
            let style = if i == 0 { Style::new().add_modifier(Modifier::BOLD) } else { Style::new() };
            push(
                &mut v,
                Line::from(vec![
                    Span::styled("│", border),
                    Span::styled(text, style),
                    Span::raw(" ".repeat(pad)),
                    Span::styled("│", border),
                ]),
                Some(Target::CommitBox),
            );
        }
    }
    push(&mut v, Line::styled(format!("╰{}╯", "─".repeat(inner_w)), border), Some(Target::CommitBox));

    // ── buttons: [✓ commit] [✦ IA]      model ▾ ──
    let row = v.lines.len();
    let commit = " ✓ commit ".to_string();
    let ai = crate::i18n::tr(" ✦ AI ", " ✦ IA ").to_string();
    let (cw, aw) = (commit.chars().count() as u16, ai.chars().count() as u16);
    let model = match app.commit_models.get(app.commit_model) {
        Some(m) => format!("{} ▾", m.name.strip_prefix("claude ").unwrap_or(&m.name)),
        None => crate::i18n::tr("no model", "sin modelo").to_string(),
    };
    let room = w.saturating_sub((cw + aw + 2) as usize);
    let model: String = if model.chars().count() > room {
        model.chars().take(room.saturating_sub(2)).collect::<String>() + "…▾"
    } else {
        model
    };
    let mw = model.chars().count() as u16;
    let mut spans = vec![
        Span::styled(commit, Style::new().bg(theme::ACCENT).fg(theme::ON_PILL).add_modifier(Modifier::BOLD)),
        Span::raw(" "),
        Span::styled(ai, Style::new().fg(theme::ACCENT).add_modifier(Modifier::REVERSED)),
    ];
    let gap = (width).saturating_sub(cw + aw + 1 + mw);
    spans.push(Span::raw(" ".repeat(gap as usize)));
    spans.push(Span::styled(model, theme::fg(theme::INFO)));
    push(&mut v, Line::from(spans), None);
    v.buttons.push((row, 0, cw, Target::CommitButton));
    v.buttons.push((row, cw + 1, aw, Target::CommitGenerate));
    v.buttons.push((row, width.saturating_sub(mw), mw, Target::CommitModel));
    // Status under the buttons.
    if let Some(f) = form {
        let line = match (f.busy, &f.error) {
            (Some(crate::dialog::Busy::Committing), _) => {
                Line::styled(trf!("{} committing…", "{} haciendo commit…", theme::spinner(app.tick)), theme::fg(theme::OK))
            }
            (_, Some(e)) => Line::styled(e.clone(), theme::fg(theme::ERR)),
            _ if f.all && f.staged == 0 => Line::styled(trf!("all: {} file(s)", "todo: {} archivo(s)", f.total), theme::dim()),
            _ if f.all => Line::styled(trf!("all: {} · C-t staged only", "todo: {} · C-t solo stage", f.total), theme::dim()),
            _ => Line::styled(trf!("staged: {} · C-t all ({})", "stage: {} · C-t todo ({})", f.staged, f.total), theme::dim()),
        };
        push(&mut v, ellipsize(line, w), None);
    }

    if status.changes.is_empty() {
        push(&mut v, Line::raw(""), None);
        push(&mut v, Line::styled(crate::i18n::tr("no changes", "sin cambios"), theme::dim()), None);
        return v;
    }
    let mut section = None;
    for (i, c) in status.changes.iter().enumerate() {
        if section != Some(c.section) {
            section = Some(c.section);
            let n = status.changes.iter().filter(|x| x.section == c.section).count();
            let (name, act) = match c.section {
                ChangeSection::Conflicts => (crate::i18n::tr("conflicts", "conflictos"), FileAct::Stage),
                ChangeSection::Staged => ("staged", FileAct::Unstage),
                ChangeSection::Unstaged => (crate::i18n::tr("changes", "cambios"), FileAct::Stage),
                ChangeSection::Untracked => (crate::i18n::tr("untracked", "sin seguimiento"), FileAct::Stage),
            };
            push(&mut v, Line::raw(""), None);
            let button = if act == FileAct::Stage { "+" } else { "−" };
            let row = v.lines.len();
            push(
                &mut v,
                spread(
                    vec![Span::styled(format!("{name} ({n})"), theme::dim())],
                    vec![Span::styled(button, theme::fg(theme::INFO))],
                    width,
                ),
                None,
            );
            v.buttons.push((row, width.saturating_sub(3), 3, Target::SectionAct(c.section, act)));
        }
        let selected = i == app.side.changes_cursor;
        if selected {
            v.sel = Some(v.lines.len());
        }
        let (mark, mc) = icons::git_mark(c.mark);
        let file = c.path.rsplit('/').next().unwrap_or(&c.path).to_string();
        let row = v.lines.len();
        let mut right = Vec::new();
        if selected {
            // Buttons on the selected file: stage or unstage, discard.
            let (b, act) = if c.section == ChangeSection::Staged { ("−", FileAct::Unstage) } else { ("+", FileAct::Stage) };
            right.push(Span::styled(b, theme::bold(theme::INFO)));
            right.push(Span::raw("  "));
            right.push(Span::styled("↺", theme::bold(theme::WARN)));
            v.buttons.push((row, width.saturating_sub(5), 3, Target::ChangeAct(i, act)));
            v.buttons.push((row, width.saturating_sub(2), 2, Target::ChangeAct(i, FileAct::Discard)));
        } else {
            if let Some(a) = c.added.filter(|a| *a > 0) {
                right.push(Span::styled(format!("+{a}"), theme::fg(theme::OK)));
            }
            if let Some(r) = c.removed.filter(|r| *r > 0) {
                right.push(Span::styled(format!(" −{r}"), theme::fg(theme::ERR)));
            }
            if c.added.is_none() && c.mark != GitMark::Deleted {
                right.push(Span::styled("bin", theme::dim()));
            }
        }
        let mut left = vec![Span::styled(format!("{mark} "), theme::fg(mc))];
        if icons::set() == icons::IconSet::Nerd {
            let (icon, ic) = icons::file(&file, false, false);
            left.push(Span::styled(format!("{icon} "), theme::fg(ic)));
        }
        left.push(Span::raw(file));
        push(&mut v, spread(left, right, width), Some(Target::SideEntry(i)));
    }
    if let Some(c) = app.side.selected_change() {
        push(&mut v, Line::raw(""), None);
        let path = match &c.orig {
            Some(o) => format!("{o} → {}", c.path),
            None => c.path.clone(),
        };
        push(&mut v, Line::styled(path, theme::dim()), None);
    }
    v
}

#[cfg(test)]
mod tests {
    #[test]
    fn ellipsize_cuts_with_marker() {
        use ratatui::text::{Line, Span};
        let l = Line::from(vec![Span::raw("  "), Span::raw("carpeta no existe")]);
        assert_eq!(super::ellipsize(l.clone(), 30).to_string(), "  carpeta no existe");
        assert_eq!(super::ellipsize(l.clone(), 10).to_string(), "  carpeta…");
        assert_eq!(super::ellipsize(l, 10).width(), 10);
    }
}
