//! Demo data for tests.

use crate::model::*;
use crate::side::*;

fn tab(name: &str, kind: TabKind, launch: Launch) -> Tab {
    Tab {
        id: String::new(),
        name: name.into(),
        kind,
        launch,
        status: TabStatus::NotStarted,
        activity: Activity::Idle,
        unseen: false,
        last_output: None,
        session: None,
        resumed: false,
    }
}

fn shell() -> Tab {
    tab("shell", TabKind::Shell, Launch::Shell)
}

fn claude() -> Tab {
    tab(
        "claude",
        TabKind::Agent(AgentKind::Claude),
        Launch::Program { command: "claude".into(), args: vec![] },
    )
}

fn cmd(name: &str, line: &str) -> Tab {
    tab(name, TabKind::Command, Launch::ShellCommand { line: line.into(), env: vec![] })
}

fn main_ws(name: &str, path: &str, tabs: Vec<Tab>) -> Workspace {
    Workspace { name: name.into(), kind: WorkspaceKind::Main, path: path.into(), tabs, active_tab: 0 }
}

fn wt(branch: &str, base: &str, path: &str, tabs: Vec<Tab>) -> Workspace {
    Workspace {
        name: branch.into(),
        kind: WorkspaceKind::Worktree { branch: branch.into(), base: base.into() },
        path: path.into(),
        tabs,
        active_tab: 0,
    }
}

fn folder(name: &str, path: &str, lang: Lang, workspaces: Vec<Workspace>) -> Folder {
    Folder { name: name.into(), repo_path: path.into(), lang, workspaces }
}

pub fn projects() -> Vec<Project> {
    let mut projects = vec![
        Project {
            collapsed: false,
            icon: None,
            color: None,
            group: None,
            name: "deck".into(),
            selected: 0,
            folders: vec![folder(
                "deck",
                "~/github/deck",
                Lang::Rust,
                vec![main_ws("main", "~/github/deck", vec![shell(), claude()])],
            )],
        },
        Project {
            collapsed: false,
            icon: None,
            color: None,
            group: None,
            name: "tienda".into(),
            selected: 1,
            folders: vec![
                folder(
                    "backend",
                    "~/github/tienda/backend",
                    Lang::Rust,
                    vec![
                        main_ws("dev", "~/github/tienda/backend", vec![shell()]),
                        wt(
                            "feat/shopping-cart",
                            "dev",
                            "~/github/tienda/backend-wt/feat-shopping-cart",
                            vec![claude(), shell(), cmd("cargo watch", "cargo watch -x check")],
                        ),
                        wt("fix/auth", "dev", "~/github/tienda/backend-wt/fix-auth", vec![claude()]),
                    ],
                ),
                folder(
                    "frontend",
                    "~/github/tienda/frontend",
                    Lang::TypeScript,
                    vec![
                        main_ws("main", "~/github/tienda/frontend", vec![cmd("pnpm dev", "pnpm dev")]),
                        wt(
                            "feat/shopping-cart",
                            "main",
                            "~/github/tienda/frontend-wt/feat-shopping-cart",
                            vec![shell()],
                        ),
                    ],
                ),
                folder("infra", "~/github/tienda/infra", Lang::Infra, vec![main_ws("main", "~/github/tienda/infra", vec![])]),
            ],
        },
        Project {
            collapsed: false,
            icon: None,
            color: None,
            group: None,
            name: "blog".into(),
            selected: 0,
            folders: vec![folder("blog", "~/github/blog", Lang::TypeScript, vec![main_ws("main", "~/github/blog", vec![])])],
        },
    ];
    for p in &mut projects {
        for f in &mut p.folders {
            for w in &mut f.workspaces {
                for t in &mut w.tabs {
                    t.id = format!("{}#{}", w.path.display(), t.name);
                }
            }
        }
    }
    projects
}

pub fn side_panel() -> SidePanel {
    let mut s = SidePanel::default();
    let root = std::path::Path::new("/nonexistent/deck-fake");
    s.set_root(root);
    s.set_git(
        root,
        Ok(parse_status(
            "## dev...origin/dev [ahead 3]\0M  src/routes/mod.rs\0 M Cargo.toml\0 D src/old_rl.rs\0?? src/cart/mod.rs\0?? migrations/0007_cart.sql\0",
        )),
    );
    s
}
