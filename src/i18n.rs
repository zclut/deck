//! Interface language. Every user-facing text is written twice, English and
//! Spanish, right where it is used: `tr("Cancel", "Cancelar")` for fixed
//! text, `trf!("{n} files", "{n} archivos")` for formatted text.

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    En,
    Es,
}

impl Lang {
    /// `language = "…"` in config.toml.
    pub fn parse(s: &str) -> Option<Lang> {
        match s.trim().to_ascii_lowercase().as_str() {
            "en" | "english" | "inglés" | "ingles" => Some(Lang::En),
            "es" | "spanish" | "español" | "espanol" => Some(Lang::Es),
            _ => None,
        }
    }
}

static LANG: AtomicU8 = AtomicU8::new(0);

/// Chosen once at start, from config. Tests never change it (they run in
/// parallel), so they see English.
pub fn set(l: Lang) {
    LANG.store(l as u8, Ordering::Relaxed);
}

pub fn get() -> Lang {
    if LANG.load(Ordering::Relaxed) == Lang::Es as u8 { Lang::Es } else { Lang::En }
}

pub fn pick<T>(l: Lang, en: T, es: T) -> T {
    match l {
        Lang::En => en,
        Lang::Es => es,
    }
}

/// Fixed text in the current language.
pub fn tr(en: &'static str, es: &'static str) -> &'static str {
    pick(get(), en, es)
}

/// Formatted text in the current language: `trf!("{n} files", "{n} archivos")`.
#[macro_export]
macro_rules! trf {
    ($en:literal, $es:literal $(, $arg:expr)* $(,)?) => {
        match $crate::i18n::get() {
            $crate::i18n::Lang::En => format!($en $(, $arg)*),
            $crate::i18n::Lang::Es => format!($es $(, $arg)*),
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_pick() {
        assert_eq!(Lang::parse("ES"), Some(Lang::Es));
        assert_eq!(Lang::parse("english"), Some(Lang::En));
        assert_eq!(Lang::parse("fr"), None);
        assert_eq!(pick(Lang::Es, "yes", "sí"), "sí");
        let n = 3;
        assert_eq!(trf!("{n} files", "{n} archivos"), "3 files", "tests run in English");
    }
}
