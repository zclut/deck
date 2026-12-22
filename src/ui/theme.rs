//! Colors. Only named ANSI colors, so the UI follows the terminal's theme.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;

pub const ACCENT: Color = Color::Blue;
pub const OK: Color = Color::Green;
pub const WARN: Color = Color::Yellow;
pub const ERR: Color = Color::Red;
pub const DIM: Color = Color::DarkGray;
pub const BRANCH: Color = Color::Magenta;
pub const CLAUDE: Color = Color::LightRed;
pub const INFO: Color = Color::Cyan;
pub const SEL_BG: Color = Color::DarkGray;
/// Text drawn on top of a colored pill.
pub const ON_PILL: Color = Color::Black;

pub fn dim() -> Style {
    Style::new().fg(DIM)
}

pub fn fg(c: Color) -> Style {
    Style::new().fg(c)
}

pub fn bold(c: Color) -> Style {
    Style::new().fg(c).add_modifier(Modifier::BOLD)
}

pub fn border(focused: bool, color: Color) -> Style {
    if focused { Style::new().fg(color) } else { dim() }
}

/// Selected row: gray background; dim text is lifted so it stays readable.
pub fn highlight(line: Line<'_>) -> Line<'_> {
    let spans = line
        .spans
        .into_iter()
        .map(|mut s| {
            if s.style.fg == Some(DIM) {
                s.style.fg = Some(Color::Gray);
            }
            s.style.bg = Some(SEL_BG);
            s
        })
        .collect::<Vec<_>>();
    Line::from(spans).style(Style::new().bg(SEL_BG))
}

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub fn spinner(tick: u64) -> &'static str {
    SPINNER[(tick % SPINNER.len() as u64) as usize]
}
