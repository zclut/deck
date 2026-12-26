//! A new branch from another one, in a folder of its own: what goes along
//! (uncommitted changes, `.env` files, `node_modules`), and how far each
//! branch is from the one it came from. The origin is only read.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

use anyhow::{Result, bail};
use deck::git::{self, git_in};
use deck::i18n::tr;
use deck::integrations::{Naming, Start};
use deck::model::{Launch, TabKind, Workspace, WorkspaceKind};
use deck::trf;
use tauri::State;

use crate::{Backend, Res};

/// Files git lists, one per NUL.
fn list(dir: &Path, args: &[&str]) -> Result<Vec<String>> {
    Ok(git_in(dir, args)?.split('\0').filter(|s| !s.is_empty()).map(str::to_string).collect())
}

/// Copy `rel` from one folder to the other, never over something. On a Mac
/// it is a clone: at once, and it takes no room until one of them changes.
fn copy(from: &Path, to: &Path, rel: &str) -> Result<()> {
    let rel = Path::new(rel.trim_end_matches('/'));
    if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        bail!("{}", rel.display());
    }
    let (src, dst) = (from.join(rel), to.join(rel));
    if dst.symlink_metadata().is_ok() {
        return Ok(());
    }
    if let Some(p) = dst.parent() {
        std::fs::create_dir_all(p)?;
    }
    let flags = if cfg!(target_os = "macos") { "-cRpP" } else { "-RpP" };
    let out = Command::new("/bin/cp").arg(flags).arg(&src).arg(&dst).stdin(Stdio::null()).output()?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or("cp"));
    }
    Ok(())
}

/// Bring the uncommitted changes of `from` to `to`, which is at the same
/// commit. `from` keeps them: `stash create` doesn't touch its files.
pub fn carry_changes(from: &Path, to: &Path) -> Result<()> {
    let head = |d: &Path| git_in(d, &["rev-parse", "HEAD"]);
    if head(from)? != head(to)? {
        bail!(tr("the new branch doesn't start where those changes are", "la rama nueva no sale de donde están esos cambios"));
    }
    let new = list(from, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    let stash = git_in(from, &["stash", "create"])?;
    if !stash.trim().is_empty() {
        git_in(to, &["stash", "apply", "--index", "-q", stash.trim()])?;
    }
    // One that ends in / is another repository: not ours to copy.
    for f in new.iter().filter(|f| !f.ends_with('/')) {
        copy(from, to, f)?;
    }
    Ok(())
}

/// What git ignores and the project needs to run: `.env*` files and
/// `node_modules`.
pub fn carry_ignored(from: &Path, to: &Path) -> Result<()> {
    let all = list(from, &["ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z"])?;
    for f in &all {
        let name = f.trim_end_matches('/').rsplit('/').next().unwrap_or("");
        if name == "node_modules" || (name.starts_with(".env") && !f.ends_with('/')) {
            copy(from, to, f)?;
        }
    }
    Ok(())
}

/// By the commits of both branches.
type Known = HashMap<(String, String), (u32, u32)>;

/// Commits of `branch` that `base` lacks, and the other way round, for each
/// branch of a folder that came from another. Read again only when one of
/// the two moved.
pub fn gaps(repo: &Path, all: &[Workspace]) -> HashMap<PathBuf, (u32, u32)> {
    static SEEN: Mutex<Option<Known>> = Mutex::new(None);
    let pairs: Vec<(&PathBuf, &str, &str)> = all
        .iter()
        .filter_map(|w| match &w.kind {
            WorkspaceKind::Worktree { branch, base } if !base.is_empty() && base != branch => Some((&w.path, branch.as_str(), base.as_str())),
            _ => None,
        })
        .collect();
    if pairs.is_empty() {
        return HashMap::new();
    }
    let refs = git_in(repo, &["for-each-ref", "--format=%(refname:short) %(objectname)", "refs/heads", "refs/remotes"]).unwrap_or_default();
    let at: HashMap<&str, &str> = refs.lines().filter_map(|l| l.split_once(' ')).collect();
    let mut out = HashMap::new();
    for (path, branch, base) in pairs {
        let (Some(b), Some(o)) = (at.get(branch), at.get(base)) else { continue };
        let key = (b.to_string(), o.to_string());
        let known = SEEN.lock().unwrap().get_or_insert_default().get(&key).copied();
        let gap = known.or_else(|| {
            let n = git_in(repo, &["rev-list", "--left-right", "--count", &format!("{b}...{o}")]).ok()?;
            let mut n = n.split_whitespace().map(|x| x.parse().ok());
            let gap = (n.next()??, n.next()??);
            let mut seen = SEEN.lock().unwrap();
            let seen = seen.get_or_insert_default();
            if seen.len() > 2000 {
                seen.clear();
            }
            seen.insert(key, gap);
            Some(gap)
        });
        if let Some(g) = gap {
            out.insert(path.clone(), g);
        }
    }
    out
}

/// The new workspace, and what couldn't be brought to it.
#[derive(serde::Serialize)]
pub struct Created {
    path: String,
    warnings: Vec<String>,
}

/// New worktree workspace on `branch` for the folder whose repo is `repo`.
/// An existing branch is checked out; a new one starts at `base`. From the
/// folder `from` come its uncommitted `changes` and the ignored `files` the
/// project needs, if asked.
#[tauri::command]
pub async fn workspace_create(b: State<'_, Backend>, repo: PathBuf, branch: String, base: String, from: Option<PathBuf>, changes: bool, files: bool) -> Res<Created> {
    let branch = branch.trim().to_string();
    if branch.is_empty() {
        return Err(tr("enter the branch name", "pon el nombre de la rama").into());
    }
    let base = if base.trim().is_empty() { "HEAD".to_string() } else { base.trim().to_string() };
    let (r, br, bs) = (repo.clone(), branch.clone(), base.clone());
    let (path, existed) = tauri::async_runtime::spawn_blocking(move || {
        // Its own remote branch is not where it came from either.
        let own = bs.ends_with(&format!("/{br}")) && !git::branch_exists(&r, &bs);
        let existed = own || git::branch_exists(&r, &br);
        git::add_worktree(&r, &br, &bs).map(|p| (p, existed))
    })
    .await
    .map_err(crate::err)?
    .map_err(|e| format!("{e:#}"))?;
    // One that was there already didn't come from `base`.
    let base = if existed || base == "HEAD" { String::new() } else { base };
    let ws = deck::state::new_workspace(&path, WorkspaceKind::Worktree { branch, base });
    let (mut projects, _) = b.load()?;
    let mut at = None;
    for (pi, p) in projects.iter_mut().enumerate() {
        if let Some(f) = p.folders.iter_mut().find(|f| f.repo_path == repo) {
            f.workspaces.retain(|w| w.path != path);
            f.workspaces.push(ws);
            p.collapsed = false;
            at = Some(pi);
            break;
        }
    }
    let active = at.ok_or(tr("folder not found", "carpeta no encontrada"))?;
    b.save(&projects, active)?;

    let to = path.clone();
    let warnings = tauri::async_runtime::spawn_blocking(move || {
        let from = from.unwrap_or(repo);
        let mut w = vec![];
        if changes && let Err(e) = carry_changes(&from, &to) {
            w.push(trf!("The uncommitted changes were not all copied: {e:#}", "No se copiaron todos los cambios sin commit: {e:#}"));
        }
        if files && let Err(e) = carry_ignored(&from, &to) {
            w.push(trf!(".env and node_modules were not all copied: {e:#}", "No se copiaron del todo .env y node_modules: {e:#}"));
        }
        w
    })
    .await
    .map_err(crate::err)?;
    Ok(Created { path: path.display().to_string(), warnings })
}

/// Run what the project needs to be ready (`pnpm install`…), in a console
/// of the workspace at `path`.
#[tauri::command]
pub fn prepare_tab(b: State<Backend>, path: PathBuf, line: String) -> Res<String> {
    let launch = Launch::ShellCommand { line, env: vec![] };
    let s = Start { kind: TabKind::Command, launch: launch.clone(), keep: launch, typed: None, type_delay_ms: 0 };
    crate::integrations::open(&b, &path, tr("setup", "preparación"), Naming::Fresh, &s, Some((40, 120)))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn g(d: &Path, a: &[&str]) -> String {
        git_in(d, a).unwrap()
    }
    fn put(d: &Path, f: &str, text: &str) {
        let p = d.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    fn read(d: &Path, f: &str) -> String {
        std::fs::read_to_string(d.join(f)).unwrap_or_else(|_| "-".into())
    }
    fn repo(name: &str) -> (Tmp, PathBuf) {
        let t = Tmp(std::env::temp_dir().join(format!("deck-branches-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&t.0);
        let r = t.0.join("r");
        std::fs::create_dir_all(&r).unwrap();
        let r = r.canonicalize().unwrap();
        g(&r, &["init", "-q", "-b", "dev"]);
        g(&r, &["config", "user.name", "t"]);
        g(&r, &["config", "user.email", "t@t"]);
        put(&r, ".gitignore", ".env*\n!.env.example\nnode_modules\ntarget\n");
        put(&r, "a.txt", "a\n");
        put(&r, "b.txt", "b\n");
        put(&r, "c.txt", "c\n");
        g(&r, &["add", "."]);
        g(&r, &["commit", "-qm", "one"]);
        (t, r)
    }

    #[test]
    fn a_branch_with_its_changes_and_files() {
        let (_t, r) = repo("carry");
        put(&r, "a.txt", "staged\n");
        g(&r, &["add", "a.txt"]);
        put(&r, "b.txt", "not staged\n");
        std::fs::remove_file(r.join("c.txt")).unwrap();
        put(&r, "new dir/ñ.txt", "new\n");
        put(&r, ".env", "KEY=1\n");
        put(&r, "apps/web/.env.local", "KEY=2\n");
        put(&r, "node_modules/x/index.js", "x\n");
        put(&r, "apps/web/node_modules/y/index.js", "y\n");
        std::os::unix::fs::symlink("../x/index.js", r.join("node_modules/link")).unwrap();
        put(&r, "target/big", "no\n");
        let before = g(&r, &["status", "--porcelain"]);

        let w = git::add_worktree(&r, "feat/child", "dev").unwrap();
        carry_changes(&r, &w).unwrap();
        carry_ignored(&r, &w).unwrap();
        assert_eq!(g(&w, &["status", "--porcelain"]), before, "the same changes, staged as they were");
        assert_eq!((read(&w, "a.txt"), read(&w, "b.txt"), read(&w, "new dir/ñ.txt")), ("staged\n".into(), "not staged\n".into(), "new\n".into()));
        assert_eq!((read(&w, ".env"), read(&w, "apps/web/.env.local")), ("KEY=1\n".into(), "KEY=2\n".into()));
        assert_eq!((read(&w, "node_modules/x/index.js"), read(&w, "apps/web/node_modules/y/index.js")), ("x\n".into(), "y\n".into()));
        assert_eq!(std::fs::read_link(w.join("node_modules/link")).unwrap(), Path::new("../x/index.js"));
        assert!(!w.join("target").exists(), "builds stay");

        // The origin is as it was, and each one goes its own way.
        assert_eq!(g(&r, &["status", "--porcelain"]), before);
        assert_eq!(g(&r, &["branch", "--show-current"]).trim(), "dev");
        assert_eq!(g(&r, &["stash", "list"]), "");
        put(&w, "node_modules/x/index.js", "changed\n");
        assert_eq!(read(&r, "node_modules/x/index.js"), "x\n");

        // Not over what is there, nor from another commit.
        put(&w, ".env", "mine\n");
        carry_ignored(&r, &w).unwrap();
        assert_eq!(read(&w, ".env"), "mine\n");
        g(&w, &["commit", "-qam", "two"]);
        assert!(carry_changes(&r, &w).is_err());
    }

    #[test]
    fn nothing_to_carry() {
        let (_t, r) = repo("none");
        let w = git::add_worktree(&r, "x", "dev").unwrap();
        carry_changes(&r, &w).unwrap();
        carry_ignored(&r, &w).unwrap();
        assert_eq!(g(&w, &["status", "--porcelain"]), "");
    }

    #[test]
    fn how_far_from_its_origin() {
        let (_t, r) = repo("gaps");
        let w = git::add_worktree(&r, "child", "dev").unwrap();
        let ws = |path: &Path, branch: &str, base: &str| deck::state::new_workspace(path, WorkspaceKind::Worktree { branch: branch.into(), base: base.into() });
        let all = [deck::state::new_workspace(&r, WorkspaceKind::Main), ws(&w, "child", "dev"), ws(Path::new("/x"), "gone", "dev"), ws(Path::new("/y"), "child", "")];
        assert_eq!(gaps(&r, &all), HashMap::from([(w.clone(), (0, 0))]));
        for n in ["1", "2"] {
            put(&w, "a.txt", n);
            g(&w, &["commit", "-qam", n]);
        }
        put(&r, "b.txt", "z");
        g(&r, &["commit", "-qam", "z"]);
        assert_eq!(gaps(&r, &all)[&w], (2, 1));
    }
}
