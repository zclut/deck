//! Modal dialogs: a one-line text field and the new-tab / rename forms.
//! Pure state machines driven by key events.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use std::path::{Path, PathBuf};

use crate::agents::Template;
use crate::i18n::tr;
use crate::model::{Launch, TabKind};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextInput {
    pub value: String,
    /// Cursor position in chars.
    pub cursor: usize,
}

impl TextInput {
    pub fn new(s: &str) -> Self {
        TextInput { value: s.into(), cursor: s.chars().count() }
    }

    pub fn set(&mut self, s: &str) {
        *self = TextInput::new(s);
    }

    pub fn insert(&mut self, c: char) {
        let b = self.byte_at(self.cursor);
        self.value.insert(b, c);
        self.cursor += 1;
    }

    /// Line and column (in chars) of the cursor, for multi-line values.
    pub fn line_col(&self) -> (usize, usize) {
        let before: String = self.value.chars().take(self.cursor).collect();
        let line = before.matches('\n').count();
        let col = before.rsplit('\n').next().unwrap_or("").chars().count();
        (line, col)
    }

    /// Up / down a line in a multi-line value, keeping the column.
    pub fn move_line(&mut self, delta: isize) {
        let (line, col) = self.line_col();
        let lines: Vec<&str> = self.value.split('\n').collect();
        let target = line as isize + delta;
        if target < 0 || target >= lines.len() as isize {
            return;
        }
        let target = target as usize;
        let start: usize = lines[..target].iter().map(|l| l.chars().count() + 1).sum();
        self.cursor = start + col.min(lines[target].chars().count());
    }

    fn byte_at(&self, char_idx: usize) -> usize {
        self.value.char_indices().nth(char_idx).map(|(b, _)| b).unwrap_or(self.value.len())
    }

    /// Apply an editing key; returns false if the key is not an edit.
    pub fn handle(&mut self, key: &KeyEvent) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let len = self.value.chars().count();
        match key.code {
            KeyCode::Char('u') if ctrl => {
                let b = self.byte_at(self.cursor);
                self.value.replace_range(..b, "");
                self.cursor = 0;
            }
            KeyCode::Char('w') if ctrl => {
                let chars: Vec<char> = self.value.chars().collect();
                let mut start = self.cursor;
                while start > 0 && chars[start - 1] == ' ' {
                    start -= 1;
                }
                while start > 0 && chars[start - 1] != ' ' {
                    start -= 1;
                }
                let (a, b) = (self.byte_at(start), self.byte_at(self.cursor));
                self.value.replace_range(a..b, "");
                self.cursor = start;
            }
            KeyCode::Char(_) if ctrl => return false,
            KeyCode::Char(c) => {
                let b = self.byte_at(self.cursor);
                self.value.insert(b, c);
                self.cursor += 1;
            }
            KeyCode::Backspace if self.cursor > 0 => {
                let b = self.byte_at(self.cursor - 1);
                self.value.remove(b);
                self.cursor -= 1;
            }
            KeyCode::Delete if self.cursor < len => {
                let b = self.byte_at(self.cursor);
                self.value.remove(b);
            }
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(len),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = len,
            KeyCode::Backspace | KeyCode::Delete => {}
            _ => return false,
        }
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome<T> {
    Continue,
    Cancel,
    Submit(T),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTab {
    pub name: String,
    pub kind: TabKind,
    pub launch: Launch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Template,
    Name,
    Command,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTabForm {
    pub templates: Vec<Template>,
    /// Index into `templates`; `templates.len()` means "custom command".
    pub selected: usize,
    pub name: TextInput,
    name_edited: bool,
    pub command: TextInput,
    pub focus: Field,
    pub error: Option<String>,
}

impl NewTabForm {
    pub fn new(templates: Vec<Template>) -> Self {
        let name = templates.first().map(|t| t.label.clone()).unwrap_or_default();
        NewTabForm {
            templates,
            selected: 0,
            name: TextInput::new(&name),
            name_edited: false,
            command: TextInput::default(),
            focus: Field::Template,
            error: None,
        }
    }

    pub fn is_custom(&self) -> bool {
        self.selected == self.templates.len()
    }

    /// Number of entries in the template list (templates + custom).
    pub fn options(&self) -> usize {
        self.templates.len() + 1
    }

    fn default_name(&self) -> String {
        if self.is_custom() {
            self.command.value.split_whitespace().next().unwrap_or(tr("command", "comando")).to_string()
        } else {
            self.templates[self.selected].label.clone()
        }
    }

    fn refresh_name(&mut self) {
        if !self.name_edited {
            let n = self.default_name();
            self.name.set(&n);
        }
    }

    fn fields(&self) -> Vec<Field> {
        if self.is_custom() {
            vec![Field::Template, Field::Command, Field::Name]
        } else {
            vec![Field::Template, Field::Name]
        }
    }

    fn cycle_focus(&mut self, delta: isize) {
        let f = self.fields();
        let i = f.iter().position(|x| *x == self.focus).unwrap_or(0) as isize;
        self.focus = f[(i + delta).rem_euclid(f.len() as isize) as usize];
    }

    pub fn handle(&mut self, key: &KeyEvent) -> Outcome<NewTab> {
        match key.code {
            KeyCode::Esc => return Outcome::Cancel,
            KeyCode::Enter => return self.submit(),
            KeyCode::Tab => self.cycle_focus(1),
            KeyCode::BackTab => self.cycle_focus(-1),
            KeyCode::Up | KeyCode::Down if self.focus == Field::Template => {
                let n = self.options() as isize;
                let d = if key.code == KeyCode::Up { -1 } else { 1 };
                self.selected = (self.selected as isize + d).rem_euclid(n) as usize;
                self.error = None;
                self.refresh_name();
            }
            _ => match self.focus {
                Field::Template => {
                    // Typing on the list goes to the field the user most
                    // likely wants: the command for "custom", else the name.
                    let target = if self.is_custom() { Field::Command } else { Field::Name };
                    if matches!(key.code, KeyCode::Char(_)) {
                        self.focus = target;
                        return self.handle(key);
                    }
                }
                Field::Name => {
                    if self.name.handle(key) {
                        self.name_edited = true;
                        self.error = None;
                    }
                }
                Field::Command => {
                    if self.command.handle(key) {
                        self.error = None;
                        self.refresh_name();
                    }
                }
            },
        }
        Outcome::Continue
    }

    fn submit(&mut self) -> Outcome<NewTab> {
        let name = self.name.value.trim().to_string();
        let (kind, launch) = if self.is_custom() {
            let cmd = self.command.value.trim().to_string();
            if cmd.is_empty() {
                self.error = Some(tr("type a command", "escribe un comando").into());
                self.focus = Field::Command;
                return Outcome::Continue;
            }
            (TabKind::Command, Launch::ShellCommand { line: cmd, env: vec![] })
        } else {
            let t = &self.templates[self.selected];
            (t.kind.clone(), t.launch.clone())
        };
        if name.is_empty() {
            self.error = Some(tr("the tab needs a name", "la tab necesita un nombre").into());
            self.focus = Field::Name;
            return Outcome::Continue;
        }
        Outcome::Submit(NewTab { name, kind, launch })
    }
}

/// New workspace: a branch (new or existing) and the base for a new one,
/// typed or picked from the repo's branches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewWorkspaceForm {
    pub branch: TextInput,
    pub base: TextInput,
    /// true: editing the base.
    pub on_base: bool,
    pub error: Option<String>,
    /// Local and remote branches, most recent first (empty until loaded).
    pub branches: Vec<crate::git::Branch>,
    /// What was typed in the base field; filters `branches`.
    pub query: String,
    /// Highlighted line of `matches()`; its name is in `base`.
    pub picked: Option<usize>,
    base_edited: bool,
}

/// Rows of the branch list in the new workspace form.
pub const BRANCH_ROWS: usize = 6;

impl NewWorkspaceForm {
    pub fn new(base: &str) -> Self {
        let mut b = TextInput::default();
        b.set(base);
        NewWorkspaceForm {
            branch: TextInput::default(),
            base: b,
            on_base: false,
            error: None,
            branches: Vec::new(),
            query: String::new(),
            picked: None,
            base_edited: false,
        }
    }

    /// The repo's branches arrived. Unless a base was typed already, the
    /// default becomes the checked-out branch (else origin/main, main).
    pub fn set_branches(&mut self, list: Vec<crate::git::Branch>) {
        self.branches = list;
        if self.base_edited {
            return;
        }
        let default = self
            .branches
            .iter()
            .find(|b| b.current)
            .or_else(|| self.branches.iter().find(|b| b.name == "origin/main"))
            .or_else(|| self.branches.iter().find(|b| b.name == "main"))
            .map(|b| b.name.clone());
        if let Some(name) = default {
            self.base.set(&name);
        }
        self.picked = self.matches().iter().position(|b| b.name == self.base.value);
    }

    /// Branches whose name contains what was typed (any case).
    pub fn matches(&self) -> Vec<&crate::git::Branch> {
        let q = self.query.to_lowercase();
        self.branches.iter().filter(|b| b.name.to_lowercase().contains(&q)).collect()
    }

    fn pick(&mut self, delta: isize) {
        let n = self.matches().len();
        if n == 0 {
            return;
        }
        let next = match self.picked {
            None if delta > 0 => Some(0),
            None => None,
            Some(0) if delta < 0 => None,
            Some(i) => Some((i as isize + delta).clamp(0, n as isize - 1) as usize),
        };
        self.picked = next;
        let name = match next {
            Some(i) => self.matches()[i].name.clone(),
            // Back above the list: what was typed.
            None if self.base_edited => self.query.clone(),
            None => return,
        };
        self.base.set(&name);
        self.error = None;
    }

    pub fn handle(&mut self, key: &KeyEvent) -> Outcome<(String, String)> {
        match key.code {
            KeyCode::Esc => return Outcome::Cancel,
            KeyCode::Tab | KeyCode::BackTab => self.on_base = !self.on_base,
            KeyCode::Down if !self.on_base => self.on_base = true,
            KeyCode::Up | KeyCode::Down if self.on_base => self.pick(if key.code == KeyCode::Up { -1 } else { 1 }),
            KeyCode::Enter => {
                let (branch, base) = (self.branch.value.trim(), self.base.value.trim());
                if branch.is_empty() {
                    self.error = Some(tr("type the branch name", "escribe el nombre de la rama").into());
                    self.on_base = false;
                } else if branch.contains(char::is_whitespace) {
                    self.error = Some(tr("the branch cannot contain spaces", "la rama no puede tener espacios").into());
                    self.on_base = false;
                } else if base.is_empty() {
                    self.error = Some(tr("type the base branch", "escribe la rama base").into());
                    self.on_base = true;
                } else {
                    return Outcome::Submit((branch.to_string(), base.to_string()));
                }
            }
            _ if self.on_base => {
                if self.base.handle(key) {
                    self.error = None;
                    self.base_edited = true;
                    self.query = self.base.value.clone();
                    self.picked = None;
                }
            }
            _ => {
                if self.branch.handle(key) {
                    self.error = None;
                }
            }
        }
        Outcome::Continue
    }
}

/// New project: a name and the path of its first folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProjectForm {
    pub name: TextInput,
    name_edited: bool,
    pub path: PathInput,
    /// true: editing the path; false: the name.
    pub on_path: bool,
    pub error: Option<String>,
}

impl NewProjectForm {
    pub fn new(path: PathInput) -> Self {
        let mut f = NewProjectForm { name: TextInput::default(), name_edited: false, path, on_path: true, error: None };
        f.name.set(&f.path.base_name());
        f
    }

    fn sync_name(&mut self) {
        if !self.name_edited {
            let base = self.path.base_name();
            self.name.set(&base);
        }
    }

    pub fn handle(&mut self, key: &KeyEvent) -> Outcome<(String, String)> {
        match key.code {
            KeyCode::Esc => return Outcome::Cancel,
            // Tab completes the folder first; with nothing to complete it
            // goes to the name.
            KeyCode::Tab if self.on_path && self.path.complete() => self.sync_name(),
            KeyCode::Tab | KeyCode::BackTab => self.on_path = !self.on_path,
            KeyCode::Enter => {
                let path = self.path.value();
                let (name, path) = (self.name.value.trim(), path.trim());
                if path.is_empty() {
                    self.error = Some(tr("type the path of the first folder", "escribe la ruta de la primera carpeta").into());
                    self.on_path = true;
                } else if name.is_empty() {
                    self.error = Some(tr("the project needs a name", "el proyecto necesita un nombre").into());
                    self.on_path = false;
                } else {
                    return Outcome::Submit((name.to_string(), path.to_string()));
                }
            }
            _ if self.on_path => {
                if self.path.handle(key) {
                    self.error = None;
                    self.sync_name();
                }
            }
            _ => {
                if self.name.handle(key) {
                    self.error = None;
                    self.name_edited = true;
                }
            }
        }
        Outcome::Continue
    }
}

/// A folder under the typed path, offered for completion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub name: String,
    /// Has a `.git`: probably what you want.
    pub repo: bool,
}

/// Most folders listed under the path field.
const MAX_SUGGESTIONS: usize = 50;

/// A path field that lists the folders under what is typed: ↑↓ pick one,
/// Tab completes it, Enter accepts (the picked one if the typed path is not
/// a folder yet).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathInput {
    pub input: TextInput,
    pub suggestions: Vec<Suggestion>,
    pub selected: usize,
    home: PathBuf,
    /// Still the suggested start: typing `/` or `~` replaces it.
    fresh: bool,
    /// A suggestion was chosen with ↑↓ since the last edit.
    picked: bool,
}

impl PathInput {
    pub fn new(start: &str) -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        Self::with_home(start, home)
    }

    pub fn with_home(start: &str, home: PathBuf) -> Self {
        let mut p = PathInput { input: TextInput::new(start), suggestions: vec![], selected: 0, home, fresh: true, picked: false };
        p.refresh();
        p
    }

    fn expand(&self, s: &str) -> PathBuf {
        match s.strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => self.home.join(rest.trim_start_matches('/')),
            _ => PathBuf::from(s),
        }
    }

    /// Typed text split at the last `/`: the folder to list and the start
    /// of a name in it.
    fn parts(&self) -> (&str, &str) {
        let v = &self.input.value;
        match v.rfind('/') {
            Some(i) => (&v[..=i], &v[i + 1..]),
            None if v == "~" => ("", ""),
            None => ("", v),
        }
    }

    pub fn refresh(&mut self) {
        self.selected = 0;
        self.picked = false;
        self.suggestions.clear();
        let (dir, prefix) = self.parts();
        if dir.is_empty() {
            return;
        }
        let real = self.expand(dir);
        let Ok(read) = std::fs::read_dir(&real) else { return };
        let want = prefix.to_lowercase();
        let mut starts = Vec::new();
        let mut contains = Vec::new();
        for e in read.filter_map(Result::ok) {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') && !prefix.starts_with('.') {
                continue;
            }
            // Follows symlinks to folders.
            if !real.join(&name).is_dir() {
                continue;
            }
            let lower = name.to_lowercase();
            let bucket = if lower.starts_with(&want) {
                &mut starts
            } else if lower.contains(&want) {
                &mut contains
            } else {
                continue;
            };
            let repo = real.join(&name).join(".git").exists();
            bucket.push(Suggestion { name, repo });
        }
        let by_name = |a: &Suggestion, b: &Suggestion| a.name.to_lowercase().cmp(&b.name.to_lowercase());
        starts.sort_by(by_name);
        contains.sort_by(by_name);
        self.suggestions = starts.into_iter().chain(contains).take(MAX_SUGGESTIONS).collect();
    }

    fn with_selected(&self) -> Option<String> {
        let s = self.suggestions.get(self.selected)?;
        Some(format!("{}{}/", self.parts().0, s.name))
    }

    /// Tab: complete to the picked folder. False if there is nothing new.
    pub fn complete(&mut self) -> bool {
        match self.with_selected() {
            Some(v) if v != self.input.value => {
                self.input.set(&v);
                self.refresh();
                true
            }
            _ => false,
        }
    }

    /// What Enter accepts: the typed path if it is a folder, else the
    /// suggestion if it was chosen with ↑↓ or starts with what was typed
    /// (not one that merely contains a letter of it), else the typed text.
    pub fn value(&self) -> String {
        let typed = self.input.value.trim();
        if typed.is_empty() || self.expand(typed).is_dir() {
            return typed.to_string();
        }
        let completes = self
            .suggestions
            .get(self.selected)
            .is_some_and(|s| s.name.to_lowercase().starts_with(&self.parts().1.to_lowercase()));
        match self.with_selected() {
            Some(v) if self.picked || completes => v,
            _ => typed.to_string(),
        }
    }

    /// ↑↓ and editing keys; false if the key is neither.
    pub fn handle(&mut self, key: &KeyEvent) -> bool {
        match key.code {
            KeyCode::Up => {
                self.selected = self.selected.saturating_sub(1);
                self.picked = true;
            }
            KeyCode::Down => {
                self.selected = (self.selected + 1).min(self.suggestions.len().saturating_sub(1));
                self.picked = true;
            }
            _ => {
                if self.fresh && matches!(key.code, KeyCode::Char('/' | '~')) {
                    self.input.set("");
                }
                if !self.input.handle(key) {
                    return false;
                }
                self.fresh = false;
                self.refresh();
            }
        }
        true
    }

    /// Last part of the accepted path, to name a project after it.
    pub fn base_name(&self) -> String {
        let v = self.value();
        Path::new(v.trim_end_matches('/')).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }
}

/// What the commit dialog is waiting for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Busy {
    Generating,
    Committing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommitOutcome {
    Continue,
    Cancel,
    /// Ask the selected model for a message.
    Generate,
    Commit(String),
}

/// Commit dialog: a message typed or generated by a model, and whether to
/// commit only what is staged or everything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitForm {
    /// May hold several lines.
    pub message: TextInput,
    pub models: Vec<String>,
    pub model: usize,
    /// Stage everything (`git add -A`) first.
    pub all: bool,
    pub staged: usize,
    pub total: usize,
    pub busy: Option<Busy>,
    /// Bumped on every request, so a cancelled answer is ignored.
    pub generation: u64,
    pub error: Option<String>,
}

impl CommitForm {
    pub fn new(models: Vec<String>, model: usize, staged: usize, total: usize) -> Self {
        CommitForm {
            message: TextInput::default(),
            model: model.min(models.len().saturating_sub(1)),
            models,
            all: staged == 0,
            staged,
            total,
            busy: None,
            generation: 0,
            error: None,
        }
    }

    pub fn handle(&mut self, key: &KeyEvent) -> CommitOutcome {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let newline = key.modifiers.intersects(KeyModifiers::SHIFT | KeyModifiers::ALT);
        match self.busy {
            Some(Busy::Committing) => return CommitOutcome::Continue,
            Some(Busy::Generating) if key.code == KeyCode::Esc => {
                self.busy = None;
                self.generation += 1;
                return CommitOutcome::Continue;
            }
            _ => {}
        }
        match key.code {
            KeyCode::Esc => return CommitOutcome::Cancel,
            KeyCode::Enter if newline => self.message.insert('\n'),
            KeyCode::Char('j') if ctrl => self.message.insert('\n'),
            KeyCode::Enter => {
                let msg = self.message.value.trim();
                if msg.is_empty() {
                    self.error = Some(tr("type the message or generate one with Ctrl+G", "escribe el mensaje o genera uno con Ctrl+G").into());
                } else if self.busy.is_none() {
                    self.busy = Some(Busy::Committing);
                    self.error = None;
                    return CommitOutcome::Commit(msg.to_string());
                }
            }
            KeyCode::Char('g') if ctrl => {
                if self.models.is_empty() {
                    self.error = Some(tr("no models: install claude or add [[commit_model]] to config.toml", "no hay modelos: instala claude o añade [[commit_model]] a config.toml").into());
                } else {
                    self.busy = Some(Busy::Generating);
                    self.generation += 1;
                    self.error = None;
                    return CommitOutcome::Generate;
                }
            }
            KeyCode::Tab if !self.models.is_empty() => self.model = (self.model + 1) % self.models.len(),
            KeyCode::BackTab if !self.models.is_empty() => {
                self.model = (self.model + self.models.len() - 1) % self.models.len()
            }
            KeyCode::Char('t') if ctrl && self.staged > 0 => self.all = !self.all,
            KeyCode::Up => self.message.move_line(-1),
            KeyCode::Down => self.message.move_line(1),
            _ => {
                if self.message.handle(key) {
                    self.error = None;
                }
            }
        }
        CommitOutcome::Continue
    }

    /// How many files go into the commit.
    pub fn count(&self) -> usize {
        if self.all { self.total } else { self.staged }
    }
}

/// Path field dialog (add folder).
pub fn handle_path(input: &mut PathInput, key: &KeyEvent) -> Outcome<String> {
    match key.code {
        KeyCode::Esc => Outcome::Cancel,
        KeyCode::Tab => {
            input.complete();
            Outcome::Continue
        }
        KeyCode::Enter => {
            let v = input.value();
            if v.is_empty() { Outcome::Continue } else { Outcome::Submit(v) }
        }
        _ => {
            input.handle(key);
            Outcome::Continue
        }
    }
}

/// Single-field dialog (rename).
pub fn handle_text(input: &mut TextInput, key: &KeyEvent) -> Outcome<String> {
    match key.code {
        KeyCode::Esc => Outcome::Cancel,
        KeyCode::Enter => {
            let v = input.value.trim();
            if v.is_empty() { Outcome::Continue } else { Outcome::Submit(v.to_string()) }
        }
        _ => {
            input.handle(key);
            Outcome::Continue
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AgentKind;

    fn k(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }
    fn ctrl(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }
    fn typ(f: &mut NewTabForm, s: &str) {
        for c in s.chars() {
            f.handle(&k(KeyCode::Char(c)));
        }
    }
    fn templates() -> Vec<Template> {
        vec![
            Template { label: "shell".into(), kind: TabKind::Shell, launch: Launch::Shell },
            Template {
                label: "claude".into(),
                kind: TabKind::Agent(AgentKind::Claude),
                launch: Launch::Program { command: "claude".into(), args: vec![] },
            },
        ]
    }

    #[test]
    fn text_input_edits_with_unicode() {
        let mut t = TextInput::new("añb");
        t.handle(&k(KeyCode::Left));
        t.handle(&k(KeyCode::Backspace));
        assert_eq!(t.value, "ab");
        t.handle(&k(KeyCode::Char('é')));
        assert_eq!((t.value.as_str(), t.cursor), ("aéb", 2));
        t.handle(&k(KeyCode::Home));
        t.handle(&k(KeyCode::Delete));
        assert_eq!(t.value, "éb");
        t.handle(&k(KeyCode::End));
        t.handle(&k(KeyCode::Backspace));
        t.handle(&k(KeyCode::Backspace));
        t.handle(&k(KeyCode::Backspace)); // nothing left: no panic
        assert_eq!((t.value.as_str(), t.cursor), ("", 0));
    }

    #[test]
    fn text_input_ctrl_w_and_ctrl_u() {
        let mut t = TextInput::new("cargo watch -x");
        t.handle(&ctrl('w'));
        assert_eq!(t.value, "cargo watch ");
        t.handle(&ctrl('w'));
        assert_eq!(t.value, "cargo ");
        t.handle(&ctrl('u'));
        assert_eq!(t.value, "");
        assert!(!t.handle(&ctrl('x')));
    }

    #[test]
    fn choosing_template_sets_default_name_and_submits() {
        let mut f = NewTabForm::new(templates());
        assert_eq!(f.name.value, "shell");
        f.handle(&k(KeyCode::Down));
        assert_eq!(f.name.value, "claude");
        assert_eq!(
            f.handle(&k(KeyCode::Enter)),
            Outcome::Submit(NewTab {
                name: "claude".into(),
                kind: TabKind::Agent(AgentKind::Claude),
                launch: Launch::Program { command: "claude".into(), args: vec![] },
            })
        );
    }

    #[test]
    fn edited_name_survives_template_change() {
        let mut f = NewTabForm::new(templates());
        f.handle(&k(KeyCode::Tab));
        f.handle(&ctrl('u'));
        typ(&mut f, "mio");
        f.handle(&k(KeyCode::BackTab));
        f.handle(&k(KeyCode::Down));
        assert_eq!(f.name.value, "mio");
    }

    #[test]
    fn custom_command_requires_command_and_names_itself() {
        let mut f = NewTabForm::new(templates());
        f.handle(&k(KeyCode::Up)); // wraps to "custom"
        assert!(f.is_custom());
        assert_eq!(f.handle(&k(KeyCode::Enter)), Outcome::Continue);
        assert!(f.error.is_some());
        assert_eq!(f.focus, Field::Command);
        typ(&mut f, "pnpm dev");
        assert!(f.error.is_none());
        assert_eq!(f.name.value, "pnpm");
        assert_eq!(
            f.handle(&k(KeyCode::Enter)),
            Outcome::Submit(NewTab {
                name: "pnpm".into(),
                kind: TabKind::Command,
                launch: Launch::ShellCommand { line: "pnpm dev".into(), env: vec![] },
            })
        );
    }

    #[test]
    fn typing_on_list_jumps_to_field() {
        let mut f = NewTabForm::new(templates());
        typ(&mut f, "x");
        assert_eq!(f.focus, Field::Name);
        assert_eq!(f.name.value, "shellx");
    }

    #[test]
    fn empty_name_is_rejected_and_esc_cancels() {
        let mut f = NewTabForm::new(templates());
        f.handle(&k(KeyCode::Tab));
        f.handle(&ctrl('u'));
        assert_eq!(f.handle(&k(KeyCode::Enter)), Outcome::Continue);
        assert_eq!(f.focus, Field::Name);
        assert_eq!(f.handle(&k(KeyCode::Esc)), Outcome::Cancel);
    }

    #[test]
    fn new_workspace_form() {
        let mut f = NewWorkspaceForm::new("dev");
        assert_eq!(f.handle(&k(KeyCode::Enter)), Outcome::Continue);
        assert!(f.error.is_some());
        for c in "feat x".chars() {
            f.handle(&k(KeyCode::Char(c)));
        }
        f.handle(&k(KeyCode::Enter));
        assert!(f.error.as_deref().unwrap().contains("spaces"));
        f.handle(&k(KeyCode::Backspace));
        f.handle(&k(KeyCode::Backspace));
        for c in "/cart".chars() {
            f.handle(&k(KeyCode::Char(c)));
        }
        assert_eq!(f.handle(&k(KeyCode::Enter)), Outcome::Submit(("feat/cart".into(), "dev".into())));
        f.handle(&k(KeyCode::Tab));
        f.handle(&k(KeyCode::Char('2')));
        assert_eq!(f.handle(&k(KeyCode::Enter)), Outcome::Submit(("feat/cart".into(), "dev2".into())));
        assert_eq!(f.handle(&k(KeyCode::Esc)), Outcome::Cancel);
    }

    fn br(name: &str, current: bool) -> crate::git::Branch {
        crate::git::Branch {
            name: name.into(),
            remote: name.contains('/'),
            current,
            date: String::new(),
            subject: String::new(),
        }
    }

    #[test]
    fn new_workspace_base_from_branch_list() {
        let mut f = NewWorkspaceForm::new("main");
        f.set_branches(vec![br("feat/a", false), br("dev", true), br("origin/main", false), br("origin/dev", false)]);
        assert_eq!(f.base.value, "dev", "the current branch is the default");
        assert_eq!(f.picked, Some(1));
        for c in "x".chars() {
            f.handle(&k(KeyCode::Char(c)));
        }
        // ↓ from the branch field goes to the base; ↓ ↑ move in the list.
        f.handle(&k(KeyCode::Down));
        assert!(f.on_base);
        f.handle(&k(KeyCode::Down));
        assert_eq!(f.base.value, "origin/main");
        f.handle(&k(KeyCode::Up));
        f.handle(&k(KeyCode::Up));
        assert_eq!(f.base.value, "feat/a");
        // Typing filters (any case) and drops the pick.
        f.base.set("");
        for c in "DEV".chars() {
            f.handle(&k(KeyCode::Char(c)));
        }
        let names: Vec<&str> = f.matches().iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["dev", "origin/dev"]);
        assert_eq!(f.picked, None);
        f.handle(&k(KeyCode::Down));
        f.handle(&k(KeyCode::Down));
        assert_eq!(f.base.value, "origin/dev");
        assert_eq!(f.handle(&k(KeyCode::Enter)), Outcome::Submit(("x".into(), "origin/dev".into())));
        // Up past the top: back to what was typed.
        f.handle(&k(KeyCode::Up));
        f.handle(&k(KeyCode::Up));
        assert_eq!((f.picked, f.base.value.as_str()), (None, "DEV"));
        // A ref that is no branch can still be typed.
        f.base.set("");
        for c in "v1.2.0".chars() {
            f.handle(&k(KeyCode::Char(c)));
        }
        assert!(f.matches().is_empty());
        f.handle(&k(KeyCode::Down));
        assert_eq!(f.handle(&k(KeyCode::Enter)), Outcome::Submit(("x".into(), "v1.2.0".into())));
    }

    #[test]
    fn new_workspace_default_base_without_current_branch() {
        let mut f = NewWorkspaceForm::new("main");
        f.set_branches(vec![br("feat/a", false), br("origin/main", false), br("main", false)]);
        assert_eq!(f.base.value, "origin/main");
        // A base typed before the list arrives is kept.
        let mut f = NewWorkspaceForm::new("main");
        f.handle(&k(KeyCode::Tab));
        f.handle(&k(KeyCode::Char('2')));
        f.set_branches(vec![br("dev", true)]);
        assert_eq!(f.base.value, "main2");
    }

    #[test]
    fn new_project_names_itself_from_path() {
        let mut f = NewProjectForm::new(PathInput::with_home("", "/nonexistent".into()));
        assert_eq!(f.handle(&k(KeyCode::Enter)), Outcome::Continue);
        assert!(f.error.is_some());
        for c in "~/github/tienda/".chars() {
            f.handle(&k(KeyCode::Char(c)));
        }
        assert_eq!(f.name.value, "tienda");
        f.handle(&k(KeyCode::Tab));
        f.handle(&k(KeyCode::Char('2')));
        f.handle(&k(KeyCode::Tab));
        f.handle(&k(KeyCode::Backspace));
        assert_eq!(f.name.value, "tienda2", "edited name is kept");
        assert_eq!(f.handle(&k(KeyCode::Enter)), Outcome::Submit(("tienda2".into(), "~/github/tienda".into())));
        assert_eq!(f.handle(&k(KeyCode::Esc)), Outcome::Cancel);
    }

    #[test]
    fn path_input_suggests_folders_and_completes() {
        let d = crate::testutil::TempDir::new();
        let home = d.0.clone();
        for p in ["github/tienda/.git", "github/Tiendita", "github/blog", "github/.oculta", "github/mitienda-old"] {
            std::fs::create_dir_all(home.join(p)).unwrap();
        }
        std::fs::write(home.join("github/tienda.txt"), "").unwrap();
        let mut p = PathInput::with_home("~/github/", home.clone());
        let names = |p: &PathInput| p.suggestions.iter().map(|s| s.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&p), ["blog", "mitienda-old", "tienda", "Tiendita"], "folders only, no hidden");
        assert!(p.suggestions[2].repo && !p.suggestions[3].repo);

        for c in "tie".chars() {
            p.handle(&k(KeyCode::Char(c)));
        }
        assert_eq!(names(&p), ["tienda", "Tiendita", "mitienda-old"], "starts first, then contains");
        assert_eq!(p.value(), "~/github/tienda/", "Enter takes the picked one");
        p.handle(&k(KeyCode::Down));
        assert_eq!(p.base_name(), "Tiendita");
        assert!(p.complete());
        assert_eq!(p.input.value, "~/github/Tiendita/");
        assert!(p.suggestions.is_empty() && !p.complete());
        assert_eq!(p.value(), "~/github/Tiendita/", "an existing folder is taken as typed");

        let mut fresh = PathInput::with_home("~/github/", home.clone());
        fresh.handle(&k(KeyCode::Char('/')));
        assert_eq!(fresh.input.value, "/", "an absolute path replaces the suggested start");

        let mut f = NewProjectForm::new(PathInput::with_home("~/github/bl", home));
        assert_eq!(f.name.value, "blog");
        f.handle(&k(KeyCode::Tab));
        assert_eq!((f.path.input.value.as_str(), f.on_path), ("~/github/blog/", true), "Tab completes first");
        f.handle(&k(KeyCode::Tab));
        assert!(!f.on_path, "then moves to the name");
    }

    #[test]
    fn commit_form() {
        let models = vec!["claude haiku".to_string(), "claude sonnet".to_string()];
        let mut f = CommitForm::new(models.clone(), 1, 0, 3);
        assert!(f.all, "nothing staged: everything");
        f.handle(&KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL));
        assert!(f.all, "and it cannot be switched off");
        assert_eq!(f.handle(&k(KeyCode::Enter)), CommitOutcome::Continue);
        assert!(f.error.is_some(), "empty message");
        f.handle(&k(KeyCode::Tab));
        assert_eq!(f.model, 0);
        assert_eq!(f.handle(&KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL)), CommitOutcome::Generate);
        assert_eq!((f.busy, f.generation), (Some(Busy::Generating), 1));
        f.handle(&k(KeyCode::Esc));
        assert_eq!((f.busy, f.generation), (None, 2), "Esc cancels the request, not the dialog");

        for c in "feat: x".chars() {
            f.handle(&k(KeyCode::Char(c)));
        }
        f.handle(&KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT));
        f.handle(&KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL));
        f.handle(&k(KeyCode::Char('b')));
        assert_eq!(f.message.line_col(), (2, 1));
        f.handle(&k(KeyCode::Up));
        f.handle(&k(KeyCode::Up));
        assert_eq!(f.message.line_col(), (0, 0), "through the empty line");
        assert_eq!(f.handle(&k(KeyCode::Enter)), CommitOutcome::Commit("feat: x\n\nb".into()));
        assert_eq!(f.handle(&k(KeyCode::Esc)), CommitOutcome::Continue, "busy committing");

        let mut s = CommitForm::new(models, 0, 2, 5);
        assert!(!s.all && s.count() == 2);
        s.handle(&KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL));
        assert_eq!(s.count(), 5);
        let mut none = CommitForm::new(vec![], 0, 1, 1);
        assert_eq!(none.handle(&KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL)), CommitOutcome::Continue);
        assert!(none.error.unwrap().contains("commit_model"));
    }

    #[test]
    fn rename_dialog() {
        let mut t = TextInput::new("shell");
        assert_eq!(handle_text(&mut t, &k(KeyCode::Char('2'))), Outcome::Continue);
        assert_eq!(handle_text(&mut t, &k(KeyCode::Enter)), Outcome::Submit("shell2".into()));
        let mut e = TextInput::new("  ");
        assert_eq!(handle_text(&mut e, &k(KeyCode::Enter)), Outcome::Continue);
        assert_eq!(handle_text(&mut e, &k(KeyCode::Esc)), Outcome::Cancel);
    }

    #[test]
    fn enter_keeps_the_typed_path_over_unrelated_suggestions() {
        let d = crate::testutil::TempDir::new();
        for n in ["systemd-xyz", "xenial", "work"] {
            std::fs::create_dir_all(d.0.join(n)).unwrap();
        }
        let base = format!("{}/", d.0.display());
        let mut p = PathInput::with_home(&base, d.0.clone());
        for c in "x".chars() {
            p.handle(&KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        assert_eq!(p.value(), format!("{base}xenial/"), "a suggestion that starts like it completes it");
        for c in "q".chars() {
            p.handle(&KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        assert_eq!(p.value(), format!("{base}xq"), "nothing starts with xq: the typed path");
        let mut p = PathInput::with_home(&base, d.0.clone());
        p.handle(&KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE));
        assert_eq!(p.value(), format!("{base}y"), "systemd-xyz only contains it");
        p.handle(&KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(p.value(), format!("{base}systemd-xyz/"), "unless chosen with ↑↓");
    }
}
