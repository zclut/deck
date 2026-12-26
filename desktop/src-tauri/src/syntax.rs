//! Colors in vim for more languages: which ones there are, and adding the
//! user's own syntax files.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use deck::i18n::tr;
use deck::vimrc;
use tauri::State;

use crate::{Backend, Res, err};

fn own(b: &Backend) -> PathBuf {
    b.config_dir.join(vimrc::ADDED).join("syntax")
}

fn names(dir: &Path) -> impl Iterator<Item = String> {
    std::fs::read_dir(dir).into_iter().flatten().filter_map(Result::ok).filter_map(|e| {
        let p = e.path();
        let name = p.file_stem()?.to_str()?.to_string();
        (p.extension()? == "vim" && vimrc::is_language(&name)).then_some(name)
    })
}

/// Every language vim (or neovim) can color here.
#[tauri::command]
pub fn syntax_list(b: State<Backend>) -> Vec<String> {
    let mut all: BTreeSet<String> = names(&own(&b)).chain(names(&b.config_dir.join(vimrc::ADDED).join("more/syntax"))).collect();
    for root in ["/usr/share/vim", "/opt/homebrew/share/vim", "/usr/local/share/vim"] {
        for v in std::fs::read_dir(root).into_iter().flatten().filter_map(Result::ok) {
            all.extend(names(&v.path().join("syntax")));
        }
    }
    for root in ["/opt/homebrew", "/usr/local"] {
        all.extend(names(&Path::new(root).join("share/nvim/runtime/syntax")));
    }
    // Pieces of vim's own, not languages.
    for no in ["syntax", "synload", "syncolor", "manual", "nosyntax", "hitest", "colortest", "2html"] {
        all.remove(no);
    }
    all.into_iter().collect()
}

/// deck's themes with their colors, and the names of the ones vim brings.
#[tauri::command]
pub fn themes() -> Res<serde_json::Value> {
    let ours: serde_json::Value = serde_json::from_str(vimrc::THEMES).map_err(err)?;
    let mut own = BTreeSet::new();
    for v in std::fs::read_dir("/usr/share/vim").into_iter().flatten().filter_map(Result::ok) {
        own.extend(names(&v.path().join("colors")));
    }
    let bare = std::env::var_os("HOME").is_some_and(|h| !vimrc::user_has_config(Path::new(&h)));
    let default = if bare { vimrc::DEFAULT_THEME } else { "own" };
    Ok(serde_json::json!({ "ours": ours, "vim": own, "default": default }))
}

/// Copy a syntax file to deck's folder. The language it is for, by its name.
fn add(dir: &Path, file: &Path) -> Res<String> {
    let name = file.file_stem().and_then(|n| n.to_str()).unwrap_or_default().to_string();
    if file.extension().is_none_or(|e| e != "vim") || !vimrc::is_language(&name) {
        return Err(tr("choose a syntax file like name.vim", "elige un fichero de sintaxis como nombre.vim").into());
    }
    let to = dir.join(format!("{name}.vim"));
    let text = std::fs::read(file).map_err(err)?;
    if to.exists() && std::fs::read(&to).map_err(err)? != text {
        // The one it takes the place of can be got back.
        deck::trash::move_to(&deck::trash::trash_dir().map_err(err)?, &to).map_err(err)?;
    }
    std::fs::create_dir_all(dir).map_err(err)?;
    std::fs::write(&to, text).map_err(err)?;
    Ok(name)
}

/// Ask for a syntax file and add it. `None` when cancelled.
#[tauri::command]
pub async fn syntax_add(b: State<'_, Backend>, prompt: String) -> Res<Option<String>> {
    let script = format!("POSIX path of (choose file with prompt {})", serde_json::to_string(&prompt).map_err(err)?);
    let ask = move || Command::new("/usr/bin/osascript").args(["-e", &script]).output();
    let out = tauri::async_runtime::spawn_blocking(ask).await.map_err(err)?.map_err(err)?;
    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || path.is_empty() {
        return Ok(None);
    }
    add(&own(&b), Path::new(&path)).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_syntax_files() {
        let root = std::env::temp_dir().join(format!("deck-syntax-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let (good, bad) = (root.join("foo.vim"), root.join("foo.txt"));
        std::fs::write(&good, "syntax keyword a b").unwrap();
        std::fs::write(&bad, "").unwrap();
        let dir = root.join("syntax");
        assert_eq!(add(&dir, &good).unwrap(), "foo");
        assert_eq!(names(&dir).collect::<Vec<_>>(), ["foo"]);
        assert!(add(&dir, &bad).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
