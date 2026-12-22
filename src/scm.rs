//! What the changes panel does to files: stage, unstage, discard. Discarding
//! never loses work outright: new files go to the Trash, and a copy of a
//! changed file goes there before git restores it.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use serde_json::{Value, json};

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

// ── history ──────────────────────────────────────────────────────────────

/// A commit id from the page: hex only, so it can't be read as an option.
pub fn commit_id(s: &str) -> Result<&str> {
    if (4..=64).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_hexdigit()) {
        Ok(s)
    } else {
        bail!(trf!("invalid commit: {s}", "commit no válido: {s}"))
    }
}

/// `limit` commits of HEAD's history after the first `skip`, newest first.
pub fn log(dir: &Path, skip: usize, limit: usize) -> Result<Value> {
    if !has_head(dir) {
        return Ok(json!([]));
    }
    let out = git_in(
        dir,
        &[
            "log",
            "--no-color",
            &format!("--skip={skip}"),
            &format!("-n{}", limit.clamp(1, 500)),
            "--format=%H%x00%h%x00%an%x00%ae%x00%at%x00%ar%x00%D%x00%P%x00%s%x00%b%x1e",
            "HEAD",
        ],
    )?;
    let list: Vec<Value> = out
        .split('\x1e')
        .filter_map(|rec| {
            let f: Vec<&str> = rec.trim_start_matches('\n').splitn(10, '\0').collect();
            if f.len() < 10 {
                return None;
            }
            Some(json!({
                "hash": f[0],
                "short": f[1],
                "author": f[2],
                "email": f[3],
                "time": f[4].parse::<i64>().unwrap_or(0),
                "date": f[5],
                "refs": f[6].split(", ").filter(|r| !r.is_empty()).collect::<Vec<_>>(),
                "parents": f[7].split(' ').filter(|p| !p.is_empty()).count(),
                "subject": f[8],
                "body": f[9].trim(),
            }))
        })
        .collect();
    Ok(json!(list))
}

/// The files one commit changed (against its first parent), with +/− lines.
pub fn commit_files(dir: &Path, hash: &str) -> Result<Value> {
    let hash = commit_id(hash)?;
    let status = git_in(dir, &["diff-tree", "--no-commit-id", "-r", "-M", "--root", "--name-status", "-z", hash])?;
    let nums = git_in(dir, &["diff-tree", "--no-commit-id", "-r", "-M", "--root", "--numstat", "-z", hash]).unwrap_or_default();
    // numstat -z: "add\tdel\tpath\0" or, for renames, "add\tdel\t\0old\0new\0".
    let mut counts = std::collections::HashMap::new();
    let mut it = nums.split('\0');
    while let Some(head) = it.next() {
        let mut p = head.splitn(3, '\t');
        let (Some(a), Some(d), Some(path)) = (p.next(), p.next(), p.next()) else { continue };
        let path = if path.is_empty() {
            it.next();
            it.next().unwrap_or("")
        } else {
            path
        };
        counts.insert(path.to_string(), (a.parse::<u64>().ok(), d.parse::<u64>().ok()));
    }
    let mut out = Vec::new();
    let mut it = status.split('\0').filter(|s| !s.is_empty());
    while let Some(code) = it.next() {
        let letter = &code[..1];
        let (orig, path) = if letter == "R" || letter == "C" {
            let o = it.next().unwrap_or("");
            (Some(o), it.next().unwrap_or(""))
        } else {
            (None, it.next().unwrap_or(""))
        };
        let (added, removed) = counts.get(path).copied().unwrap_or((None, None));
        let mark = match letter {
            "A" | "C" => "A",
            "D" => "D",
            "R" => "R",
            _ => "M",
        };
        out.push(json!({ "path": path, "orig": orig, "mark": mark, "added": added, "removed": removed }));
    }
    Ok(json!(out))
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

    #[test]
    fn history_and_commit_files() {
        let d = TempDir::new();
        let (r, _) = setup(&d);
        std::fs::write(r.join("a.txt"), "uno\ndos\n").unwrap();
        std::fs::rename(r.join("b.txt"), r.join("c.txt")).unwrap();
        sh(&r, &["add", "-A"]);
        sh(&r, &["commit", "-q", "-m", "segundo\n\ncuerpo"]);
        let l = log(&r, 0, 10).unwrap();
        let l = l.as_array().unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!(l[0]["subject"], "segundo");
        assert_eq!(l[0]["body"], "cuerpo");
        assert_eq!(log(&r, 1, 10).unwrap().as_array().unwrap().len(), 1);
        let h = l[0]["hash"].as_str().unwrap();
        let f = commit_files(&r, h).unwrap();
        let f = f.as_array().unwrap();
        let a = f.iter().find(|x| x["path"] == "a.txt").unwrap();
        assert_eq!((a["mark"].as_str(), a["added"].as_u64(), a["removed"].as_u64()), (Some("M"), Some(1), Some(0)));
        let c = f.iter().find(|x| x["path"] == "c.txt").unwrap();
        assert_eq!((c["mark"].as_str(), c["orig"].as_str()), (Some("R"), Some("b.txt")));
        // Root commit: everything added.
        let root = commit_files(&r, l[1]["hash"].as_str().unwrap()).unwrap();
        assert!(root.as_array().unwrap().iter().all(|x| x["mark"] == "A"));
        assert!(commit_files(&r, "--output=x").is_err());
        assert!(commit_id("abc").is_err() && commit_id("abcd").is_ok());
    }
}
