//! Client-side copy of each tab's terminal screen, fed by daemon events.

use std::collections::HashMap;
use std::num::NonZeroU16;

use crate::protocol::TabId;

const SCROLLBACK: usize = 5000;

fn nz(n: u16) -> NonZeroU16 {
    NonZeroU16::new(n.max(1)).expect("max(1) is non-zero")
}

#[derive(Default)]
pub struct Terminals {
    map: HashMap<TabId, vt100::Parser>,
}

impl Terminals {
    pub fn screen(&self, id: &str) -> Option<&vt100::Screen> {
        self.map.get(id).map(|p| p.screen())
    }

    /// Replace the tab's screen with a daemon snapshot.
    pub fn snapshot(&mut self, id: TabId, rows: u16, cols: u16, data: &[u8]) {
        let mut p = vt100::Parser::new(nz(rows), nz(cols), SCROLLBACK);
        p.process(data);
        self.map.insert(id, p);
    }

    pub fn output(&mut self, id: &str, data: &[u8]) {
        if let Some(p) = self.map.get_mut(id) {
            let offset = p.screen().scrollback();
            let before = p.screen().scrollback_len();
            p.process(data);
            if offset > 0 {
                // Keep the scrolled view on the same lines while output
                // keeps coming.
                let grown = p.screen().scrollback_len().saturating_sub(before);
                p.screen_mut().set_scrollback(offset + grown);
            }
        }
    }

    /// Lines scrolled up and lines of history, or None for an unknown tab.
    #[cfg(test)]
    pub fn scroll_info(&self, id: &str) -> Option<(usize, usize)> {
        self.screen(id).map(|s| (s.scrollback(), s.scrollback_len()))
    }

    /// Move the view `lines` up (positive, older) or down. Returns false
    /// when there is no history to scroll (e.g. full-screen programs).
    pub fn scroll(&mut self, id: &str, lines: isize) -> bool {
        let Some(p) = self.map.get_mut(id) else { return false };
        let s = p.screen();
        if s.alternate_screen() || s.scrollback_len() == 0 {
            return false;
        }
        let next = (s.scrollback() as isize + lines).clamp(0, s.scrollback_len() as isize) as usize;
        p.screen_mut().set_scrollback(next);
        true
    }

    pub fn scroll_to(&mut self, id: &str, top: bool) -> bool {
        self.scroll(id, if top { isize::MAX / 2 } else { isize::MIN / 2 })
    }

    /// Resize the local screen; returns true if the size changed (so the
    /// daemon must be told too).
    pub fn resize(&mut self, id: &str, rows: u16, cols: u16) -> bool {
        let Some(p) = self.map.get_mut(id) else { return false };
        let (r, c) = p.screen().size();
        if (r.get(), c.get()) == (rows.max(1), cols.max(1)) {
            return false;
        }
        let offset = p.screen().scrollback();
        p.screen_mut().set_size(nz(rows), nz(cols));
        // Resizing resets the view; keep reading where we were.
        p.screen_mut().set_scrollback(offset);
        true
    }

    pub fn remove(&mut self, id: &str) {
        self.map.remove(id);
    }

    pub fn clear(&mut self) {
        self.map.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(n: usize) -> Vec<u8> {
        (1..=n).map(|i| format!("linea {i}\r\n")).collect::<String>().into_bytes()
    }

    fn top_row(t: &Terminals) -> String {
        t.screen("a").unwrap().contents().lines().next().unwrap_or("").to_string()
    }

    #[test]
    fn scrolls_history_and_keeps_view_while_output_arrives() {
        let mut t = Terminals::default();
        t.snapshot("a".into(), 5, 20, b"");
        assert!(!t.scroll("a", 1), "no history yet");
        t.output("a", &lines(20));
        // 20 lines + empty cursor line on a 5-row screen: 16 in history.
        assert_eq!(t.scroll_info("a"), Some((0, 16)));
        assert!(t.scroll("a", 3));
        assert_eq!(top_row(&t), "linea 14");
        t.output("a", b"mas\r\nmas\r\n");
        assert_eq!(top_row(&t), "linea 14", "view stays put");
        assert!(t.scroll_to("a", true));
        assert_eq!(top_row(&t), "linea 1");
        assert!(t.scroll("a", 1000));
        assert_eq!(t.scroll_info("a").unwrap().0, 18, "clamped");
        t.scroll_to("a", false);
        assert_eq!(t.scroll_info("a"), Some((0, 18)));
        assert!(!t.scroll("b", 1));
        t.scroll("a", 5);
        assert!(t.resize("a", 8, 30));
        assert_eq!(t.scroll_info("a").unwrap().0, 5, "resize keeps the view");
    }

    #[test]
    fn no_scroll_on_alternate_screen() {
        let mut t = Terminals::default();
        t.snapshot("a".into(), 5, 20, b"");
        t.output("a", &lines(20));
        t.output("a", b"\x1b[?1049h");
        assert!(!t.scroll("a", 1));
    }
}
