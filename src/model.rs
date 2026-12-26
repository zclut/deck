//! Domain model: projects contain folders (repos), folders contain workspaces
//! (a checkout of the repo on one branch), workspaces contain tabs.

use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Project {
    pub name: String,
    pub folders: Vec<Folder>,
    /// Workspace selected last time this project was shown (index into
    /// `workspaces()`); UI state, not persisted.
    pub selected: usize,
    /// Folded in the sidebar (only its header shows).
    pub collapsed: bool,
    /// Icon and color ("#rrggbb") in the desktop app's sidebar; the TUI only
    /// keeps them.
    pub icon: Option<String>,
    pub color: Option<String>,
    /// The group ("Work", "Personal"…) it is listed under in the desktop
    /// app; the TUI only keeps it.
    pub group: Option<String>,
}

impl Project {
    /// Every workspace of the project, folder by folder, in display order.
    pub fn workspaces(&self, project: usize) -> Vec<WsRef> {
        self.folders
            .iter()
            .enumerate()
            .flat_map(|(fi, f)| {
                (0..f.workspaces.len()).map(move |wi| WsRef { project, folder: fi, workspace: wi })
            })
            .collect()
    }
}

#[derive(Debug, Clone)]
pub struct Folder {
    pub name: String,
    pub repo_path: PathBuf,
    pub lang: Lang,
    pub workspaces: Vec<Workspace>,
}

/// Main language of a folder; only used to pick its icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Rust,
    TypeScript,
    Infra,
    Other,
}

#[derive(Debug, Clone)]
pub struct Workspace {
    pub name: String,
    pub kind: WorkspaceKind,
    pub path: PathBuf,
    pub tabs: Vec<Tab>,
    pub active_tab: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceKind {
    /// The repo's original checkout.
    Main,
    /// A `git worktree` on its own branch.
    Worktree { branch: String, base: String },
}

impl Workspace {
    pub fn branch(&self) -> &str {
        match &self.kind {
            WorkspaceKind::Main => &self.name,
            WorkspaceKind::Worktree { branch, .. } => branch,
        }
    }

    pub fn active(&self) -> Option<&Tab> {
        self.tabs.get(self.active_tab)
    }

    /// Aggregate shown next to the workspace in the tree.
    pub fn summary(&self) -> WorkspaceSummary {
        let mut s = WorkspaceSummary::default();
        for t in &self.tabs {
            match t.status {
                TabStatus::Running => s.running += 1,
                TabStatus::Exited(code) if code != 0 => s.failed = true,
                _ => {}
            }
            match t.activity {
                Activity::Working => s.working += 1,
                Activity::WaitingInput => s.waiting = true,
                _ => {}
            }
            if t.unseen {
                s.unseen = true;
            }
        }
        s
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct WorkspaceSummary {
    pub running: usize,
    pub working: usize,
    pub waiting: bool,
    pub unseen: bool,
    pub failed: bool,
}

#[derive(Debug, Clone)]
pub struct Tab {
    /// Stable id shared with the daemon; survives restarts of the TUI.
    pub id: String,
    pub name: String,
    pub kind: TabKind,
    pub launch: Launch,
    pub status: TabStatus,
    pub activity: Activity,
    pub unseen: bool,
    /// Tick of the last output received, for "2m ago" in the sidebar.
    pub last_output: Option<u64>,
    /// Agent conversation to resume (claude's session id), from its hooks.
    pub session: Option<String>,
    /// The running process was started with `--resume`.
    pub resumed: bool,
}

/// How a tab's process is started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    /// The user's login shell.
    Shell,
    /// A program run directly (agents).
    Program { command: String, args: Vec<String> },
    /// A command line run through `$SHELL -lc`, so pipes and aliases work.
    ShellCommand { line: String, env: Vec<(String, String)> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TabKind {
    Agent(AgentKind),
    Shell,
    Command,
    Editor { file: PathBuf },
    /// Pager on one file's diff; closes itself on exit.
    Diff { file: PathBuf },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentKind {
    Claude,
    Codex,
    Gemini,
    Other(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabStatus {
    NotStarted,
    Running,
    Exited(i32),
}

/// What an agent is doing. Non-agent tabs stay `Idle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    Idle,
    Working,
    WaitingInput,
    Done,
}

/// Index path to one workspace inside `App::projects`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WsRef {
    pub project: usize,
    pub folder: usize,
    pub workspace: usize,
}
