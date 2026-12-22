//! Source Control view (like VS Code's): status, stage/unstage/discard,
//! commit (amend too), commit message generation, pull/push/sync, both
//! sides of a file for the diff editor, branches and checkout.
//!
//! Each command runs git in the background and returns a readable error.
//! Discards go through `deck::scm::run`, which keeps a copy in the Trash.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use deck::git::git_in;
use deck::i18n::tr;
use deck::side::{ChangeSection, GitMark};
use deck::trf;
use deck::{config, git, scm};
use serde::Deserialize;
use serde_json::{Value, json};
use tauri::State;

use crate::Backend;

type Res<T> = Result<T, String>;

fn readable(e: anyhow::Error) -> String {
    format!("{e:#}")
}

/// Run `f` off the main thread; errors as readable text.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Res<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?.map_err(readable)
}

fn mark_str(m: GitMark) -> &'static str {
    match m {
        GitMark::Modified => "M",
        GitMark::Added => "A",
        GitMark::Deleted => "D",
        GitMark::Renamed => "R",
        GitMark::Untracked => "U",
        GitMark::Ignored => "I",
        GitMark::Conflict => "C",
    }
}

fn mark_from(s: &str) -> GitMark {
    match s {
        "A" => GitMark::Added,
        "D" => GitMark::Deleted,
        "R" => GitMark::Renamed,
        "U" => GitMark::Untracked,
        "C" => GitMark::Conflict,
        _ => GitMark::Modified,
    }
}

fn section_str(s: ChangeSection) -> &'static str {
    match s {
        ChangeSection::Conflicts => "conflicts",
        ChangeSection::Staged => "staged",
        ChangeSection::Unstaged => "unstaged",
        ChangeSection::Untracked => "untracked",
    }
}

fn section_from(s: &str) -> Result<ChangeSection> {
    Ok(match s {
        "conflicts" => ChangeSection::Conflicts,
        "staged" => ChangeSection::Staged,
        "unstaged" => ChangeSection::Unstaged,
        "untracked" => ChangeSection::Untracked,
        _ => bail!(trf!("unknown section: {s}", "sección desconocida: {s}")),
    })
}

fn has_head(dir: &Path) -> bool {
    git_in(dir, &["rev-parse", "--verify", "-q", "HEAD"]).is_ok()
}

// ── status ───────────────────────────────────────────────────────────────

pub fn status(dir: &Path) -> Result<Value> {
    let s = git::status(dir)?;
    let changes: Vec<Value> = s
        .changes
        .iter()
        .map(|c| {
            json!({
                "section": section_str(c.section),
                "path": c.path,
                "orig": c.orig,
                "mark": mark_str(c.mark),
                "added": c.added,
                "removed": c.removed,
            })
        })
        .collect();
    let head = has_head(dir);
    let last = if head { git_in(dir, &["log", "-1", "--format=%B"]).unwrap_or_default().trim().to_string() } else { String::new() };
    let remotes: Vec<String> = git_in(dir, &["remote"]).unwrap_or_default().lines().map(str::to_string).collect();
    let merging = git_in(dir, &["rev-parse", "-q", "--verify", "MERGE_HEAD"]).is_ok();
    Ok(json!({
        "branch": s.branch,
        "upstream": s.upstream,
        "ahead": s.ahead,
        "behind": s.behind,
        "changes": changes,
        "hasHead": head,
        "lastMessage": last,
        "remotes": remotes,
        "merging": merging,
    }))
}

// ── stage / unstage / discard ────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize)]
pub struct Item {
    pub path: String,
    pub section: String,
    pub mark: String,
}

/// Discard each item (a copy of every changed file goes to `trash`).
/// Goes on after a failure; returns what happened, failures last.
pub fn discard(dir: &Path, trash: &Path, items: &[Item]) -> Result<Vec<String>> {
    let mut done = vec![];
    let mut failed = vec![];
    for it in items {
        let op = scm::GitOp::Discard { path: it.path.clone(), section: section_from(&it.section)?, mark: mark_from(&it.mark) };
        match scm::run(dir, trash, &op) {
            Ok(msg) => done.push(msg),
            Err(e) => failed.push(readable(e)),
        }
    }
    if !failed.is_empty() && done.is_empty() {
        bail!(failed.join("; "));
    }
    done.extend(failed);
    Ok(done)
}

// ── commit ───────────────────────────────────────────────────────────────

/// `mode`: "staged" (only the index), "all" (stage everything first) or
/// "auto" (all when nothing is staged, like VS Code's smart commit).
/// Returns "abc1234 subject".
pub fn commit(dir: &Path, message: &str, mode: &str, amend: bool) -> Result<String> {
    let staged = |d: &Path| git_in(d, &["diff", "--cached", "--quiet"]).is_err() || !has_head(d) && git_in(d, &["ls-files", "--cached"]).is_ok_and(|s| !s.trim().is_empty());
    let all = match mode {
        "all" => true,
        "staged" => false,
        _ => !staged(dir),
    };
    if all {
        git_in(dir, &["add", "-A"])?;
    }
    if message.trim().is_empty() && !amend {
        bail!(tr("Type a message to commit", "Escribe un mensaje para confirmar"));
    }
    if !amend && !staged(dir) {
        bail!(tr("There are no changes to commit", "No hay cambios para confirmar"));
    }
    if amend && !has_head(dir) {
        bail!(tr("There is no commit to amend", "No hay ningún commit que modificar"));
    }
    let mut args = vec!["commit", "-q"];
    if amend {
        args.push("--amend");
    }
    if message.trim().is_empty() {
        args.push("--no-edit");
    } else {
        args.extend(["-m", message]);
    }
    git_in(dir, &args)?;
    Ok(git_in(dir, &["log", "-1", "--format=%h %s"])?.trim().to_string())
}

/// Most time a model gets to write the message.
const GENERATE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// Write a commit message with commit model `run` (a command that reads
/// the prompt on stdin): for the staged changes, or every change when
/// nothing is staged.
pub fn generate(dir: &Path, run: &str) -> Result<String> {
    let staged = git_in(dir, &["diff", "--cached", "--quiet"]).is_err();
    let prompt = git::commit_prompt(dir, !staged)?;
    git::run_generator(dir, run, &prompt, GENERATE_TIMEOUT)
}

// ── remotes ──────────────────────────────────────────────────────────────

/// git for network work: no prompts, and on failure the lines that say
/// why (`error:`, `fatal:`, `! [rejected]`…), not progress.
fn git_net(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .context(tr("couldn't run git", "no pude ejecutar git"))?;
    let err = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        let lines: Vec<&str> = err.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        let why: Vec<&str> = lines
            .iter()
            .copied()
            .filter(|l| l.starts_with("error:") || l.starts_with("fatal:") || l.starts_with("! ") || l.starts_with("CONFLICT"))
            .collect();
        let why = if why.is_empty() { lines.last().copied().unwrap_or(tr("unknown error", "error desconocido")).to_string() } else { why.join(" ") };
        bail!("git {}: {}", args.first().copied().unwrap_or(""), why.trim_start_matches("fatal: ").trim_start_matches("error: "));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn upstream(dir: &Path) -> Option<String> {
    git_in(dir, &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"]).ok().map(|s| s.trim().to_string())
}

fn current_branch(dir: &Path) -> Result<String> {
    let b = git_in(dir, &["symbolic-ref", "--short", "-q", "HEAD"]).map(|s| s.trim().to_string()).unwrap_or_default();
    if b.is_empty() {
        bail!(tr("HEAD is not on any branch", "HEAD no está en ninguna rama"));
    }
    Ok(b)
}

fn default_remote(dir: &Path) -> Result<String> {
    let remotes: Vec<String> = git_in(dir, &["remote"])?.lines().map(str::to_string).collect();
    if remotes.iter().any(|r| r == "origin") {
        return Ok("origin".into());
    }
    remotes.into_iter().next().context(tr("No remotes configured", "No hay remotos configurados"))
}

pub fn pull(dir: &Path) -> Result<String> {
    if upstream(dir).is_none() {
        bail!(trf!("Branch {} has no upstream branch (publish it first)", "La rama {} no tiene rama remota (publícala primero)", current_branch(dir)?));
    }
    git_net(dir, &["pull", "--no-edit"])?;
    Ok(tr("Pulled", "Extraído").into())
}

/// Push; a branch without upstream is published (`push -u`).
pub fn push(dir: &Path) -> Result<String> {
    if upstream(dir).is_some() {
        git_net(dir, &["push"])?;
        return Ok(tr("Pushed", "Enviado").into());
    }
    let branch = current_branch(dir)?;
    let remote = default_remote(dir)?;
    git_net(dir, &["push", "-u", &remote, &branch])?;
    Ok(trf!("Branch {branch} published to {remote}", "Rama {branch} publicada en {remote}"))
}

/// Pull then push, like VS Code's Sync.
pub fn sync(dir: &Path) -> Result<String> {
    if upstream(dir).is_none() {
        return push(dir);
    }
    git_net(dir, &["pull", "--no-edit"])?;
    git_net(dir, &["push"])?;
    Ok(tr("Synced", "Sincronizado").into())
}

pub fn fetch(dir: &Path) -> Result<String> {
    git_net(dir, &["fetch", "--all", "--prune"])?;
    Ok(tr("Fetched", "Recuperado").into())
}

// ── both sides of a file, for the diff editor ────────────────────────────

/// Largest file shown in the diff editor.
const MAX_DIFF_FILE: usize = 4_000_000;

/// `git show <spec>` as bytes (None when it does not exist there).
fn show(dir: &Path, spec: &str) -> Option<Vec<u8>> {
    let out = Command::new("git").arg("-C").arg(dir).args(["show", spec]).stdin(Stdio::null()).output().ok()?;
    out.status.success().then_some(out.stdout)
}

fn disk(dir: &Path, rel: &str) -> Result<Option<Vec<u8>>> {
    let file = deck::trash::inside(dir, Path::new(rel))?;
    Ok(std::fs::read(&file).ok())
}

fn side_json(bytes: Option<Vec<u8>>, title: String) -> Value {
    match bytes {
        None => json!({ "exists": false, "text": "", "binary": false, "big": false, "title": title }),
        Some(b) if b.len() > MAX_DIFF_FILE => json!({ "exists": true, "text": "", "binary": false, "big": true, "title": title }),
        Some(b) if b.iter().take(8000).any(|c| *c == 0) => json!({ "exists": true, "text": "", "binary": true, "big": false, "title": title }),
        Some(b) => json!({ "exists": true, "text": String::from_utf8_lossy(&b), "binary": false, "big": false, "title": title }),
    }
}

/// Left and right of `path` as VS Code shows them: staged = HEAD ↔ index,
/// unstaged = index ↔ working tree, untracked = nothing ↔ working tree,
/// conflicts = HEAD ↔ working tree (with the markers).
pub fn diff_sides(dir: &Path, path: &str, orig: Option<&str>, section: &str) -> Result<Value> {
    let name = path.rsplit('/').next().unwrap_or(path);
    // A file as one commit changed it: its parent ↔ the commit.
    if let Some(hash) = section.strip_prefix("commit:") {
        let hash = commit_id(hash)?;
        let short = &hash[..hash.len().min(7)];
        let old = orig.unwrap_or(path);
        let left = show(dir, &format!("{hash}^:{old}"));
        let right = show(dir, &format!("{hash}:{path}"));
        let lt = format!("{} ({short}^)", old.rsplit('/').next().unwrap_or(old));
        return Ok(json!({ "path": path, "section": section, "left": side_json(left, lt), "right": side_json(right, format!("{name} ({short})")) }));
    }
    let (left, right, lt, rt) = match section_from(section)? {
        ChangeSection::Staged => (
            show(dir, &format!("HEAD:{}", orig.unwrap_or(path))),
            show(dir, &format!(":{path}")),
            format!("{} (HEAD)", orig.map(|o| o.rsplit('/').next().unwrap_or(o)).unwrap_or(name)),
            trf!("{name} (Index)", "{name} (Índice)"),
        ),
        ChangeSection::Unstaged => (show(dir, &format!(":{path}")), disk(dir, path)?, trf!("{name} (Index)", "{name} (Índice)"), trf!("{name} (Working Tree)", "{name} (Árbol de trabajo)")),
        ChangeSection::Untracked => (None, disk(dir, path)?, String::new(), trf!("{name} (Untracked)", "{name} (Sin seguimiento)")),
        ChangeSection::Conflicts => (show(dir, &format!("HEAD:{path}")), disk(dir, path)?, format!("{name} (HEAD)"), trf!("{name} (Working Tree)", "{name} (Árbol de trabajo)")),
    };
    Ok(json!({ "path": path, "section": section, "left": side_json(left, lt), "right": side_json(right, rt) }))
}

// ── history ──────────────────────────────────────────────────────────────

/// A commit id from the page: hex only, so it can't be read as an option.
fn commit_id(s: &str) -> Result<&str> {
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

// ── branches ─────────────────────────────────────────────────────────────

pub fn branches(dir: &Path) -> Result<Value> {
    let out = git_in(
        dir,
        &["for-each-ref", "--sort=-committerdate", "--format=%(HEAD)%00%(refname)%00%(refname:short)%00%(objectname:short)%00%(committerdate:relative)%00%(subject)", "refs/heads", "refs/remotes"],
    )?;
    let list: Vec<Value> = out
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\0').collect();
            if f.len() < 6 || f[1].ends_with("/HEAD") {
                return None;
            }
            Some(json!({
                "current": f[0] == "*",
                "remote": f[1].starts_with("refs/remotes/"),
                "name": f[2],
                "hash": f[3],
                "date": f[4],
                "subject": f[5],
            }))
        })
        .collect();
    Ok(json!(list))
}

/// Switch to `name` (a local branch, or a remote one: then a local branch
/// that tracks it), or with `create` make a new branch from HEAD.
pub fn checkout(dir: &Path, name: &str, create: bool) -> Result<String> {
    if create {
        git::check_branch_name(dir, name)?;
        git_in(dir, &["switch", "-c", name])?;
        return Ok(trf!("Branch {name} created", "Rama {name} creada"));
    }
    if git::branch_exists(dir, name) {
        git_in(dir, &["switch", name])?;
        return Ok(trf!("On branch {name}", "En la rama {name}"));
    }
    let remote = git_in(dir, &["show-ref", "--verify", "-q", &format!("refs/remotes/{name}")]).is_ok();
    if !remote {
        bail!(trf!("Branch {name} doesn't exist", "No existe la rama {name}"));
    }
    let local = name.split_once('/').map(|(_, b)| b).unwrap_or(name);
    if git::branch_exists(dir, local) {
        git_in(dir, &["switch", local])?;
    } else {
        git_in(dir, &["switch", "-c", local, "--track", name])?;
    }
    Ok(trf!("On branch {local}", "En la rama {local}"))
}

// ── tauri commands ───────────────────────────────────────────────────────

fn trash() -> Result<PathBuf> {
    deck::trash::trash_dir()
}

#[tauri::command]
pub async fn scm_status(path: PathBuf) -> Res<Value> {
    blocking(move || status(&path)).await
}

#[tauri::command]
pub async fn scm_stage(path: PathBuf, files: Vec<String>) -> Res<()> {
    blocking(move || scm::run(&path, &trash()?, &scm::GitOp::Stage(files)).map(|_| ())).await
}

#[tauri::command]
pub async fn scm_unstage(path: PathBuf, files: Vec<String>) -> Res<()> {
    blocking(move || scm::run(&path, &trash()?, &scm::GitOp::Unstage(files)).map(|_| ())).await
}

#[tauri::command]
pub async fn scm_stage_all(path: PathBuf) -> Res<()> {
    blocking(move || scm::run(&path, &trash()?, &scm::GitOp::StageAll).map(|_| ())).await
}

#[tauri::command]
pub async fn scm_unstage_all(path: PathBuf) -> Res<()> {
    blocking(move || scm::run(&path, &trash()?, &scm::GitOp::UnstageAll).map(|_| ())).await
}

#[tauri::command]
pub async fn scm_discard(path: PathBuf, items: Vec<Item>) -> Res<Vec<String>> {
    blocking(move || discard(&path, &trash()?, &items)).await
}

#[tauri::command]
pub async fn scm_commit(path: PathBuf, message: String, mode: String, amend: bool) -> Res<String> {
    blocking(move || commit(&path, &message, &mode, amend)).await
}

/// Names of the commit models (configured, or detected).
#[tauri::command]
pub fn scm_models(b: State<'_, Backend>) -> Vec<String> {
    let (cfg, _) = config::load(&b.config_dir);
    config::commit_models(&cfg, deck::agents::installed).into_iter().map(|m| m.name).collect()
}

/// Generate a commit message with model `model` (its name; the first one
/// when empty).
#[tauri::command]
pub async fn scm_generate(b: State<'_, Backend>, path: PathBuf, model: String) -> Res<String> {
    let (cfg, _) = config::load(&b.config_dir);
    let models = config::commit_models(&cfg, deck::agents::installed);
    let m = models
        .iter()
        .find(|m| m.name == model)
        .or(models.first())
        .ok_or(tr("No models to generate the message (set commit_models or install claude/codex)", "No hay modelos para generar el mensaje (configura commit_models o instala claude/codex)"))?
        .clone();
    blocking(move || generate(&path, &m.run)).await
}

#[tauri::command]
pub async fn scm_pull(path: PathBuf) -> Res<String> {
    blocking(move || pull(&path)).await
}

#[tauri::command]
pub async fn scm_push(path: PathBuf) -> Res<String> {
    blocking(move || push(&path)).await
}

#[tauri::command]
pub async fn scm_sync(path: PathBuf) -> Res<String> {
    blocking(move || sync(&path)).await
}

#[tauri::command]
pub async fn scm_fetch(path: PathBuf) -> Res<String> {
    blocking(move || fetch(&path)).await
}

#[tauri::command]
pub async fn scm_diff(path: PathBuf, file: String, orig: Option<String>, section: String) -> Res<Value> {
    blocking(move || diff_sides(&path, &file, orig.as_deref(), &section)).await
}

#[tauri::command]
pub async fn scm_branches(path: PathBuf) -> Res<Value> {
    blocking(move || branches(&path)).await
}

#[tauri::command]
pub async fn scm_checkout(path: PathBuf, name: String, create: bool) -> Res<String> {
    blocking(move || checkout(&path, &name, create)).await
}

#[tauri::command]
pub async fn scm_log(path: PathBuf, skip: usize, limit: usize) -> Res<Value> {
    blocking(move || log(&path, skip, limit)).await
}

#[tauri::command]
pub async fn scm_commit_files(path: PathBuf, hash: String) -> Res<Value> {
    blocking(move || commit_files(&path, &hash)).await
}

// ── tests ────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Tmp {
            let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
            let p = std::env::temp_dir().join(format!("deck-scm-{tag}-{}-{stamp}", std::process::id()));
            std::fs::create_dir_all(&p).unwrap();
            Tmp(p.canonicalize().unwrap())
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn g(dir: &Path, args: &[&str]) -> String {
        git_in(dir, args).unwrap()
    }

    fn repo(at: &Path) -> PathBuf {
        std::fs::create_dir_all(at).unwrap();
        g(at, &["init", "-q", "-b", "main"]);
        g(at, &["config", "user.name", "t"]);
        g(at, &["config", "user.email", "t@t"]);
        g(at, &["config", "commit.gpgsign", "false"]);
        g(at, &["config", "pull.rebase", "false"]);
        at.to_path_buf()
    }

    fn write(dir: &Path, f: &str, s: &str) {
        std::fs::write(dir.join(f), s).unwrap();
    }

    fn porcelain(r: &Path) -> String {
        g(r, &["status", "--porcelain"])
    }

    #[test]
    fn status_commit_amend() {
        let t = Tmp::new("commit");
        let r = repo(&t.0.join("r"));
        let s = status(&r).unwrap();
        assert_eq!(s["hasHead"], false);
        assert!(commit(&r, "x", "auto", false).is_err(), "nothing to commit");
        write(&r, "a.txt", "uno\n");
        // auto with nothing staged commits everything.
        let line = commit(&r, "primero", "auto", false).unwrap();
        assert!(line.ends_with("primero"), "{line}");
        assert_eq!(porcelain(&r), "");

        write(&r, "a.txt", "dos\n");
        write(&r, "b.txt", "b\n");
        g(&r, &["add", "b.txt"]);
        // staged only: a.txt stays changed.
        commit(&r, "segundo", "staged", false).unwrap();
        assert_eq!(porcelain(&r), " M a.txt\n");
        assert!(commit(&r, "", "staged", false).is_err(), "empty message");
        assert!(commit(&r, "x", "staged", false).is_err(), "nothing staged");

        // amend with all: a.txt joins the last commit, message kept.
        commit(&r, "", "all", true).unwrap();
        assert_eq!(porcelain(&r), "");
        assert_eq!(g(&r, &["log", "--format=%s"]), "segundo\nprimero\n");
        commit(&r, "segundo bis", "staged", true).unwrap();
        assert_eq!(g(&r, &["log", "-1", "--format=%s"]), "segundo bis\n");

        let s = status(&r).unwrap();
        assert_eq!(s["hasHead"], true);
        assert_eq!(s["lastMessage"], "segundo bis");
        assert_eq!(s["branch"], "main");
    }

    #[test]
    fn diff_sides_and_discard() {
        let t = Tmp::new("diff");
        let r = repo(&t.0.join("r"));
        let trash = t.0.join("Trash");
        write(&r, "a.txt", "uno\n");
        write(&r, "old.txt", "viejo\n");
        commit(&r, "init", "all", false).unwrap();
        write(&r, "a.txt", "dos\n");
        g(&r, &["add", "a.txt"]);
        write(&r, "a.txt", "tres\n");
        write(&r, "n.txt", "nuevo\n");
        g(&r, &["mv", "old.txt", "new.txt"]);

        let d = diff_sides(&r, "a.txt", None, "staged").unwrap();
        assert_eq!((d["left"]["text"].as_str(), d["right"]["text"].as_str()), (Some("uno\n"), Some("dos\n")));
        let d = diff_sides(&r, "a.txt", None, "unstaged").unwrap();
        assert_eq!((d["left"]["text"].as_str(), d["right"]["text"].as_str()), (Some("dos\n"), Some("tres\n")));
        let d = diff_sides(&r, "n.txt", None, "untracked").unwrap();
        assert_eq!((d["left"]["exists"].as_bool(), d["right"]["text"].as_str()), (Some(false), Some("nuevo\n")));
        let d = diff_sides(&r, "new.txt", Some("old.txt"), "staged").unwrap();
        assert_eq!(d["left"]["text"], "viejo\n");
        assert!(diff_sides(&r, "../x", None, "unstaged").is_err(), "outside the repo");
        std::fs::write(r.join("bin"), [0u8, 1, 2]).unwrap();
        assert_eq!(diff_sides(&r, "bin", None, "untracked").unwrap()["right"]["binary"], true);
        std::fs::remove_file(r.join("bin")).unwrap();

        let st = status(&r).unwrap();
        let ch = st["changes"].as_array().unwrap();
        assert!(ch.iter().any(|c| c["mark"] == "R" && c["orig"] == "old.txt"));

        let item = |p: &str, s: &str, m: &str| Item { path: p.into(), section: s.into(), mark: m.into() };
        // A rename can't be discarded; the rest still is.
        let msgs = discard(&r, &trash, &[item("new.txt", "staged", "R"), item("a.txt", "unstaged", "M"), item("n.txt", "untracked", "U")]).unwrap();
        assert_eq!(msgs.len(), 3);
        assert_eq!(std::fs::read_to_string(r.join("a.txt")).unwrap(), "dos\n");
        assert_eq!(std::fs::read_to_string(trash.join("a.txt")).unwrap(), "tres\n", "copy kept");
        assert!(!r.join("n.txt").exists() && trash.join("n.txt").exists());
        assert!(discard(&r, &trash, &[item("new.txt", "staged", "R")]).is_err());
    }

    #[test]
    fn push_pull_sync_with_a_bare_remote() {
        let t = Tmp::new("sync");
        let bare = t.0.join("remote.git");
        std::fs::create_dir_all(&bare).unwrap();
        g(&bare, &["init", "-q", "--bare", "-b", "main"]);
        let a = repo(&t.0.join("a"));
        assert!(push(&a).is_err(), "no remote");
        g(&a, &["remote", "add", "origin", bare.to_str().unwrap()]);
        write(&a, "f.txt", "1\n");
        commit(&a, "uno", "all", false).unwrap();
        assert!(pull(&a).is_err(), "no upstream yet");
        let msg = push(&a).unwrap();
        assert!(msg.contains("published"), "{msg}");
        assert_eq!(status(&a).unwrap()["upstream"], "origin/main");

        let b = t.0.join("b");
        g(&t.0, &["clone", "-q", bare.to_str().unwrap(), b.to_str().unwrap()]);
        g(&b, &["config", "user.name", "t"]);
        g(&b, &["config", "user.email", "t@t"]);
        g(&b, &["config", "pull.rebase", "false"]);
        write(&b, "g.txt", "g\n");
        commit(&b, "desde b", "all", false).unwrap();
        assert_eq!(status(&b).unwrap()["ahead"], 1);
        sync(&b).unwrap();
        assert_eq!(status(&b).unwrap()["ahead"], 0);

        // a is behind; a local commit too: sync merges and pushes.
        write(&a, "h.txt", "h\n");
        commit(&a, "desde a", "all", false).unwrap();
        fetch(&a).unwrap();
        let s = status(&a).unwrap();
        assert_eq!((s["ahead"].as_u64(), s["behind"].as_u64()), (Some(1), Some(1)));
        sync(&a).unwrap();
        let s = status(&a).unwrap();
        assert_eq!((s["ahead"].as_u64(), s["behind"].as_u64()), (Some(0), Some(0)));
        pull(&b).unwrap();
        assert!(b.join("h.txt").exists());

        // Rejected push: readable reason.
        write(&b, "x.txt", "x\n");
        commit(&b, "x", "all", false).unwrap();
        push(&b).unwrap();
        write(&a, "y.txt", "y\n");
        commit(&a, "y", "all", false).unwrap();
        let e = push(&a).unwrap_err().to_string();
        assert!(e.contains("rejected") || e.contains("failed to push"), "{e}");
    }

    #[test]
    fn branches_and_checkout() {
        let t = Tmp::new("br");
        let bare = t.0.join("remote.git");
        std::fs::create_dir_all(&bare).unwrap();
        g(&bare, &["init", "-q", "--bare", "-b", "main"]);
        let r = repo(&t.0.join("r"));
        g(&r, &["remote", "add", "origin", bare.to_str().unwrap()]);
        write(&r, "a", "a\n");
        commit(&r, "init", "all", false).unwrap();
        push(&r).unwrap();
        g(&r, &["push", "-q", "origin", "main:feat/remota"]);
        fetch(&r).unwrap();

        assert!(checkout(&r, "-mal", true).is_err());
        checkout(&r, "nueva", true).unwrap();
        assert_eq!(current_branch(&r).unwrap(), "nueva");
        checkout(&r, "main", false).unwrap();
        assert_eq!(current_branch(&r).unwrap(), "main");
        checkout(&r, "origin/feat/remota", false).unwrap();
        assert_eq!(current_branch(&r).unwrap(), "feat/remota");
        assert_eq!(upstream(&r).as_deref(), Some("origin/feat/remota"));
        assert!(checkout(&r, "no-existe", false).is_err());

        let list = branches(&r).unwrap();
        let names: Vec<&str> = list.as_array().unwrap().iter().map(|b| b["name"].as_str().unwrap()).collect();
        for n in ["main", "nueva", "feat/remota", "origin/main", "origin/feat/remota"] {
            assert!(names.contains(&n), "{n} in {names:?}");
        }
        assert!(!names.contains(&"origin/HEAD") && !names.contains(&"origin"));
        let cur: Vec<&Value> = list.as_array().unwrap().iter().filter(|b| b["current"] == true).collect();
        assert_eq!(cur.len(), 1);
        assert_eq!(cur[0]["name"], "feat/remota");
    }

    #[test]
    fn unstage_a_rename_with_its_old_name() {
        let t = Tmp::new("mv");
        let r = repo(&t.0.join("r"));
        write(&r, "old.txt", "x\n");
        commit(&r, "init", "all", false).unwrap();
        g(&r, &["mv", "old.txt", "new.txt"]);
        scm::run(&r, &t.0.join("Trash"), &scm::GitOp::Unstage(vec!["new.txt".into(), "old.txt".into()])).unwrap();
        assert_eq!(porcelain(&r), " D old.txt\n?? new.txt\n");
    }

    #[test]
    fn generate_with_a_fake_model() {
        let t = Tmp::new("gen");
        let r = repo(&t.0.join("r"));
        write(&r, "a.txt", "uno\n");
        assert!(generate(&r, "cat >/dev/null; echo '```'; echo 'feat: añade a'; echo '```'").unwrap() == "feat: añade a");
        assert!(generate(&r, "exit 3").is_err());
    }

    #[test]
    fn history_and_commit_files() {
        let t = Tmp::new("log");
        let r = repo(&t.0.join("r"));
        write(&r, "a.txt", "uno\n");
        write(&r, "b.txt", "b\n");
        commit(&r, "primero", "all", false).unwrap();
        write(&r, "a.txt", "uno\ndos\n");
        std::fs::rename(r.join("b.txt"), r.join("c.txt")).unwrap();
        commit(&r, "segundo\n\ncuerpo", "all", false).unwrap();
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
        let d = diff_sides(&r, "a.txt", None, &format!("commit:{h}")).unwrap();
        assert_eq!((d["left"]["text"].as_str(), d["right"]["text"].as_str()), (Some("uno\n"), Some("uno\ndos\n")));
        assert!(commit_files(&r, "--output=x").is_err());
    }

}
