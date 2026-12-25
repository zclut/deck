//! vim with no config of its own starts bare: no syntax colors, no line
//! numbers. Then deck gives it a small vimrc (`vim -u`). Any config of the
//! user's wins: deck never adds it then. Neovim has colors by default.

use std::path::{Path, PathBuf};

use anyhow::Result;

pub const FILE: &str = "vimrc";

/// Colors from the terminal's 16-color theme (the default colorscheme), so
/// vim matches Ghostty's theme like the rest of deck.
pub const VIMRC: &str = r#"" Written by deck: used only if you have no ~/.vimrc or ~/.vim/vimrc.
" To change it, create your own ~/.vimrc and deck will stop using this one.
set nocompatible
filetype plugin indent on
syntax on
set number
set ruler showcmd laststatus=2
set backspace=indent,eol,start
set incsearch hlsearch ignorecase smartcase
set scrolloff=4
set wildmenu
set mouse=a
set autoindent expandtab shiftwidth=4 softtabstop=4
set encoding=utf-8
set ttimeout ttimeoutlen=50
highlight LineNr ctermfg=8
" Swap files (unsaved changes) next to this file, not in your projects.
let s:swap = expand('<sfile>:p:h') . '/swap'
silent! call mkdir(s:swap, 'p', 0700)
let &directory = escape(s:swap, ', ') . '//,' . &directory
"#;

/// Is `editor` plain vim (not neovim, not a GUI)?
pub fn is_vim(editor: &str) -> bool {
    let bin = editor.split_whitespace().next().unwrap_or("");
    matches!(Path::new(bin).file_name().and_then(|n| n.to_str()), Some("vim" | "vi"))
}

/// Does the user have a vim config of their own?
pub fn user_has_config(home: &Path) -> bool {
    std::env::var_os("VIMINIT").is_some() || home.join(".vimrc").exists() || home.join(".vim/vimrc").exists()
}

/// Write deck's vimrc and return it, if `editor` should use it.
pub fn for_editor(editor: &str, config_dir: &Path, home: Option<&Path>) -> Result<Option<PathBuf>> {
    if !is_vim(editor) || home.is_none_or(user_has_config) {
        return Ok(None);
    }
    let path = config_dir.join(FILE);
    if std::fs::read_to_string(&path).ok().as_deref() != Some(VIMRC) {
        std::fs::create_dir_all(config_dir)?;
        std::fs::write(&path, VIMRC)?;
    }
    Ok(Some(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn only_bare_vim_gets_it() {
        assert!(is_vim("vim") && is_vim("/usr/bin/vim") && is_vim("vi -p"));
        assert!(!is_vim("nvim") && !is_vim("code -w") && !is_vim("mvim"));
        let home = TempDir::new();
        let cfg = TempDir::new();
        let rc = for_editor("vim", &cfg.0, Some(&home.0)).unwrap().unwrap();
        assert!(std::fs::read_to_string(rc).unwrap().contains("syntax on"));
        assert_eq!(for_editor("nvim", &cfg.0, Some(&home.0)).unwrap(), None);
        std::fs::write(home.0.join(".vimrc"), "").unwrap();
        assert_eq!(for_editor("vim", &cfg.0, Some(&home.0)).unwrap(), None, "the user's own config wins");
    }
}
