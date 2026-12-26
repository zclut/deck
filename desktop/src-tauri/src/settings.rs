//! The desktop app's own settings: `desktop.json` in deck's config dir
//! (keyboard shortcuts and, later, other sections). The file is one JSON
//! object; each section of the settings page owns a key, and the backend
//! keeps whatever the page sends without knowing its shape.

use std::fs;
use std::path::{Path, PathBuf};

use deck::i18n::tr;
use serde_json::{Map, Value};

fn path_in(dir: &Path) -> PathBuf {
    dir.join("desktop.json")
}

/// The settings in `dir`, or `{}` if there is no file yet (or it isn't a
/// JSON object).
pub fn load(dir: &Path) -> Result<Value, String> {
    match fs::read_to_string(path_in(dir)) {
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(v @ Value::Object(_)) => Ok(v),
            Ok(_) => Ok(Value::Object(Map::new())),
            Err(e) => Err(format!("desktop.json: {e}")),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Object(Map::new())),
        Err(e) => Err(e.to_string()),
    }
}

/// Replace the settings in `dir` with `value` (written to a temp file
/// first, so a crash never leaves half a file).
pub fn save(dir: &Path, value: &Value) -> Result<(), String> {
    if !value.is_object() {
        return Err(tr("settings must be a JSON object", "los ajustes deben ser un objeto JSON").into());
    }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    let tmp = dir.join("desktop.json.tmp");
    fs::write(&tmp, text + "\n").map_err(|e| e.to_string())?;
    fs::rename(&tmp, path_in(dir)).map_err(|e| e.to_string())
}

/// The language setting ("auto", "en" or "es", shared with the TUI
/// through config.toml) and the language it gives now.
#[tauri::command]
pub fn language_get() -> serde_json::Value {
    let dir = deck::config::config_dir();
    let lang = deck::config::language(&dir);
    serde_json::json!({ "setting": deck::config::language_setting(&dir), "lang": deck::i18n::pick(lang, "en", "es") })
}

/// Choose the language ("auto", "en" or "es"); returns the one it gives.
#[tauri::command]
pub fn language_set(value: String) -> Result<String, String> {
    let dir = deck::config::config_dir();
    deck::config::set_language(&dir, &value).map_err(|e| format!("{e:#}"))?;
    let lang = deck::config::language(&dir);
    deck::i18n::set(lang);
    Ok(deck::i18n::pick(lang, "en", "es").into())
}

#[tauri::command]
pub fn get_settings() -> Result<Value, String> {
    load(&deck::config::config_dir())
}

#[tauri::command]
pub fn set_settings(settings: Value) -> Result<(), String> {
    let dir = deck::config::config_dir();
    save(&dir, &settings)?;
    for_vim(&dir, &settings)
}

/// The settings vim follows (Settings → Editor).
fn for_vim(dir: &Path, settings: &Value) -> Result<(), String> {
    let types: Vec<(String, String)> = settings["syntax"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| Some((x["ext"].as_str()?.to_string(), x["lang"].as_str()?.to_string())))
        .collect();
    deck::vimrc::write_options(dir, settings["autosave"] == true, settings["vimTheme"].as_str(), &types).map_err(|e| format!("{e:#}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn vim_follows_them() {
        let d = scratch("vim");
        for_vim(&d, &json!({"autosave": true, "syntax": [{"ext": ".Foo", "lang": "python"}, {"ext": 1}]})).unwrap();
        assert!(d.join("vim/autosave").exists());
        assert_eq!(fs::read_to_string(d.join("vim/filetypes")).unwrap(), "foo python\n");
        for_vim(&d, &json!({})).unwrap();
        assert!(!d.join("vim/autosave").exists() && !d.join("vim/filetypes").exists());
        fs::remove_dir_all(d).unwrap();
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("deck-desktop-settings-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn missing_file_is_empty_object() {
        let d = scratch("missing");
        assert_eq!(load(&d).unwrap(), json!({}));
    }

    #[test]
    fn save_then_load_round_trips() {
        let d = scratch("roundtrip");
        let v = json!({ "keybindings": { "side.toggle": ["cmd+b"] }, "other": 1 });
        save(&d, &v).unwrap();
        assert_eq!(load(&d).unwrap(), v);
        assert!(!d.join("desktop.json.tmp").exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn rejects_non_objects() {
        let d = scratch("reject");
        assert!(save(&d, &json!([1, 2])).is_err());
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("desktop.json"), "[1]").unwrap();
        assert_eq!(load(&d).unwrap(), json!({}));
        let _ = fs::remove_dir_all(&d);
    }
}
