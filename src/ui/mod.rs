//! Drawing. Reads `App`, never mutates it.

mod automation;
mod dialogs;
mod history;
pub mod icons;
mod panels;
mod screen;
pub mod theme;

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph};
use ratatui::Frame;

use crate::app::{App, Focus, Hits, Mode, Overlay};
use crate::i18n::tr;
use crate::model::WorkspaceKind;
use crate::term::Terminals;

const LEFT_W: u16 = 34;
const RIGHT_W: u16 = 34;
/// Below this width the right panel hides itself.
const RIGHT_MIN_TOTAL: u16 = 110;

/// Where each part of the screen goes for the current layout state.
pub struct Areas {
    pub header: Rect,
    pub left: Option<Rect>,
    pub tabs: Option<Rect>,
    pub term: Rect,
    pub right: Option<Rect>,
    pub status: Rect,
}

pub fn areas(app: &App, full: Rect) -> Areas {
    let [header, body, status] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(full);
    if app.layout.zen {
        return Areas { header, left: None, tabs: None, term: body, right: None, status };
    }
    let show_right = app.side_shown() && body.width >= RIGHT_MIN_TOTAL;
    let right_w = if show_right { RIGHT_W } else { 0 };
    let [left, center, right] = Layout::horizontal([
        Constraint::Length(LEFT_W),
        Constraint::Min(20),
        Constraint::Length(right_w),
    ])
    .areas(body);
    let [tabs, term] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(center);
    Areas {
        header,
        left: Some(left),
        tabs: Some(tabs),
        term,
        right: show_right.then_some(right),
        status,
    }
}

/// Size (rows, cols) the active tab's PTY should have.
pub fn terminal_size(app: &App, full: Rect) -> (u16, u16) {
    let a = areas(app, full);
    let inner = panels::terminal_block(app, !app.layout.zen).inner(a.term);
    (inner.height, inner.width)
}

/// Draw a frame; returns where the mouse can click.
pub fn draw(f: &mut Frame, app: &App, terms: &Terminals) -> Hits {
    let mut hits = Hits::default();
    let a = areas(app, f.area());
    if app.layout.zen {
        draw_zen_header(f, a.header, app);
    } else {
        draw_header(f, a.header, app);
    }
    if let Some(left) = a.left {
        panels::sidebar(f, left, app, &mut hits);
    }
    if let Some(tabs) = a.tabs {
        panels::tabs(f, tabs, app, &mut hits);
    }
    panels::terminal(f, a.term, app, terms, !app.layout.zen, &mut hits);
    if let Some(right) = a.right {
        panels::side(f, right, app, &mut hits);
    }
    draw_status(f, a.status, app);

    match &app.overlay {
        Overlay::None => {}
        Overlay::Quit { alive } => draw_quit(f, *alive),
        Overlay::Help => dialogs::help(f, app.keys.esc),
        Overlay::ConfirmTrash { rel, is_dir } => dialogs::confirm_trash(f, rel, *is_dir),
        Overlay::Image { rel } => {
            let area = dialogs::image(f, rel);
            hits.push(area, crate::app::Target::ImageArea);
        }
        Overlay::Markdown(v) => {
            let area = dialogs::markdown(f, v);
            hits.push(area, crate::app::Target::MarkdownArea);
        }
        Overlay::Palette(p) => dialogs::palette(f, p, &mut hits),
        // Drawn inside the changes panel; a box only when the panel does
        // not fit.
        Overlay::Commit(form) if a.right.is_none() => dialogs::commit(f, form, app.active_ws().branch(), app.tick),
        Overlay::Commit(_) => {}
        Overlay::ModelPick { selected, .. } => {
            let anchor = hits.rect(crate::app::Target::CommitModel);
            dialogs::model_pick(f, &app.commit_models, *selected, anchor, &mut hits)
        }
        Overlay::ConfirmRemoveProject { index, alive } => {
            dialogs::confirm_remove_project(f, &app.projects[*index].name, *alive)
        }
        Overlay::ConfirmDiscard { path, section, .. } => dialogs::confirm_discard(f, path, *section),
        Overlay::NewTab(form) => dialogs::new_tab(f, form),
        Overlay::Rename { target, input } => dialogs::rename(f, *target, input),
        Overlay::ConfirmClose { name, .. } => dialogs::confirm_close(f, name),
        Overlay::NewProject(form) => dialogs::new_project(f, form),
        Overlay::AddFolder(input) => dialogs::add_folder(f, input, &app.projects[app.project].name),
        Overlay::Commands { list, selected } => dialogs::commands(f, list, *selected),
        Overlay::Relaunch { count } => dialogs::relaunch(f, *count),
        Overlay::NewWorkspace { form, repo, folder } => dialogs::new_workspace(f, form, repo, folder),
        Overlay::ConfirmDeleteWs { path, branch, delete_branch, missing, .. } => {
            dialogs::confirm_delete_ws(f, path, branch, *delete_branch, *missing)
        }
        Overlay::Auto(s) => automation::draw(f, app, s),
    }
    hits
}

fn breadcrumb(app: &App) -> Vec<Span<'static>> {
    // The branch is in the status bar; the folder only when it adds something.
    let r = app.active;
    let p = &app.projects[r.project];
    let fo = &p.folders[r.folder];
    let mut out = vec![Span::styled(p.name.clone(), theme::dim())];
    if fo.name != p.name {
        out.push(Span::styled(" › ", theme::dim()));
        out.push(Span::styled(fo.name.clone(), theme::dim()));
    }
    out
}

fn mode_pill(app: &App) -> (String, Color) {
    if app.keys.pending {
        return (" C-a … ".into(), theme::BRANCH);
    }
    match app.mode {
        Mode::Navigation => (" NAV ".into(), theme::ACCENT),
        Mode::Terminal => (" TERM ".into(), theme::OK),
        Mode::Scroll => (" SCROLL ".into(), theme::WARN),
    }
}

fn draw_header(f: &mut Frame, area: Rect, app: &App) {
    let mut left = vec![
        Span::styled(format!(" {} Deck", icons::logo()), theme::bold(theme::ACCENT)),
        Span::raw("   "),
    ];
    left.extend(breadcrumb(app));

    let (working, waiting) = app.agent_totals();
    let mut right = Vec::new();
    if working > 0 {
        right.push(Span::styled(
            trf!("{} {working} working  ", "{} {working} trabajando  ", theme::spinner(app.tick)),
            theme::fg(theme::OK),
        ));
    }
    if waiting > 0 {
        right.push(Span::styled(
            trf!("{} {waiting} waiting  ", "{} {waiting} esperando  ", icons::waiting()),
            theme::fg(theme::WARN),
        ));
    }
    let (label, color) = mode_pill(app);
    right.extend(pill(&label, color));
    right.push(Span::raw(" "));

    // Plan usage goes in whatever room the rest leaves.
    let used = |s: &[Span]| s.iter().map(Span::width).sum::<usize>();
    let room = (area.width as usize).saturating_sub(used(&left) + used(&right) + 4);
    let mut usage = usage_spans(&app.usage, crate::usage::now(), room);
    if !usage.is_empty() {
        usage.push(Span::raw("  "));
        usage.extend(right);
        right = usage;
    }

    f.render_widget(Paragraph::new(Line::from(left)), area);
    f.render_widget(Paragraph::new(Line::from(right)).right_aligned(), area);
}

/// Claude and Codex plan usage: `✻ 5h 23% 2h50m  7d 4%`, the time being
/// until the window resets. The details go
/// first when it doesn't fit in `room` cells: other resets, then other
/// windows, then whole providers.
fn usage_spans(list: &[crate::usage::Usage], now: i64, room: usize) -> Vec<Span<'static>> {
    use crate::usage::{Provider, until};
    for detail in (0..3).rev() {
        let mut out: Vec<Span<'static>> = Vec::new();
        for u in list {
            // Same mark for both, told apart by color: the Codex glyph is a
            // plain box in many fonts.
            let color = match u.provider {
                Provider::Claude => theme::CLAUDE,
                Provider::Codex => Color::Gray,
            };
            if !out.is_empty() {
                out.push(Span::raw("   "));
            }
            out.push(Span::styled("✻ ", theme::fg(color)));
            if let Some(e) = &u.error {
                out.push(Span::styled(e.clone(), theme::dim()));
                continue;
            }
            let tight = u.tightest().map(|w| w.label.clone());
            let mut first = true;
            for w in &u.windows {
                let is_tight = tight.as_deref() == Some(w.label.as_str());
                if detail == 0 && !is_tight {
                    continue;
                }
                // Already reset since the last read.
                let reset = w.resets_at.filter(|t| *t > now);
                let used = if w.resets_at.is_some() && reset.is_none() { 0.0 } else { w.used };
                let level = if used >= 90.0 {
                    theme::ERR
                } else if used >= 70.0 {
                    theme::WARN
                } else {
                    theme::OK
                };
                if !first {
                    out.push(Span::raw("  "));
                }
                first = false;
                out.push(Span::styled(format!("{} ", w.label), theme::dim()));
                out.push(Span::styled(format!("{used:.0}%"), theme::fg(level)));
                if let Some(t) = reset
                    && (is_tight || detail == 2)
                {
                    out.push(Span::styled(format!(" {}", until(t, now).replace(' ', "")), theme::dim()));
                }
            }
        }
        if out.iter().map(Span::width).sum::<usize>() <= room {
            return out;
        }
    }
    Vec::new()
}

fn draw_zen_header(f: &mut Frame, area: Rect, app: &App) {
    let mut left = vec![Span::raw(" ")];
    if let Some(t) = app.active_tab() {
        let (icon, color) = icons::tab(&t.kind);
        left.push(Span::styled(format!("{icon} {}", t.name), theme::fg(color)));
        left.push(Span::styled(" · ", theme::dim()));
    }
    left.push(Span::styled(
        format!("{} {}", icons::branch(), app.active_ws().branch()),
        theme::fg(theme::BRANCH),
    ));

    // Workspaces other than this one that are waiting on the user.
    let mut right = Vec::new();
    for p in &app.projects {
        for fo in &p.folders {
            for w in &fo.workspaces {
                let is_active = std::ptr::eq(w, app.active_ws());
                if !is_active && w.summary().waiting {
                    right.push(Span::styled(
                        format!("{} {}  ", icons::waiting(), w.branch()),
                        theme::fg(theme::WARN),
                    ));
                }
            }
        }
    }
    right.push(Span::styled(tr("z exit ", "z salir "), theme::dim()));

    f.render_widget(Paragraph::new(Line::from(left)), area);
    f.render_widget(Paragraph::new(Line::from(right)).right_aligned(), area);
}

/// A label on a colored rounded pill.
fn pill(label: &str, color: Color) -> Vec<Span<'static>> {
    let (l, r) = icons::pill_caps();
    vec![
        Span::styled(l, theme::fg(color)),
        Span::styled(label.to_string(), Style::new().bg(color).fg(theme::ON_PILL)),
        Span::styled(r, theme::fg(color)),
    ]
}

fn hints(app: &App) -> Vec<(&'static str, &'static str)> {
    match &app.overlay {
        Overlay::None => {}
        Overlay::Auto(s) => return automation::hints(s),
        Overlay::Quit { .. } => {
            return vec![("d", tr("detach", "desacoplar")), ("k", tr("kill all", "matar todo")), ("Esc", tr("cancel", "cancelar"))];
        }
        Overlay::Help => return vec![(tr("any key", "cualquier tecla"), tr("close", "cerrar"))],
        Overlay::ConfirmTrash { .. } => return vec![("y", tr("to Trash", "a la Papelera")), ("n", tr("cancel", "cancelar"))],
        Overlay::Image { .. } => {
            return vec![
                ("Esc", tr("close", "cerrar")),
                ("␣", tr("open in its app", "abrir en su app")),
                ("o", "Finder"),
                ("e", tr("edit", "editar")),
            ];
        }
        Overlay::Commit(_) => {
            return vec![
                ("⏎", "commit"),
                ("⇧⏎", tr("new line", "nueva línea")),
                ("C-g", tr("generate", "generar")),
                ("Tab", tr("model", "modelo")),
                ("Esc", tr("exit", "salir")),
            ];
        }
        Overlay::ModelPick { .. } => {
            return vec![("↑↓", tr("choose", "elegir")), ("⏎", tr("use", "usar")), ("Esc", tr("cancel", "cancelar"))];
        }
        Overlay::ConfirmDiscard { .. } => return vec![("y", tr("discard", "descartar")), ("n", tr("cancel", "cancelar"))],
        Overlay::ConfirmRemoveProject { .. } => return vec![("y", tr("remove", "quitar")), ("n", tr("cancel", "cancelar"))],
        Overlay::Palette(_) => {
            return vec![
                ("↑↓", tr("choose", "elegir")),
                ("⏎", tr("open", "abrir")),
                (tr("> actions", "> acciones"), ""),
                (tr("/ files", "/ archivos"), ""),
                ("Esc", tr("close", "cerrar")),
            ];
        }
        Overlay::NewTab(_) => {
            return vec![
                ("↑↓", tr("template", "plantilla")),
                ("Tab", tr("field", "campo")),
                ("⏎", tr("create", "crear")),
                ("Esc", tr("cancel", "cancelar")),
            ];
        }
        Overlay::Markdown(v) => {
            return vec![
                ("↑↓ PgUp PgDn g G", tr("scroll", "desplazar")),
                ("c", if v.code { tr("preview", "vista previa") } else { tr("code", "código") }),
                ("e", tr("edit", "editar")),
                ("o", "Finder"),
                ("Esc", tr("close", "cerrar")),
            ];
        }
        Overlay::Rename { .. } => return vec![("⏎", tr("save", "guardar")), ("Esc", tr("cancel", "cancelar"))],
        Overlay::ConfirmClose { .. } => {
            return vec![("y", tr("close and kill", "cerrar y matar")), ("n", tr("cancel", "cancelar"))];
        }
        Overlay::NewProject(_) => {
            return vec![("Tab", tr("field", "campo")), ("⏎", tr("create", "crear")), ("Esc", tr("cancel", "cancelar"))];
        }
        Overlay::AddFolder(_) => return vec![("⏎", tr("add", "añadir")), ("Esc", tr("cancel", "cancelar"))],
        Overlay::Commands { .. } => {
            return vec![("1-9", tr("launch", "lanzar")), ("↑↓ ⏎", tr("choose", "elegir")), ("Esc", tr("close", "cerrar"))];
        }
        Overlay::Relaunch { .. } => {
            return vec![("y", tr("relaunch all", "relanzar todas")), ("n", tr("when opened", "al abrirlas"))];
        }
        Overlay::NewWorkspace { .. } => {
            return vec![("Tab", tr("branch/base", "rama/base")), ("⏎", tr("create", "crear")), ("Esc", tr("cancel", "cancelar"))];
        }
        Overlay::ConfirmDeleteWs { missing: false, .. } => {
            return vec![
                ("y", tr("delete", "borrar")),
                ("b", tr("the branch too", "también la rama")),
                ("n", tr("cancel", "cancelar")),
            ];
        }
        Overlay::ConfirmDeleteWs { .. } => return vec![("y", tr("remove", "quitar")), ("n", tr("cancel", "cancelar"))],
    }
    let esc = app.esc_exits();
    if app.keys.pending {
        let first = if esc { ("Esc", tr("send Esc", "enviar Esc")) } else { ("Esc", tr("navigation", "navegación")) };
        return vec![
            first,
            ("C-a", tr("send C-a", "enviar C-a")),
            ("z", "zen"),
            ("b", "panel"),
            ("p", tr("palette", "paleta")),
        ];
    }
    match (app.mode, app.focus) {
        (Mode::Scroll, _) => vec![
            ("↑↓ j k", tr("line", "línea")),
            ("PgUp PgDn", tr("page", "página")),
            ("C-u C-d", tr("half", "media")),
            ("g G", tr("top/bottom", "inicio/final")),
            ("⏎", tr("type", "escribir")),
            ("Esc q", tr("exit", "salir")),
        ],
        (Mode::Terminal, _) if esc => vec![
            ("Esc", tr("navigation", "navegación")),
            ("⌥←→ · C-Tab", "tabs"),
            ("C-a Esc", tr("send Esc", "enviar Esc")),
            ("C-a z", "zen"),
        ],
        (Mode::Terminal, _) => vec![
            ("C-a Esc", tr("navigation", "navegación")),
            ("⌥←→ · C-Tab", "tabs"),
            ("C-a C-a", tr("send C-a", "enviar C-a")),
        ],
        (Mode::Navigation, Focus::Side) if app.side.view == crate::side::SideView::History => vec![
            ("↑↓", tr("move", "mover")),
            ("⏎", tr("files / diff", "archivos / diff")),
            ("←", tr("fold", "plegar")),
            ("H", tr("reload", "recargar")),
            ("f", tr("files", "archivos")),
            ("g", tr("changes", "cambios")),
            ("Tab", tr("tree", "árbol")),
            ("b", tr("hide", "ocultar")),
        ],
        (Mode::Navigation, Focus::Side) => vec![
            ("↑↓", tr("move", "mover")),
            ("⏎", tr("open", "abrir")),
            (tr("space · + −", "espacio · + −"), "stage"),
            ("d", tr("discard", "descartar")),
            ("C", "commit"),
            ("m", tr("model", "modelo")),
            ("f", tr("files", "archivos")),
            ("g", tr("changes", "cambios")),
            ("H", tr("history", "historial")),
            ("Tab", tr("tree", "árbol")),
            ("b", tr("hide", "ocultar")),
        ],
        (Mode::Navigation, Focus::Tree) if app.header.is_some() => vec![
            ("↑↓", tr("move", "mover")),
            ("⏎", tr("fold", "plegar")),
            ("← →", tr("fold/unfold", "plegar/abrir")),
            ("X ×", tr("remove", "quitar")),
            ("r", tr("rename", "renombrar")),
            ("w", "workspace"),
            ("a", tr("folder", "carpeta")),
            ("p", tr("new project", "proyecto nuevo")),
            ("?", tr("help", "ayuda")),
        ],
        (Mode::Navigation, Focus::Tree) => vec![
            ("↑↓", "workspace"),
            ("←→", "tab"),
            ("⏎", tr("enter", "entrar")),
            ("n", tr("new", "nueva")),
            ("x", tr("close", "cerrar")),
            ("c", tr("commands", "comandos")),
            ("w/X", "workspace"),
            ("p/a", tr("project/folder", "proyecto/carpeta")),
            ("f/g", "panel"),
            ("z", "zen"),
            ("?", tr("help", "ayuda")),
            ("q", tr("quit", "salir")),
        ],
    }
}

fn draw_status(f: &mut Frame, area: Rect, app: &App) {
    let (label, color) = mode_pill(app);
    let sep = icons::segment_sep();
    let ws = app.active_ws();
    let branch_bg = Color::DarkGray;

    let mut spans = vec![
        Span::styled(label, Style::new().bg(color).fg(theme::ON_PILL)),
        Span::styled(sep, Style::new().fg(color).bg(branch_bg)),
        Span::styled(
            format!(" {} {} ", icons::branch(), ws.branch()),
            Style::new().bg(branch_bg).fg(Color::White),
        ),
    ];
    if let WorkspaceKind::Worktree { base, .. } = &ws.kind
        && !base.is_empty()
    {
        spans.push(Span::styled(format!("← {base} "), Style::new().bg(branch_bg).fg(Color::Gray)));
    }
    spans.push(Span::styled(sep, theme::fg(branch_bg)));
    spans.push(Span::raw(" "));

    if let Some((msg, _)) = &app.flash {
        spans.push(Span::styled(msg.clone(), theme::fg(theme::WARN)));
    } else {
        // Only whole hints: drop the ones that do not fit.
        let mut used: usize = spans.iter().map(|s| s.width()).sum();
        for (k, what) in hints(app) {
            let key = Span::styled(k, theme::fg(theme::INFO));
            let text = Span::styled(format!(" {what}  "), theme::dim());
            used += key.width() + text.width();
            if used > area.width as usize + 2 {
                break;
            }
            spans.push(key);
            spans.push(text);
        }
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_quit(f: &mut Frame, alive: usize) {
    let area = centered(f.area(), 52, 9);
    f.render_widget(Clear, area);
    let (there, plural) = if alive == 1 {
        (tr("  There is ", "  Hay "), tr("live process", "proceso vivo"))
    } else {
        (tr("  There are ", "  Hay "), tr("live processes", "procesos vivos"))
    };
    let key = |k: &'static str| Span::styled(k, theme::fg(theme::INFO));
    let text = vec![
        Line::raw(""),
        Line::from(vec![
            Span::raw(there),
            Span::styled(alive.to_string(), theme::bold(theme::WARN)),
            Span::raw(format!(" {plural}.")),
        ]),
        Line::raw(""),
        Line::from(vec![key("  d ⏎"), Span::raw(tr("  detach: they keep running", "  desacoplar: siguen corriendo"))]),
        Line::from(vec![key("  k  "), Span::raw(tr("  kill all and stop the daemon", "  matar todo y cerrar el daemon"))]),
        Line::from(vec![key("  Esc"), Span::styled(tr("  cancel", "  cancelar"), theme::dim())]),
    ];
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(theme::fg(theme::WARN))
        .title(Span::styled(tr(" quit ", " salir "), theme::fg(theme::WARN)));
    f.render_widget(Paragraph::new(text).block(block), area);
}

fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Hits;
    use crate::fake;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::Terminal;

    fn render(app: &App, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| {
            draw(f, app, &Terminals::default());
        })
        .unwrap();
        let buf = t.backend().buffer().clone();
        (0..h)
            .map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Draw and return the screen text plus the hit map.
    fn frame(app: &App, w: u16, h: u16) -> (Vec<String>, Hits) {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        let mut hits = Hits::default();
        t.draw(|f| hits = draw(f, app, &Terminals::default())).unwrap();
        let buf = t.backend().buffer().clone();
        let rows = (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>()).collect();
        (rows, hits)
    }

    /// Column of `needle` in `row` (in cells).
    fn col_of(row: &str, needle: &str) -> u16 {
        let i = row.find(needle).unwrap_or_else(|| panic!("{needle:?} not in {row:?}"));
        row[..i].chars().count() as u16
    }

    #[test]
    fn hit_map_matches_what_is_drawn() {
        use crate::app::Target;
        use crate::model::WsRef;
        use crate::side::SideView;
        let mut app = App::new(fake::projects(), fake::side_panel(), crate::agents::templates_from("", |_| false));
        app.cycle_project(1);
        let (rows, hits) = frame(&app, 130, 30);
        let find_row = |needle: &str| rows.iter().position(|r| r.contains(needle)).unwrap() as u16;

        // Cards: both lines of a card point at its workspace.
        let y = find_row("fix/auth");
        let x = col_of(&rows[y as usize], "fix/auth");
        let fix = Target::Workspace(WsRef { project: 1, folder: 0, workspace: 2 });
        assert_eq!(hits.at(x, y), Some(fix));
        // The active workspace's detail line points at it too.
        let y = find_row("missing");
        assert_eq!(hits.at(5, y), Some(Target::Workspace(WsRef { project: 1, folder: 0, workspace: 1 })));
        // Folder labels are not clickable, but the wheel still works there.
        let label = rows.iter().position(|r| r.contains(" backend ") && !r.contains('›')).unwrap() as u16;
        assert_eq!(hits.at(3, label), Some(Target::Sidebar));
        // Project headers.
        assert_eq!(hits.at(3, find_row("▾ blog")), Some(Target::Project(2)));
        assert_eq!(hits.at(3, find_row("▾ deck")), Some(Target::Project(0)));

        // Changes panel buttons.
        let mut app = app;
        app.on_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE), false);
        let (rows, hits) = frame(&app, 130, 30);
        let find_row = |needle: &str| rows.iter().position(|r| r.contains(needle)).unwrap() as u16;
        let y = find_row("commit ");
        assert_eq!(hits.at(col_of(&rows[y as usize], "commit"), y), Some(Target::CommitButton));
        assert_eq!(hits.at(col_of(&rows[y as usize], "AI"), y), Some(Target::CommitGenerate));
        let y = find_row("message");
        assert_eq!(hits.at(col_of(&rows[y as usize], "message"), y), Some(Target::CommitBox));
        let y = find_row("staged (1)");
        let minus = rows[y as usize].chars().count() as u16 - 3;
        assert_eq!(hits.at(minus, y), Some(Target::SectionAct(crate::side::ChangeSection::Staged, crate::app::FileAct::Unstage)));
        let y = find_row(" mod.rs");
        // The − then the ↺ at the right edge.
        assert_eq!(hits.at(minus - 3, y), Some(Target::ChangeAct(0, crate::app::FileAct::Unstage)));
        assert_eq!(hits.at(minus, y), Some(Target::ChangeAct(0, crate::app::FileAct::Discard)));

        // Tab pills.
        let y = find_row("cargo watch");
        assert_eq!(hits.at(col_of(&rows[y as usize], "cargo watch"), y), Some(Target::Tab(2)));
        assert_eq!(hits.at(col_of(&rows[y as usize], "shell"), y), Some(Target::Tab(1)));

        // Right panel tabs and entries.
        let y = find_row("Changes 5");
        let row = &rows[y as usize];
        assert_eq!(hits.at(col_of(row, "Changes"), y), Some(Target::SideView(SideView::Changes)));
        assert_eq!(hits.at(col_of(row, "Files"), y), Some(Target::SideView(SideView::Files)));

        // Terminal area.
        let t = hits.rect(Target::Terminal).unwrap();
        assert_eq!(hits.at(t.x + 2, t.y + 2), Some(Target::Terminal));

        // Changes view: entry lines map to change indexes, headers do not.
        app.on_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE), false);
        let (rows, hits) = frame(&app, 130, 30);
        let y = rows.iter().position(|r| r.contains("Cargo.toml")).unwrap() as u16;
        let x = col_of(&rows[y as usize], "Cargo.toml");
        assert_eq!(hits.at(x, y), Some(Target::SideEntry(1)));
        let y = rows.iter().position(|r| r.contains("staged (1)")).unwrap() as u16;
        assert_eq!(hits.at(col_of(&rows[y as usize], "staged"), y), Some(Target::SidePanel));
    }

    #[test]
    fn renders_at_many_sizes_without_panicking() {
        let mut app = App::new(fake::projects(), fake::side_panel(), crate::agents::templates_from("", |_| false));
        let keys = [KeyCode::Down, KeyCode::Char('g'), KeyCode::Char('q'), KeyCode::Char('z')];
        for (i, code) in std::iter::once(None).chain(keys.map(Some)).enumerate() {
            if let Some(code) = code {
                app.on_key(KeyEvent::new(code, KeyModifiers::NONE), false);
            }
            for (w, h) in [(1, 1), (10, 3), (40, 10), (80, 24), (109, 30), (160, 45)] {
                let _ = render(&app, w, h);
            }
            let _ = i;
        }
    }

    #[test]
    #[ignore = "prints a snapshot; run with --ignored --nocapture"]
    fn snapshot() {
        let mut app = App::new(fake::projects(), fake::side_panel(), crate::agents::templates_from("/bin", |p| p.ends_with("claude")));
        app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE), false);
        println!("{}", render(&app, 110, 14));
        app.on_key(KeyEvent::new(KeyCode::Char('X'), KeyModifiers::NONE), false);
        println!("{}", render(&app, 110, 14));
    }

    #[test]
    fn plan_usage_in_the_header_shrinks_to_fit() {
        use crate::usage::{Provider, Usage, Window};
        let now = 1_000_000;
        let w = |label: &str, used: f64, secs: i64| Window { label: label.into(), used, resets_at: Some(now + secs) };
        let mut app = App::new(fake::projects(), fake::side_panel(), crate::agents::templates_from("", |_| false));
        app.usage = vec![
            Usage { provider: Provider::Claude, windows: vec![w("5h", 23.0, 2 * 3600 + 50 * 60), w("7d", 4.0, 6 * 86400)], error: None },
            Usage { provider: Provider::Codex, windows: vec![w("30d", 92.0, 86400)], error: None },
        ];
        let text = |room| usage_spans(&app.usage, now, room).iter().map(|s| s.content.to_string()).collect::<String>();
        let width = |room| usage_spans(&app.usage, now, room).iter().map(Span::width).sum::<usize>();
        assert_eq!(text(200), "✻ 5h 23% 2h50m  7d 4% 6d0h   ✻ 30d 92% 1d0h");
        let all = width(200);
        assert_eq!(text(all - 1), "✻ 5h 23% 2h50m  7d 4%   ✻ 30d 92% 1d0h");
        assert_eq!(text(all - 6), "✻ 5h 23% 2h50m   ✻ 30d 92% 1d0h");
        assert_eq!(text(10), "");
        // A window whose reset time passed shows as fresh.
        assert_eq!(usage_spans(&app.usage, now + 3 * 3600, 200)[2].content, "0%");
        // It reaches the header (at the real time, past those resets).
        let screen = render(&app, 140, 10);
        assert!(screen.lines().next().unwrap().contains("5h 0%  7d 0%"), "{screen}");
    }

    #[test]
    fn markdown_view_renders_and_remembers_its_size() {
        let mut app = App::new(fake::projects(), fake::side_panel(), crate::agents::templates_from("", |_| false));
        let text: String = "# Notes\n\n**bold** words\n\n".to_string() + &"- item\n".repeat(60);
        app.open_markdown("docs/notes.md".into(), Ok(text));
        let (rows, hits) = frame(&app, 100, 30);
        let screen = rows.join("\n");
        assert!(screen.contains("docs/notes.md") && screen.contains("# Notes") && screen.contains("• item"), "{screen}");
        assert!(!screen.contains("**bold**"));
        let crate::app::Overlay::Markdown(v) = &app.overlay else { panic!() };
        let (max, page) = v.fit.get();
        assert!(page > 20 && max > 30, "{max} {page}");
        assert!(hits.at(50, 15) == Some(crate::app::Target::MarkdownArea));
        // Code view: the raw text with line numbers.
        app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), false);
        let screen = render(&app, 100, 30);
        assert!(screen.contains("1 │ # Notes") && screen.contains("**bold**"), "{screen}");
        assert!(screen.contains("code"));
    }

    #[test]
    fn new_workspace_dialog_lists_branches() {
        let mut app = App::new(fake::projects(), fake::side_panel(), crate::agents::templates_from("", |_| false));
        app.on_key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE), false);
        let crate::app::Overlay::NewWorkspace { repo, .. } = &app.overlay else { panic!() };
        let repo = repo.clone();
        let b = |name: &str, current: bool| crate::git::Branch {
            name: name.into(),
            remote: name.starts_with("origin/"),
            current,
            date: "2 days ago".into(),
            subject: String::new(),
        };
        let list = (0..9).map(|i| b(&format!("feat/{i}"), false)).chain([b("main", true), b("origin/main", false)]).collect();
        app.branches_loaded(&repo, list);
        let screen = render(&app, 100, 40);
        // Scrolled so the current branch (the default base) shows.
        assert!(screen.contains("feat/4") && screen.contains("● main") && screen.contains("2 days ago") && screen.contains("5 more"), "{screen}");
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), false);
        app.on_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL), false);
        for c in "origin".chars() {
            app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE), false);
        }
        let screen = render(&app, 100, 40);
        assert!(screen.contains("origin/main") && !screen.contains("feat/0"), "{screen}");
    }

    #[test]
    fn files_panel_has_a_finder_button() {
        let mut app = App::new(fake::projects(), fake::side_panel(), crate::agents::templates_from("", |_| false));
        app.side.view = crate::side::SideView::Files;
        let (lines, hits) = frame(&app, 140, 20);
        let r = hits.rect(crate::app::Target::RevealFiles).expect("button");
        assert_eq!(r.y, 18, "on the panel's bottom edge");
        assert!(lines[18].contains("↗"), "{}", lines[18]);
    }

    #[test]
    fn workspaces_with_open_consoles_always_show_them() {
        let mut app = App::new(fake::projects(), fake::side_panel(), crate::agents::templates_from("", |_| false));
        // Every tab of the other workspaces closed: only the active one has a card line.
        let active = app.active;
        for (pi, p) in app.projects.iter_mut().enumerate() {
            for (fi, fo) in p.folders.iter_mut().enumerate() {
                for (wi, ws) in fo.workspaces.iter_mut().enumerate() {
                    if (pi, fi, wi) != (active.project, active.folder, active.workspace) {
                        for t in &mut ws.tabs {
                            t.status = crate::model::TabStatus::Exited(0);
                        }
                    }
                }
            }
        }
        // Fake workspaces aren't on disk: their card line says "missing".
        let cards = |app: &App| render(app, 140, 30).lines().filter(|l| l.contains("missing")).count();
        let before = cards(&app);
        // Open a console in another workspace (tienda › backend › dev): its line appears.
        let other = &mut app.projects[1].folders[0].workspaces[0];
        assert_eq!(other.name, "dev");
        for t in &mut other.tabs {
            t.status = crate::model::TabStatus::Running;
        }
        assert_eq!(cards(&app), before + 1, "{}", render(&app, 140, 30));
    }

    #[test]
    fn history_view_draws_commits_and_files() {
        use crate::app::Target;
        use serde_json::json;
        let mut app = App::new(fake::projects(), fake::side_panel(), crate::agents::templates_from("", |_| false));
        app.on_key(KeyEvent::new(KeyCode::Char('H'), KeyModifiers::NONE), false);
        let root = app.side.root.clone().unwrap();
        let (rows, _) = frame(&app, 130, 30);
        assert!(rows.iter().any(|r| r.contains("reading history")), "{}", rows.join("\n"));
        let (root2, skip) = app.side.history.want(&root).unwrap();
        let page = json!([
            {"hash": "a".repeat(40), "short": "aaaaaaa", "subject": "fix the cart", "author": "ana", "date": "2 hours ago", "refs": ["HEAD -> main", "tag: v1"]},
            {"hash": "b".repeat(40), "short": "bbbbbbb", "subject": "first", "author": "luis", "date": "3 days ago", "refs": []}
        ]);
        app.side.history.loaded(&root2, skip, Ok(page));
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), false);
        let hash = "a".repeat(40);
        app.side.history.files_loaded(&root, &hash, Ok(json!([{"path": "src/cart.rs", "orig": null, "mark": "M", "added": 4, "removed": 2}])));
        let (rows, hits) = frame(&app, 130, 30);
        let all = rows.join("\n");
        for needle in ["History", "fix the cart", "main v1 aaaaaaa · ana", "M cart.rs", "+4 −2", "first"] {
            assert!(all.contains(needle), "{needle:?} missing in\n{all}");
        }
        let y = rows.iter().position(|r| r.contains("cart.rs")).unwrap() as u16;
        assert_eq!(hits.at(col_of(&rows[y as usize], "cart.rs"), y), Some(Target::SideEntry(1)));
        // Enter on the file opens that commit's diff in a tab.
        app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE), false);
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), false);
        let t = app.active_tab().unwrap();
        assert_eq!(t.name, "Δ cart.rs @aaaaaaa");
        assert!(matches!(&t.kind, crate::model::TabKind::Diff { .. }));
        assert!(matches!(&t.launch, crate::model::Launch::ShellCommand { line, .. } if line.starts_with("git show")));
    }

    #[test]
    fn automation_screen_renders_each_view() {
        let d = crate::testutil::TempDir::new();
        let mut app = App::new(fake::projects(), fake::side_panel(), crate::agents::templates_from("", |_| false));
        app.auto.dir = Some(d.0.clone());
        crate::automation::save_bot(&d.0, crate::automation::Bot { name: "Revisor".into(), agent: "claude".into(), prompt: "Revisa".into(), ..Default::default() }).unwrap();
        let k = |app: &mut App, code: KeyCode| app.on_key(KeyEvent::new(code, KeyModifiers::NONE), false);
        k(&mut app, KeyCode::Char('A'));
        let all = render(&app, 120, 34);
        assert!(all.contains("3 Automations (0)") && all.contains("No tasks yet"), "{all}");
        k(&mut app, KeyCode::Char('n'));
        let all = render(&app, 120, 34);
        for needle in ["New task", "Runs", "a bot", "Revisor", "every day at", "09:00", "next:"] {
            assert!(all.contains(needle), "{needle:?} missing in\n{all}");
        }
        k(&mut app, KeyCode::Esc);
        k(&mut app, KeyCode::Char('2'));
        let all = render(&app, 120, 34);
        assert!(all.contains("Revisor") && all.contains("in view"), "{all}");
        k(&mut app, KeyCode::Enter);
        let all = render(&app, 120, 34);
        assert!(all.contains("Edit bot") && all.contains("Prompt"), "{all}");
        k(&mut app, KeyCode::Esc);
        k(&mut app, KeyCode::Char('1'));
        let all = render(&app, 120, 34);
        assert!(all.contains("Claude Code") && all.contains("Gemini"), "{all}");
        for (w, h) in [(10, 3), (40, 10), (80, 24)] {
            let _ = render(&app, w, h);
        }
    }
}
