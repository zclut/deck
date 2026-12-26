//! vim with no config of its own starts bare: no syntax colors, no line
//! numbers. Then deck gives it a small vimrc (`vim -u`). Any config of the
//! user's wins: deck never adds it then. Neovim has colors by default.

use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::model::Launch;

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
" Long lines go on to the right: scroll there, or `:set wrap`.
set nowrap sidescroll=1 sidescrolloff=4
set wildmenu
set mouse=a
set autoindent expandtab shiftwidth=4 softtabstop=4
set encoding=utf-8
set ttimeout ttimeoutlen=50
highlight LineNr ctermfg=8
" Until you choose another in Settings, Editor.
let g:deck_default_theme = 'one-dark-pro-darker'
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

// ── what deck adds to any vim it opens ──────────────────────────────────

/// Saving by itself and more colors: a script of deck's, loaded next to the
/// user's own config. It lives in this folder of deck's config, with
/// `autosave` (there: on), `filetypes` and the user's own `syntax/`.
pub const ADDED: &str = "vim";

const SCRIPTS: [(&str, &str); 19] = [
    ("more/paint.vim", include_str!("vim/paint.vim")),
    ("deck.vim", include_str!("vim/deck.vim")),
    ("more/syntax/typescript.vim", include_str!("vim/typescript.vim")),
    ("more/syntax/typescriptreact.vim", include_str!("vim/typescript.vim")),
    ("more/syntax/javascript.vim", include_str!("vim/typescript.vim")),
    ("more/syntax/javascriptreact.vim", include_str!("vim/typescript.vim")),
    ("more/syntax/deck/code.vim", include_str!("vim/code.vim")),
    ("more/syntax/astro.vim", include_str!("vim/astro.vim")),
    ("more/syntax/svelte.vim", include_str!("vim/astro.vim")),
    ("more/syntax/rust.vim", include_str!("vim/extra.vim")),
    ("more/syntax/python.vim", include_str!("vim/extra.vim")),
    ("more/syntax/go.vim", include_str!("vim/extra.vim")),
    ("more/syntax/css.vim", include_str!("vim/extra.vim")),
    ("more/syntax/json.vim", include_str!("vim/extra.vim")),
    ("more/syntax/html.vim", include_str!("vim/extra.vim")),
    ("more/syntax/mdx.vim", include_str!("vim/mdx.vim")),
    ("more/syntax/prisma.vim", include_str!("vim/prisma.vim")),
    ("more/syntax/wgsl.vim", include_str!("vim/wgsl.vim")),
    ("more/syntax/elixir.vim", include_str!("vim/elixir.vim")),
];

/// deck's themes: `[{id, name, colors: {bg, fg, …}}]`. One Dark Pro's
/// colors are Binaryify's (MIT).
pub const THEMES: &str = include_str!("vim/themes.json");

/// The theme when none was chosen: only for who has no config of their own.
pub const DEFAULT_THEME: &str = "one-dark-pro-darker";

/// Each theme as a colorscheme: file name and contents.
fn theme_files() -> Vec<(String, String)> {
    let themes: Vec<serde_json::Value> = serde_json::from_str(THEMES).expect("themes.json");
    let file = |t: &serde_json::Value| {
        let id = t["id"].as_str().expect("id");
        // A JSON object of strings is a dictionary in vim too.
        let text = format!("let g:deck_palette = {}\nruntime paint.vim\nlet g:colors_name = '{id}'\n", t["colors"]);
        (format!("more/colors/{id}.vim"), text)
    };
    themes.iter().map(file).collect()
}

/// Runs vim (or neovim)?
fn is_vim_like(command: &str) -> bool {
    is_vim(command) || Path::new(command).file_name().is_some_and(|n| n == "nvim")
}

/// `launch` with deck's script, if it opens vim; else as it is.
pub fn with_added(launch: &Launch, config_dir: &Path) -> Result<Launch> {
    let dir = config_dir.join(ADDED);
    // In vim's quotes: any path is fine.
    let load = format!("execute 'source' fnameescape('{}')", dir.join("deck.vim").to_string_lossy().replace('\'', "''"));
    let new = match launch {
        Launch::Program { command, args } if is_vim_like(command) => {
            let args = ["--cmd".to_string(), load].into_iter().chain(args.iter().cloned()).collect();
            Launch::Program { command: command.clone(), args }
        }
        Launch::ShellCommand { line, env } => match line.split_once(' ') {
            Some((bin, rest)) if is_vim_like(bin) => {
                Launch::ShellCommand { line: format!("{bin} --cmd {} {rest}", crate::git::shell_quote(&load)), env: env.clone() }
            }
            _ => return Ok(launch.clone()),
        },
        _ => return Ok(launch.clone()),
    };
    let scripts = SCRIPTS.iter().map(|(n, t)| (n.to_string(), t.to_string()));
    for (name, text) in scripts.chain(theme_files()) {
        let path = dir.join(name);
        if std::fs::read_to_string(&path).ok().as_ref() != Some(&text) {
            std::fs::create_dir_all(path.parent().expect("in dir"))?;
            std::fs::write(&path, text)?;
        }
    }
    Ok(new)
}

/// Languages are the names of vim's syntax files.
pub fn is_language(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// What the open vims read: does it save by itself, its colorscheme (None:
/// not chosen; "own": the one of the user's config), and the language of each file ending (or whole name).
pub fn write_options(config_dir: &Path, autosave: bool, theme: Option<&str>, types: &[(String, String)]) -> Result<()> {
    let dir = config_dir.join(ADDED);
    let put = |name: &str, text: Option<String>| -> Result<()> {
        let path = dir.join(name);
        if std::fs::read_to_string(&path).ok() == text {
            return Ok(());
        }
        match text {
            Some(t) => {
                std::fs::create_dir_all(&dir)?;
                std::fs::write(&path, t)?;
            }
            None => std::fs::remove_file(&path)?,
        }
        Ok(())
    };
    put("autosave", autosave.then(String::new))?;
    put("theme", theme.filter(|t| is_language(t)).map(|t| format!("{t}\n")))?;
    let lines: String = types
        .iter()
        .map(|(e, l)| (e.trim().trim_start_matches(['*', '.']).to_lowercase(), l))
        .filter(|(e, l)| !e.is_empty() && !e.contains(char::is_whitespace) && is_language(l))
        .map(|(e, l)| format!("{e} {l}\n"))
        .collect();
    put("filetypes", (!lines.is_empty()).then_some(lines))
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

    fn run_vim(cfg: &Path, rc: &Path, file: &Path, command: &str) {
        let base = Launch::Program { command: "/usr/bin/vim".into(), args: vec![file.to_string_lossy().into_owned()] };
        let Launch::Program { command: vim, args } = with_added(&base, cfg).unwrap() else { panic!() };
        let mut c = std::process::Command::new(vim);
        c.args(["-es", "-N", "-i", "NONE", "-u"]).arg(rc).args(args).args(["-c", command, "-c", "qa!"]);
        c.env("TERM", "xterm-256color").stdin(std::process::Stdio::null()).output().unwrap();
    }

    #[test]
    fn more_colors_in_a_real_vim() {
        if !Path::new("/usr/bin/vim").exists() || !cfg!(target_os = "macos") {
            return;
        }
        let cfg = TempDir::new();
        let cfg = cfg.0.join("it's, a dir");
        std::fs::create_dir_all(cfg.join("vim/syntax")).unwrap();
        let home = TempDir::new();
        let rc = for_editor("vim", &cfg, Some(&home.0)).unwrap().unwrap();
        std::fs::write(cfg.join("vim/syntax/mine.vim"), "syntax keyword mineWord hello\nlet b:current_syntax = 'mine'\n").unwrap();
        write_options(&cfg, false, None, &[(".foo".into(), "python".into()), ("*.bar".into(), "mine".into()), ("Buildfile".into(), "make".into()), ("x".into(), "a b".into())]).unwrap();
        let look = |name: &str, text: &str, at: (u32, u32)| {
            let f = home.0.join(name);
            std::fs::write(&f, text).unwrap();
            let id = format!("call writefile([&filetype . ' ' . get(b:, 'current_syntax', '-') . ' ' . synIDattr(synID({}, {}, 1), 'name')], '{}')", at.0, at.1, home.0.join("o").display());
            let _ = std::fs::remove_file(home.0.join("o"));
            run_vim(&cfg, &rc, &f, &id);
            std::fs::read_to_string(home.0.join("o")).unwrap_or_default().trim().to_string()
        };
        assert_eq!(look("a.foo", "def x(): pass", (1, 1)), "python python pythonStatement", "mapped by the user");
        assert_eq!(look("a.bar", "hello", (1, 1)), "mine mine mineWord", "a syntax file of the user's");
        assert_eq!(look("Buildfile", "a: b", (1, 1)), "make make makeTarget");
        assert_eq!(look("a.svelte", "<script lang=\"ts\">\n  const a: number = 1;\n</script>\n{#if a}<b on:click={go}>x</b>{/if}\n", (4, 2)), "svelte svelte deckKw");
        assert_eq!(look("a.svelte", "<script lang=\"ts\">\n  interface A { b: number }\n</script>\n", (2, 3)), "svelte svelte deckKw");
        assert_eq!(look("schema.prisma", "model User {\n  id Int @id\n}\n", (2, 6)), "prisma prisma prismaType");
        assert_eq!(look("a.mdx", "import A from 'a'\n\n# Hi\n\n<A b=\"c\" />\n", (5, 2)), "mdx mdx mdxTagName");
        assert_eq!(look("a.ex", "defmodule A.B do\nend\n", (1, 1)), "elixir elixir elixirDefine");
        assert_eq!(look("a.wgsl", "fn main() {}\n", (1, 1)), "wgsl wgsl wgslKeyword");
        assert_eq!(look("a.rs", "fn main() {}\n", (1, 1)), "rust rust rustKeyword", "vim's own as always");
        // Vim's own rules take minutes on this one.
        let ts = "export function t() {\n  const net = cart.lines.reduce((sum, l) => sum + l.price * l.qty, 0);\n  if (net === 0) {\n    return 1;\n  }\n}\n";
        let start = std::time::Instant::now();
        assert_eq!(look("a.ts", ts, (2, 45)), "typescript typescript deckVar");
        // One start of vim, also on a slow machine.
        assert!(start.elapsed().as_secs() < 20);
        assert_eq!(look("a.tsx", ts, (4, 5)), "typescriptreact typescriptreact deckKw");
        let astro = "---\nconst g = list(Astro.props.x).sort((a, b) => a.f);\n---\n<ul class=\"a\" set:html={g.map((t) => t.x)} />\n<p>const x</p>\n";
        for (at, group) in [((1, 1), "deckCom"), ((2, 11), "deckFn"), ((2, 16), "deckType"), ((2, 15), "deckB1"), ((2, 36), "deckB2"), ((4, 2), "deckTag"), ((4, 5), "deckAttr"), ((4, 27), "deckFn"), ((5, 4), "")] {
            assert_eq!(look("a.astro", astro, at), format!("astro astro {group}").trim(), "{at:?}");
        }
    }

    #[test]
    fn themes_in_a_real_vim() {
        if !Path::new("/usr/bin/vim").exists() || !cfg!(target_os = "macos") {
            return;
        }
        let (cfg, home) = (TempDir::new(), TempDir::new());
        let rc = for_editor("vim", &cfg.0, Some(&home.0)).unwrap().unwrap();
        let (f, o) = (home.0.join("a.rs"), home.0.join("o"));
        std::fs::write(&f, "fn main() {}\n").unwrap();
        let look = |theme: Option<&str>| {
            write_options(&cfg.0, false, theme, &[]).unwrap();
            let _ = std::fs::remove_file(&o);
            let ask = |g: &str, w: &str| format!("synIDattr(synIDtrans(hlID('{g}')), '{w}', 'gui')");
            let cmd = format!(
                "doautocmd VimEnter | call writefile([get(g:, 'colors_name', '-') . ' ' . &tgc . ' ' . {} . ' ' . {} . ' ' . {}], '{}')",
                ask("Normal", "bg"), ask("rustKeyword", "fg"), ask("rustFuncName", "fg"), o.display()
            );
            run_vim(&cfg.0, &rc, &f, &cmd);
            std::fs::read_to_string(&o).unwrap_or_default().trim().to_string()
        };
        assert_eq!(look(Some("one-dark-pro-darker")), "one-dark-pro-darker 1 #23272e #c678dd #61afef");
        for (name, _) in theme_files() {
            let id = name.trim_start_matches("more/colors/").trim_end_matches(".vim").to_string();
            assert!(look(Some(&id)).starts_with(&format!("{id} 1 #")), "{id}");
        }
        assert!(look(Some("habamax")).starts_with("habamax 1 "), "vim's own too");
        assert!(look(Some("own")).starts_with("- 0 "), "vim's colors");
        assert!(look(None).starts_with(DEFAULT_THEME), "nothing chosen and no config");
    }

    #[test]
    fn only_vim_gets_the_script() {
        let cfg = TempDir::new();
        let sh = |line: &str| Launch::ShellCommand { line: line.into(), env: vec![] };
        assert_eq!(with_added(&sh("code -w 'a'"), &cfg.0).unwrap(), sh("code -w 'a'"));
        assert_eq!(with_added(&Launch::Shell, &cfg.0).unwrap(), Launch::Shell);
        assert!(!cfg.0.join(ADDED).exists());
        let Launch::ShellCommand { line, .. } = with_added(&sh("nvim -p 'a b'"), &cfg.0).unwrap() else { panic!() };
        assert!(line.starts_with("nvim --cmd ") && line.ends_with(" -p 'a b'"), "{line}");
        write_options(&cfg.0, true, None, &[]).unwrap();
        assert!(cfg.0.join("vim/autosave").exists());
        write_options(&cfg.0, false, None, &[]).unwrap();
        assert!(!cfg.0.join("vim/autosave").exists() && !cfg.0.join("vim/filetypes").exists());
    }
}
