//! Copies a vt100 screen into a ratatui buffer, cell by cell.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

fn color(c: vt100::Color) -> Color {
    match c {
        vt100::Color::Default => Color::Reset,
        vt100::Color::Idx(i) => Color::Indexed(i),
        vt100::Color::Rgb(r, g, b) => Color::Rgb(r, g, b),
    }
}

fn style(cell: &vt100::Cell) -> Style {
    let mut s = Style::new().fg(color(cell.fgcolor())).bg(color(cell.bgcolor()));
    let mut m = Modifier::empty();
    if cell.bold() {
        m |= Modifier::BOLD;
    }
    if cell.dim() {
        m |= Modifier::DIM;
    }
    if cell.italic() {
        m |= Modifier::ITALIC;
    }
    if cell.underline() {
        m |= Modifier::UNDERLINED;
    }
    if cell.inverse() {
        m |= Modifier::REVERSED;
    }
    s = s.add_modifier(m);
    s
}

/// Draw `screen` into `area`; anything outside either is clipped.
pub fn render(screen: &vt100::Screen, area: Rect, buf: &mut Buffer) {
    let (rows, cols) = screen.size();
    let rows = rows.get().min(area.height);
    let cols = cols.get().min(area.width);
    for r in 0..rows {
        for c in 0..cols {
            let Some(cell) = screen.cell(r, c) else { continue };
            if cell.is_wide_continuation() {
                continue;
            }
            let sym = if cell.has_contents() { cell.contents() } else { " " };
            // A wide char in the last column would spill out of the panel.
            let sym = if cell.is_wide() && c + 1 >= cols { " " } else { sym };
            buf[(area.x + c, area.y + r)].set_symbol(sym).set_style(style(cell));
        }
    }
}

/// Cursor position inside `area`, if the program shows it and it fits.
pub fn cursor(screen: &vt100::Screen, area: Rect) -> Option<(u16, u16)> {
    if screen.hide_cursor() {
        return None;
    }
    let (r, c) = screen.cursor_position();
    (r < area.height && c < area.width).then_some((area.x + c, area.y + r))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU16;

    fn parser(rows: u16, cols: u16, bytes: &[u8]) -> vt100::Parser {
        let mut p = vt100::Parser::new(NonZeroU16::new(rows).unwrap(), NonZeroU16::new(cols).unwrap(), 0);
        p.process(bytes);
        p
    }

    #[test]
    fn copies_text_colors_and_attributes() {
        let p = parser(3, 10, b"\x1b[31;1mA\x1b[0m\x1b[48;2;1;2;3mB\x1b[7mC");
        let area = Rect::new(2, 1, 10, 3);
        let mut buf = Buffer::empty(Rect::new(0, 0, 20, 5));
        render(p.screen(), area, &mut buf);
        let a = &buf[(2, 1)];
        assert_eq!(a.symbol(), "A");
        assert_eq!(a.fg, Color::Indexed(1));
        assert!(a.modifier.contains(Modifier::BOLD));
        let b = &buf[(3, 1)];
        assert_eq!(b.bg, Color::Rgb(1, 2, 3));
        assert_eq!(b.fg, Color::Reset);
        assert!(buf[(4, 1)].modifier.contains(Modifier::REVERSED));
    }

    #[test]
    fn clips_to_smaller_area() {
        let p = parser(5, 20, b"0123456789abcdefghij");
        let area = Rect::new(0, 0, 4, 2);
        let mut buf = Buffer::empty(Rect::new(0, 0, 6, 3));
        render(p.screen(), area, &mut buf);
        assert_eq!(buf[(3, 0)].symbol(), "3");
        assert_eq!(buf[(4, 0)].symbol(), " ");
    }

    #[test]
    fn wide_chars_take_two_cells() {
        let p = parser(1, 6, "日x".as_bytes());
        let mut buf = Buffer::empty(Rect::new(0, 0, 6, 1));
        render(p.screen(), Rect::new(0, 0, 6, 1), &mut buf);
        assert_eq!(buf[(0, 0)].symbol(), "日");
        assert_eq!(buf[(2, 0)].symbol(), "x");
    }

    #[test]
    fn cursor_follows_program_and_hides() {
        let p = parser(5, 10, b"ab\r\ncd");
        let area = Rect::new(10, 3, 10, 5);
        assert_eq!(cursor(p.screen(), area), Some((12, 4)));
        let p = parser(5, 10, b"\x1b[?25l");
        assert_eq!(cursor(p.screen(), area), None);
    }
}
