//! What the changes panel does to files: stage, unstage, discard. Discarding
//! never loses work outright: new files go to the Trash, and a copy of a
//! changed file goes there before git restores it.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

use crate::git::git_in;
use crate::side::{ChangeSection, GitMark};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitOp {
    Stage(Vec<String>),
    Unstage(Vec<String>),
    StageAll,
    UnstageAll,
    Discard { path: String, section: ChangeSection, mark: GitMark },
}

fn has_head(dir: &Path) -> bool {
    git_in(dir, &["rev-parse", "--verify", "-q", "HEAD"]).is_ok()
}

fn with_paths<'a>(args: &[&'a str], paths: &'a [String]) -> Vec<&'a str> {
    let mut v = args.to_vec();
    v.push("--");
    v.extend(paths.iter().map(String::as_str));
    v
}

/// Run `op` in the repo at `dir`, moving things to `trash` when discarding.
/// Returns a line for the user (empty: nothing worth saying).
pub fn run(dir: &Path, trash: &Path, op: &GitOp) -> Result<String> {
    match op {
        GitOp::Stage(paths) => {
            git_in(dir, &with_paths(&["add", "-A"], paths))?;
            Ok(String::new())
        }
        GitOp::StageAll => {
            git_in(dir, &["add", "-A"])?;
            Ok(String::new())
        }
        GitOp::Unstage(paths) if has_head(dir) => {
            git_in(dir, &with_paths(&["restore", "--staged"], paths))?;
            Ok(String::new())
        }
        GitOp::Unstage(paths) => {
            git_in(dir, &with_paths(&["rm", "--cached", "-r", "-q"], paths))?;
            Ok(String::new())
        }
        GitOp::UnstageAll if has_head(dir) => {
            git_in(dir, &["restore", "--staged", "."])?;
            Ok(String::new())
        }
        GitOp::UnstageAll => {
            git_in(dir, &["rm", "--cached", "-r", "-q", "."])?;
            Ok(String::new())
        }
        GitOp::Discard { path, section, mark } => discard(dir, trash, path, *section, *mark),
    }
}

fn discard(dir: &Path, trash: &Path, path: &str, section: ChangeSection, mark: GitMark) -> Result<String> {
    let file: PathBuf = crate::trash::inside(dir, Path::new(path.trim_end_matches('/')))?;
    let paths = [path.to_string()];
    match (section, mark) {
        (ChangeSection::Conflicts, _) => bail!(trf!("{path} has conflicts: resolve them by hand", "{path} tiene conflictos: resuélvelos a mano")),
        (_, GitMark::Renamed) => bail!(trf!("{path} is a rename: undo it by hand", "{path} es un renombrado: deshazlo a mano")),
        (ChangeSection::Untracked, _) => {
            crate::trash::move_to(trash, &file)?;
            Ok(trf!("{path} moved to the Trash", "{path} movido a la Papelera"))
        }
        // New in the index: drop it from git, the file goes to the Trash.
        (ChangeSection::Staged, GitMark::Added) => {
            git_in(dir, &with_paths(&["rm", "--cached", "-q"], &paths))?;
            if file.exists() {
                crate::trash::move_to(trash, &file)?;
            }
            Ok(trf!("{path} removed; the file is in the Trash", "{path} quitado; el archivo está en la Papelera"))
        }
        (section, _) => {
            let backup = file.is_file().then(|| crate::trash::copy_to(trash, &file)).transpose()?;
            if section == ChangeSection::Staged {
                git_in(dir, &with_paths(&["restore", "--source=HEAD", "--staged", "--worktree"], &paths))?;
            } else {
                git_in(dir, &with_paths(&["restore", "--worktree"], &paths))?;
            }
            Ok(match backup {
                Some(_) => trf!("changes to {path} discarded (copy in the Trash)", "cambios de {path} descartados (copia en la Papelera)"),
                None => trf!("{path} restored", "{path} restaurado"),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    fn sh(dir: &Path, args: &[&str]) -> String {
        git_in(dir, args).unwrap()
    }

    fn setup(d: &TempDir) -> (PathBuf, PathBuf) {
        let r = d.0.join("r");
        std::fs::create_dir_all(&r).unwrap();
        sh(&r, &["init", "-q", "-b", "main"]);
        sh(&r, &["config", "user.name", "t"]);
        sh(&r, &["config", "user.email", "t@t"]);
        std::fs::write(r.join("a.txt"), "uno\n").unwrap();
        std::fs::write(r.join("b.txt"), "b\n").unwrap();
        sh(&r, &["add", "."]);
        sh(&r, &["commit", "-q", "-m", "init"]);
        (r, d.0.join("Trash"))
    }

    fn porcelain(r: &Path) -> String {
        sh(r, &["status", "--porcelain"])
    }

    #[test]
    fn stage_unstage_and_all() {
        let d = TempDir::new();
        let (r, t) = setup(&d);
        std::fs::write(r.join("a.txt"), "dos\n").unwrap();
        std::fs::remove_file(r.join("b.txt")).unwrap();
        std::fs::write(r.join("n.txt"), "n\n").unwrap();
        run(&r, &t, &GitOp::Stage(vec!["b.txt".into()])).unwrap();
        assert_eq!(porcelain(&r), " M a.txt\nD  b.txt\n?? n.txt\n", "a deletion stages too");
        run(&r, &t, &GitOp::Unstage(vec!["b.txt".into()])).unwrap();
        assert_eq!(porcelain(&r), " M a.txt\n D b.txt\n?? n.txt\n");
        run(&r, &t, &GitOp::StageAll).unwrap();
        assert_eq!(porcelain(&r), "M  a.txt\nD  b.txt\nA  n.txt\n");
        run(&r, &t, &GitOp::UnstageAll).unwrap();
        assert_eq!(porcelain(&r), " M a.txt\n D b.txt\n?? n.txt\n");
    }

    #[test]
    fn discard_keeps_a_copy() {
        let d = TempDir::new();
        let (r, t) = setup(&d);
        let discard = |path: &str, section, mark| GitOp::Discard { path: path.into(), section, mark };
        std::fs::write(r.join("a.txt"), "mi trabajo\n").unwrap();
        run(&r, &t, &discard("a.txt", ChangeSection::Unstaged, GitMark::Modified)).unwrap();
        assert_eq!(std::fs::read_to_string(r.join("a.txt")).unwrap(), "uno\n");
        assert_eq!(std::fs::read_to_string(t.join("a.txt")).unwrap(), "mi trabajo\n", "backup");

        // Staged and changed again: both go back to HEAD.
        std::fs::write(r.join("a.txt"), "x\n").unwrap();
        sh(&r, &["add", "a.txt"]);
        std::fs::write(r.join("a.txt"), "y\n").unwrap();
        run(&r, &t, &discard("a.txt", ChangeSection::Staged, GitMark::Modified)).unwrap();
        assert_eq!(porcelain(&r), "");
        assert_eq!(std::fs::read_to_string(t.join("a 2.txt")).unwrap(), "y\n");

        // Deleted file comes back.
        std::fs::remove_file(r.join("b.txt")).unwrap();
        run(&r, &t, &discard("b.txt", ChangeSection::Unstaged, GitMark::Deleted)).unwrap();
        assert!(r.join("b.txt").exists());

        // New files: to the Trash.
        std::fs::write(r.join("n.txt"), "n\n").unwrap();
        run(&r, &t, &discard("n.txt", ChangeSection::Untracked, GitMark::Untracked)).unwrap();
        assert!(!r.join("n.txt").exists() && t.join("n.txt").exists());
        std::fs::write(r.join("m.txt"), "m\n").unwrap();
        sh(&r, &["add", "m.txt"]);
        run(&r, &t, &discard("m.txt", ChangeSection::Staged, GitMark::Added)).unwrap();
        assert_eq!(porcelain(&r), "");
        assert!(t.join("m.txt").exists());

        assert!(run(&r, &t, &discard("../fuera", ChangeSection::Untracked, GitMark::Untracked)).is_err());
        assert!(run(&r, &t, &discard("a.txt", ChangeSection::Conflicts, GitMark::Conflict)).is_err());
    }
}
