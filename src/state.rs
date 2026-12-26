//! `~/.config/deck/state.toml`: projects, folders, workspaces and tab
//! definitions (never processes). Written by deck; the model is mapped to
//! plain DTOs so the file stays readable and stable.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::model::{
    Activity, AgentKind, Folder, Lang, Launch, Project, Tab, TabKind, TabStatus, Workspace, WorkspaceKind,
};

const VERSION: u32 = 1;

#[derive(Debug, Serialize, Deserialize)]
struct StateFile {
    version: u32,
    #[serde(default)]
    active_project: usize,
    #[serde(default, rename = "project")]
    projects: Vec<ProjectS>,
}

#[derive(Debug, Serialize, Deserialize)]
struct ProjectS {
    name: String,
    #[serde(default)]
    selected: usize,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    collapsed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    group: Option<String>,
    #[serde(default, rename = "folder")]
    folders: Vec<FolderS>,
}

#[derive(Debug, Serialize, Deserialize)]
struct FolderS {
    name: String,
    path: PathBuf,
    #[serde(default)]
    lang: String,
    #[serde(default, rename = "workspace")]
    workspaces: Vec<WorkspaceS>,
}

#[derive(Debug, Serialize, Deserialize)]
struct WorkspaceS {
    name: String,
    path: PathBuf,
    /// Set for git worktrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base: Option<String>,
    #[serde(default)]
    active_tab: usize,
    #[serde(default, rename = "tab")]
    tabs: Vec<TabS>,
}

#[derive(Debug, Serialize, Deserialize)]
struct TabS {
    id: String,
    name: String,
    /// shell | command | claude | codex | gemini | agent:<name> | editor:<file>
    kind: String,
    /// Program run directly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    command: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    args: Vec<String>,
    /// Line run through `$SHELL -lc`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    line: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    env: BTreeMap<String, String>,
    /// Agent conversation to resume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session: Option<String>,
}

fn lang_str(l: Lang) -> &'static str {
    match l {
        Lang::Rust => "rust",
        Lang::TypeScript => "typescript",
        Lang::Infra => "infra",
        Lang::Other => "other",
    }
}

fn lang_from(s: &str) -> Lang {
    match s {
        "rust" => Lang::Rust,
        "typescript" => Lang::TypeScript,
        "infra" => Lang::Infra,
        _ => Lang::Other,
    }
}

fn kind_str(k: &TabKind) -> String {
    match k {
        TabKind::Shell => "shell".into(),
        TabKind::Command => "command".into(),
        TabKind::Agent(AgentKind::Claude) => "claude".into(),
        TabKind::Agent(AgentKind::Codex) => "codex".into(),
        TabKind::Agent(AgentKind::Gemini) => "gemini".into(),
        TabKind::Agent(AgentKind::Other(n)) => format!("agent:{n}"),
        TabKind::Editor { file } => format!("editor:{}", file.display()),
        TabKind::Diff { file } => format!("diff:{}", file.display()),
    }
}

fn kind_from(s: &str) -> TabKind {
    match s {
        "shell" => TabKind::Shell,
        "claude" => TabKind::Agent(AgentKind::Claude),
        "codex" => TabKind::Agent(AgentKind::Codex),
        "gemini" => TabKind::Agent(AgentKind::Gemini),
        s if s.starts_with("agent:") => TabKind::Agent(AgentKind::Other(s["agent:".len()..].into())),
        s if s.starts_with("editor:") => TabKind::Editor { file: s["editor:".len()..].into() },
        s if s.starts_with("diff:") => TabKind::Diff { file: s["diff:".len()..].into() },
        _ => TabKind::Command,
    }
}

fn tab_to(t: &Tab) -> TabS {
    let (command, args, line, env) = match &t.launch {
        Launch::Shell => (None, vec![], None, BTreeMap::new()),
        Launch::Program { command, args } => (Some(command.clone()), args.clone(), None, BTreeMap::new()),
        Launch::ShellCommand { line, env } => (None, vec![], Some(line.clone()), env.iter().cloned().collect()),
    };
    TabS {
        id: t.id.clone(),
        name: t.name.clone(),
        kind: kind_str(&t.kind),
        command,
        args,
        line,
        env,
        session: t.session.clone(),
    }
}

fn tab_from(t: TabS) -> Tab {
    let launch = match (t.command, t.line) {
        (Some(command), _) => Launch::Program { command, args: t.args },
        (None, Some(line)) => Launch::ShellCommand { line, env: t.env.into_iter().collect() },
        (None, None) => Launch::Shell,
    };
    Tab {
        id: t.id,
        name: t.name,
        kind: kind_from(&t.kind),
        launch,
        status: TabStatus::NotStarted,
        activity: Activity::Idle,
        unseen: false,
        last_output: None,
        session: t.session,
        resumed: false,
    }
}

pub fn to_string(projects: &[Project], active_project: usize) -> Result<String> {
    let file = StateFile {
        version: VERSION,
        active_project,
        projects: projects
            .iter()
            .map(|p| ProjectS {
                name: p.name.clone(),
                selected: p.selected,
                collapsed: p.collapsed,
                icon: p.icon.clone(),
                color: p.color.clone(),
                group: p.group.clone(),
                folders: p
                    .folders
                    .iter()
                    .map(|f| FolderS {
                        name: f.name.clone(),
                        path: f.repo_path.clone(),
                        lang: lang_str(f.lang).into(),
                        workspaces: f
                            .workspaces
                            .iter()
                            .map(|w| {
                                let (branch, base) = match &w.kind {
                                    WorkspaceKind::Main => (None, None),
                                    WorkspaceKind::Worktree { branch, base } => {
                                        (Some(branch.clone()), Some(base.clone()))
                                    }
                                };
                                WorkspaceS {
                                    name: w.name.clone(),
                                    path: w.path.clone(),
                                    branch,
                                    base,
                                    active_tab: w.active_tab,
                                    tabs: w.tabs.iter().map(tab_to).collect(),
                                }
                            })
                            .collect(),
                    })
                    .collect(),
            })
            .collect(),
    };
    let header = crate::i18n::tr(
        "# deck: saved automatically. You can edit it while deck is closed.\n",
        "# deck: estado guardado automáticamente. Puedes editarlo con deck cerrado.\n",
    );
    Ok(format!("{header}{}", toml::to_string(&file)?))
}

/// Parse a state file. Indexes are clamped so a hand-edited file cannot
/// point outside its own lists.
pub fn from_str(text: &str) -> Result<(Vec<Project>, usize)> {
    let file: StateFile = toml::from_str(text)?;
    let projects: Vec<Project> = file
        .projects
        .into_iter()
        .map(|p| Project {
            name: p.name,
            selected: p.selected,
            collapsed: p.collapsed,
            icon: p.icon,
            color: p.color,
            group: p.group,
            folders: p
                .folders
                .into_iter()
                .map(|f| Folder {
                    name: f.name,
                    repo_path: f.path,
                    lang: lang_from(&f.lang),
                    workspaces: f
                        .workspaces
                        .into_iter()
                        .map(|w| {
                            let tabs: Vec<Tab> = w.tabs.into_iter().map(tab_from).collect();
                            Workspace {
                                name: w.name,
                                kind: match w.branch {
                                    Some(branch) => WorkspaceKind::Worktree { branch, base: w.base.unwrap_or_default() },
                                    None => WorkspaceKind::Main,
                                },
                                path: w.path,
                                active_tab: w.active_tab.min(tabs.len().saturating_sub(1)),
                                tabs,
                            }
                        })
                        .collect(),
                })
                .collect(),
        })
        .collect();
    let active = file.active_project.min(projects.len().saturating_sub(1));
    Ok((projects, active))
}

pub enum Loaded {
    /// No state file yet.
    Fresh,
    Ok(Vec<Project>, usize),
    /// The file could not be read; it was moved aside so it is not lost.
    Broken(String),
}

pub fn load(dir: &Path) -> Loaded {
    let path = dir.join("state.toml");
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Loaded::Fresh,
        Err(e) => return Loaded::Broken(trf!("could not read {}: {e}", "no pude leer {}: {e}", path.display())),
    };
    match from_str(&text) {
        Ok((p, a)) if p.iter().any(|p| p.folders.iter().any(|f| !f.workspaces.is_empty())) => Loaded::Ok(p, a),
        Ok(_) => Loaded::Fresh,
        Err(e) => {
            let aside = dir.join("state.toml.roto");
            let _ = std::fs::rename(&path, &aside);
            Loaded::Broken(trf!("invalid state.toml ({e}); moved it to {}", "state.toml inválido ({e}); lo moví a {}", aside.display()))
        }
    }
}

/// Write atomically: a crash mid-write never leaves a half file.
pub fn save(dir: &Path, projects: &[Project], active_project: usize) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let text = to_string(projects, active_project)?;
    let tmp = dir.join("state.toml.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, dir.join("state.toml")).context(crate::i18n::tr("save state.toml", "guardar state.toml"))
}

// ── folders from disk ────────────────────────────────────────────────────

/// Nearest ancestor (or `dir` itself) holding `.git`.
pub fn repo_root(dir: &Path) -> Option<PathBuf> {
    dir.ancestors().find(|d| d.join(".git").exists()).map(Path::to_path_buf)
}

/// Current branch of the checkout at `dir` (reads `.git/HEAD`, no git
/// process). Detached heads give the short hash.
pub fn current_branch(dir: &Path) -> Option<String> {
    let dot = dir.join(".git");
    let git_dir = if dot.is_dir() {
        dot
    } else {
        let text = std::fs::read_to_string(&dot).ok()?;
        let p = PathBuf::from(text.strip_prefix("gitdir:")?.trim());
        if p.is_absolute() { p } else { dir.join(p) }
    };
    let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let head = head.trim();
    match head.strip_prefix("ref: refs/heads/") {
        Some(b) => Some(b.to_string()),
        None => Some(head.chars().take(7).collect()),
    }
}

pub fn detect_lang(dir: &Path) -> Lang {
    let has = |f: &str| dir.join(f).exists();
    if has("Cargo.toml") {
        Lang::Rust
    } else if has("package.json") || has("tsconfig.json") {
        Lang::TypeScript
    } else if has("terraform") || has("main.tf") || has("Pulumi.yaml") || has("ansible.cfg") {
        Lang::Infra
    } else {
        Lang::Other
    }
}

pub fn expand_home(p: &Path) -> PathBuf {
    match (p.strip_prefix("~"), std::env::var_os("HOME")) {
        (Ok(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => p.to_path_buf(),
    }
}

fn basename(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
}

/// A workspace at `path` with one shell tab.
pub fn new_workspace(path: &Path, kind: WorkspaceKind) -> Workspace {
    let name = match &kind {
        WorkspaceKind::Main => current_branch(path).unwrap_or_else(|| "local".into()),
        WorkspaceKind::Worktree { branch, .. } => branch.clone(),
    };
    let shell = Tab {
        id: format!("{}#shell", path.display()),
        name: "shell".into(),
        kind: TabKind::Shell,
        launch: Launch::Shell,
        status: TabStatus::NotStarted,
        activity: Activity::Idle,
        unseen: false,
        last_output: None,
        session: None,
        resumed: false,
    };
    Workspace { name, kind, path: path.to_path_buf(), tabs: vec![shell], active_tab: 0 }
}

/// A folder for `path` with its main workspace and one shell tab.
pub fn new_folder(path: &Path) -> Result<Folder> {
    let path = expand_home(path);
    let path = path.canonicalize().with_context(|| trf!("{} does not exist", "{} no existe", path.display()))?;
    anyhow::ensure!(path.is_dir(), trf!("{} is not a folder", "{} no es una carpeta", path.display()));
    Ok(Folder {
        name: basename(&path),
        lang: detect_lang(&path),
        workspaces: vec![new_workspace(&path, WorkspaceKind::Main)],
        repo_path: path,
    })
}

fn same_path(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

/// Bring a folder in line with `git worktree list`: refresh branch names
/// and add worktrees made outside deck. Never removes anything. Returns
/// how many workspaces were added.
pub fn sync_folder(folder: &mut Folder, list: &[crate::git::WorktreeInfo]) -> usize {
    let mut added = 0;
    for wt in list {
        let name = wt.branch.clone().unwrap_or_else(|| wt.head.clone());
        let existing = folder.workspaces.iter_mut().find(|w| same_path(&w.path, &wt.path));
        match existing {
            Some(ws) => {
                ws.name = name.clone();
                if let WorkspaceKind::Worktree { branch, .. } = &mut ws.kind {
                    *branch = name;
                }
            }
            None if wt.main || wt.prunable => {}
            None => {
                let path = wt.path.canonicalize().unwrap_or_else(|_| wt.path.clone());
                folder.workspaces.push(new_workspace(&path, WorkspaceKind::Worktree { branch: name, base: String::new() }));
                added += 1;
            }
        }
    }
    added
}

/// First run: one project for the repo (or folder) deck was started in.
pub fn bootstrap(cwd: &Path) -> Result<Vec<Project>> {
    let root = repo_root(cwd).unwrap_or_else(|| cwd.to_path_buf());
    let folder = new_folder(&root)?;
    Ok(vec![Project { name: folder.name.clone(), folders: vec![folder], selected: 0, collapsed: false, icon: None, color: None, group: None }])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    fn sample() -> Vec<Project> {
        let mut p = crate::fake::projects();
        let ws = &mut p[1].folders[0].workspaces[1];
        ws.tabs.push(Tab {
            id: "x#migrar".into(),
            name: "migrar".into(),
            kind: TabKind::Command,
            launch: Launch::ShellCommand { line: "sqlx migrate run".into(), env: vec![("DB".into(), "pg://".into())] },
            status: TabStatus::Running,
            activity: Activity::Working,
            unseen: true,
            last_output: Some(5),
            session: None,
            resumed: false,
        });
        ws.tabs.push(Tab {
            id: "x#vim".into(),
            name: "mod.rs".into(),
            kind: TabKind::Editor { file: "src/a b.rs".into() },
            launch: Launch::Program { command: "nvim".into(), args: vec!["src/a b.rs".into()] },
            status: TabStatus::Exited(1),
            activity: Activity::Idle,
            unseen: false,
            last_output: None,
            session: None,
            resumed: false,
        });
        ws.tabs.push(Tab {
            id: "x#aider".into(),
            name: "aider".into(),
            kind: TabKind::Agent(AgentKind::Other("aider".into())),
            launch: Launch::Program { command: "aider".into(), args: vec![] },
            status: TabStatus::NotStarted,
            activity: Activity::Idle,
            unseen: false,
            last_output: None,
            session: None,
            resumed: false,
        });
        ws.active_tab = 3;
        p[1].selected = 2;
        p[2].collapsed = true;
        p[1].folders[0].workspaces[1].tabs[0].session = Some("abc-123".into());
        p
    }

    /// Compare what is persisted (runtime fields are reset on load).
    fn persisted(p: &[Project]) -> String {
        to_string(p, 0).unwrap()
    }

    #[test]
    fn roundtrip_keeps_definitions_and_drops_runtime_state() {
        let p = sample();
        let text = to_string(&p, 1).unwrap();
        let (back, active) = from_str(&text).unwrap();
        assert_eq!(active, 1);
        assert_eq!(persisted(&back), persisted(&p));
        let ws = &back[1].folders[0].workspaces[1];
        assert_eq!(ws.active_tab, 3);
        assert_eq!(back[1].selected, 2);
        assert!(back[2].collapsed && !back[1].collapsed);
        assert_eq!(back[1].folders[0].workspaces[1].tabs[0].session.as_deref(), Some("abc-123"));
        let migrar = &ws.tabs[3];
        assert_eq!(migrar.status, TabStatus::NotStarted);
        assert_eq!((migrar.activity, migrar.unseen, migrar.last_output), (Activity::Idle, false, None));
        assert_eq!(ws.kind, WorkspaceKind::Worktree { branch: "feat/shopping-cart".into(), base: "dev".into() });
        assert_eq!(ws.tabs[5].kind, TabKind::Agent(AgentKind::Other("aider".into())));
        assert_eq!(ws.tabs[4].kind, TabKind::Editor { file: "src/a b.rs".into() });
    }

    #[test]
    fn roundtrip_keeps_icon_and_color() {
        let mut p = sample();
        p[0].icon = Some("🚀".into());
        p[0].color = Some("#4f8ff7".into());
        p[0].group = Some("Work".into());
        let (back, _) = from_str(&to_string(&p, 0).unwrap()).unwrap();
        assert_eq!((back[0].icon.as_deref(), back[0].color.as_deref()), (Some("🚀"), Some("#4f8ff7")));
        assert_eq!((&back[1].icon, &back[1].color), (&None, &None));
    }

    #[test]
    fn file_is_readable_toml() {
        let text = to_string(&sample(), 0).unwrap();
        assert!(text.contains("[[project.folder.workspace.tab]]"), "{text}");
        assert!(text.contains("line = \"sqlx migrate run\""));
        assert!(!text.contains("status"), "runtime state is not persisted");
    }

    #[test]
    fn hand_edited_indexes_are_clamped() {
        let text = "version = 1\nactive_project = 9\n[[project]]\nname = \"p\"\n[[project.folder]]\nname = \"f\"\npath = \"/tmp\"\n[[project.folder.workspace]]\nname = \"main\"\npath = \"/tmp\"\nactive_tab = 7\n";
        let (p, active) = from_str(text).unwrap();
        assert_eq!(active, 0);
        assert_eq!(p[0].folders[0].workspaces[0].active_tab, 0);
        assert_eq!(p[0].folders[0].lang, Lang::Other);
    }

    #[test]
    fn save_and_load() {
        let d = TempDir::new();
        assert!(matches!(load(&d.0), Loaded::Fresh));
        let p = sample();
        save(&d.0, &p, 1).unwrap();
        assert!(!d.0.join("state.toml.tmp").exists());
        match load(&d.0) {
            Loaded::Ok(back, 1) => assert_eq!(persisted(&back), persisted(&p)),
            _ => panic!("expected Ok"),
        }
    }

    #[test]
    fn broken_file_is_moved_aside_not_lost() {
        let d = TempDir::new();
        std::fs::write(d.0.join("state.toml"), "esto no es toml [").unwrap();
        assert!(matches!(load(&d.0), Loaded::Broken(_)));
        assert!(!d.0.join("state.toml").exists());
        assert_eq!(std::fs::read_to_string(d.0.join("state.toml.roto")).unwrap(), "esto no es toml [");
    }

    #[test]
    fn reads_branch_from_head_and_worktree_file() {
        let d = TempDir::new();
        std::fs::create_dir_all(d.0.join("repo/.git")).unwrap();
        std::fs::write(d.0.join("repo/.git/HEAD"), "ref: refs/heads/feat/x\n").unwrap();
        assert_eq!(current_branch(&d.0.join("repo")).as_deref(), Some("feat/x"));

        std::fs::create_dir_all(d.0.join("gitdirs/wt")).unwrap();
        std::fs::write(d.0.join("gitdirs/wt/HEAD"), "0123456789abcdef\n").unwrap();
        std::fs::create_dir_all(d.0.join("wt")).unwrap();
        std::fs::write(d.0.join("wt/.git"), format!("gitdir: {}\n", d.0.join("gitdirs/wt").display())).unwrap();
        assert_eq!(current_branch(&d.0.join("wt")).as_deref(), Some("0123456"));
        assert_eq!(current_branch(&d.0), None);
    }

    #[test]
    fn bootstrap_uses_repo_root_name_branch_and_lang() {
        let d = TempDir::new();
        let repo = d.0.join("tienda");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("src/deep")).unwrap();
        std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/dev\n").unwrap();
        std::fs::write(repo.join("package.json"), "{}").unwrap();
        let p = bootstrap(&repo.join("src/deep")).unwrap();
        assert_eq!(p[0].name, "tienda");
        let f = &p[0].folders[0];
        assert_eq!(f.lang, Lang::TypeScript);
        assert_eq!(f.workspaces[0].name, "dev");
        assert_eq!(f.workspaces[0].tabs[0].launch, Launch::Shell);
        assert_eq!(f.repo_path, repo.canonicalize().unwrap());
    }

    #[test]
    fn sync_adds_external_worktrees_and_refreshes_branches() {
        use crate::git::WorktreeInfo;
        let d = TempDir::new();
        for p in ["r", "r-wt/a", "r-wt/b"] {
            std::fs::create_dir_all(d.0.join(p)).unwrap();
        }
        let root = d.0.canonicalize().unwrap();
        let mut f = Folder {
            name: "r".into(),
            repo_path: root.join("r"),
            lang: Lang::Other,
            workspaces: vec![
                new_workspace(&root.join("r"), WorkspaceKind::Main),
                new_workspace(&root.join("r-wt/a"), WorkspaceKind::Worktree { branch: "a".into(), base: "dev".into() }),
            ],
        };
        let info = |p: &str, b: Option<&str>, main, prunable| WorktreeInfo {
            path: d.0.join(p),
            branch: b.map(Into::into),
            head: "abc1234".into(),
            main,
            prunable,
        };
        let list = vec![
            info("r", Some("main"), true, false),
            info("r-wt/a", Some("a2"), false, false),
            info("r-wt/b", None, false, false),
            info("r-wt/gone", Some("g"), false, true),
        ];
        assert_eq!(sync_folder(&mut f, &list), 1);
        assert_eq!(f.workspaces[0].name, "main");
        assert_eq!(f.workspaces[1].kind, WorkspaceKind::Worktree { branch: "a2".into(), base: "dev".into() });
        assert_eq!(f.workspaces[2].name, "abc1234");
        assert_eq!(f.workspaces[2].path, root.join("r-wt/b"));
        assert_eq!(sync_folder(&mut f, &list), 0, "idempotent");
    }

    #[test]
    fn new_folder_rejects_missing_paths() {
        assert!(new_folder(Path::new("/no/existe/seguro")).is_err());
    }
}
