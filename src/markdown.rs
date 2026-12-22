//! Markdown drawn as terminal lines: the read-only preview of `.md` files.
//! `render` turns the source into styled lines wrapped to a width;
//! `source` shows the raw text with line numbers (the "code" view).

use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use crate::ui::theme;

/// Does this path look like Markdown?
pub fn is_markdown(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "md" | "markdown" | "mdown" | "mkd"))
}

/// The raw source with line numbers; long lines are not wrapped.
pub fn source(src: &str) -> Vec<Line<'static>> {
    let lines: Vec<&str> = src.lines().collect();
    let digits = lines.len().max(1).to_string().len();
    lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            Line::from(vec![
                Span::styled(format!("{:>digits$} │ ", i + 1), theme::dim()),
                Span::raw(l.replace('\t', "    ")),
            ])
        })
        .collect()
}

/// `src` rendered for a view `width` columns wide.
pub fn render(src: &str, width: u16) -> Vec<Line<'static>> {
    let opts = Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS | Options::ENABLE_STRIKETHROUGH;
    let mut r = Renderer { width: width.max(10) as usize, ..Renderer::default() };
    for ev in Parser::new_ext(src, opts) {
        r.event(ev);
    }
    r.flush();
    while r.out.last().is_some_and(|l| l.spans.is_empty()) {
        r.out.pop();
    }
    r.out
}

const CODE_BG: Color = Color::Black;

#[derive(Debug, Default)]
struct ListLevel {
    /// Next number of an ordered list.
    next: Option<u64>,
    /// Columns taken by this level's marker (indent of its continuation lines).
    width: usize,
}

#[derive(Debug, Default)]
struct Table {
    aligns: Vec<Alignment>,
    rows: Vec<Vec<String>>,
    /// Rows of the head (the first ones).
    head: usize,
    row: Vec<String>,
}

#[derive(Debug, Default)]
struct Renderer {
    width: usize,
    out: Vec<Line<'static>>,
    /// Inline text of the block being read; `"\n"` spans are hard breaks.
    cur: Vec<Span<'static>>,
    bold: usize,
    italic: usize,
    strike: usize,
    link: Vec<String>,
    heading: Option<HeadingLevel>,
    quote: usize,
    lists: Vec<ListLevel>,
    /// Marker of the item whose first line is not out yet.
    marker: Option<Span<'static>>,
    code: Option<(String, String)>,
    table: Option<Table>,
    /// Text of the HTML block being read.
    html: Option<String>,
}

impl Renderer {
    fn style(&self) -> Style {
        let mut s = Style::new();
        if let Some(level) = self.heading {
            s = match level {
                HeadingLevel::H1 => theme::bold(theme::ACCENT).add_modifier(Modifier::UNDERLINED),
                HeadingLevel::H2 => theme::bold(theme::ACCENT),
                HeadingLevel::H3 => theme::bold(theme::INFO),
                _ => Style::new().add_modifier(Modifier::BOLD),
            };
        }
        if self.bold > 0 {
            s = s.add_modifier(Modifier::BOLD);
        }
        if self.italic > 0 {
            s = s.add_modifier(Modifier::ITALIC);
        }
        if self.strike > 0 {
            s = s.add_modifier(Modifier::CROSSED_OUT);
        }
        if !self.link.is_empty() {
            s = s.fg(theme::ACCENT).add_modifier(Modifier::UNDERLINED);
        }
        s
    }

    fn text(&mut self, t: &str) {
        let style = self.style();
        self.cur.push(Span::styled(t.to_string(), style));
    }

    /// An empty line between blocks (never two, never at the top).
    fn gap(&mut self) {
        if self.out.last().is_some_and(|l| !l.spans.is_empty()) {
            self.out.push(Line::default());
        }
    }

    /// Prefix of a line: quote bars and list indentation, with the item's
    /// marker on its first line.
    fn prefix(&mut self, first: bool) -> Vec<Span<'static>> {
        let mut p = Vec::new();
        if self.quote > 0 {
            p.push(Span::styled("│ ".repeat(self.quote), theme::fg(theme::DIM)));
        }
        let n = self.lists.len();
        for (i, l) in self.lists.iter().enumerate() {
            if i + 1 == n && first && self.marker.is_some() {
                break;
            }
            p.push(Span::raw(" ".repeat(l.width)));
        }
        if first && let Some(m) = self.marker.take() {
            p.push(m);
        }
        p
    }

    fn prefix_width(&self) -> usize {
        2 * self.quote + self.lists.iter().map(|l| l.width).sum::<usize>()
    }

    /// Wrap the pending inline text into lines.
    fn flush(&mut self) {
        if self.cur.is_empty() {
            if self.marker.is_some() {
                // An item with nothing on its first line yet (a nested list).
                let p = self.prefix(true);
                self.out.push(Line::from(p));
            }
            return;
        }
        let spans = std::mem::take(&mut self.cur);
        let avail = self.width.saturating_sub(self.prefix_width()).max(8);
        let mut lines = wrap(&spans, avail);
        if let Some(level) = self.heading {
            let marks = "#".repeat(level as usize);
            if let Some(first) = lines.first_mut() {
                first.insert(0, Span::styled(format!("{marks} "), theme::fg(theme::DIM)));
            }
        }
        for (i, l) in lines.into_iter().enumerate() {
            let mut p = self.prefix(i == 0);
            p.extend(l);
            self.out.push(Line::from(p));
        }
    }

    fn event(&mut self, ev: Event) {
        if let Some((_, buf)) = &mut self.code {
            match ev {
                Event::Text(t) => buf.push_str(&t),
                Event::End(TagEnd::CodeBlock) => self.end_code(),
                _ => {}
            }
            return;
        }
        match ev {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(t) => self.text(&t),
            Event::Code(t) => {
                let s = self.style().fg(theme::WARN).bg(CODE_BG);
                self.cur.push(Span::styled(t.to_string(), s));
            }
            Event::InlineMath(t) | Event::DisplayMath(t) => {
                self.cur.push(Span::styled(t.to_string(), theme::fg(theme::INFO)))
            }
            Event::Html(t) => match &mut self.html {
                Some(buf) => buf.push_str(&t),
                None => self.inline_html(&t),
            },
            Event::InlineHtml(t) => self.inline_html(&t),
            Event::FootnoteReference(t) => self.cur.push(Span::styled(format!("[^{t}]"), theme::dim())),
            Event::SoftBreak => self.text(" "),
            Event::HardBreak => self.cur.push(Span::raw("\n")),
            Event::Rule => {
                self.flush();
                self.gap();
                let w = self.width.saturating_sub(self.prefix_width());
                let mut p = self.prefix(false);
                p.push(Span::styled("─".repeat(w), theme::dim()));
                self.out.push(Line::from(p));
                self.gap();
            }
            Event::TaskListMarker(done) => {
                let m = if done {
                    Span::styled("[x] ", theme::fg(theme::OK))
                } else {
                    Span::styled("[ ] ", theme::dim())
                };
                if let Some(l) = self.lists.last_mut() {
                    l.width = 4;
                }
                self.marker = Some(m);
            }
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph => {
                // A paragraph opening an item goes on the marker's line.
                if self.marker.is_none() {
                    self.gap();
                }
            }
            Tag::Heading { level, .. } => {
                self.flush();
                self.gap();
                self.heading = Some(level);
            }
            Tag::BlockQuote(_) => {
                self.flush();
                self.gap();
                self.quote += 1;
            }
            Tag::CodeBlock(kind) => {
                self.flush();
                if self.marker.is_none() {
                    self.gap();
                }
                let lang = match kind {
                    CodeBlockKind::Fenced(l) => l.split([',', ' ']).next().unwrap_or("").to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some((lang, String::new()));
            }
            Tag::List(first) => {
                self.flush();
                if self.lists.is_empty() {
                    self.gap();
                }
                self.lists.push(ListLevel { next: first, width: 2 });
            }
            Tag::Item => {
                self.flush();
                let depth = self.lists.len();
                let Some(l) = self.lists.last_mut() else { return };
                let m = match &mut l.next {
                    Some(n) => {
                        let m = format!("{n}. ");
                        *n += 1;
                        m
                    }
                    None => ["• ", "◦ ", "▪ "][(depth.saturating_sub(1)) % 3].to_string(),
                };
                l.width = m.chars().count();
                self.marker = Some(Span::styled(m, theme::fg(theme::ACCENT)));
            }
            Tag::Table(aligns) => {
                self.flush();
                self.gap();
                self.table = Some(Table { aligns, ..Table::default() });
            }
            Tag::TableHead | Tag::TableRow => {
                if let Some(t) = &mut self.table {
                    t.row.clear();
                }
            }
            Tag::TableCell => self.cur.clear(),
            Tag::Emphasis => self.italic += 1,
            Tag::Strong => self.bold += 1,
            Tag::Strikethrough => self.strike += 1,
            Tag::Link { dest_url, .. } => self.link.push(dest_url.to_string()),
            Tag::Image { dest_url, .. } => {
                self.cur.push(Span::styled("🖼 ", theme::dim()));
                self.link.push(dest_url.to_string());
            }
            Tag::FootnoteDefinition(name) => {
                self.flush();
                self.gap();
                self.cur.push(Span::styled(format!("[^{name}]: "), theme::dim()));
            }
            Tag::HtmlBlock => self.html = Some(String::new()),
            Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
            | Tag::Superscript
            | Tag::Subscript
            | Tag::MetadataBlock(_) => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::FootnoteDefinition => self.flush(),
            TagEnd::HtmlBlock => {
                let html = self.html.take().unwrap_or_default();
                self.flush();
                let text = html_text(&html);
                if !text.is_empty() {
                    self.gap();
                    self.cur.push(Span::styled(text, theme::dim()));
                    self.flush();
                }
            }
            TagEnd::DefinitionListTitle | TagEnd::DefinitionListDefinition => self.flush(),
            TagEnd::Heading(_) => {
                self.flush();
                self.heading = None;
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.quote = self.quote.saturating_sub(1);
                self.gap();
            }
            TagEnd::CodeBlock => self.end_code(),
            TagEnd::List(_) => {
                self.flush();
                self.lists.pop();
                if self.lists.is_empty() {
                    self.gap();
                }
            }
            TagEnd::Item => {
                self.flush();
                self.marker = None;
            }
            TagEnd::TableCell => {
                let text: String = self.cur.drain(..).map(|s| s.content.into_owned()).collect();
                if let Some(t) = &mut self.table {
                    t.row.push(text);
                }
            }
            TagEnd::TableHead | TagEnd::TableRow => {
                if let Some(t) = &mut self.table {
                    let row = std::mem::take(&mut t.row);
                    t.rows.push(row);
                    if tag == TagEnd::TableHead {
                        t.head = t.rows.len();
                    }
                }
            }
            TagEnd::Table => {
                if let Some(t) = self.table.take() {
                    self.draw_table(t);
                }
                self.gap();
            }
            TagEnd::Emphasis => self.italic = self.italic.saturating_sub(1),
            TagEnd::Strong => self.bold = self.bold.saturating_sub(1),
            TagEnd::Strikethrough => self.strike = self.strike.saturating_sub(1),
            TagEnd::Link | TagEnd::Image => {
                let Some(url) = self.link.pop() else { return };
                // The url after the text, unless the text is the url.
                let text: String = self.cur.iter().rev().take(4).map(|s| s.content.as_ref()).collect();
                if !url.is_empty() && !text.contains(url.as_str()) {
                    self.cur.push(Span::styled(format!(" ‹{url}›"), theme::dim()));
                }
            }
            TagEnd::Superscript | TagEnd::Subscript | TagEnd::MetadataBlock(_) | TagEnd::DefinitionList => {}
        }
    }

    /// A tag inside text: `<br>` breaks the line, an image shows its alt
    /// text, other tags are left out.
    fn inline_html(&mut self, t: &str) {
        let tag = t.trim().to_ascii_lowercase();
        if tag.starts_with("<br") {
            self.cur.push(Span::raw("\n"));
        } else if tag.starts_with("<img") {
            let text = html_text(t);
            if !text.is_empty() {
                self.cur.push(Span::styled(text, theme::dim()));
            }
        }
    }

    fn end_code(&mut self) {
        let Some((lang, buf)) = self.code.take() else { return };
        let w = self.width.saturating_sub(self.prefix_width()).max(8);
        let bg = Style::new().bg(CODE_BG);
        if !lang.is_empty() {
            let mut p = self.prefix(true);
            let label = format!(" {lang} ");
            let pad = w.saturating_sub(label.chars().count());
            p.push(Span::styled(label, theme::dim().bg(CODE_BG)));
            p.push(Span::styled(" ".repeat(pad), bg));
            self.out.push(Line::from(p));
        }
        for l in buf.trim_end_matches('\n').split('\n') {
            let l = format!(" {}", l.replace('\t', "    "));
            let pad = w.saturating_sub(Span::raw(l.as_str()).width());
            let mut p = self.prefix(true);
            p.push(Span::styled(l, Style::new().fg(Color::Gray).bg(CODE_BG)));
            p.push(Span::styled(" ".repeat(pad), bg));
            self.out.push(Line::from(p));
        }
        if self.lists.is_empty() {
            self.gap();
        }
    }

    fn draw_table(&mut self, t: Table) {
        let cols = t.rows.iter().map(Vec::len).max().unwrap_or(0);
        if cols == 0 {
            return;
        }
        let cell_w = |s: &str| Span::raw(s).width();
        let mut widths: Vec<usize> =
            (0..cols).map(|c| t.rows.iter().filter_map(|r| r.get(c)).map(|s| cell_w(s)).max().unwrap_or(0).max(1)).collect();
        // Shrink the widest columns until the table fits.
        let avail = self.width.saturating_sub(self.prefix_width() + 3 * (cols - 1));
        while widths.iter().sum::<usize>() > avail {
            let Some((i, w)) = widths.iter().enumerate().max_by_key(|(_, w)| **w) else { break };
            if *w <= 3 {
                break;
            }
            widths[i] -= 1;
        }
        let sep = || Span::styled(" │ ", theme::dim());
        for (ri, row) in t.rows.iter().enumerate() {
            let head = ri < t.head;
            let style = if head { theme::bold(theme::ACCENT) } else { Style::new() };
            let mut p = self.prefix(false);
            for (c, w) in widths.iter().enumerate() {
                if c > 0 {
                    p.push(sep());
                }
                let text = fit(row.get(c).map(String::as_str).unwrap_or(""), *w);
                let pad = w - cell_w(&text);
                let (l, r) = match t.aligns.get(c) {
                    Some(Alignment::Right) => (pad, 0),
                    Some(Alignment::Center) => (pad / 2, pad - pad / 2),
                    _ => (0, pad),
                };
                p.push(Span::styled(format!("{}{text}{}", " ".repeat(l), " ".repeat(r)), style));
            }
            self.out.push(Line::from(p));
            if head && ri + 1 == t.head {
                let mut p = self.prefix(false);
                let rule: Vec<String> = widths.iter().map(|w| "─".repeat(*w)).collect();
                p.push(Span::styled(rule.join("─┼─"), theme::dim()));
                self.out.push(Line::from(p));
            }
        }
    }
}

/// The readable text of some HTML: tags dropped, images as `🖼 alt`,
/// whitespace collapsed.
fn html_text(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let Some(j) = rest[i..].find('>') else {
            rest = "";
            break;
        };
        let tag = &rest[i..i + j + 1];
        if tag.to_ascii_lowercase().starts_with("<img") {
            let alt = attr(tag, "alt").unwrap_or_default();
            out.push_str(&format!(" 🖼 {alt} "));
        }
        rest = &rest[i + j + 1..];
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Value of `name="…"` in a tag.
fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let at = lower.find(&format!("{name}=\""))? + name.len() + 2;
    let end = tag[at..].find('"')?;
    Some(tag[at..at + end].to_string())
}

/// `s` cut to `w` columns, with … when cut.
fn fit(s: &str, w: usize) -> String {
    if Span::raw(s).width() <= w {
        return s.to_string();
    }
    let mut out = String::new();
    for c in s.chars() {
        if Span::raw(format!("{out}{c}…")).width() > w {
            break;
        }
        out.push(c);
    }
    out.push('…');
    out
}

/// Word-wrap styled text to `width` columns. Spaces at the break go away;
/// a word longer than a line is cut.
fn wrap(spans: &[Span<'static>], width: usize) -> Vec<Vec<Span<'static>>> {
    let mut lines: Vec<Vec<Span<'static>>> = vec![vec![]];
    let mut col = 0usize;
    for span in spans {
        if span.content == "\n" {
            lines.push(vec![]);
            col = 0;
            continue;
        }
        for word in split_words(&span.content) {
            let space = word.starts_with(' ');
            let w = Span::raw(word).width();
            if space {
                if col == 0 {
                    continue;
                }
                if col + w >= width {
                    lines.push(vec![]);
                    col = 0;
                    continue;
                }
            } else if col + w > width && col > 0 {
                trim_end(lines.last_mut().expect("a line"));
                lines.push(vec![]);
                col = 0;
            }
            if !space && w > width {
                // Cut a long word into pieces.
                let mut piece = String::new();
                for c in word.chars() {
                    let cw = Span::raw(c.to_string()).width();
                    if col + Span::raw(piece.as_str()).width() + cw > width {
                        lines.last_mut().expect("a line").push(Span::styled(std::mem::take(&mut piece), span.style));
                        lines.push(vec![]);
                        col = 0;
                    }
                    piece.push(c);
                }
                col += Span::raw(piece.as_str()).width();
                lines.last_mut().expect("a line").push(Span::styled(piece, span.style));
                continue;
            }
            lines.last_mut().expect("a line").push(Span::styled(word.to_string(), span.style));
            col += w;
        }
    }
    for l in &mut lines {
        trim_end(l);
    }
    lines
}

fn trim_end(line: &mut Vec<Span<'static>>) {
    while line.last().is_some_and(|s| s.content.trim().is_empty() && !s.content.is_empty()) {
        line.pop();
    }
}

/// Runs of spaces and runs of other characters.
fn split_words(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut prev: Option<bool> = None;
    for (i, c) in s.char_indices() {
        let sp = c == ' ';
        if prev.is_some_and(|p| p != sp) {
            out.push(&s[start..i]);
            start = i;
        }
        prev = Some(sp);
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(lines: &[Line]) -> Vec<String> {
        lines.iter().map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect::<String>()).collect()
    }

    fn span<'a>(lines: &'a [Line<'static>], needle: &str) -> &'a Span<'static> {
        lines
            .iter()
            .flat_map(|l| &l.spans)
            .find(|s| s.content.contains(needle))
            .unwrap_or_else(|| panic!("no span with {needle:?}"))
    }

    const SAMPLE: &str = "# Title\n\nSome **bold**, *italic* and `code` text that is long enough to wrap around.\n\n## Lists\n\n- one\n- two\n  - nested\n1. first\n2. second\n\n- [x] done\n- [ ] todo\n\n> quoted line\n\n```rust\nfn main() { println!(\"a very long line that must not be wrapped at all\"); }\n```\n\n| Name | Qty |\n|:-----|----:|\n| apple | 3 |\n| kiwi | 12 |\n\nSee [docs](https://example.com/docs) or <https://x.io>.\n\n---\n\nend\n";

    #[test]
    fn renders_blocks() {
        let lines = render(SAMPLE, 40);
        let t = text(&lines);
        assert_eq!(t[0], "# Title");
        assert!(span(&lines, "Title").style.add_modifier.contains(Modifier::BOLD));
        assert_eq!(t[1], "", "gap after the heading");
        // Paragraph wrapped to 40 columns, inline styles kept.
        assert_eq!(t[2], "Some bold, italic and code text that is");
        assert_eq!(t[3], "long enough to wrap around.");
        assert!(span(&lines, "bold").style.add_modifier.contains(Modifier::BOLD));
        assert!(span(&lines, "italic").style.add_modifier.contains(Modifier::ITALIC));
        assert_eq!(span(&lines, "code").style.fg, Some(theme::WARN));
        assert!(t.contains(&"## Lists".to_string()));
        for want in ["• one", "• two", "  ◦ nested", "1. first", "2. second", "[x] done", "[ ] todo", "│ quoted line"] {
            assert!(t.contains(&want.to_string()), "{want:?} in {t:#?}");
        }
        // Code block: language label, one unwrapped line padded with the background.
        let code = t.iter().find(|l| l.contains("fn main")).unwrap();
        assert!(code.starts_with(" fn main() { println!(\"a very long line that must not be wrapped at all\"); }"));
        assert!(t.iter().any(|l| l.trim() == "rust"));
        assert_eq!(span(&lines, "fn main").style.bg, Some(CODE_BG));
        // Table: aligned columns, right-aligned numbers.
        assert!(t.contains(&"Name  │ Qty".to_string()), "{t:#?}");
        assert!(t.contains(&"──────┼────".to_string()));
        assert!(t.contains(&"apple │   3".to_string()));
        assert!(t.contains(&"kiwi  │  12".to_string()));
        // Links: text, then the url dim; an autolink shows once.
        assert!(t.iter().any(|l| l == "See docs ‹https://example.com/docs› or"), "{t:#?}");
        assert!(t.iter().any(|l| l == "https://x.io."));
        assert_eq!(span(&lines, "‹https").style.fg, Some(theme::DIM));
        assert!(t.contains(&"─".repeat(40)));
        assert_eq!(t.last().unwrap(), "end");
        assert!(lines.iter().all(|l| l.width() <= 80));
    }

    #[test]
    fn wraps_lists_and_quotes_under_their_prefix() {
        let t = text(&render("- a list item with words that wrap\n\n> a quote with words that wrap too\n", 20));
        assert_eq!(t[0..2], ["• a list item with", "  words that wrap"]);
        assert_eq!(t[3..5], ["│ a quote with words", "│ that wrap too"]);
    }

    #[test]
    fn html_shows_its_text() {
        let src = "<div align=\"center\">\n<img src=\"a.gif\" alt=\"Deck demo,\nmoving\" width=\"100%\">\n</div>\n\nline<br>next <kbd>x</kbd>\n";
        let t = text(&render(src, 40));
        assert_eq!(t, ["🖼 Deck demo, moving", "", "line", "next x"]);
    }

    #[test]
    fn long_words_are_cut() {
        let t = text(&render("abcdefghijklmnopqrstuvwxyz", 10));
        assert_eq!(t, ["abcdefghij", "klmnopqrst", "uvwxyz"]);
    }

    #[test]
    fn source_numbers_lines() {
        let t = text(&source("# a\n\nb\tc"));
        assert_eq!(t, ["1 │ # a", "2 │ ", "3 │ b    c"]);
    }

    #[test]
    fn markdown_extensions() {
        assert!(is_markdown(std::path::Path::new("docs/README.MD")));
        assert!(is_markdown(std::path::Path::new("a.markdown")));
        assert!(!is_markdown(std::path::Path::new("a.rs")));
    }
}
