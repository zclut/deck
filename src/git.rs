//! Git worktrees through the `git` command. Every function runs `git -C`
//! on a path and returns git's own message on failure.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use crate::i18n::tr;
use crate::side::{self, ChangeEntry, ChangeSection, GitStatus};

/// `git -C dir args…` for other modules.
pub fn git_in(dir: &Path, args: &[&str]) -> Result<String> {
    git(dir, args)
}

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .env("GIT_TERMINAL_PROMPT", "0")
        // Looking never writes the index: it would get in the way of an
        // agent's git, and be one more change to look at.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .context(tr("could not run git (is it installed?)", "no pude ejecutar git (¿está instalado?)"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let msg = err.lines().find(|l| !l.trim().is_empty()).unwrap_or(tr("unknown error", "error desconocido"));
        bail!("git {}: {}", args.first().copied().unwrap_or(""), msg.trim_start_matches("fatal: "));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeInfo {
    pub path: PathBuf,
    /// None when detached.
    pub branch: Option<String>,
    pub head: String,
    /// The first entry: the repo's main checkout.
    pub main: bool,
    pub prunable: bool,
}

/// Parse `git worktree list --porcelain`.
pub fn parse_worktrees(text: &str) -> Vec<WorktreeInfo> {
    let mut out = Vec::new();
    for block in text.split("\n\n").filter(|b| !b.trim().is_empty()) {
        let mut wt = WorktreeInfo { path: PathBuf::new(), branch: None, head: String::new(), main: out.is_empty(), prunable: false };
        let mut bare = false;
        for line in block.lines() {
            let (key, value) = line.split_once(' ').unwrap_or((line, ""));
            match key {
                "worktree" => wt.path = PathBuf::from(value),
                "HEAD" => wt.head = value.chars().take(7).collect(),
                "branch" => wt.branch = Some(value.trim_start_matches("refs/heads/").to_string()),
                "bare" => bare = true,
                "prunable" => wt.prunable = true,
                _ => {}
            }
        }
        if !bare && !wt.path.as_os_str().is_empty() {
            out.push(wt);
        }
    }
    out
}

pub fn worktrees(repo: &Path) -> Result<Vec<WorktreeInfo>> {
    Ok(parse_worktrees(&git(repo, &["worktree", "list", "--porcelain"])?))
}

/// A local or remote branch, as `git for-each-ref` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch {
    /// Short name: `main`, `origin/main`.
    pub name: String,
    pub remote: bool,
    /// Checked out in `dir`.
    pub current: bool,
    /// Last commit, relative (`2 days ago`).
    pub date: String,
    pub subject: String,
}

const BRANCH_FORMAT: &str =
    "--format=%(HEAD)%00%(refname)%00%(refname:short)%00%(committerdate:relative)%00%(subject)";

/// Local and remote branches of the repo at `dir`, most recent commit first.
pub fn branches(dir: &Path) -> Result<Vec<Branch>> {
    let out = git(dir, &["for-each-ref", "--sort=-committerdate", BRANCH_FORMAT, "refs/heads", "refs/remotes"])?;
    Ok(parse_branches(&out))
}

/// Lines of `for-each-ref` with `BRANCH_FORMAT` (`origin/HEAD` left out).
pub fn parse_branches(text: &str) -> Vec<Branch> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\0').collect();
            if f.len() < 5 || f[1].ends_with("/HEAD") {
                return None;
            }
            Some(Branch {
                current: f[0] == "*",
                remote: f[1].starts_with("refs/remotes/"),
                name: f[2].to_string(),
                date: f[3].to_string(),
                subject: f[4].to_string(),
            })
        })
        .collect()
}

pub fn branch_exists(repo: &Path, branch: &str) -> bool {
    git(repo, &["show-ref", "--verify", "--quiet", &format!("refs/heads/{branch}")]).is_ok()
}

/// Is `name` a valid new branch name?
pub fn check_branch_name(repo: &Path, name: &str) -> Result<()> {
    if name.starts_with('-') {
        bail!(trf!("invalid branch name: {name}", "nombre de rama inválido: {name}"));
    }
    git(repo, &["check-ref-format", "--branch", name]).map(|_| ()).map_err(|_| anyhow::anyhow!(trf!("invalid branch name: {name}", "nombre de rama inválido: {name}")))
}

/// `feat/shopping-cart` → `feat-shopping-cart`.
pub fn slug(branch: &str) -> String {
    branch.chars().map(|c| if c == '/' || c.is_whitespace() { '-' } else { c }).collect()
}

/// `<repo>/../<repo>-wt/<slug>`.
pub fn worktree_path(repo: &Path, branch: &str) -> PathBuf {
    let name = repo.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "repo".into());
    repo.parent().unwrap_or(repo).join(format!("{name}-wt")).join(slug(branch))
}

/// Create a worktree for `branch` at its default path. An existing branch is
/// checked out; a new one starts at `base`. Returns the worktree path.
pub fn add_worktree(repo: &Path, branch: &str, base: &str) -> Result<PathBuf> {
    let path = worktree_path(repo, branch);
    if path.exists() {
        bail!(trf!("{} already exists", "{} ya existe", path.display()));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| trf!("create {}", "crear {}", parent.display()))?;
    }
    let p = path.to_string_lossy().into_owned();
    if branch_exists(repo, branch) {
        git(repo, &["worktree", "add", &p, branch])?;
    } else {
        check_branch_name(repo, branch)?;
        if base.starts_with('-') {
            bail!(trf!("invalid base: {base}", "base inválida: {base}"));
        }
        // `origin/x` as x follows it; any other new branch follows none, or
        // git would tie it to the remote one it starts from.
        let same = base.split_once('/').is_some_and(|(_, b)| b == branch) && !branch_exists(repo, base);
        git(repo, &["worktree", "add", if same { "--track" } else { "--no-track" }, "-b", branch, &p, base])?;
    }
    Ok(path.canonicalize().unwrap_or(path))
}

/// Uncommitted changes (staged, unstaged and untracked), as porcelain lines.
pub fn changes(dir: &Path) -> Result<Vec<String>> {
    Ok(git(dir, &["status", "--porcelain", "--untracked-files=normal"])?
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect())
}

/// Remove a worktree. Refuses if it has uncommitted changes: deck never
/// deletes work. git itself refuses too (no `--force`).
pub fn remove_worktree(repo: &Path, path: &Path) -> Result<()> {
    if path.exists() {
        let c = changes(path)?;
        if !c.is_empty() {
            bail!(trf!("it has {} uncommitted change(s); not deleting it", "tiene {} cambio(s) sin commit; no lo borro", c.len()));
        }
        git(repo, &["worktree", "remove", &path.to_string_lossy()])?;
    } else {
        git(repo, &["worktree", "prune"])?;
    }
    Ok(())
}

/// Delete a branch only if it is merged (`git branch -d`).
pub fn delete_branch(repo: &Path, branch: &str) -> Result<()> {
    git(repo, &["branch", "-d", "--", branch]).map(|_| ())
}

/// Status of the checkout at `dir`: changes with line counts, branch,
/// ahead/behind and ignored paths.
pub fn status(dir: &Path) -> Result<GitStatus> {
    let mut s = brief_status(dir)?;
    let ignored = git(dir, &["ls-files", "-z", "--others", "--ignored", "--exclude-standard", "--directory"]).unwrap_or_default();
    s.ignored = ignored.split('\0').filter(|p| !p.is_empty()).map(str::to_string).collect();
    Ok(s)
}

/// `status` without the ignored paths. Lines are only counted where there
/// is something to count.
pub fn brief_status(dir: &Path) -> Result<GitStatus> {
    let mut s = side::parse_status(&git(dir, &["status", "--porcelain=v1", "-z", "--branch", "--untracked-files=all"])?);
    for (section, args) in [(ChangeSection::Unstaged, &["diff", "--numstat", "-z"][..]), (ChangeSection::Staged, &["diff", "--cached", "--numstat", "-z"])] {
        if s.changes.iter().any(|c| c.section == section) {
            side::apply_numstat(&mut s, section, &side::parse_numstat(&git(dir, args).unwrap_or_default()));
        }
    }
    for c in s.changes.iter_mut().filter(|c| c.section == ChangeSection::Untracked) {
        c.added = count_lines(&dir.join(&c.path));
        c.removed = c.added.map(|_| 0);
    }
    Ok(s)
}

/// Lines of a new text file (None for big or binary files).
fn count_lines(path: &Path) -> Option<u32> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 2_000_000 {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if bytes.contains(&0) {
        return None;
    }
    let n = bytes.iter().filter(|b| **b == b'\n').count();
    let last = usize::from(!bytes.is_empty() && !bytes.ends_with(b"\n"));
    u32::try_from(n + last).ok()
}

// ── commit ───────────────────────────────────────────────────────────────

/// Most diff text sent to the model.
const MAX_DIFF: usize = 60_000;

fn has_head(dir: &Path) -> bool {
    git(dir, &["rev-parse", "--verify", "-q", "HEAD"]).is_ok()
}

/// What will be committed, as text for a model: the staged diff, or with
/// `all` every change including new files.
pub fn commit_diff(dir: &Path, all: bool) -> Result<String> {
    let mut out = String::new();
    if !all {
        out += &git(dir, &["diff", "--cached", "--stat"])?;
        out += "\n";
        out += &git(dir, &["diff", "--cached"])?;
    } else {
        if has_head(dir) {
            out += &git(dir, &["diff", "HEAD", "--stat"])?;
            out += "\n";
            out += &git(dir, &["diff", "HEAD"])?;
        } else {
            out += &git(dir, &["diff", "--cached"])?;
            out += &git(dir, &["diff"])?;
        }
        let new = git(dir, &["ls-files", "-z", "--others", "--exclude-standard"])?;
        for f in new.split('\0').filter(|f| !f.is_empty()).take(30) {
            out += &trf!("\nNew file: {f}\n", "\nArchivo nuevo: {f}\n");
            if let Ok(text) = std::fs::read_to_string(dir.join(f))
                && text.len() < 50_000
            {
                for l in text.lines().take(150) {
                    out += "+";
                    out += l;
                    out += "\n";
                }
            }
        }
    }
    if out.len() > MAX_DIFF {
        let mut cut = MAX_DIFF;
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
        out += tr("\n[… diff truncated]\n", "\n[… diff recortado]\n");
    }
    Ok(out)
}

/// Instructions plus recent subjects plus the diff: the model's stdin.
pub fn commit_prompt(dir: &Path, all: bool) -> Result<String> {
    let diff = commit_diff(dir, all)?;
    if diff.trim().is_empty() {
        bail!(tr("nothing to commit", "no hay cambios que commitear"));
    }
    let recent = if has_head(dir) { git(dir, &["log", "-8", "--format=%s"]).unwrap_or_default() } else { String::new() };
    let recent = if recent.trim().is_empty() { tr("(none)\n", "(ninguno)\n").to_string() } else { recent };
    Ok(trf!(
        "Write the git commit message for these changes.\n\
         - First line 72 characters at most, in the imperative mood.\n\
         - Only if it adds something, a blank line and a short body.\n\
         - Follow the language and style of the recent commits; if there are none, write in English.\n\
         - Reply with the message only: no quotes, no code blocks, no explanations.\n\n\
         Recent commits:\n{recent}\n\
         Changes:\n{diff}",
        "Escribe el mensaje de commit de git para estos cambios.\n\
         - Primera línea de 72 caracteres como mucho, en imperativo.\n\
         - Solo si aporta, una línea en blanco y un cuerpo breve.\n\
         - Usa el idioma y el estilo de los commits recientes; si no hay, escribe en español.\n\
         - Responde solo con el mensaje: sin comillas, sin bloques de código, sin explicaciones.\n\n\
         Commits recientes:\n{recent}\n\
         Cambios:\n{diff}"
    ))
}

/// The model's answer without code fences, quotes or blank edges.
pub fn clean_message(out: &str) -> String {
    let lines: Vec<&str> = out.trim().lines().filter(|l| !l.trim_start().starts_with("```")).collect();
    let text = lines.join("\n");
    let text = text.trim();
    let text = text.strip_prefix('"').and_then(|t| t.strip_suffix('"')).unwrap_or(text);
    text.trim().to_string()
}

/// Run a generator (`sh -c run` in `dir`) with `input` on stdin; its
/// stdout, cleaned, is the message.
pub fn run_generator(dir: &Path, run: &str, input: &str, timeout: std::time::Duration) -> Result<String> {
    use std::io::{Read, Write};
    use std::os::unix::process::CommandExt;
    let mut child = Command::new("sh")
        .arg("-c")
        .arg(run)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Own process group: keys typed in deck never reach it.
        .process_group(0)
        .spawn()
        .with_context(|| trf!("could not run {run}", "no pude ejecutar {run}"))?;
    let mut stdin = child.stdin.take().context(tr("no stdin", "sin stdin"))?;
    let input = input.to_string();
    std::thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let mut so = child.stdout.take().context(tr("no stdout", "sin stdout"))?;
    let mut se = child.stderr.take().context(tr("no stderr", "sin stderr"))?;
    let out = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = so.read_to_string(&mut s);
        s
    });
    let err = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = se.read_to_string(&mut s);
        s
    });
    let start = std::time::Instant::now();
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if start.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            bail!(trf!("{run}: no answer in {} s", "{run}: sin respuesta en {} s", timeout.as_secs()));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    let (out, err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    if !status.success() {
        let why = err.lines().chain(out.lines()).find(|l| !l.trim().is_empty()).unwrap_or(tr("failed", "falló"));
        bail!("{run}: {}", why.trim());
    }
    let msg = clean_message(&out);
    if msg.is_empty() {
        bail!(trf!("{run} returned nothing", "{run} no devolvió nada"));
    }
    Ok(msg)
}

/// Commit (staging everything first with `all`); returns "abc1234 subject".
pub fn commit(dir: &Path, message: &str, all: bool) -> Result<String> {
    if all {
        git(dir, &["add", "-A"])?;
    }
    git(dir, &["commit", "-q", "-m", message])?;
    Ok(git(dir, &["log", "-1", "--format=%h %s"])?.trim().to_string())
}

/// What a file tree shows of a repository.
pub struct Listing {
    /// Tracked and new files, plus the ignored ones outside ignored folders.
    pub files: Vec<String>,
    /// What git ignores (folders end in '/').
    pub ignored: Vec<String>,
    /// Repositories inside this one, not entered.
    pub closed: Vec<String>,
}

/// `list_files` and `left_out` together, asking git each thing once. None
/// outside a repository.
pub fn listing(dir: &Path) -> Option<Listing> {
    let ask = |args: &[&str]| git(dir, args);
    let (all, ignored, gone) = std::thread::scope(|s| {
        let ignored = s.spawn(|| ask(&["ls-files", "-z", "--others", "--ignored", "--exclude-standard", "--directory"]));
        let gone = s.spawn(|| ask(&["ls-files", "-z", "--deleted"]));
        let all = ask(&["ls-files", "-z", "--cached", "--others", "--exclude-standard"]);
        (all, ignored.join().unwrap().unwrap_or_default(), gone.join().unwrap().unwrap_or_default())
    });
    let all = all.ok()?;
    let split = |s: &'_ str| s.split('\0').filter(|p| !p.is_empty()).map(str::to_string).collect::<Vec<_>>();
    let ignored: Vec<String> = split(&ignored).into_iter().filter(|p| !p.ends_with(".DS_Store")).collect();
    let mut seen: std::collections::HashSet<&str> = gone.split('\0').collect();
    let files = all.split('\0').chain(ignored.iter().map(String::as_str)).filter(|p| !p.is_empty() && !p.ends_with('/') && seen.insert(p)).take(MAX_FILES).map(str::to_string).collect();
    let closed = all.split('\0').filter_map(|p| p.strip_suffix('/')).map(str::to_string).collect();
    Some(Listing { files, ignored, closed })
}

/// Most files listed for the palette.
const MAX_FILES: usize = 20_000;

/// Files of a workspace for the palette, relative to `dir`: git's view
/// (tracked and new, not ignored), else a walk that skips hidden folders
/// and the usual build output.
pub fn list_files(dir: &Path) -> Vec<PathBuf> {
    if let Ok(out) = git(dir, &["ls-files", "-z", "--cached", "--others", "--exclude-standard"]) {
        // Ignored files too (.env and the like), but not ignored folders:
        // `--directory` folds node_modules/, target/… into one entry ending
        // in '/', which is left out.
        let ignored = git(dir, &["ls-files", "-z", "--others", "--ignored", "--exclude-standard", "--directory"])
            .unwrap_or_default();
        // Deleted ones are still in the index until that is staged.
        let gone = git(dir, &["ls-files", "-z", "--deleted"]).unwrap_or_default();
        let mut seen: std::collections::HashSet<&str> = gone.split('\0').collect();
        return out
            .split('\0')
            .chain(ignored.split('\0').filter(|p| !p.ends_with('/') && !p.ends_with(".DS_Store")))
            .filter(|p| !p.is_empty() && seen.insert(*p))
            .take(MAX_FILES)
            .map(PathBuf::from)
            .collect();
    }
    let mut out = Vec::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let Ok(read) = std::fs::read_dir(dir.join(&rel)) else { continue };
        let mut entries: Vec<_> = read.filter_map(Result::ok).collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().into_owned();
            let path = rel.join(&name);
            match e.file_type() {
                Ok(t) if t.is_dir() => {
                    if !name.starts_with('.') && !matches!(name.as_str(), "node_modules" | "target" | "dist" | "build") {
                        stack.push(path);
                    }
                }
                Ok(_) => out.push(path),
                Err(_) => {}
            }
            if out.len() >= MAX_FILES {
                return out;
            }
        }
    }
    out.sort();
    out
}

/// What `list_files` leaves out of a workspace, for a file tree: the entries
/// git ignores (folders end in '/') and the other folders it doesn't enter
/// (repositories inside this one; without git, hidden and build folders).
pub fn left_out(dir: &Path) -> (Vec<String>, Vec<String>) {
    let split = |out: String| out.split('\0').filter(|p| !p.is_empty() && !p.ends_with(".DS_Store")).map(String::from).collect::<Vec<_>>();
    if let Ok(ignored) = git(dir, &["ls-files", "-z", "--others", "--ignored", "--exclude-standard", "--directory"]) {
        let inner = git(dir, &["ls-files", "-z", "--others", "--exclude-standard"]).unwrap_or_default();
        let inner = split(inner).into_iter().filter_map(|p| p.strip_suffix('/').map(String::from)).collect();
        return (split(ignored), inner);
    }
    let mut closed = Vec::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let Ok(read) = std::fs::read_dir(dir.join(&rel)) else { continue };
        for e in read.filter_map(Result::ok).filter(|e| e.file_type().is_ok_and(|t| t.is_dir())) {
            let name = e.file_name().to_string_lossy().into_owned();
            let path = rel.join(&name);
            if name == ".git" {
                continue;
            } else if name.starts_with('.') || matches!(name.as_str(), "node_modules" | "target" | "dist" | "build") {
                closed.push(path.to_string_lossy().into_owned());
            } else {
                stack.push(path);
            }
        }
        if closed.len() + stack.len() >= MAX_FILES {
            break;
        }
    }
    closed.sort();
    (vec![], closed)
}

/// `'it''s'` style quoting for `sh`.
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Shell line that pages the diff of one change.
pub fn diff_command(c: &ChangeEntry) -> String {
    let p = shell_quote(&c.path);
    let pager = "${DECK_PAGER:-less -R}";
    match c.section {
        ChangeSection::Staged => format!("git diff --cached --color=always -M -- {p} | {pager}"),
        ChangeSection::Untracked => format!("git diff --no-index --color=always -- /dev/null {p} | {pager}"),
        ChangeSection::Unstaged | ChangeSection::Conflicts => format!("git diff --color=always -- {p} | {pager}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;
    use std::time::Duration;

    fn run(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(ok.status.success(), "{args:?}: {}", String::from_utf8_lossy(&ok.stderr));
    }

    /// `<tmp>/tienda` with one commit on `dev`.
    fn repo(d: &TempDir) -> PathBuf {
        let r = d.0.join("tienda");
        std::fs::create_dir_all(&r).unwrap();
        run(&r, &["init", "-q", "-b", "dev"]);
        std::fs::write(r.join("a.txt"), "a").unwrap();
        run(&r, &["add", "."]);
        run(&r, &["commit", "-q", "-m", "init"]);
        r.canonicalize().unwrap()
    }

    #[test]
    fn parses_porcelain() {
        let text = "worktree /r\nHEAD 0123456789abcdef\nbranch refs/heads/dev\n\nworktree /r-wt/x\nHEAD fedcba9876543210\ndetached\nprunable gitdir file points to non-existent location\n\nworktree /bare\nbare\n";
        let w = parse_worktrees(text);
        assert_eq!(w.len(), 2);
        assert_eq!(w[0], WorktreeInfo { path: "/r".into(), branch: Some("dev".into()), head: "0123456".into(), main: true, prunable: false });
        assert_eq!((w[1].branch.clone(), w[1].main, w[1].prunable), (None, false, true));
    }

    #[test]
    fn lists_local_and_remote_branches() {
        let d = TempDir::new();
        let r = repo(&d);
        run(&r, &["branch", "feat/x"]);
        run(&r, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        run(&r, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"]);
        let list = branches(&r).unwrap();
        let mut names: Vec<&str> = list.iter().map(|b| b.name.as_str()).collect();
        names.sort();
        assert_eq!(names, ["dev", "feat/x", "origin/main"], "no origin/HEAD");
        let dev = list.iter().find(|b| b.name == "dev").unwrap();
        assert!(dev.current && !dev.remote);
        assert_eq!(dev.subject, "init");
        assert!(list.iter().find(|b| b.name == "origin/main").unwrap().remote);
        assert!(branches(&d.0).is_err(), "not a repo");
    }

    #[test]
    fn parses_branch_lines() {
        let text = "*\0refs/heads/main\0main\x003 days ago\0fix: a\n \0refs/remotes/origin/HEAD\0origin\0x\0y\n \0refs/remotes/origin/dev\0origin/dev\x001 hour ago\0wip\n";
        let b = parse_branches(text);
        assert_eq!(b.len(), 2);
        assert_eq!(b[0], Branch { name: "main".into(), remote: false, current: true, date: "3 days ago".into(), subject: "fix: a".into() });
        assert!(b[1].remote && !b[1].current);
    }

    #[test]
    fn paths_and_slugs() {
        assert_eq!(slug("feat/shopping cart"), "feat-shopping-cart");
        assert_eq!(worktree_path(Path::new("/g/tienda"), "feat/x"), PathBuf::from("/g/tienda-wt/feat-x"));
    }

    #[test]
    fn add_list_and_remove_worktrees() {
        let d = TempDir::new();
        let r = repo(&d);
        assert!(worktrees(&d.0).is_err(), "not a repo");

        let p = add_worktree(&r, "feat/cart", "dev").unwrap();
        assert_eq!(p, d.0.canonicalize().unwrap().join("tienda-wt/feat-cart"));
        assert!(p.join("a.txt").exists());
        assert!(branch_exists(&r, "feat/cart"));
        assert!(add_worktree(&r, "feat/cart", "dev").is_err(), "path taken");

        let list = worktrees(&r).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].branch.as_deref(), Some("feat/cart"));
        assert_eq!(list[1].path.canonicalize().unwrap(), p);

        // Existing branch without worktree: checked out, not recreated.
        run(&r, &["branch", "fix/auth"]);
        let q = add_worktree(&r, "fix/auth", "nope").unwrap();
        assert!(q.ends_with("tienda-wt/fix-auth"));

        assert!(add_worktree(&r, "bad..name", "dev").is_err());
        // Only the remote's own branch is followed.
        let head = git(&r, &["rev-parse", "HEAD"]).unwrap();
        git(&r, &["remote", "add", "origin", "/nowhere"]).unwrap();
        git(&r, &["update-ref", "refs/remotes/origin/far", head.trim()]).unwrap();
        let upstream = |b: &str| git(&r, &["for-each-ref", "--format=%(upstream:short)", &format!("refs/heads/{b}")]).unwrap().trim().to_string();
        let far = add_worktree(&r, "far", "origin/far").unwrap();
        let mine = add_worktree(&r, "mine", "origin/far").unwrap();
        assert_eq!((upstream("far").as_str(), upstream("mine").as_str()), ("origin/far", ""));
        for w in [far, mine] {
            remove_worktree(&r, &w).unwrap();
        }
        assert!(add_worktree(&r, "nueva", "no-existe").is_err());
        assert!(add_worktree(&r, "-x", "dev").is_err());

        assert!(changes(&p).unwrap().is_empty());
        remove_worktree(&r, &p).unwrap();
        assert!(!p.exists());
        delete_branch(&r, "feat/cart").unwrap();
        assert!(!branch_exists(&r, "feat/cart"));
    }

    #[test]
    fn never_removes_uncommitted_work() {
        let d = TempDir::new();
        let r = repo(&d);
        let p = add_worktree(&r, "wip", "dev").unwrap();
        std::fs::write(p.join("nuevo.txt"), "sin commit").unwrap();
        let err = remove_worktree(&r, &p).unwrap_err().to_string();
        assert!(err.contains("1 uncommitted change"), "{err}");
        assert!(p.join("nuevo.txt").exists());

        // Committed but unmerged: worktree goes, branch stays (`-d` refuses).
        run(&p, &["add", "."]);
        run(&p, &["commit", "-q", "-m", "wip"]);
        remove_worktree(&r, &p).unwrap();
        assert!(delete_branch(&r, "wip").is_err());
        assert!(branch_exists(&r, "wip"));
    }

    #[test]
    fn status_of_real_repo() {
        let d = TempDir::new();
        let r = repo(&d);
        std::fs::write(r.join(".gitignore"), "target/\n").unwrap();
        std::fs::create_dir_all(r.join("target")).unwrap();
        std::fs::write(r.join("target/x"), "x").unwrap();
        std::fs::write(r.join("a.txt"), "a\nb\nc\n").unwrap();
        std::fs::create_dir_all(r.join("src")).unwrap();
        std::fs::write(r.join("src/new file.rs"), "1\n2").unwrap();
        run(&r, &["add", "src"]);
        std::fs::write(r.join("img.bin"), [0u8, 1, 2]).unwrap();
        let s = status(&r).unwrap();
        assert_eq!(s.branch, "dev");
        let got: Vec<_> = s.changes.iter().map(|c| (c.section, c.path.as_str(), c.added, c.removed)).collect();
        assert_eq!(
            got,
            [
                (ChangeSection::Staged, "src/new file.rs", Some(2), Some(0)),
                (ChangeSection::Unstaged, "a.txt", Some(3), Some(1)),
                (ChangeSection::Untracked, ".gitignore", Some(1), Some(0)),
                (ChangeSection::Untracked, "img.bin", None, None),
            ]
        );
        assert_eq!(s.ignored, ["target/"]);
        assert!(status(&d.0).is_err());
    }

    /// The same as asking each thing on its own, with fewer runs of git.
    #[test]
    fn listing_is_all_a_tree_shows() {
        let d = TempDir::new();
        let r = repo(&d);
        assert!(listing(&d.0).is_none());
        std::fs::write(r.join(".gitignore"), "target/\n.env\n").unwrap();
        std::fs::write(r.join(".env"), "x").unwrap();
        for dir in ["target", "src", "inner"] {
            std::fs::create_dir_all(r.join(dir)).unwrap();
            std::fs::write(r.join(dir).join("x"), "x").unwrap();
        }
        std::fs::remove_file(r.join("a.txt")).unwrap();
        run(&r.join("inner"), &["init", "-q"]);
        run(&r.join("inner"), &["commit", "-q", "--allow-empty", "-m", "x"]);
        let l = listing(&r).unwrap();
        let mut before: Vec<_> = list_files(&r).iter().map(|p| p.to_string_lossy().into_owned()).filter(|p| !p.ends_with('/')).collect();
        let mut files = l.files.clone();
        before.sort();
        files.sort();
        assert_eq!(files, before);
        assert_eq!(files, [".env", ".gitignore", "src/x"]);
        assert_eq!((l.ignored, l.closed), left_out(&r));
    }

    #[test]
    fn commit_staged_or_everything_and_generators() {
        let d = TempDir::new();
        let r = repo(&d);
        std::fs::write(r.join("a.txt"), "cambiado\n").unwrap();
        std::fs::write(r.join("nuevo.rs"), "fn main() {}\n").unwrap();
        assert!(commit_diff(&r, false).unwrap().trim().is_empty(), "nothing staged");
        let all = commit_diff(&r, true).unwrap();
        assert!(all.contains("+cambiado") && all.contains("New file: nuevo.rs") && all.contains("+fn main"));
        let prompt = commit_prompt(&r, true).unwrap();
        assert!(prompt.contains("Recent commits:") && prompt.contains("+cambiado"));
        assert!(commit_prompt(&r, false).is_err());

        // A generator gets the prompt on stdin; its answer is cleaned up.
        let msg = run_generator(&r, "grep -c Changes >/dev/null && printf '```\\nfeat: algo\\n```\\n'", &prompt, Duration::from_secs(5)).unwrap();
        assert_eq!(msg, "feat: algo");
        let err = run_generator(&r, "echo malo >&2; exit 3", "", Duration::from_secs(5)).unwrap_err();
        assert!(format!("{err:#}").contains("malo"));
        assert!(run_generator(&r, "sleep 5", "", Duration::from_millis(300)).is_err());

        let done = commit(&r, "feat: todo\n\ncuerpo", true).unwrap();
        assert!(done.ends_with("feat: todo"), "{done}");
        assert!(changes(&r).unwrap().is_empty());
        let body = git(&r, &["log", "-1", "--format=%b"]).unwrap();
        assert_eq!(body.trim(), "cuerpo");

        std::fs::write(r.join("a.txt"), "otra\n").unwrap();
        std::fs::write(r.join("b.txt"), "b\n").unwrap();
        git(&r, &["add", "b.txt"]).unwrap();
        commit(&r, "solo b", false).unwrap();
        assert_eq!(changes(&r).unwrap().len(), 1, "a.txt stays uncommitted");
    }

    #[test]
    fn clean_messages() {
        assert_eq!(clean_message("\n\"fix: x\"\n"), "fix: x");
        assert_eq!(clean_message("```text\nfix: x\n\ncuerpo\n```"), "fix: x\n\ncuerpo");
    }

    #[test]
    fn lists_files_with_git_or_by_walking() {
        let d = TempDir::new();
        let r = repo(&d);
        std::fs::write(r.join(".gitignore"), "target/\n.env\n*.log\n").unwrap();
        std::fs::create_dir_all(r.join("target")).unwrap();
        std::fs::write(r.join("target/x"), "").unwrap();
        std::fs::write(r.join("nuevo.rs"), "").unwrap();
        std::fs::write(r.join(".env"), "").unwrap();
        std::fs::write(r.join("debug.log"), "").unwrap();
        let mut files = list_files(&r);
        files.sort();
        let want = [".env", ".gitignore", "a.txt", "debug.log", "nuevo.rs"].map(PathBuf::from);
        assert_eq!(files, want, "ignored files yes, ignored folders no");

        let plain = d.0.join("plain");
        for p in ["src", "node_modules/x", ".hidden"] {
            std::fs::create_dir_all(plain.join(p)).unwrap();
        }
        for f in ["src/main.rs", "node_modules/x/i.js", ".hidden/h", ".env", "README.md"] {
            std::fs::write(plain.join(f), "").unwrap();
        }
        assert_eq!(list_files(&plain), [PathBuf::from(".env"), "README.md".into(), "src/main.rs".into()]);
    }

    #[test]
    fn quoting_and_diff_commands() {
        assert_eq!(shell_quote("it's a.rs"), "'it'\\''s a.rs'");
        let c = |section| ChangeEntry { section, path: "a b.rs".into(), orig: None, mark: side::GitMark::Modified, added: None, removed: None };
        assert!(diff_command(&c(ChangeSection::Staged)).starts_with("git diff --cached --color=always -M -- 'a b.rs' |"));
        assert!(diff_command(&c(ChangeSection::Untracked)).contains("--no-index --color=always -- /dev/null 'a b.rs'"));
    }

    #[test]
    fn missing_worktree_is_pruned() {
        let d = TempDir::new();
        let r = repo(&d);
        let p = add_worktree(&r, "gone", "dev").unwrap();
        std::fs::remove_dir_all(&p).unwrap();
        assert!(worktrees(&r).unwrap()[1].prunable);
        remove_worktree(&r, &p).unwrap();
        assert_eq!(worktrees(&r).unwrap().len(), 1);
    }
}
