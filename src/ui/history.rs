//! The right panel's commit history.

use ratatui::style::Modifier;
use ratatui::text::{Line, Span};

use super::{panels::ellipsize, theme};
use crate::app::{App, Target};
use crate::history::HistRow;
use crate::i18n::tr;

/// Lines, the selected one and what each is on click. A commit takes two
/// lines (subject; refs, author and date), its files one each.
pub fn lines(app: &App, width: u16) -> (Vec<Line<'static>>, Option<usize>, Vec<Option<Target>>) {
    let h = &app.side.history;
    let w = width as usize;
    let mut lines = Vec::new();
    let mut targets = Vec::new();
    let mut sel = None;
    if let Some(e) = &h.error {
        lines.push(Line::styled(tr("no history here", "sin historial aquí"), theme::dim()));
        lines.push(Line::styled(e.clone(), theme::dim()));
        return (lines, None, vec![None, None]);
    }
    if h.commits.is_empty() {
        let text = if h.loading || !h.done { tr("reading history…", "leyendo historial…") } else { tr("no commits yet", "aún no hay commits") };
        return (vec![Line::styled(text, theme::dim())], None, vec![None]);
    }
    for (row, r) in h.rows().into_iter().enumerate() {
        if row == h.cursor {
            sel = Some(lines.len());
        }
        let t = Some(Target::SideEntry(row));
        match r {
            HistRow::Commit(i) => {
                let c = &h.commits[i];
                let fold = if c.expanded { "▾ " } else { "▸ " };
                let subject = Line::from(vec![
                    Span::styled(fold, theme::dim()),
                    Span::styled(c.subject.clone(), ratatui::style::Style::new().add_modifier(Modifier::BOLD)),
                ]);
                lines.push(ellipsize(subject, w));
                targets.push(t);
                let mut info = vec![Span::raw("  ")];
                for r in &c.refs {
                    let name = r.strip_prefix("HEAD -> ").or_else(|| r.strip_prefix("tag: ")).unwrap_or(r);
                    let color = if r.starts_with("tag: ") { theme::WARN } else { theme::BRANCH };
                    info.push(Span::styled(format!("{name} "), theme::fg(color)));
                }
                info.push(Span::styled(format!("{} · {} · {}", c.short, c.author, c.date), theme::dim()));
                lines.push(ellipsize(Line::from(info), w));
                targets.push(t);
                if c.expanded && c.loading {
                    lines.push(Line::styled(format!("    {}", theme::spinner(app.tick)), theme::dim()));
                    targets.push(None);
                }
                if c.expanded
                    && let Some(Err(e)) = &c.files
                {
                    lines.push(ellipsize(Line::styled(format!("    {e}"), theme::fg(theme::ERR)), w));
                    targets.push(None);
                }
            }
            HistRow::File(i, f) => {
                let Some(Ok(files)) = &h.commits[i].files else { continue };
                let file = &files[f];
                let color = match file.mark {
                    'A' => theme::OK,
                    'D' => theme::ERR,
                    'R' => theme::INFO,
                    _ => theme::WARN,
                };
                let name = file.path.rsplit('/').next().unwrap_or(&file.path).to_string();
                let mut right = vec![];
                if let Some(a) = file.added.filter(|a| *a > 0) {
                    right.push(Span::styled(format!("+{a}"), theme::fg(theme::OK)));
                }
                if let Some(r) = file.removed.filter(|r| *r > 0) {
                    right.push(Span::styled(format!(" −{r}"), theme::fg(theme::ERR)));
                }
                if file.added.is_none() && file.mark != 'D' {
                    right.push(Span::styled("bin", theme::dim()));
                }
                let rw: usize = right.iter().map(|s| s.width()).sum();
                let left = ellipsize(
                    Line::from(vec![Span::raw("    "), Span::styled(format!("{} ", file.mark), theme::fg(color)), Span::raw(name)]),
                    w.saturating_sub(rw + 1),
                );
                let gap = w.saturating_sub(left.width() + rw).max(1);
                let mut spans = left.spans;
                spans.push(Span::raw(" ".repeat(gap)));
                spans.extend(right);
                lines.push(Line::from(spans));
                targets.push(t);
            }
        }
    }
    if h.loading {
        lines.push(Line::styled(format!("{} {}", theme::spinner(app.tick), tr("more…", "más…")), theme::dim()));
        targets.push(None);
    }
    (lines, sel, targets)
}

