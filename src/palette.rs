//! Command palette: fuzzy search over workspaces, tabs, files, saved
//! commands, templates and actions.

use std::path::PathBuf;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::config::SavedCommand;
use crate::dialog::TextInput;
use crate::input::Action;
use crate::model::WsRef;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Workspace(WsRef),
    Tab { ws: WsRef, index: usize },
    /// Relative to the active workspace.
    File(PathBuf),
    Command(SavedCommand),
    Template(usize),
    Action(Action),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Workspace,
    Tab,
    File,
    Command,
    Template,
    Action,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub item: Item,
    pub kind: Kind,
    /// Searched and shown.
    pub label: String,
    /// Shown dimmed after the label; not searched.
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub entry: usize,
    pub score: i32,
    /// Char indexes of `label` that matched.
    pub positions: Vec<usize>,
}

/// Most results kept after filtering.
const MAX_RESULTS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette {
    pub input: TextInput,
    pub entries: Vec<Entry>,
    pub matches: Vec<Match>,
    pub selected: usize,
}

pub enum Outcome {
    Continue,
    Cancel,
    Pick(Item),
}

impl Palette {
    pub fn new(entries: Vec<Entry>) -> Self {
        let mut p = Palette { input: TextInput::default(), entries, matches: Vec::new(), selected: 0 };
        p.refilter();
        p
    }

    /// `>` at the start limits the search to actions, `/` to files.
    fn refilter(&mut self) {
        let q = self.input.value.trim_start();
        let (only, q) = match q.chars().next() {
            Some('>') => (Some(Kind::Action), q[1..].trim_start()),
            Some('/') => (Some(Kind::File), q[1..].trim_start()),
            _ => (None, q),
        };
        let mut out: Vec<Match> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| only.is_none_or(|k| e.kind == k))
            // Files only show up once something is typed: there are many.
            .filter(|(_, e)| !q.is_empty() || only.is_some() || e.kind != Kind::File)
            .filter_map(|(i, e)| {
                let (score, positions) = fuzzy(q, &e.label)?;
                Some(Match { entry: i, score: score - kind_penalty(e.kind), positions })
            })
            .collect();
        // Stable: equal scores keep the order entries were given in.
        out.sort_by_key(|m| std::cmp::Reverse(m.score));
        out.truncate(MAX_RESULTS);
        self.matches = out;
        self.selected = 0;
    }

    pub fn selected_entry(&self) -> Option<&Entry> {
        self.matches.get(self.selected).map(|m| &self.entries[m.entry])
    }

    pub fn select(&mut self, i: usize) {
        if i < self.matches.len() {
            self.selected = i;
        }
    }

    pub fn handle(&mut self, key: &KeyEvent) -> Outcome {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let n = self.matches.len();
        match key.code {
            KeyCode::Esc => return Outcome::Cancel,
            KeyCode::Enter => {
                return match self.selected_entry() {
                    Some(e) => Outcome::Pick(e.item.clone()),
                    None => Outcome::Continue,
                };
            }
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Char('p' | 'k') if ctrl => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down | KeyCode::Tab => self.selected = (self.selected + 1).min(n.saturating_sub(1)),
            KeyCode::Char('n' | 'j') if ctrl => self.selected = (self.selected + 1).min(n.saturating_sub(1)),
            KeyCode::PageUp => self.selected = self.selected.saturating_sub(10),
            KeyCode::PageDown => self.selected = (self.selected + 10).min(n.saturating_sub(1)),
            _ => {
                if self.input.handle(key) {
                    self.refilter();
                }
            }
        }
        Outcome::Continue
    }
}

/// With equal matches, places come before files and actions.
fn kind_penalty(k: Kind) -> i32 {
    match k {
        Kind::Tab | Kind::Workspace => 0,
        Kind::Command | Kind::Template => 1,
        Kind::Action => 2,
        Kind::File => 3,
    }
}

/// Fuzzy match: every char of `query` must appear in `text` in order (case
/// insensitive). Higher scores for consecutive chars, word starts and an
/// early first match. An empty query matches everything with score 0.
pub fn fuzzy(query: &str, text: &str) -> Option<(i32, Vec<usize>)> {
    let q: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect();
    if q.is_empty() {
        return Some((0, Vec::new()));
    }
    let t: Vec<char> = text.chars().collect();
    let lower: Vec<char> = t.iter().map(|c| c.to_lowercase().next().unwrap_or(*c)).collect();
    let is_start = |i: usize| {
        i == 0 || {
            let p = t[i - 1];
            !p.is_alphanumeric() || (p.is_lowercase() && t[i].is_uppercase())
        }
    };

    // Greedy from each possible first char; keep the best.
    let mut best: Option<(i32, Vec<usize>)> = None;
    for start in (0..lower.len()).filter(|&i| lower[i] == q[0]) {
        let mut pos = vec![start];
        let mut ti = start + 1;
        for &qc in &q[1..] {
            // Prefer a word start, else the next occurrence.
            let next = (ti..lower.len()).find(|&i| lower[i] == qc);
            let Some(next) = next else { break };
            let word = (ti..lower.len()).find(|&i| lower[i] == qc && is_start(i));
            let pick = match word {
                Some(w) if w != next && next != ti => w,
                _ => next,
            };
            pos.push(pick);
            ti = pick + 1;
        }
        if pos.len() != q.len() {
            continue;
        }
        let mut score = 0;
        for (k, &p) in pos.iter().enumerate() {
            score += 1;
            if is_start(p) {
                score += 8;
            }
            if k > 0 {
                let gap = p - pos[k - 1] - 1;
                if gap == 0 {
                    score += 8;
                } else {
                    score -= gap.min(3) as i32;
                }
            }
        }
        score -= (pos[0] as i32).min(10);
        // Shorter texts win ties.
        score -= (t.len() as i32 / 16).min(4);
        if best.as_ref().is_none_or(|(b, _)| score > *b) {
            best = Some((score, pos));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(c: KeyCode) -> KeyEvent {
        KeyEvent::new(c, KeyModifiers::NONE)
    }

    fn entry(kind: Kind, label: &str) -> Entry {
        let item = match kind {
            Kind::File => Item::File(label.into()),
            _ => Item::Action(Action::Help),
        };
        Entry { item, kind, label: label.into(), detail: String::new() }
    }

    #[test]
    fn fuzzy_matches_in_order_case_insensitive() {
        assert_eq!(fuzzy("", "x"), Some((0, vec![])));
        assert!(fuzzy("xyz", "zyx").is_none());
        let (_, pos) = fuzzy("FSC", "feat/shopping-cart").unwrap();
        assert_eq!(pos, [0, 5, 14], "word starts preferred");
        assert!(fuzzy("tb d", "tienda › backend › dev").is_some(), "spaces ignored");
    }

    #[test]
    fn fuzzy_ranks_word_starts_and_runs() {
        let s = |q, t| fuzzy(q, t).unwrap().0;
        assert!(s("cart", "src/cart/mod.rs") > s("cart", "src/scarlet.rs"));
        assert!(s("main", "src/main.rs") > s("main", "src/domain_info.rs"));
        assert!(s("dev", "dev") > s("dev", "frontend › devtools"));
        assert!(s("mr", "MyReader") > s("mr", "summary"), "camelCase starts");
        assert!(s("cart", "src/cart/mod.rs") - 3 > s("cart", "cerrar tab") - 2, "runs beat scattered starts");
    }

    #[test]
    fn palette_filters_scopes_and_picks() {
        let mut p = Palette::new(vec![
            entry(Kind::Workspace, "tienda › backend › dev"),
            entry(Kind::Action, "nueva tab"),
            entry(Kind::File, "src/main.rs"),
            entry(Kind::Action, "modo zen"),
        ]);
        assert_eq!(p.matches.len(), 3, "files hidden until typing");
        for c in "zen".chars() {
            p.handle(&k(KeyCode::Char(c)));
        }
        assert_eq!(p.selected_entry().unwrap().label, "modo zen");

        let mut p = Palette::new(p.entries.clone());
        p.handle(&k(KeyCode::Char('/')));
        assert_eq!(p.matches.len(), 1);
        assert_eq!(p.selected_entry().unwrap().label, "src/main.rs");
        let mut p = Palette::new(p.entries.clone());
        p.handle(&k(KeyCode::Char('>')));
        assert_eq!(p.matches.len(), 2);
        p.handle(&k(KeyCode::Down));
        p.handle(&k(KeyCode::Down));
        assert_eq!(p.selected, 1, "clamped");
        assert!(matches!(p.handle(&k(KeyCode::Enter)), Outcome::Pick(Item::Action(Action::Help))));
        p.handle(&k(KeyCode::Char('q')));
        p.handle(&k(KeyCode::Char('q')));
        assert!(p.matches.is_empty());
        assert!(matches!(p.handle(&k(KeyCode::Enter)), Outcome::Continue));
        assert!(matches!(p.handle(&k(KeyCode::Esc)), Outcome::Cancel));
    }

    #[test]
    fn equal_matches_prefer_places_over_files() {
        let p = {
            let mut p = Palette::new(vec![entry(Kind::File, "dev"), entry(Kind::Workspace, "dev")]);
            p.handle(&k(KeyCode::Char('d')));
            p
        };
        assert_eq!(p.selected_entry().unwrap().kind, Kind::Workspace);
    }
}
