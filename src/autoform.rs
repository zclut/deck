//! A small form for the automation screens (agents, bots, tasks): text
//! fields, a multi-line field and pickers, some hidden depending on the
//! others. Pure state, driven by keys.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::dialog::TextInput;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Text(TextInput),
    /// Several lines: ⇧⏎ / ⌥⏎ adds one.
    Multi(TextInput),
    /// (value, label) options; ← → or space change it.
    Pick { options: Vec<(String, String)>, sel: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub key: &'static str,
    pub label: String,
    pub input: Input,
    pub hidden: bool,
}

impl Field {
    pub fn text(key: &'static str, label: &str, value: &str) -> Field {
        Field { key, label: label.into(), input: Input::Text(TextInput::new(value)), hidden: false }
    }

    pub fn multi(key: &'static str, label: &str, value: &str) -> Field {
        Field { key, label: label.into(), input: Input::Multi(TextInput::new(value)), hidden: false }
    }

    /// A picker on `value` (the first option if it is not there).
    pub fn pick(key: &'static str, label: &str, options: Vec<(String, String)>, value: &str) -> Field {
        let sel = options.iter().position(|(v, _)| v == value).unwrap_or(0);
        Field { key, label: label.into(), input: Input::Pick { options, sel }, hidden: false }
    }
}

/// What a key did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormKey {
    /// A value changed (the owner may show or hide fields).
    Changed,
    /// Focus moved, or nothing happened.
    Moved,
    Submit,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Form {
    pub fields: Vec<Field>,
    pub focus: usize,
    pub error: Option<String>,
}

impl Form {
    pub fn new(fields: Vec<Field>) -> Form {
        Form { fields, focus: 0, error: None }
    }

    fn field(&self, key: &str) -> &Field {
        self.fields.iter().find(|f| f.key == key).unwrap_or_else(|| panic!("no field {key}"))
    }

    fn field_mut(&mut self, key: &str) -> &mut Field {
        self.fields.iter_mut().find(|f| f.key == key).unwrap_or_else(|| panic!("no field {key}"))
    }

    /// A text field's value, or a picker's chosen value.
    pub fn value(&self, key: &str) -> String {
        match &self.field(key).input {
            Input::Text(t) | Input::Multi(t) => t.value.clone(),
            Input::Pick { options, sel } => options.get(*sel).map(|o| o.0.clone()).unwrap_or_default(),
        }
    }

    pub fn set_value(&mut self, key: &str, value: &str) {
        match &mut self.field_mut(key).input {
            Input::Text(t) | Input::Multi(t) => t.set(value),
            Input::Pick { options, sel } => {
                if let Some(i) = options.iter().position(|(v, _)| v == value) {
                    *sel = i;
                }
            }
        }
    }

    /// New options for a picker, keeping its value if it is still there.
    pub fn set_options(&mut self, key: &str, new: Vec<(String, String)>) {
        let cur = self.value(key);
        if let Input::Pick { options, sel } = &mut self.field_mut(key).input {
            *sel = new.iter().position(|(v, _)| *v == cur).unwrap_or(0);
            *options = new;
        }
    }

    pub fn show(&mut self, key: &str, shown: bool) {
        self.field_mut(key).hidden = !shown;
    }

    pub fn focused(&self) -> Option<&Field> {
        self.fields.get(self.focus)
    }

    /// Focus the field `key` (to point at an error).
    pub fn focus_on(&mut self, key: &str) {
        if let Some(i) = self.fields.iter().position(|f| f.key == key && !f.hidden) {
            self.focus = i;
        }
    }

    /// Move the focus to the next visible field; never a change.
    fn step(&mut self, delta: isize) -> bool {
        let n = self.fields.len() as isize;
        let mut i = self.focus as isize;
        for _ in 0..n {
            i = (i + delta).rem_euclid(n);
            if !self.fields[i as usize].hidden {
                self.focus = i as usize;
                break;
            }
        }
        false
    }

    /// Keep the focus on a visible field after fields were hidden.
    pub fn fix_focus(&mut self) {
        if self.fields.get(self.focus).is_some_and(|f| f.hidden) {
            self.step(1);
        }
    }

    pub fn handle(&mut self, key: &KeyEvent) -> FormKey {
        let newline = key.modifiers.intersects(KeyModifiers::SHIFT | KeyModifiers::ALT);
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let Some(field) = self.fields.get(self.focus) else { return FormKey::Cancel };
        let (multi, line, last) = match &field.input {
            Input::Multi(t) => (true, t.line_col().0, t.value.matches('\n').count()),
            _ => (false, 0, 0),
        };
        let pick = matches!(field.input, Input::Pick { .. });
        let changed = match key.code {
            KeyCode::Esc => return FormKey::Cancel,
            KeyCode::Enter if multi && newline => self.edit(|t| {
                t.insert('\n');
                true
            }),
            KeyCode::Char('j') if multi && ctrl => self.edit(|t| {
                t.insert('\n');
                true
            }),
            KeyCode::Enter => return FormKey::Submit,
            KeyCode::Char('s') if ctrl => return FormKey::Submit,
            KeyCode::Tab => self.step(1),
            KeyCode::BackTab => self.step(-1),
            // Inside a multi-line value ↑↓ move between its lines first.
            KeyCode::Up if multi && line > 0 => self.edit(|t| {
                t.move_line(-1);
                false
            }),
            KeyCode::Down if multi && line < last => self.edit(|t| {
                t.move_line(1);
                false
            }),
            KeyCode::Up => self.step(-1),
            KeyCode::Down => self.step(1),
            KeyCode::Left | KeyCode::Char('h') if pick => self.cycle(-1),
            KeyCode::Right | KeyCode::Char('l' | ' ') if pick => self.cycle(1),
            _ if pick => false,
            _ => self.edit(|t| t.handle(key)),
        };
        if changed {
            self.error = None;
            FormKey::Changed
        } else {
            FormKey::Moved
        }
    }

    /// Apply `f` to the focused text; returns what it returns.
    fn edit(&mut self, f: impl FnOnce(&mut TextInput) -> bool) -> bool {
        match self.fields.get_mut(self.focus).map(|x| &mut x.input) {
            Some(Input::Text(t) | Input::Multi(t)) => f(t),
            _ => false,
        }
    }

    fn cycle(&mut self, delta: isize) -> bool {
        match self.fields.get_mut(self.focus).map(|x| &mut x.input) {
            Some(Input::Pick { options, sel }) if !options.is_empty() => {
                *sel = (*sel as isize + delta).rem_euclid(options.len() as isize) as usize;
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn form() -> Form {
        Form::new(vec![
            Field::text("name", "Name", "a"),
            Field::pick("kind", "Kind", vec![("x".into(), "X".into()), ("y".into(), "Y".into())], "y"),
            Field::multi("prompt", "Prompt", "uno"),
            Field::text("args", "Args", ""),
        ])
    }

    #[test]
    fn fields_move_edit_and_skip_hidden() {
        let mut f = form();
        assert_eq!(f.value("kind"), "y");
        assert_eq!(f.handle(&k(KeyCode::Char('b'))), FormKey::Changed);
        assert_eq!(f.value("name"), "ab");
        f.show("kind", false);
        f.handle(&k(KeyCode::Tab));
        assert_eq!(f.focused().unwrap().key, "prompt", "hidden fields are skipped");
        f.handle(&KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT));
        f.handle(&k(KeyCode::Char('d')));
        assert_eq!(f.value("prompt"), "uno\nd");
        // ↑ moves inside the text first, then to the field above.
        f.handle(&k(KeyCode::Up));
        assert_eq!(f.focused().unwrap().key, "prompt");
        f.handle(&k(KeyCode::Up));
        assert_eq!(f.focused().unwrap().key, "name");
        f.handle(&k(KeyCode::BackTab));
        assert_eq!(f.focused().unwrap().key, "args", "wraps around");
        assert_eq!(f.handle(&k(KeyCode::Enter)), FormKey::Submit);
        assert_eq!(f.handle(&k(KeyCode::Esc)), FormKey::Cancel);
    }

    #[test]
    fn pickers_cycle_and_keep_values() {
        let mut f = form();
        f.show("kind", true);
        f.focus_on("kind");
        assert_eq!(f.handle(&k(KeyCode::Right)), FormKey::Changed);
        assert_eq!(f.value("kind"), "x");
        assert_eq!(f.handle(&k(KeyCode::Left)), FormKey::Changed);
        assert_eq!(f.value("kind"), "y");
        assert_eq!(f.handle(&k(KeyCode::Char('q'))), FormKey::Moved, "letters don't edit a picker");
        f.set_options("kind", vec![("z".into(), "Z".into()), ("y".into(), "Y".into())]);
        assert_eq!(f.value("kind"), "y");
        f.set_options("kind", vec![("z".into(), "Z".into())]);
        assert_eq!(f.value("kind"), "z", "gone: the first one");
        f.show("kind", false);
        f.fix_focus();
        assert_eq!(f.focused().unwrap().key, "prompt");
    }
}
