//! Modal dialogs: new tab, rename, confirm close.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Padding, Paragraph};

use super::{centered, icons, theme};
use crate::config::{Origin, SavedCommand};
use std::path::Path;

use crate::app::{Hits, Target};
use crate::dialog::{Busy, CommitForm, Field, NewProjectForm, NewTabForm, NewWorkspaceForm, PathInput, TextInput};
use crate::palette::{Kind, Palette};
use crate::model::{Launch, TabKind};

pub(super) fn frame<'a>(title: &'a str, color: ratatui::style::Color) -> Block<'a> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(theme::fg(color))
        .title(Span::styled(format!(" {title} "), theme::bold(color)))
        .padding(Padding::horizontal(1))
}

fn label(text: &str, focused: bool) -> Line<'static> {
    let style = if focused { theme::bold(theme::ACCENT) } else { theme::dim() };
    Line::styled(text.to_string(), style)
}

/// One-line input box `width` cells wide; returns the line and the cursor
/// column (in cells). Text that doesn't fit scrolls so the cursor stays in
/// view, with "…" where it is cut.
fn input_line(input: &TextInput, focused: bool, width: u16) -> (Line<'static>, u16) {
    let border = if focused { theme::fg(theme::ACCENT) } else { theme::dim() };
    let (shown, col) = scroll_view(&input.value, input.cursor, (width as usize).saturating_sub(2));
    (Line::from(vec![Span::styled("▏ ", border), Span::raw(shown)]), 2 + col as u16)
}

/// The part of `value` to show in `room` cells so the cursor (a char index)
/// is visible, and the cursor's cell column in it.
pub(super) fn scroll_view(value: &str, cursor: usize, room: usize) -> (String, usize) {
    let chars: Vec<char> = value.chars().collect();
    let cursor = cursor.min(chars.len());
    let w = |c: &char| Span::raw(c.to_string()).width();
    let span = |a: usize, b: usize| chars[a..b].iter().map(w).sum::<usize>();
    let room = room.max(4);
    // Fits, with a cell for the cursor at the end.
    if span(0, chars.len()) < room {
        return (value.to_string(), span(0, cursor));
    }
    // First char shown: as far left as possible while the cursor (plus a
    // cell for "…" on each side) still fits.
    let tail = 1 + usize::from(cursor < chars.len());
    let mut start = 0;
    while start < cursor && usize::from(start > 0) + span(start, cursor) + tail > room {
        start += 1;
    }
    let mut used = usize::from(start > 0);
    let mut end = start;
    while end < chars.len() {
        let after = usize::from(end + 1 < chars.len());
        if used + w(&chars[end]) + after > room {
            break;
        }
        used += w(&chars[end]);
        end += 1;
    }
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    out.extend(&chars[start..end]);
    if end < chars.len() {
        out.push('…');
    }
    (out, usize::from(start > 0) + span(start, cursor))
}

fn launch_hint(launch: &Launch) -> String {
    match launch {
        Launch::Shell => "$SHELL -l".into(),
        Launch::Program { command, args } => {
            std::iter::once(command.as_str()).chain(args.iter().map(String::as_str)).collect::<Vec<_>>().join(" ")
        }
        Launch::ShellCommand { line, .. } => line.clone(),
    }
}

pub fn new_tab(f: &mut Frame, form: &NewTabForm) {
    let options = form.options() as u16;
    let extra = if form.is_custom() { 3 } else { 0 };
    let err = u16::from(form.error.is_some());
    let wide = if form.is_custom() { f.area().width.saturating_sub(6).clamp(56, 100) } else { 56 };
    let area = centered(f.area(), wide, options + 7 + extra + err);
    f.render_widget(Clear, area);
    let block = frame(crate::i18n::tr("new tab", "nueva tab"), theme::ACCENT);
    let inner = block.inner(area);
    f.render_widget(block, area);

    let mut lines = vec![label(crate::i18n::tr("template", "plantilla"), form.focus == Field::Template)];
    for (i, t) in form.templates.iter().enumerate() {
        let (icon, color) = icons::tab(&t.kind);
        let sel = i == form.selected;
        let mut line = Line::from(vec![
            Span::styled(if sel { "› " } else { "  " }, theme::fg(theme::ACCENT)),
            Span::styled(format!("{icon} "), theme::fg(color)),
            Span::styled(t.label.clone(), if sel { theme::bold(theme::ACCENT) } else { Style::new() }),
            Span::styled(format!("  {}", launch_hint(&t.launch)), theme::dim()),
        ]);
        if sel && form.focus == Field::Template {
            line = theme::highlight(line);
        }
        lines.push(line);
    }
    let sel = form.is_custom();
    let (cicon, ccolor) = icons::tab(&TabKind::Command);
    let mut custom = Line::from(vec![
        Span::styled(if sel { "› " } else { "  " }, theme::fg(theme::ACCENT)),
        Span::styled(format!("{cicon} "), theme::fg(ccolor)),
        Span::styled(crate::i18n::tr("command…", "comando…"), if sel { theme::bold(theme::ACCENT) } else { Style::new() }),
        Span::styled(crate::i18n::tr("  any shell line", "  cualquier línea de shell"), theme::dim()),
    ]);
    if sel && form.focus == Field::Template {
        custom = theme::highlight(custom);
    }
    lines.push(custom);

    let mut cursor = None;
    if form.is_custom() {
        lines.push(Line::raw(""));
        lines.push(label(crate::i18n::tr("command", "comando"), form.focus == Field::Command));
        let (l, col) = input_line(&form.command, form.focus == Field::Command, inner.width);
        if form.focus == Field::Command {
            cursor = Some((col, lines.len() as u16));
        }
        lines.push(l);
    }
    lines.push(Line::raw(""));
    lines.push(label(crate::i18n::tr("name", "nombre"), form.focus == Field::Name));
    let (l, col) = input_line(&form.name, form.focus == Field::Name, inner.width);
    if form.focus == Field::Name {
        cursor = Some((col, lines.len() as u16));
    }
    lines.push(l);
    if let Some(e) = &form.error {
        lines.push(Line::styled(e.clone(), theme::fg(theme::ERR)));
    }

    f.render_widget(Paragraph::new(lines), inner);
    set_cursor(f, inner, cursor);
}

pub fn rename(f: &mut Frame, target: crate::app::RenameTarget, input: &TextInput) {
    use crate::app::RenameTarget;
    let area = centered(f.area(), 44, 5);
    f.render_widget(Clear, area);
    let title = match target {
        RenameTarget::Tab => crate::i18n::tr("rename tab", "renombrar tab"),
        RenameTarget::Project(_) => crate::i18n::tr("rename project", "renombrar proyecto"),
        RenameTarget::Folder { .. } => crate::i18n::tr("rename folder", "renombrar carpeta"),
    };
    let block = frame(title, theme::ACCENT);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let (l, col) = input_line(input, true, inner.width);
    f.render_widget(Paragraph::new(vec![Line::raw(""), l]), inner);
    set_cursor(f, inner, Some((col, 1)));
}

pub fn confirm_close(f: &mut Frame, name: &str) {
    let area = centered(f.area(), 48, 7);
    f.render_widget(Clear, area);
    let block = frame(crate::i18n::tr("close tab", "cerrar tab"), theme::WARN);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let text = vec![
        Line::raw(""),
        Line::from(vec![
            Span::raw(crate::i18n::tr("\"", "«")),
            Span::styled(name.to_string(), theme::bold(theme::WARN)),
            Span::raw(crate::i18n::tr("\" is still running.", "» sigue corriendo.")),
        ]),
        Line::raw(""),
        Line::from(vec![
            Span::styled("y", theme::fg(theme::INFO)),
            Span::styled(crate::i18n::tr(" close and kill the process   ", " cerrar y matar el proceso   "), theme::dim()),
            Span::styled("n", theme::fg(theme::INFO)),
            Span::styled(crate::i18n::tr(" cancel", " cancelar"), theme::dim()),
        ]),
    ];
    f.render_widget(Paragraph::new(text), inner);
}

pub(super) fn set_cursor(f: &mut Frame, inner: Rect, at: Option<(u16, u16)>) {
    if let Some((x, y)) = at
        && x < inner.width
        && y < inner.height
    {
        f.set_cursor_position((inner.x + x, inner.y + y));
    }
}

/// Rows of folder suggestions under a path field.
const SUGGESTION_ROWS: usize = 8;

/// The path field plus its folder suggestions (always `SUGGESTION_ROWS`
/// lines so the box does not jump). Returns the lines and the cursor column.
fn path_field(p: &PathInput, active: bool, width: u16) -> (Vec<Line<'static>>, u16) {
    let (l, col) = input_line(&p.input, active, width);
    let mut lines = vec![l];
    let first = p.selected.saturating_sub(SUGGESTION_ROWS - 1);
    for (i, s) in p.suggestions.iter().enumerate().skip(first).take(SUGGESTION_ROWS) {
        let (icon, color) = if s.repo { (icons::branch(), theme::BRANCH) } else { (icons::folder(false), theme::INFO) };
        let line = Line::from(vec![
            Span::raw("  "),
            Span::styled(format!("{icon} "), theme::fg(color)),
            Span::raw(format!("{}/", s.name)),
            Span::styled(if s.repo { "  git" } else { "" }, theme::dim()),
        ]);
        lines.push(if active && i == p.selected { theme::highlight(line) } else { line });
    }
    if p.suggestions.is_empty() {
        lines.push(Line::styled(crate::i18n::tr("  (no folders here)", "  (sin carpetas aquí)"), theme::dim()));
    }
    lines.resize(SUGGESTION_ROWS + 1, Line::raw(""));
    (lines, col)
}

pub fn new_project(f: &mut Frame, form: &NewProjectForm) {
    let err = u16::from(form.error.is_some());
    let area = centered(f.area(), 64, 9 + SUGGESTION_ROWS as u16 + err);
    f.render_widget(Clear, area);
    let block = frame(crate::i18n::tr("new project", "nuevo proyecto"), theme::ACCENT);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let mut lines = vec![label(crate::i18n::tr("folder (git repo)", "carpeta (repo git)"), form.on_path)];
    let (field, pcol) = path_field(&form.path, form.on_path, inner.width);
    lines.extend(field);
    lines.push(Line::styled(crate::i18n::tr("↑↓ choose · Tab complete · ⏎ accept", "↑↓ elegir · Tab completar · ⏎ aceptar"), theme::dim()));
    lines.push(label(crate::i18n::tr("name", "nombre"), !form.on_path));
    let name_row = lines.len() as u16;
    let (l, ncol) = input_line(&form.name, !form.on_path, inner.width);
    lines.push(l);
    if let Some(e) = &form.error {
        lines.push(Line::styled(e.clone(), theme::fg(theme::ERR)));
    }
    f.render_widget(Paragraph::new(lines), inner);
    set_cursor(f, inner, Some(if form.on_path { (pcol, 1) } else { (ncol, name_row) }));
}

pub fn add_folder(f: &mut Frame, input: &PathInput, project: &str) {
    let area = centered(f.area(), 64, 6 + SUGGESTION_ROWS as u16);
    f.render_widget(Clear, area);
    let title = trf!("add folder to {project}", "añadir carpeta a {project}");
    let block = frame(&title, theme::ACCENT);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let mut lines = vec![label(crate::i18n::tr("folder (git repo)", "carpeta (repo git)"), true)];
    let (field, col) = path_field(input, true, inner.width);
    lines.extend(field);
    lines.push(Line::styled(crate::i18n::tr("↑↓ choose · Tab complete · ⏎ add", "↑↓ elegir · Tab completar · ⏎ añadir"), theme::dim()));
    f.render_widget(Paragraph::new(lines), inner);
    set_cursor(f, inner, Some((col, 1)));
}

pub fn commands(f: &mut Frame, list: &[SavedCommand], selected: usize) {
    let area = centered(f.area(), 64, list.len() as u16 + 4);
    f.render_widget(Clear, area);
    let block = frame(crate::i18n::tr("saved commands", "comandos guardados"), theme::ACCENT);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let mut lines = vec![Line::raw("")];
    for (i, c) in list.iter().enumerate() {
        let key = match c.key {
            Some(k) => k.to_string(),
            None if i < 9 => (i + 1).to_string(),
            None => " ".into(),
        };
        let origin = match c.origin {
            Origin::Global => "global",
            Origin::Project => crate::i18n::tr("project", "proyecto"),
            Origin::Folder => crate::i18n::tr("folder", "carpeta"),
            Origin::Repo => ".deck.toml",
        };
        let left = vec![
            Span::styled(format!(" {key} "), Style::new().bg(theme::SEL_BG).fg(ratatui::style::Color::White)),
            Span::raw("  "),
            Span::styled(c.name.clone(), if i == selected { theme::bold(theme::ACCENT) } else { Style::new() }),
            Span::styled(format!("  {}", c.run), theme::dim()),
        ];
        let lw: usize = left.iter().map(|s| s.width()).sum();
        let gap = (inner.width as usize).saturating_sub(lw + origin.len()).max(1);
        let mut spans = left;
        spans.push(Span::raw(" ".repeat(gap)));
        spans.push(Span::styled(origin, theme::dim()));
        let line = Line::from(spans);
        lines.push(if i == selected { theme::highlight(line) } else { line });
    }
    f.render_widget(Paragraph::new(lines), inner);
}

pub fn relaunch(f: &mut Frame, count: usize) {
    let area = centered(f.area(), 54, 7);
    f.render_widget(Clear, area);
    let block = frame(crate::i18n::tr("relaunch", "relanzar"), theme::ACCENT);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let plural = if count == 1 {
        crate::i18n::tr("saved tab has no", "tab guardada no tiene")
    } else {
        crate::i18n::tr("saved tabs have no", "tabs guardadas no tienen")
    };
    let text = vec![
        Line::raw(""),
        Line::from(vec![Span::styled(count.to_string(), theme::bold(theme::ACCENT)), Span::raw(trf!(" {plural} process.", " {plural} proceso."))]),
        Line::raw(""),
        Line::from(vec![
            Span::styled("y", theme::fg(theme::INFO)),
            Span::styled(crate::i18n::tr(" relaunch all now   ", " relanzar todas ahora   "), theme::dim()),
            Span::styled("n", theme::fg(theme::INFO)),
            Span::styled(crate::i18n::tr(" each when opened", " cada una al abrirla"), theme::dim()),
        ]),
    ];
    f.render_widget(Paragraph::new(text), inner);
}

fn tilde(p: &Path) -> String {
    match std::env::var_os("HOME").map(std::path::PathBuf::from) {
        Some(h) if p.starts_with(&h) => format!("~/{}", p.strip_prefix(&h).unwrap_or(p).display()),
        _ => p.display().to_string(),
    }
}

pub fn new_workspace(f: &mut Frame, form: &NewWorkspaceForm, repo: &Path, folder: &str) {
    let err = u16::from(form.error.is_some());
    let list = !form.branches.is_empty();
    let rows = if list { crate::dialog::BRANCH_ROWS as u16 + 1 } else { 0 };
    let area = centered(f.area(), 64, 10 + err + rows);
    f.render_widget(Clear, area);
    let title = trf!("new workspace in {folder}", "nuevo workspace en {folder}");
    let block = frame(&title, theme::ACCENT);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let branch = form.branch.value.trim();
    let mut lines = vec![label(crate::i18n::tr("branch (new or existing)", "rama (nueva o existente)"), !form.on_base)];
    let (l, bcol) = input_line(&form.branch, !form.on_base, inner.width);
    lines.push(l);
    lines.push(label(crate::i18n::tr("from (↑↓ to pick a branch)", "desde (↑↓ para elegir rama)"), form.on_base));
    let (l, basecol) = input_line(&form.base, form.on_base, inner.width);
    lines.push(l);
    if list {
        lines.extend(branch_list(form, inner.width as usize));
    }
    lines.push(Line::raw(""));
    let where_ = if branch.is_empty() {
        crate::i18n::tr("git worktree at <repo>-wt/<branch>", "git worktree en <repo>-wt/<rama>").to_string()
    } else {
        trf!("git worktree at {}", "git worktree en {}", tilde(&crate::git::worktree_path(repo, branch)))
    };
    lines.push(Line::styled(where_, theme::dim()));
    lines.push(Line::styled(crate::i18n::tr("an existing branch is used as is and «from» is ignored", "si la rama ya existe se usa tal cual y se ignora «desde»"), theme::dim()));
    if let Some(e) = &form.error {
        lines.push(Line::styled(e.clone(), theme::fg(theme::ERR)));
    }
    f.render_widget(Paragraph::new(lines), inner);
    set_cursor(f, inner, Some(if form.on_base { (basecol, 3) } else { (bcol, 1) }));
}

/// The branches matching the base field, the picked one highlighted;
/// always `BRANCH_ROWS` lines and a count.
fn branch_list(form: &NewWorkspaceForm, width: usize) -> Vec<Line<'static>> {
    let rows = crate::dialog::BRANCH_ROWS;
    let matches = form.matches();
    let first = form.picked.map_or(0, |p| p.saturating_sub(rows - 1));
    let mut out = Vec::with_capacity(rows + 1);
    for (i, b) in matches.iter().enumerate().skip(first).take(rows) {
        let mark = if b.current { "● " } else { "  " };
        let color = if b.remote { theme::INFO } else { theme::BRANCH };
        let date = b.date.clone();
        let room = width.saturating_sub(date.chars().count() + 4);
        let name = super::panels::truncate(&b.name, room);
        let pad = width.saturating_sub(2 + Span::raw(name.as_str()).width() + date.chars().count() + 1);
        let line = Line::from(vec![
            Span::styled(mark, theme::fg(theme::OK)),
            Span::styled(name, theme::fg(color)),
            Span::raw(" ".repeat(pad + 1)),
            Span::styled(date, theme::dim()),
        ]);
        out.push(if form.picked == Some(i) && form.on_base { theme::highlight(line) } else { line });
    }
    if matches.is_empty() {
        out.push(Line::styled(
            crate::i18n::tr("  no branch matches; the text is used as the ref", "  ninguna rama coincide; se usa el texto como ref"),
            theme::dim(),
        ));
    }
    out.resize(rows, Line::raw(""));
    let more = matches.len().saturating_sub(rows);
    out.push(if more > 0 {
        Line::styled(trf!("  … {more} more, type to filter", "  … {more} más, escribe para filtrar"), theme::dim())
    } else {
        Line::raw("")
    });
    out
}

pub fn confirm_delete_ws(f: &mut Frame, path: &Path, branch: &str, delete_branch: bool, missing: bool) {
    let area = centered(f.area(), 64, 9);
    f.render_widget(Clear, area);
    let block = frame(crate::i18n::tr("delete workspace", "borrar workspace"), theme::WARN);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let key = |k: &'static str| Span::styled(k, theme::fg(theme::INFO));
    let mut text = vec![
        Line::raw(""),
        Line::from(vec![Span::styled(branch.to_string(), theme::bold(theme::WARN)), Span::styled(format!("  {}", tilde(path)), theme::dim())]),
        Line::raw(""),
    ];
    if missing {
        text.push(Line::raw(crate::i18n::tr("The folder no longer exists: it is removed from deck and git worktree prune runs.", "La carpeta ya no existe: se quita de deck y se hace git worktree prune.")));
        text.push(Line::raw(""));
        text.push(Line::from(vec![key("y"), Span::styled(crate::i18n::tr(" remove   ", " quitar   "), theme::dim()), key("n"), Span::styled(crate::i18n::tr(" cancel", " cancelar"), theme::dim())]));
    } else {
        text.push(Line::raw(crate::i18n::tr("No uncommitted changes. Its tabs are closed and the folder is deleted.", "Sin cambios sin commit. Se cierran sus tabs y se borra la carpeta.")));
        let mark = if delete_branch { "[x]" } else { "[ ]" };
        text.push(Line::from(vec![
            key("b"),
            Span::raw(trf!(" {mark} also delete the branch (only if merged)", " {mark} borrar también la rama (solo si está mergeada)")),
        ]));
        text.push(Line::raw(""));
        text.push(Line::from(vec![key("y"), Span::styled(crate::i18n::tr(" delete   ", " borrar   "), theme::dim()), key("n"), Span::styled(crate::i18n::tr(" cancel", " cancelar"), theme::dim())]));
    }
    f.render_widget(Paragraph::new(text), inner);
}

fn help_nav() -> Vec<(&'static str, &'static str)> {
    use crate::i18n::tr;
    vec![
        ("↑↓ j k", tr("workspace or project", "workspace o proyecto")),
        ("⏎ · ← →", tr("on a project: fold / open", "en un proyecto: plegar / abrir")),
        ("X · ×", tr("on a project: remove it from deck", "en un proyecto: quitarlo de deck")),
        ("K J · ⇧↑↓", tr("move the project up / down", "subir / bajar el proyecto")),
        ("o · ␣", tr("show in Finder · open in its app", "mostrar en Finder · abrir en su app")),
        (tr("⌘C ⌘V · drop", "⌘C ⌘V · soltar"), tr("copy / paste files in Files", "copiar / pegar archivos en Archivos")),
        ("←→ h l · 1-9", "tab"),
        ("⌥←→ · C-Tab · C-a 1-9", tr("tab, also from inside one", "tab, también dentro de una")),
        ("⏎", tr("enter the tab", "entrar en la tab")),
        ("n · x · r", tr("new · close · rename tab", "nueva · cerrar · renombrar tab")),
        ("r · R", tr("rename project (on it) · folder", "renombrar proyecto (encima) · carpeta")),
        ("c · s", tr("run · save command", "lanzar · guardar comando")),
        ("C", tr("commit (C-g generates it with AI)", "commit (C-g lo genera con IA)")),
        ("w · X", tr("new · delete workspace", "nuevo · borrar workspace")),
        ("p · a", tr("new project · add folder", "nuevo proyecto · añadir carpeta")),
        ("f · g · H · Tab", tr("files · changes · history · focus", "archivos · cambios · historial · foco")),
        ("e", tr("open in the editor", "abrir en el editor")),
        (tr("⏎ on a .md", "⏎ en un .md"), tr("preview (c code · e edit)", "vista previa (c código · e editar)")),
        ("b · z", tr("right panel · zen", "panel derecho · zen")),
        ("PgUp", tr("tab history", "historial de la tab")),
        ("B · A", tr("bots · automations (agents: palette)", "bots · automatizaciones (agentes: paleta)")),
        ("q", tr("quit (detach or kill)", "salir (desacoplar o matar)")),
    ]
}

pub fn help(f: &mut Frame, esc: crate::input::EscMode) {
    use crate::input::EscMode;
    use crate::i18n::tr;
    let back = tr("back to navigation", "volver a navegación");
    let term: Vec<(&str, &str)> = match esc {
        EscMode::Exit => vec![("Esc", back), ("C-a Esc · Alt+Esc", tr("send Esc to the program", "mandar Esc al programa"))],
        EscMode::Program => vec![("C-a Esc", back)],
        EscMode::Auto => vec![
            ("Esc (shell, claude…)", back),
            ("Esc (vim, less…)", tr("goes to the program", "va al programa")),
            ("C-a Esc", tr("the opposite", "lo contrario")),
        ],
    };
    let term = term.into_iter().chain([
        ("C-a C-a", tr("send C-a", "mandar C-a")),
        ("C-a [ · S-PgUp", tr("history", "historial")),
        (tr("drag · ⌘C", "arrastrar · ⌘C"), tr("select text · copy it", "seleccionar texto · copiarlo")),
        ("C-a z · C-a b", tr("zen · right panel", "zen · panel derecho")),
        ("C-a ?", tr("this help", "esta ayuda")),
    ]);
    let scroll = [
        ("↑↓ j k · PgUp PgDn", tr("line · page", "línea · página")),
        ("C-u C-d · g G", tr("half page · top/bottom", "media página · inicio/final")),
        ("⏎ · Esc q", tr("back to typing · quit", "volver a escribir · salir")),
    ];
    let key_w: usize = 22;
    let mut lines = vec![Line::raw("")];
    let section = |title: &str, rows: &mut dyn Iterator<Item = (&str, &str)>, lines: &mut Vec<Line<'static>>| {
        lines.push(Line::styled(title.to_string(), theme::bold(theme::ACCENT)));
        for (k, what) in rows {
            let pad = key_w.saturating_sub(Span::raw(k).width());
            lines.push(Line::from(vec![
                Span::styled(format!("  {k}{}", " ".repeat(pad)), theme::fg(theme::INFO)),
                Span::raw(what.to_string()),
            ]));
        }
        lines.push(Line::raw(""));
    };
    section(tr("navigation", "navegación"), &mut help_nav().into_iter(), &mut lines);
    section(tr("in a tab", "en una tab"), &mut term.into_iter(), &mut lines);
    section(tr("history", "historial"), &mut scroll.into_iter(), &mut lines);
    let area = centered(f.area(), 66, lines.len() as u16 + 2);
    f.render_widget(Clear, area);
    let block = frame(tr("help", "ayuda"), theme::ACCENT);
    let inner = block.inner(area);
    f.render_widget(block, area);
    f.render_widget(Paragraph::new(lines), inner);
}

fn kind_tag(k: Kind) -> (&'static str, ratatui::style::Color) {
    match k {
        Kind::Tab => ("tab", theme::OK),
        Kind::Workspace => ("ws", theme::BRANCH),
        Kind::File => (crate::i18n::tr("file", "archivo"), theme::INFO),
        Kind::Command => ("cmd", theme::WARN),
        Kind::Template => (crate::i18n::tr("new", "nueva"), theme::OK),
        Kind::Action => (crate::i18n::tr("action", "acción"), theme::ACCENT),
    }
}

pub fn palette(f: &mut Frame, p: &Palette, hits: &mut Hits) {
    let full = f.area();
    let width = full.width.saturating_sub(4).min(84);
    let rows = (full.height.saturating_sub(8)).clamp(3, 16);
    let height = rows + 4;
    let area = Rect::new(full.x + (full.width.saturating_sub(width)) / 2, full.y + full.height.saturating_sub(height).min(3), width, height.min(full.height));
    f.render_widget(Clear, area);
    let block = frame(crate::i18n::tr("go to…", "ir a…"), theme::ACCENT);
    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.height < 2 {
        return;
    }

    let count = format!("{}", p.matches.len());
    let (input, col) = input_line(&p.input, true, inner.width.saturating_sub(count.len() as u16 + 1));
    let mut input_spans = input.spans;
    let used: usize = input_spans.iter().map(|s| s.width()).sum();
    input_spans.push(Span::raw(" ".repeat((inner.width as usize).saturating_sub(used + count.len()))));
    input_spans.push(Span::styled(count, theme::dim()));
    let mut lines = vec![Line::from(input_spans), Line::styled("─".repeat(inner.width as usize), theme::dim())];

    let visible = inner.height.saturating_sub(2) as usize;
    let first = p.selected.saturating_sub(visible.saturating_sub(1));
    if p.matches.is_empty() {
        lines.push(Line::styled(crate::i18n::tr("no matches", "nada coincide"), theme::dim()));
    }
    for (i, m) in p.matches.iter().enumerate().skip(first).take(visible) {
        let e = &p.entries[m.entry];
        let (tag, color) = kind_tag(e.kind);
        let mut spans = vec![Span::styled(format!("{tag:>7} "), theme::fg(color))];
        let sel = i == p.selected;
        let base = if sel { Style::new().add_modifier(ratatui::style::Modifier::BOLD) } else { Style::new() };
        let hl = theme::bold(theme::ACCENT);
        // Label with matched chars highlighted.
        let mut run = String::new();
        let mut run_hl = false;
        for (ci, c) in e.label.chars().enumerate() {
            let h = m.positions.contains(&ci);
            if h != run_hl && !run.is_empty() {
                spans.push(Span::styled(std::mem::take(&mut run), if run_hl { hl } else { base }));
            }
            run_hl = h;
            run.push(c);
        }
        if !run.is_empty() {
            spans.push(Span::styled(run, if run_hl { hl } else { base }));
        }
        if !e.detail.is_empty() {
            spans.push(Span::styled(format!("  {}", e.detail), theme::dim()));
        }
        let line = super::panels::ellipsize(Line::from(spans), inner.width as usize);
        let y = inner.y + lines.len() as u16;
        hits.push(Rect::new(inner.x, y, inner.width, 1), Target::PaletteEntry(i));
        lines.push(if sel { theme::highlight(line) } else { line });
    }
    f.render_widget(Paragraph::new(lines), inner);
    set_cursor(f, inner, Some((col, 0)));
}

/// Frame for an image preview; returns where the image goes (main draws
/// it with the kitty graphics protocol).
pub fn image(f: &mut Frame, rel: &Path) -> Rect {
    let full = f.area();
    let area = centered(full, full.width.saturating_sub(8).max(20), full.height.saturating_sub(4).max(6));
    f.render_widget(Clear, area);
    let name = rel.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let block = frame(&name, theme::ACCENT);
    let inner = block.inner(area);
    f.render_widget(block, area);
    inner
}

/// The Markdown view, nearly full screen; returns its area.
pub fn markdown(f: &mut Frame, v: &crate::app::MdView) -> Rect {
    let full = f.area();
    let area = centered(full, full.width.saturating_sub(6).clamp(20, 110), full.height.saturating_sub(2).max(6));
    f.render_widget(Clear, area);
    let name = v.rel.display().to_string();
    let mode = if v.code { crate::i18n::tr("code", "código") } else { crate::i18n::tr("preview", "vista previa") };
    let block = frame(&name, theme::ACCENT).title_bottom(
        Line::from(Span::styled(format!(" {mode} · c "), theme::dim())).right_aligned(),
    );
    let inner = block.inner(area);
    f.render_widget(block, area);
    let lines = if v.code {
        crate::markdown::source(&v.text)
    } else {
        crate::markdown::render(&v.text, inner.width)
    };
    let rows = inner.height as usize;
    let max = lines.len().saturating_sub(rows);
    v.fit.set((max, rows));
    let scroll = v.scroll.min(max);
    let shown: Vec<Line> = lines.into_iter().skip(scroll).take(rows).collect();
    f.render_widget(Paragraph::new(shown), inner);
    // Where in the file: a percentage when it doesn't fit.
    if let Some(pct) = (scroll * 100).checked_div(max) {
        let pct = format!(" {pct}% ");
        let w = pct.chars().count() as u16;
        if area.width > w + 4 {
            let at = Rect::new(area.x + area.width - w - 2, area.y, w, 1);
            f.render_widget(Paragraph::new(Span::styled(pct, theme::dim())), at);
        }
    }
    inner
}

pub fn confirm_trash(f: &mut Frame, rel: &Path, is_dir: bool) {
    let area = centered(f.area(), 60, 7);
    f.render_widget(Clear, area);
    let block = frame(crate::i18n::tr("delete", "borrar"), theme::WARN);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let (en, es) = if is_dir { ("folder", "la carpeta") } else { ("file", "el archivo") };
    let what = crate::i18n::tr(en, es);
    let key = |k: &'static str| Span::styled(k, theme::fg(theme::INFO));
    let text = vec![
        Line::raw(""),
        Line::from(vec![
            Span::raw(trf!("Move {what} ", "¿Mover {what} ")),
            Span::styled(rel.display().to_string(), theme::bold(theme::WARN)),
            Span::raw(crate::i18n::tr(" to the Trash?", " a la Papelera?")),
        ]),
        Line::raw(""),
        Line::from(vec![key("y"), Span::styled(crate::i18n::tr(" move   ", " mover   "), theme::dim()), key("n"), Span::styled(crate::i18n::tr(" cancel", " cancelar"), theme::dim())]),
    ];
    f.render_widget(Paragraph::new(text).wrap(ratatui::widgets::Wrap { trim: true }), inner);
}

pub fn commit(f: &mut Frame, form: &CommitForm, branch: &str, tick: u64) {
    let full = f.area();
    let width = full.width.saturating_sub(4).min(76);
    let msg_rows = 6u16;
    let err = u16::from(form.error.is_some());
    let area = centered(full, width, msg_rows + 8 + err);
    f.render_widget(Clear, area);
    let title = trf!("commit on {branch}", "commit en {branch}");
    let block = frame(&title, theme::ACCENT);
    let inner = block.inner(area);
    f.render_widget(block, area);

    let what = match (form.all, form.staged) {
        (true, 0) => trf!("{} file(s): all, nothing is staged", "{} archivo(s): todo, no hay nada en stage", form.total),
        (true, _) => trf!("{} file(s): all  · C-t staged only", "{} archivo(s): todo  · C-t solo lo de stage", form.total),
        (false, _) => trf!("{} staged file(s)  · C-t include all ({})", "{} archivo(s) en stage  · C-t incluir todo ({})", form.count(), form.total),
    };
    let mut lines = vec![Line::styled(what, theme::dim()), label(crate::i18n::tr("message", "mensaje"), form.busy.is_none())];

    // Message box: the lines around the cursor.
    let (cl, cc) = form.message.line_col();
    let all: Vec<&str> = form.message.value.split('\n').collect();
    let first = cl.saturating_sub(msg_rows as usize - 1);
    let w = inner.width as usize;
    let mut cursor = None;
    match form.busy {
        Some(Busy::Generating) => {
            let model = form.models.get(form.model).map(String::as_str).unwrap_or("");
            lines.push(Line::styled(trf!("{} generating with {model}…  Esc cancels", "{} generando con {model}…  Esc cancela", theme::spinner(tick)), theme::fg(theme::OK)));
            lines.resize(lines.len() + msg_rows as usize - 1, Line::raw(""));
        }
        _ => {
            if form.message.value.is_empty() {
                lines.push(Line::styled(crate::i18n::tr("type the message or press C-g to generate it", "escribe el mensaje o pulsa C-g para generarlo"), theme::dim()));
                cursor = Some((0u16, 2u16));
            }
            for (i, l) in all.iter().enumerate().skip(first).take(msg_rows as usize) {
                if form.message.value.is_empty() {
                    break;
                }
                // Long lines show their end when the cursor is there.
                let chars: Vec<char> = l.chars().collect();
                let skip = if i == cl { cc.saturating_sub(w.saturating_sub(1)) } else { 0 };
                let shown: String = chars.iter().skip(skip).take(w).collect();
                let style = if i == 0 { Style::new().add_modifier(ratatui::style::Modifier::BOLD) } else { Style::new() };
                if i == cl {
                    cursor = Some(((cc - skip) as u16, 2 + (i - first) as u16));
                }
                lines.push(Line::styled(shown, style));
            }
            let used = lines.len();
            lines.resize(used.max(2 + msg_rows as usize), Line::raw(""));
        }
    }
    lines.push(Line::styled("─".repeat(w), theme::dim()));
    let model_line = if form.models.is_empty() {
        Line::styled(crate::i18n::tr("no AI models · add [[commit_model]] to config.toml", "sin modelos de IA · añade [[commit_model]] a config.toml"), theme::dim())
    } else {
        let mut spans = vec![Span::styled(crate::i18n::tr("model  ", "modelo  "), theme::dim())];
        for (i, m) in form.models.iter().enumerate() {
            if i > 0 {
                spans.push(Span::styled(" · ", theme::dim()));
            }
            spans.push(if i == form.model { Span::styled(m.clone(), theme::bold(theme::ACCENT)) } else { Span::styled(m.clone(), theme::dim()) });
        }
        Line::from(spans)
    };
    lines.push(super::panels::ellipsize(model_line, w));
    let key = |k: &'static str| Span::styled(k, theme::fg(theme::INFO));
    let d = |t: &'static str| Span::styled(t, theme::dim());
    lines.push(Line::from(vec![
        key("⏎"), d(" commit  "), key("⇧⏎ C-j"), d(crate::i18n::tr(" newline  ", " línea  ")), key("C-g"), d(crate::i18n::tr(" generate  ", " generar  ")), key("Tab"), d(crate::i18n::tr(" model", " modelo")),
    ]));
    if form.busy == Some(Busy::Committing) {
        lines.push(Line::styled(trf!("{} committing…", "{} haciendo commit…", theme::spinner(tick)), theme::fg(theme::OK)));
    } else if let Some(e) = &form.error {
        lines.push(Line::styled(e.clone(), theme::fg(theme::ERR)));
    }
    f.render_widget(Paragraph::new(lines), inner);
    set_cursor(f, inner, if form.busy.is_none() { cursor } else { None });
}

/// The model list, opened under the model button (or centered).
pub fn model_pick(f: &mut Frame, models: &[crate::config::CommitModel], selected: usize, anchor: Option<Rect>, hits: &mut Hits) {
    let full = f.area();
    let w = (models.iter().map(|m| m.name.chars().count()).max().unwrap_or(10) as u16 + 6).min(full.width);
    let h = (models.len() as u16 + 2).min(full.height);
    let area = match anchor {
        Some(r) => {
            let x = r.right().saturating_sub(w).max(full.x);
            let y = if r.bottom() + h <= full.bottom() { r.bottom() } else { r.y.saturating_sub(h) };
            Rect::new(x, y, w, h)
        }
        None => centered(full, w, h),
    };
    f.render_widget(Clear, area);
    let block = frame(crate::i18n::tr("model", "modelo"), theme::ACCENT);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let lines: Vec<Line> = models
        .iter()
        .enumerate()
        .map(|(i, m)| {
            hits.push(Rect::new(inner.x, inner.y + i as u16, inner.width, 1), Target::ModelEntry(i));
            let line = Line::from(vec![Span::raw(if i == selected { "● " } else { "  " }), Span::raw(m.name.clone())]);
            if i == selected { theme::highlight(line) } else { line }
        })
        .collect();
    f.render_widget(Paragraph::new(lines), inner);
}

pub fn confirm_discard(f: &mut Frame, path: &str, section: crate::side::ChangeSection) {
    let area = centered(f.area(), 62, 8);
    f.render_widget(Clear, area);
    let block = frame(crate::i18n::tr("discard", "descartar"), theme::WARN);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let new = section == crate::side::ChangeSection::Untracked;
    let question = if new {
        crate::i18n::tr("Move to the Trash ", "¿Mover a la Papelera ")
    } else {
        crate::i18n::tr("Discard the changes to ", "¿Descartar los cambios de ")
    };
    let note = if new {
        crate::i18n::tr("it is a new file: not in git", "es un archivo nuevo: no está en git")
    } else {
        crate::i18n::tr("reverts to the git version; your version is copied to the Trash", "vuelve a la versión de git; tu versión se copia a la Papelera")
    };
    let key = |k: &'static str| Span::styled(k, theme::fg(theme::INFO));
    let text = vec![
        Line::raw(""),
        Line::from(vec![Span::raw(question), Span::styled(path.to_string(), theme::bold(theme::WARN)), Span::raw("?")]),
        Line::styled(note, theme::dim()),
        Line::raw(""),
        Line::from(vec![key("y"), Span::styled(crate::i18n::tr(" discard   ", " descartar   "), theme::dim()), key("n"), Span::styled(crate::i18n::tr(" cancel", " cancelar"), theme::dim())]),
    ];
    f.render_widget(Paragraph::new(text).wrap(ratatui::widgets::Wrap { trim: true }), inner);
}

pub fn confirm_remove_project(f: &mut Frame, name: &str, alive: usize) {
    let area = centered(f.area(), 60, 9);
    f.render_widget(Clear, area);
    let block = frame(crate::i18n::tr("remove project", "quitar proyecto"), theme::WARN);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let key = |k: &'static str| Span::styled(k, theme::fg(theme::INFO));
    let procs = match alive {
        0 => crate::i18n::tr("It has no live processes.", "No tiene procesos vivos.").to_string(),
        1 => crate::i18n::tr("1 live process in its tabs will be closed.", "Se cierra 1 proceso vivo de sus tabs.").to_string(),
        n => trf!("{n} live processes in its tabs will be closed.", "Se cierran {n} procesos vivos de sus tabs."),
    };
    let text = vec![
        Line::raw(""),
        Line::from(vec![Span::raw(crate::i18n::tr("Remove ", "¿Quitar ")), Span::styled(name.to_string(), theme::bold(theme::WARN)), Span::raw(crate::i18n::tr(" from deck?", " de deck?"))]),
        Line::styled(crate::i18n::tr("Its folders, branches and worktrees stay on disk.", "Sus carpetas, ramas y worktrees siguen en el disco."), theme::dim()),
        Line::styled(procs, if alive > 0 { theme::fg(theme::WARN) } else { theme::dim() }),
        Line::raw(""),
        Line::from(vec![key("y"), Span::styled(crate::i18n::tr(" remove   ", " quitar   "), theme::dim()), key("n"), Span::styled(crate::i18n::tr(" cancel", " cancelar"), theme::dim())]),
    ];
    f.render_widget(Paragraph::new(text).wrap(ratatui::widgets::Wrap { trim: true }), inner);
}

#[cfg(test)]
mod scroll_tests {
    use super::scroll_view;

    #[test]
    fn long_text_scrolls_to_the_cursor() {
        assert_eq!(scroll_view("corto", 5, 20), ("corto".into(), 5));
        let long = "npm run dev -- --port 3000 --host 0.0.0.0";
        let n = long.chars().count();
        let (shown, col) = scroll_view(long, n, 20);
        assert_eq!(shown.chars().count(), 19, "room for the cursor at the end");
        assert!(shown.starts_with('…') && shown.ends_with("0.0.0.0"));
        assert_eq!(col, 19);
        let (shown, col) = scroll_view(long, 0, 20);
        assert!(shown.starts_with("npm run") && shown.ends_with('…'));
        assert_eq!((shown.chars().count(), col), (20, 0));
        let (shown, col) = scroll_view(long, 20, 20);
        assert!(shown.starts_with('…') && shown.ends_with('…'));
        assert!(col < 20);
    }
}
