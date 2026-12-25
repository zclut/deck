//! vim's swap files (`.name.swp`): vim marks in them whether the file has
//! unsaved changes, and leaves them behind when it dies with some. deck
//! reads them to ask before closing and to offer what was not saved.

use std::path::{Path, PathBuf};

use crate::git::shell_quote;
use crate::model::Launch;

/// Folder in deck's config for the swap files of vim with deck's vimrc.
pub const DIR: &str = "swap";

#[derive(Clone, Debug, PartialEq)]
pub struct Swap {
    pub path: PathBuf,
    /// The vim that wrote it.
    pub pid: u32,
    /// Has changes that are not in the file.
    pub unsaved: bool,
}

/// Read the first block of a swap file (vim's `struct block0`).
fn read(path: &Path) -> Option<Swap> {
    use std::io::Read;
    let mut b = [0u8; 1008];
    std::fs::File::open(path).ok()?.read_exact(&mut b).ok()?;
    let pid = u32::from_le_bytes(b[24..28].try_into().ok()?);
    b.starts_with(b"b0VIM").then(|| Swap { path: path.to_path_buf(), pid, unsaved: b[1007] == 0x55 })
}

/// The swap files of `file`: next to it, in deck's folder or in Neovim's.
pub fn of(file: &Path, config_dir: &Path, home: Option<&Path>) -> Vec<Swap> {
    let (Some(dir), Some(name)) = (file.parent(), file.file_name()) else { return vec![] };
    let mut bases = vec![dir.join(format!(".{}", name.to_string_lossy()))];
    // In a common folder the name is the whole path, with % for /.
    let real = file.canonicalize().or_else(|_| dir.canonicalize().map(|d| d.join(name))).unwrap_or_else(|_| file.to_path_buf());
    if real.parent() != Some(dir)
        && let (Some(d), Some(n)) = (real.parent(), real.file_name())
    {
        bases.push(d.join(format!(".{}", n.to_string_lossy())));
    }
    let flat = real.to_string_lossy().replace('/', "%");
    bases.push(config_dir.join(DIR).join(&flat));
    if let Some(h) = home {
        bases.push(h.join(".local/state/nvim/swap").join(&flat));
    }
    let mut found: Vec<Swap> = vec![];
    for base in bases {
        for c in ('a'..='p').rev() {
            if let Some(s) = read(Path::new(&format!("{}.sw{c}", base.display()))) {
                let same = |o: &Swap| o.path.canonicalize().ok() == s.path.canonicalize().ok();
                if !found.iter().any(same) {
                    found.push(s);
                }
            }
        }
    }
    found
}

/// Is the vim that wrote it still running? (After a restart of the computer
/// its pid can belong to something else.)
pub fn alive(s: &Swap) -> bool {
    std::process::Command::new("ps")
        .args(["-p", &s.pid.to_string(), "-o", "stat=,comm="])
        .output()
        .is_ok_and(|o| {
            let out = String::from_utf8_lossy(&o.stdout);
            let mut words = out.trim().splitn(2, char::is_whitespace);
            let zombie = words.next().is_none_or(|s| s.starts_with('Z'));
            let bin = words.next().unwrap_or("").trim().rsplit('/').next().unwrap_or("").to_lowercase();
            !zombie && bin.contains("vi")
        })
}

/// Swap file of an open vim with unsaved changes in `file`.
pub fn unsaved(file: &Path, config_dir: &Path, home: Option<&Path>) -> Option<Swap> {
    of(file, config_dir, home).into_iter().find(|s| s.unsaved && alive(s))
}

/// Newest swap file with changes left by a vim that is gone.
pub fn left(file: &Path, config_dir: &Path, home: Option<&Path>) -> Option<Swap> {
    of(file, config_dir, home)
        .into_iter()
        .filter(|s| s.unsaved && !alive(s))
        .max_by_key(|s| std::fs::metadata(&s.path).and_then(|m| m.modified()).ok())
}

/// `launch` (vim on `rel`) changed to open what `swap` holds. Once it is
/// read, vim moves the swap file to `keep`, so it is not offered again.
pub fn recover(launch: &Launch, rel: &Path, swap: &Path, keep: &Path) -> Option<Launch> {
    let q = |p: &Path| format!("'{}'", p.to_string_lossy().replace('\'', "''"));
    let extra = ["-r".to_string(), "-c".into(), format!("call rename({}, {})", q(swap), q(keep)), swap.to_string_lossy().into_owned()];
    let rel = rel.to_string_lossy();
    match launch {
        Launch::Program { command, args } => {
            let (last, rest) = args.split_last()?;
            (*last == rel).then(|| Launch::Program { command: command.clone(), args: rest.iter().cloned().chain(extra).collect() })
        }
        Launch::ShellCommand { line, env } => {
            let head = line.strip_suffix(&shell_quote(&rel))?;
            let tail = extra.iter().map(|a| shell_quote(a)).collect::<Vec<_>>().join(" ");
            Some(Launch::ShellCommand { line: format!("{head}{tail}"), env: env.clone() })
        }
        Launch::Shell => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    fn write(path: &Path, pid: u32, unsaved: bool) {
        let mut b = vec![0u8; 4096];
        b[..9].copy_from_slice(b"b0VIM 9.1");
        b[24..28].copy_from_slice(&pid.to_le_bytes());
        b[1007] = if unsaved { 0x55 } else { 0 };
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b).unwrap();
    }

    #[test]
    fn finds_what_a_dead_vim_left() {
        let (ws, cfg) = (TempDir::new(), TempDir::new());
        let file = ws.0.join("a.txt");
        std::fs::write(&file, "x").unwrap();
        let gone = 4_000_000; // over the highest pid
        assert_eq!(left(&file, &cfg.0, None), None);
        std::fs::write(ws.0.join(".a.txt.swn"), "not a swap file").unwrap();
        write(&ws.0.join(".a.txt.swp"), gone, false);
        assert_eq!(left(&file, &cfg.0, None), None, "nothing unsaved");
        write(&ws.0.join(".a.txt.swo"), gone, true);
        assert_eq!(left(&file, &cfg.0, None).unwrap().path, ws.0.join(".a.txt.swo"));
        assert_eq!(unsaved(&file, &cfg.0, None), None, "that vim is gone");
        std::fs::remove_file(ws.0.join(".a.txt.swo")).unwrap();
        let flat = file.canonicalize().unwrap().to_string_lossy().replace('/', "%");
        write(&cfg.0.join(DIR).join(format!("{flat}.swp")), gone, true);
        assert!(left(&file, &cfg.0, None).is_some(), "in deck's folder");
        // A pid reused by something that is not vim.
        assert!(!alive(&Swap { path: file, pid: std::process::id(), unsaved: true }));
    }

    #[test]
    fn recover_replaces_the_file() {
        let (rel, swap, keep) = (Path::new("it's.txt"), Path::new("/s/it's.swp"), Path::new("/k/1.swp"));
        let l = Launch::Program { command: "vim".into(), args: vec!["-u".into(), "rc".into(), "it's.txt".into()] };
        let Some(Launch::Program { args, .. }) = recover(&l, rel, swap, keep) else { panic!() };
        assert_eq!(args, ["-u", "rc", "-r", "-c", "call rename('/s/it''s.swp', '/k/1.swp')", "/s/it's.swp"]);
        let l = Launch::ShellCommand { line: format!("vim -p {}", shell_quote("it's.txt")), env: vec![] };
        let Some(Launch::ShellCommand { line, .. }) = recover(&l, rel, swap, keep) else { panic!() };
        assert!(line.starts_with("vim -p '-r' '-c' 'call rename("), "{line}");
        assert_eq!(recover(&Launch::Shell, rel, swap, keep), None);
    }
}
