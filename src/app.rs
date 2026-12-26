//! Application state and its reducer. No I/O here: side effects (PTY input,
//! kills, respawns) are queued in `effects` and carried out by `main`.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::agents::Template;
use crate::config::SavedCommand;
use std::path::{Path, PathBuf};

use crate::dialog::{self, Busy, CommitForm, CommitOutcome, NewProjectForm, NewTab, NewTabForm, NewWorkspaceForm, Outcome, PathInput, TextInput};
use crate::input::{Action, Ctx, EscMode, KeyMapper, ScrollCmd};
use crate::i18n::tr;
use crate::protocol::AgentState;
use crate::scm::GitOp;
use crate::palette::{self, Entry, Item, Kind, Palette};
use crate::model::{Activity, Folder, Launch, Project, Tab, TabKind, TabStatus, Workspace, WorkspaceKind, WsRef};
use crate::protocol::SessionInfo;
use crate::side::{ChangeSection, GitMark, SidePanel, SideView};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Navigation,
    Terminal,
    /// Reading the active tab's history.
    Scroll,
}

/// What the + / − / ↺ buttons of the changes panel do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileAct {
    Stage,
    Unstage,
    Discard,
}

/// A line of the sidebar the cursor can stop on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Project(usize),
    Workspace(WsRef),
}

/// Something on screen the mouse can act on (recorded while drawing).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Workspace(WsRef),
    Project(usize),
    Tab(usize),
    Terminal,
    SideView(SideView),
    SideEntry(usize),
    /// A result line of the palette.
    PaletteEntry(usize),
    /// Changes panel: message box, commit / generate buttons, model.
    CommitBox,
    CommitButton,
    CommitGenerate,
    CommitModel,
    /// A line of the model list.
    ModelEntry(usize),
    /// The × on a project header.
    ProjectRemove(usize),
    /// A button on a changed file, or on a section header.
    ChangeAct(usize, FileAct),
    SectionAct(ChangeSection, FileAct),
    /// Whole panels, for the wheel.
    Sidebar,
    SidePanel,
    /// "Finder" button on the files panel.
    RevealFiles,
    /// Where an image preview goes (drawn by main, not ratatui).
    ImageArea,
    /// The Markdown view (for the wheel).
    MarkdownArea,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseAct {
    Click,
    DoubleClick,
    WheelUp,
    WheelDown,
}

/// Clickable areas of the last frame; later entries are more specific.
#[derive(Debug, Default, Clone)]
pub struct Hits {
    areas: Vec<(ratatui::layout::Rect, Target)>,
}

impl Hits {
    pub fn push(&mut self, area: ratatui::layout::Rect, target: Target) {
        if area.width > 0 && area.height > 0 {
            self.areas.push((area, target));
        }
    }

    pub fn at(&self, x: u16, y: u16) -> Option<Target> {
        let p = ratatui::layout::Position { x, y };
        self.areas.iter().rev().find(|(r, _)| r.contains(p)).map(|(_, t)| *t)
    }

    /// Rect of the first area with this target.
    pub fn rect(&self, target: Target) -> Option<ratatui::layout::Rect> {
        self.areas.iter().find(|(_, t)| *t == target).map(|(r, _)| *r)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Tree,
    Side,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Overlay {
    None,
    Quit { alive: usize },
    NewTab(NewTabForm),
    /// Rename a tab, a project or a folder (in deck only).
    Rename { target: RenameTarget, input: TextInput },
    ConfirmClose { id: String, name: String },
    NewProject(NewProjectForm),
    AddFolder(PathInput),
    Commands { list: Vec<SavedCommand>, selected: usize },
    /// Tabs restored from `state.toml` without a process: start them now?
    Relaunch { count: usize },
    NewWorkspace { form: NewWorkspaceForm, repo: PathBuf, folder: String },
    /// Key reference.
    Help,
    Palette(Box<Palette>),
    Commit(Box<CommitForm>),
    /// Choose the commit model; `form` is the commit being edited, if any.
    ModelPick { selected: usize, form: Option<Box<CommitForm>> },
    /// Take a project out of deck (folders stay on disk).
    ConfirmRemoveProject { index: usize, alive: usize },
    /// Throw away a file's changes (a copy goes to the Trash).
    ConfirmDiscard { path: String, section: ChangeSection, mark: GitMark },
    /// Move a file or folder of the active workspace to the Trash?
    ConfirmTrash { rel: PathBuf, is_dir: bool },
    /// An image of the active workspace, drawn in the terminal.
    Image { rel: PathBuf },
    /// A Markdown file of the active workspace, rendered (or its source).
    Markdown(Box<MdView>),
    /// Remove a clean worktree (or forget a missing one).
    ConfirmDeleteWs { repo: PathBuf, path: PathBuf, branch: String, delete_branch: bool, missing: bool },
    /// Agents, bots and scheduled tasks (`crate::automate`).
    Auto(Box<crate::automate::Screen>),
}

/// What `Overlay::Rename` renames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenameTarget {
    /// The active workspace's visible tab.
    Tab,
    Project(usize),
    Folder { project: usize, folder: usize },
}

/// Read-only view of a Markdown file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdView {
    pub rel: PathBuf,
    pub text: String,
    /// Showing the raw source instead of the rendered text.
    pub code: bool,
    /// First line shown.
    pub scroll: usize,
    /// Written while drawing: the last useful `scroll` and the rows shown,
    /// so keys can clamp and page.
    pub fit: std::cell::Cell<(usize, usize)>,
}

impl MdView {
    pub fn new(rel: PathBuf, text: String) -> Self {
        MdView { rel, text, code: false, scroll: 0, fit: std::cell::Cell::new((usize::MAX, 20)) }
    }

    /// Move by `delta` lines (clamped to the text).
    pub fn scroll_by(&mut self, delta: isize) {
        let (max, _) = self.fit.get();
        self.scroll = self.scroll.saturating_add_signed(delta).min(max);
    }

    /// Rows of one page.
    pub fn page(&self) -> isize {
        self.fit.get().1.saturating_sub(1).max(1) as isize
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitKind {
    /// Processes keep running in the daemon.
    Detach,
    /// Stop the daemon and every process.
    KillAll,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    Write { id: String, data: Vec<u8> },
    /// Start the tab's process again (it had exited).
    Respawn { id: String },
    /// Kill the process (if alive) and forget the session.
    Kill { id: String },
    /// Start a tab's process now, even if it is not visible.
    Start { id: String },
    /// Reload git status for the right panel now.
    RefreshGit,
    /// Move the view of a tab's history.
    Scroll { id: String, cmd: ScrollCmd },
    /// Read the saved commands for the active workspace, then call
    /// `open_commands`.
    LoadCommands,
    /// List the active workspace's files and saved commands, then call
    /// `open_palette`.
    LoadPalette,
    /// Append a saved command to config.toml.
    SaveCommand { name: String, run: String },
    /// Build a folder from `path` and call `add_project`.
    NewProject { name: String, path: String },
    /// Build a folder from `path` and call `add_folder`.
    AddFolder { path: String },
    /// Ask a model for a commit message (answer: `commit_generated`).
    GenerateCommit { root: PathBuf, all: bool, run: String, id: u64 },
    /// Desktop notification (OSC 9 to the terminal).
    Notify { text: String },
    /// Stage, unstage or discard (answer: `git_done`).
    GitOp { root: PathBuf, op: GitOp },
    /// `git commit` (answer: `committed`).
    Commit { root: PathBuf, message: String, all: bool },
    /// Move `rel` (inside the active workspace) to the Trash.
    Trash { rel: PathBuf },
    /// Show `rel` (in the active workspace; empty: its root) in Finder.
    Reveal { rel: PathBuf },
    /// Read `rel` (a Markdown file of the active workspace), then call
    /// `open_markdown`.
    LoadMarkdown { rel: PathBuf },
    /// Open `rel` in its default app (audio, PDFs…).
    OpenDefault { rel: PathBuf },
    /// Put the path of `rel` on the clipboard, to paste it as a file.
    CopyPath { rel: PathBuf },
    /// Copy files (absolute paths) into the folder `dest` of the active
    /// workspace, then `files_copied`.
    CopyFiles { sources: Vec<PathBuf>, dest: PathBuf },
    /// List the repo's branches, then `branches_loaded`.
    LoadBranches { repo: PathBuf },
    /// `git worktree add`, then `workspace_created`.
    CreateWorkspace { repo: PathBuf, branch: String, base: String },
    /// Look for uncommitted changes, then `confirm_delete_ws`.
    CheckWorkspace { repo: PathBuf, path: PathBuf },
    /// `git worktree remove` (and `git branch -d`), then `workspace_removed`.
    RemoveWorkspace { repo: PathBuf, path: PathBuf, branch: Option<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayoutState {
    pub zen: bool,
    pub side_visible: bool,
}

/// Ticks a flash message stays visible (tick = 100 ms).
const FLASH_TICKS: u64 = 25;

/// Text picked with the mouse in a tab, in screen cells (row, col). Cmd+C
/// copies it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub tab: crate::protocol::TabId,
    pub anchor: (u16, u16),
    pub head: (u16, u16),
}

impl Selection {
    /// First and last cell, in reading order.
    pub fn range(&self) -> ((u16, u16), (u16, u16)) {
        if self.anchor <= self.head { (self.anchor, self.head) } else { (self.head, self.anchor) }
    }

    pub fn contains(&self, row: u16, col: u16) -> bool {
        let (a, b) = self.range();
        (a..=b).contains(&(row, col))
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
}

#[derive(Debug, Clone)]
pub struct App {
    pub projects: Vec<Project>,
    /// Project shown in the sidebar.
    pub project: usize,
    /// Workspace shown in the center; always valid.
    pub active: WsRef,
    pub mode: Mode,
    pub focus: Focus,
    pub side: SidePanel,
    pub layout: LayoutState,
    pub overlay: Overlay,
    pub keys: KeyMapper,
    pub templates: Vec<Template>,
    /// Command that opens files (`vim`, `nvim`, `code -w`…).
    pub editor: String,
    /// deck's vimrc, when the editor is vim and you have none (`vim -u`).
    pub vimrc: Option<PathBuf>,
    /// Commands that write commit messages, and the one used last.
    pub commit_models: Vec<crate::config::CommitModel>,
    pub commit_model: usize,
    /// The commit message being written, kept when the box loses focus.
    pub commit_draft: TextInput,
    /// Notify when an agent finishes or asks, if you are not looking.
    pub notify: bool,
    /// Text being selected in the active tab.
    pub selection: Option<Selection>,
    /// Plan usage of the agents, newest read.
    pub usage: Vec<crate::usage::Usage>,
    /// The sidebar cursor is on this project's header (not on a workspace).
    pub header: Option<usize>,
    /// Whether the visible tab's program is on the alternate screen (vim,
    /// less, htop…); main updates it before each key.
    pub alt_screen: bool,
    /// Mode to go back to when leaving Scroll.
    pub scroll_back: Mode,
    pub flash: Option<(String, u64)>,
    pub tick: u64,
    pub quit: Option<QuitKind>,
    pub effects: Vec<Effect>,
    /// Hand-added agents, bots and scheduled tasks.
    pub auto: crate::automate::Auto,
    next_id: u64,
}

impl App {
    pub fn new(projects: Vec<Project>, side: SidePanel, templates: Vec<Template>) -> Self {
        assert!(
            projects.iter().any(|p| p.folders.iter().any(|f| !f.workspaces.is_empty())),
            "at least one workspace"
        );
        let project = projects.iter().position(|p| !p.workspaces(0).is_empty()).unwrap_or(0);
        // Seed tab ids so new tabs never reuse an id of a session the daemon
        // kept from an earlier run.
        let next_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_micros() as u64)
            .unwrap_or(0);
        let mut app = App {
            projects,
            project,
            active: WsRef { project, folder: 0, workspace: 0 },
            mode: Mode::Navigation,
            focus: Focus::Tree,
            side,
            layout: LayoutState { zen: false, side_visible: true },
            overlay: Overlay::None,
            keys: KeyMapper::default(),
            templates,
            editor: "vim".into(),
            vimrc: None,
            commit_models: vec![],
            commit_model: 0,
            commit_draft: TextInput::default(),
            notify: true,
            usage: Vec::new(),
            selection: None,
            scroll_back: Mode::Navigation,
            alt_screen: false,
            header: None,
            flash: None,
            tick: 0,
            quit: None,
            effects: Vec::new(),
            auto: Default::default(),
            next_id,
        };
        app.show_project(project);
        app
    }

    // ── queries ──────────────────────────────────────────────────────────

    pub fn workspace(&self, r: WsRef) -> &Workspace {
        &self.projects[r.project].folders[r.folder].workspaces[r.workspace]
    }

    fn workspace_mut(&mut self, r: WsRef) -> &mut Workspace {
        &mut self.projects[r.project].folders[r.folder].workspaces[r.workspace]
    }

    pub fn active_ws(&self) -> &Workspace {
        self.workspace(self.active)
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.active_ws().active()
    }

    /// Every line of the sidebar the cursor can stop on, top to bottom.
    pub fn sidebar_rows(&self) -> Vec<Row> {
        let mut out = Vec::new();
        for (pi, p) in self.projects.iter().enumerate() {
            out.push(Row::Project(pi));
            if !p.collapsed {
                out.extend(p.workspaces(pi).into_iter().map(Row::Workspace));
            }
        }
        out
    }

    /// Where the sidebar cursor is.
    pub fn sidebar_row(&self) -> Row {
        match self.header {
            Some(p) => Row::Project(p),
            None if self.projects[self.active.project].collapsed => Row::Project(self.active.project),
            None => Row::Workspace(self.active),
        }
    }

    fn set_row(&mut self, row: Row) {
        match row {
            Row::Project(p) => {
                self.header = Some(p);
                self.project = p;
            }
            Row::Workspace(r) => self.select_ws(r),
        }
    }

    /// Make `r` the active workspace and put the cursor on it.
    pub(crate) fn select_ws(&mut self, r: WsRef) {
        self.header = None;
        self.project = r.project;
        self.projects[r.project].collapsed = false;
        if let Some(i) = self.projects[r.project].workspaces(r.project).iter().position(|w| *w == r) {
            self.projects[r.project].selected = i;
        }
        self.active = r;
        self.mark_seen();
    }

    /// Fold or unfold a project in the sidebar.
    fn set_collapsed(&mut self, p: usize, collapsed: bool) {
        if p >= self.projects.len() {
            return;
        }
        self.projects[p].collapsed = collapsed;
        if collapsed && self.header.is_none() && self.active.project == p {
            self.header = Some(p);
        }
    }

    /// Workspaces of the project in the sidebar, in display order.
    pub fn sidebar_workspaces(&self) -> Vec<WsRef> {
        self.projects[self.project].workspaces(self.project)
    }

    /// A tab and the workspace it lives in.
    pub fn find_tab(&self, id: &str) -> Option<(&Workspace, &Tab)> {
        self.projects
            .iter()
            .flat_map(|p| &p.folders)
            .flat_map(|f| &f.workspaces)
            .find_map(|w| w.tabs.iter().find(|t| t.id == id).map(|t| (w, t)))
    }

    /// Show a project (restored from state) and, if given, the workspace
    /// checked out at `path` (where deck was started).
    pub fn open_at(&mut self, project: usize, path: Option<&std::path::Path>) {
        let found = path.and_then(|path| {
            self.projects.iter().enumerate().find_map(|(pi, p)| {
                let list = p.workspaces(pi);
                let i = list.iter().position(|r| self.workspace(*r).path == path)?;
                Some((pi, i))
            })
        });
        match found {
            Some((pi, i)) => {
                self.projects[pi].selected = i;
                self.show_project(pi);
            }
            None if project < self.projects.len() && !self.projects[project].workspaces(project).is_empty() => {
                self.show_project(project)
            }
            None => {}
        }
    }

    fn tabs(&self) -> impl Iterator<Item = &Tab> {
        self.projects.iter().flat_map(|p| &p.folders).flat_map(|f| &f.workspaces).flat_map(|w| &w.tabs)
    }

    fn tabs_mut(&mut self) -> impl Iterator<Item = &mut Tab> {
        self.projects
            .iter_mut()
            .flat_map(|p| &mut p.folders)
            .flat_map(|f| &mut f.workspaces)
            .flat_map(|w| &mut w.tabs)
    }

    pub fn tab_mut(&mut self, id: &str) -> Option<&mut Tab> {
        self.tabs_mut().find(|t| t.id == id)
    }

    /// Tabs with a live process, across all workspaces.
    pub fn alive_count(&self) -> usize {
        self.tabs().filter(|t| t.status == TabStatus::Running).count()
    }

    /// Agents working / waiting for input, across all workspaces.
    pub fn agent_totals(&self) -> (usize, usize) {
        let working = self.tabs().filter(|t| t.activity == Activity::Working).count();
        let waiting = self.tabs().filter(|t| t.activity == Activity::WaitingInput).count();
        (working, waiting)
    }

    pub fn side_shown(&self) -> bool {
        self.layout.side_visible && !self.layout.zen
    }

    #[cfg(test)]
    pub fn should_quit(&self) -> bool {
        self.quit.is_some()
    }

    fn ctx(&self, app_cursor: bool) -> Ctx {
        match (&self.overlay, self.mode) {
            (Overlay::Quit { .. }, _) => Ctx::ConfirmQuit,
            (
                Overlay::NewTab(_)
                | Overlay::Rename { .. }
                | Overlay::ConfirmClose { .. }
                | Overlay::NewProject(_)
                | Overlay::AddFolder(_)
                | Overlay::Commands { .. }
                | Overlay::Relaunch { .. }
                | Overlay::NewWorkspace { .. }
                | Overlay::Palette(_)
                | Overlay::Commit(_)
                | Overlay::ModelPick { .. }
                | Overlay::ConfirmDiscard { .. }
                | Overlay::ConfirmTrash { .. }
                | Overlay::Image { .. }
                | Overlay::Markdown(_)
                | Overlay::ConfirmDeleteWs { .. }
                | Overlay::ConfirmRemoveProject { .. }
                | Overlay::Auto(_),
                _,
            ) => Ctx::Dialog,
            (Overlay::None, Mode::Terminal) => Ctx::Terminal { app_cursor, esc_exits: self.esc_exits() },
            (Overlay::None, Mode::Scroll) => Ctx::Scroll,
            (Overlay::Help, _) => Ctx::Dialog,
            (Overlay::None, Mode::Navigation) => Ctx::Navigation,
        }
    }

    // ── input ────────────────────────────────────────────────────────────

    /// `app_cursor`: whether the active tab's program asked for
    /// application cursor keys (changes how arrows are encoded).
    pub fn on_key(&mut self, key: KeyEvent, app_cursor: bool) {
        let ctx = self.ctx(app_cursor);
        if let Some(action) = self.keys.handle(ctx, key) {
            self.apply(action);
        }
    }

    /// A click or wheel turn on something deck draws. Mouse input meant
    /// for the program in a tab never gets here (main forwards it).
    pub fn on_mouse(&mut self, target: Target, act: MouseAct) {
        if let Overlay::Palette(p) = &mut self.overlay {
            match (target, act) {
                (Target::PaletteEntry(i), MouseAct::Click) => p.select(i),
                (Target::PaletteEntry(i), MouseAct::DoubleClick) => {
                    p.select(i);
                    if let Some(item) = p.selected_entry().map(|e| e.item.clone()) {
                        self.overlay = Overlay::None;
                        self.pick(item);
                    }
                }
                (_, MouseAct::WheelUp) => p.select(p.selected.saturating_sub(1)),
                (_, MouseAct::WheelDown) => p.select(p.selected + 1),
                _ => {}
            }
            return;
        }
        if let Overlay::ModelPick { form, .. } = &mut self.overlay {
            match (target, act) {
                (Target::ModelEntry(i), MouseAct::Click | MouseAct::DoubleClick) => {
                    let form = form.take();
                    self.pick_model(i, form);
                }
                (_, MouseAct::Click | MouseAct::DoubleClick) => {
                    let form = form.take();
                    self.pick_model(self.commit_model, form);
                }
                _ => {}
            }
            return;
        }
        if matches!(self.overlay, Overlay::Commit(_)) {
            let click = matches!(act, MouseAct::Click | MouseAct::DoubleClick);
            match target {
                Target::CommitBox => return,
                Target::CommitButton if click => return self.dialog_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
                Target::CommitGenerate if click => {
                    return self.dialog_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL));
                }
                Target::CommitModel if click => return self.open_model_pick(),
                _ if click => self.leave_commit(),
                _ => return,
            }
        }
        if let Overlay::Markdown(v) = &mut self.overlay {
            match act {
                MouseAct::WheelUp => v.scroll_by(-3),
                MouseAct::WheelDown => v.scroll_by(3),
                _ => {}
            }
            return;
        }
        if self.overlay != Overlay::None {
            // Clicking anywhere closes the help, like any key.
            if matches!(self.overlay, Overlay::Help | Overlay::Image { .. }) && matches!(act, MouseAct::Click | MouseAct::DoubleClick) {
                self.overlay = Overlay::None;
            }
            return;
        }
        self.keys.pending = false;
        let wheel = match act {
            MouseAct::WheelUp => Some(-1),
            MouseAct::WheelDown => Some(1),
            _ => None,
        };
        match (target, wheel) {
            (Target::Sidebar | Target::Workspace(_) | Target::Project(_) | Target::ProjectRemove(_), Some(d)) => {
                if self.mode != Mode::Navigation {
                    return;
                }
                self.focus = Focus::Tree;
                self.move_vertical(d);
            }
            (
                Target::SidePanel
                | Target::SideView(_)
                | Target::SideEntry(_)
                | Target::ChangeAct(..)
                | Target::SectionAct(..)
                | Target::CommitBox
                | Target::CommitButton
                | Target::CommitGenerate
                | Target::CommitModel,
                Some(d),
            ) => self.side.move_cursor(d),
            (Target::CommitBox, None) => self.open_commit(),
            (Target::CommitButton, None) => {
                self.open_commit();
                if matches!(self.overlay, Overlay::Commit(_)) {
                    self.dialog_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
                }
            }
            (Target::CommitGenerate, None) => {
                self.open_commit();
                if matches!(self.overlay, Overlay::Commit(_)) {
                    self.dialog_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL));
                }
            }
            (Target::CommitModel, None) => self.open_model_pick(),
            (Target::ChangeAct(i, a), None) => {
                self.leave_tab_modes();
                self.focus = Focus::Side;
                self.side.changes_cursor = i;
                self.change_op(Some(i), a);
            }
            (Target::SectionAct(s, a), None) => self.section_op(s, a),
            (Target::ModelEntry(_), _) => {}
            (Target::RevealFiles, None) => {
                self.focus = Focus::Side;
                self.apply(Action::Reveal);
            }
            (Target::RevealFiles | Target::ImageArea | Target::MarkdownArea, _) => {}
            (Target::Tab(_), Some(d)) => self.cycle_tab(d),
            // The terminal's wheel is handled in main (history or program).
            (Target::Terminal, Some(_)) => {}
            (Target::Workspace(r), None) => {
                self.leave_tab_modes();
                self.focus = Focus::Tree;
                self.select_ws(r);
                if act == MouseAct::DoubleClick {
                    self.activate();
                }
            }
            (Target::ProjectRemove(i), None) => {
                self.leave_tab_modes();
                self.ask_remove_project(i);
            }
            (Target::Project(i), None) => {
                self.leave_tab_modes();
                if i < self.projects.len() {
                    self.focus = Focus::Tree;
                    self.set_row(Row::Project(i));
                    if act == MouseAct::Click {
                        self.set_collapsed(i, !self.projects[i].collapsed);
                    }
                }
            }
            (Target::Tab(i), None) => {
                if i < self.active_ws().tabs.len() {
                    let was = self.active_ws().active_tab;
                    if was != i {
                        self.leave_tab_modes();
                    }
                    self.select_tab(i);
                    if act == MouseAct::DoubleClick {
                        self.focus = Focus::Tree;
                        self.activate();
                    }
                }
            }
            (Target::Terminal, None) => match self.mode {
                Mode::Scroll => self.exit_scroll(true),
                Mode::Navigation => {
                    if self.active_tab().is_some_and(|t| t.status == TabStatus::Running) {
                        self.mode = Mode::Terminal;
                    }
                }
                Mode::Terminal => {}
            },
            (Target::SideView(v), None) => {
                self.leave_tab_modes();
                self.side.view = v;
                self.focus = Focus::Side;
            }
            (Target::SideEntry(i), None) => {
                self.leave_tab_modes();
                self.focus = Focus::Side;
                self.side.move_cursor(i as isize - self.side.cursor() as isize);
                let is_dir = self.side.view == SideView::Files && self.side.selected_file().is_some_and(|e| e.is_dir);
                // Folders open on one click; files and diffs on a double click.
                if is_dir || act == MouseAct::DoubleClick {
                    self.activate();
                }
            }
            (Target::Sidebar | Target::SidePanel, None) | (Target::PaletteEntry(_), _) => {}
        }
    }

    /// Clicking outside the terminal goes back to navigation.
    fn leave_tab_modes(&mut self) {
        match self.mode {
            Mode::Scroll => self.exit_scroll(false),
            Mode::Terminal => self.mode = Mode::Navigation,
            Mode::Navigation => {}
        }
        if self.mode == Mode::Terminal {
            self.mode = Mode::Navigation;
        }
    }

    pub fn on_paste(&mut self, text: &str, bracketed: bool) {
        if self.overlay != Overlay::None {
            return self.paste_into_dialog(text);
        }
        if self.mode == Mode::Navigation {
            // Files dropped on the window or pasted: into the files panel.
            let sources = crate::files::parse_paths(text);
            if !sources.is_empty() {
                let dest = self.paste_folder();
                self.effects.push(Effect::CopyFiles { sources, dest });
            }
            return;
        }
        if self.mode != Mode::Terminal {
            return;
        }
        let mut data = Vec::with_capacity(text.len() + 12);
        if bracketed {
            data.extend_from_slice(b"\x1b[200~");
        }
        data.extend_from_slice(text.as_bytes());
        if bracketed {
            data.extend_from_slice(b"\x1b[201~");
        }
        self.write_active(data);
    }

    /// Cmd+V in a dialog with a text field: type the text into it. Line
    /// breaks become spaces, except in the commit message. Dialogs without
    /// text (y/n confirmations…) ignore it, so a paste never answers them.
    fn paste_into_dialog(&mut self, text: &str) {
        let multiline = matches!(self.overlay, Overlay::Commit(_));
        let takes_text = multiline
            || matches!(
                self.overlay,
                Overlay::NewTab(_)
                    | Overlay::Rename { .. }
                    | Overlay::NewProject(_)
                    | Overlay::AddFolder(_)
                    | Overlay::NewWorkspace { .. }
                    | Overlay::Palette(_)
            );
        if !takes_text {
            return;
        }
        let text = text.trim_end_matches(['\n', '\r']);
        for c in text.chars() {
            let key = match c {
                '\r' => continue,
                '\n' if multiline => KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL),
                '\n' | '\t' => KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
                c if c.is_control() => continue,
                c => KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE),
            };
            self.on_key(key, false);
        }
    }

    pub fn on_tick(&mut self) {
        self.tick += 1;
        self.auto_tick();
        if let Some((_, at)) = &self.flash
            && self.tick.saturating_sub(*at) > FLASH_TICKS
        {
            self.flash = None;
        }
    }

    // ── daemon events ────────────────────────────────────────────────────

    /// What the daemon already runs (after the TUI reopens).
    pub fn on_sessions(&mut self, sessions: &[SessionInfo]) {
        for t in self.tabs_mut() {
            t.status = match sessions.iter().find(|s| s.id == t.id) {
                Some(SessionInfo { exited: Some(code), .. }) => TabStatus::Exited(*code),
                Some(_) => TabStatus::Running,
                None => TabStatus::NotStarted,
            };
        }
    }

    /// The daemon sent the tab's screen: its process exists.
    pub fn on_attached(&mut self, id: &str) {
        if let Some(t) = self.tab_mut(id)
            && t.status == TabStatus::NotStarted
        {
            t.status = TabStatus::Running;
        }
    }

    pub fn on_output(&mut self, id: &str) {
        let visible = self.active_tab().is_some_and(|t| t.id == id);
        let tick = self.tick;
        if let Some(t) = self.tab_mut(id) {
            t.last_output = Some(tick);
            if !visible {
                t.unseen = true;
            }
        }
    }

    pub fn on_exited(&mut self, id: &str, code: i32) {
        self.auto_exited(id, code);
        let visible = self.active_tab().is_some_and(|t| t.id == id);
        if visible && self.mode == Mode::Terminal {
            self.mode = Mode::Navigation;
        }
        // Editors and diffs close themselves when done, back to the panel.
        let transient = self
            .find_tab(id)
            .is_some_and(|(_, t)| matches!(t.kind, TabKind::Editor { .. } | TabKind::Diff { .. }));
        if transient && code == 0 {
            self.remove_tab(id);
            if visible && self.side_shown() {
                self.focus = Focus::Side;
            }
            self.effects.push(Effect::RefreshGit);
            return;
        }
        let mut lost = false;
        if let Some(t) = self.tab_mut(id) {
            t.status = TabStatus::Exited(code);
            t.activity = Activity::Idle;
            if !visible {
                t.unseen = true;
            }
            // A conversation that could not be resumed: start fresh next time.
            if t.resumed && code != 0 {
                t.session = None;
                lost = true;
            }
            t.resumed = false;
        }
        if lost {
            self.say(tr("couldn't resume the conversation; relaunching starts a new one", "no pude reanudar la conversación; al relanzar empieza una nueva"));
        }
    }

    /// An agent's hook reported (`quiet`: a catch-up list on connect, no
    /// notifications).
    pub fn on_agent(&mut self, id: &str, state: AgentState, session: Option<String>, quiet: bool) {
        let looking = self.mode == Mode::Terminal
            && self.overlay == Overlay::None
            && self.active_tab().is_some_and(|t| t.id == id);
        let Some((ws, tab)) = self.find_tab(id) else { return };
        let place = format!("{} · {}", tab.name, ws.branch());
        let notify = self.notify;
        let Some(t) = self.tab_mut(id) else { return };
        if session.is_some() {
            t.session = session;
        }
        let before = t.activity;
        t.activity = match state {
            AgentState::Idle => Activity::Idle,
            AgentState::Working => Activity::Working,
            AgentState::Waiting => Activity::WaitingInput,
            AgentState::Done => Activity::Done,
        };
        let news = match state {
            AgentState::Waiting => tr("needs you", "te necesita"),
            AgentState::Done => tr("finished", "terminó"),
            _ => return,
        };
        if quiet || before == t.activity || looking {
            return;
        }
        t.unseen = true;
        if notify {
            self.effects.push(Effect::Notify { text: format!("deck · {place}: {news}") });
        }
    }

    /// The daemon went away and was restarted: every process is gone.
    pub fn on_daemon_reset(&mut self) {
        self.mode = Mode::Navigation;
        for t in self.tabs_mut() {
            t.status = TabStatus::NotStarted;
        }
    }

    pub fn say(&mut self, msg: impl Into<String>) {
        self.flash = Some((msg.into(), self.tick));
    }

    // ── actions ──────────────────────────────────────────────────────────

    pub fn apply(&mut self, action: Action) {
        match action {
            Action::Up => self.move_vertical(-1),
            Action::Down => self.move_vertical(1),
            Action::PrevTab if self.in_file_tree() => self.side.collapse(),
            Action::PrevTab if self.focus == Focus::Side && self.side.view == SideView::History => self.side.history.collapse(),
            Action::NextTab if self.in_file_tree() => {
                if self.side.selected_file().is_some_and(|e| e.is_dir && !e.expanded) {
                    self.side.toggle_dir();
                }
            }
            Action::PrevTab if self.on_header() => {
                let p = self.project;
                self.set_collapsed(p, true);
            }
            Action::NextTab if self.on_header() => {
                let p = self.project;
                self.set_collapsed(p, false);
            }
            Action::PrevTab => self.switch_tab(|a| a.cycle_tab(-1)),
            Action::NextTab => self.switch_tab(|a| a.cycle_tab(1)),
            Action::EnterScroll(cmd) => {
                let Some(id) = self.active_tab().map(|t| t.id.clone()) else { return };
                if self.mode != Mode::Scroll {
                    self.scroll_back = self.mode;
                }
                self.mode = Mode::Scroll;
                self.effects.push(Effect::Scroll { id, cmd });
            }
            Action::Scroll(cmd) => {
                if let Some(id) = self.active_tab().map(|t| t.id.clone()) {
                    self.effects.push(Effect::Scroll { id, cmd });
                }
            }
            Action::ExitScroll { to_terminal } => self.exit_scroll(to_terminal),
            Action::Help => self.overlay = Overlay::Help,
            Action::Edit if self.focus == Focus::Side => self.edit_selected(),
            Action::Edit => self.say(tr("e opens the right panel's file in the editor (f/g)", "e abre en el editor el archivo del panel derecho (f/g)")),
            Action::GoTab(i) => {
                if i < self.active_ws().tabs.len() {
                    self.switch_tab(|a| a.select_tab(i));
                }
            }
            Action::Activate => self.activate(),
            Action::ExitTerminal => {
                self.mode = Mode::Navigation;
                // Leaving a file or diff goes back to the panel it came from.
                let from_panel =
                    self.active_tab().is_some_and(|t| matches!(t.kind, TabKind::Editor { .. } | TabKind::Diff { .. }));
                if from_panel && self.side_shown() {
                    self.focus = Focus::Side;
                }
            }
            Action::DeleteFile => self.ask_delete_file(),
            Action::Commit => self.open_commit(),
            Action::Stage => self.change_op(None, FileAct::Stage),
            Action::Unstage => self.change_op(None, FileAct::Unstage),
            Action::Discard => self.change_op(None, FileAct::Discard),
            Action::StageToggle if self.focus == Focus::Side && self.side.view == SideView::Files => {
                if let Some(e) = self.side.selected_file() {
                    self.effects.push(Effect::OpenDefault { rel: e.rel.clone() });
                }
            }
            Action::Reveal => {
                let rel = match self.side.view {
                    SideView::Files if self.focus == Focus::Side => self.side.selected_file().map(|e| e.rel.clone()),
                    _ => None,
                };
                self.effects.push(Effect::Reveal { rel: rel.unwrap_or_default() });
            }
            Action::StageToggle => {
                let staged = self.side.selected_change().is_some_and(|c| c.section == ChangeSection::Staged);
                self.change_op(None, if staged { FileAct::Unstage } else { FileAct::Stage });
            }
            Action::StageAll => {
                if let Some(root) = self.side.root.clone() {
                    self.effects.push(Effect::GitOp { root, op: GitOp::StageAll });
                }
            }
            Action::PickModel => self.open_model_pick(),
            Action::SendToPty(bytes) => self.write_active(bytes),
            Action::NewTab => self.overlay = Overlay::NewTab(NewTabForm::new(self.templates.clone())),
            Action::CloseTab => self.close_tab(),
            // On a project header, r renames the project.
            Action::RenameTab if self.on_header() => self.apply(Action::RenameProject),
            Action::RenameTab => {
                if let Some(t) = self.active_tab() {
                    self.overlay = Overlay::Rename { target: RenameTarget::Tab, input: TextInput::new(&t.name) };
                }
            }
            Action::RenameProject => {
                let p = self.project;
                if let Some(pr) = self.projects.get(p) {
                    self.overlay =
                        Overlay::Rename { target: RenameTarget::Project(p), input: TextInput::new(&pr.name) };
                }
            }
            Action::RenameFolder => {
                // The folder of the active workspace; on another project's
                // header, that project's first folder.
                let p = self.project;
                let folder = if self.active.project == p { self.active.folder } else { 0 };
                match self.projects.get(p).and_then(|pr| pr.folders.get(folder)) {
                    Some(fo) => {
                        self.overlay = Overlay::Rename {
                            target: RenameTarget::Folder { project: p, folder },
                            input: TextInput::new(&fo.name),
                        }
                    }
                    None => self.say(tr("this project has no folders", "este proyecto no tiene carpetas")),
                }
            }
            Action::DialogKey(key) => self.dialog_key(key),
            Action::NewProject => {
                self.overlay = Overlay::NewProject(NewProjectForm::new(PathInput::new(&self.start_dir())))
            }
            Action::NewWorkspace => {
                let folder = &self.projects[self.active.project].folders[self.active.folder];
                let base = folder
                    .workspaces
                    .iter()
                    .find(|w| w.kind == WorkspaceKind::Main)
                    .map(|w| w.name.clone())
                    .unwrap_or_else(|| "main".into());
                let repo = folder.repo_path.clone();
                self.overlay = Overlay::NewWorkspace {
                    form: NewWorkspaceForm::new(&base),
                    repo: repo.clone(),
                    folder: folder.name.clone(),
                };
                self.effects.push(Effect::LoadBranches { repo });
            }
            Action::DeleteWorkspace if self.on_header() => {
                let p = self.project;
                self.ask_remove_project(p);
            }
            Action::MoveProject(d) => {
                let p = self.project;
                self.move_project(p, d);
            }
            Action::SortProjects => self.sort_projects(),
            Action::RemoveProject => {
                let p = self.project;
                self.ask_remove_project(p);
            }
            Action::DeleteWorkspace => {
                let repo = self.projects[self.active.project].folders[self.active.folder].repo_path.clone();
                let ws = self.active_ws();
                if ws.kind == WorkspaceKind::Main {
                    self.say(tr("the main checkout can't be deleted; X is for worktrees", "el checkout principal no se borra; X es para worktrees"));
                } else {
                    let path = ws.path.clone();
                    self.effects.push(Effect::CheckWorkspace { repo, path });
                }
            }
            Action::AddFolder => self.overlay = Overlay::AddFolder(PathInput::new(&self.start_dir())),
            Action::Commands => self.effects.push(Effect::LoadCommands),
            Action::Palette => self.effects.push(Effect::LoadPalette),
            Action::SaveCommand => self.save_command(),
            Action::ShowSide(view) => {
                self.layout.side_visible = true;
                self.layout.zen = false;
                if view == SideView::History {
                    // Asked for again: read it fresh.
                    self.side.history.reset(self.side.root.as_deref());
                }
                self.side.view = view;
                self.focus = Focus::Side;
            }
            Action::FocusCycle => {
                self.focus = match self.focus {
                    Focus::Tree if self.side_shown() => Focus::Side,
                    _ => Focus::Tree,
                };
            }
            Action::ToggleSide => {
                self.layout.side_visible = !self.layout.side_visible;
                if !self.side_shown() {
                    self.focus = Focus::Tree;
                }
            }
            Action::ToggleZen => {
                self.layout.zen = !self.layout.zen;
                if self.layout.zen {
                    self.focus = Focus::Tree;
                }
            }
            Action::Quit => match self.alive_count() {
                0 => self.quit = Some(QuitKind::Detach),
                alive => self.overlay = Overlay::Quit { alive },
            },
            Action::Detach => {
                self.overlay = Overlay::None;
                self.quit = Some(QuitKind::Detach);
            }
            Action::KillAll => {
                self.overlay = Overlay::None;
                self.quit = Some(QuitKind::KillAll);
            }
            Action::CancelQuit => self.overlay = Overlay::None,
            Action::Automation(pane) => self.open_automation(pane),
            Action::RunBot(id) => {
                self.run_bot_now(&id);
            }
        }
    }

    fn dialog_key(&mut self, key: KeyEvent) {
        match std::mem::replace(&mut self.overlay, Overlay::None) {
            Overlay::NewTab(mut form) => match form.handle(&key) {
                Outcome::Continue => self.overlay = Overlay::NewTab(form),
                Outcome::Cancel => {}
                Outcome::Submit(new) => self.create_tab(new),
            },
            Overlay::Rename { target, mut input } => match dialog::handle_text(&mut input, &key) {
                Outcome::Continue => self.overlay = Overlay::Rename { target, input },
                Outcome::Cancel => {}
                Outcome::Submit(name) => self.rename(target, name),
            },
            Overlay::ConfirmClose { id, name } => match key.code {
                KeyCode::Char('y') | KeyCode::Char('s') | KeyCode::Enter => self.remove_tab(&id),
                KeyCode::Char('n') | KeyCode::Esc => {}
                _ => self.overlay = Overlay::ConfirmClose { id, name },
            },
            Overlay::NewProject(mut form) => match form.handle(&key) {
                Outcome::Continue => self.overlay = Overlay::NewProject(form),
                Outcome::Cancel => {}
                Outcome::Submit((name, path)) => self.effects.push(Effect::NewProject { name, path }),
            },
            Overlay::AddFolder(mut input) => match dialog::handle_path(&mut input, &key) {
                Outcome::Continue => self.overlay = Overlay::AddFolder(input),
                Outcome::Cancel => {}
                Outcome::Submit(path) => self.effects.push(Effect::AddFolder { path }),
            },
            Overlay::ModelPick { mut selected, form } => {
                let n = self.commit_models.len();
                match key.code {
                    KeyCode::Up | KeyCode::Char('k') => selected = selected.saturating_sub(1),
                    KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => selected = (selected + 1).min(n.saturating_sub(1)),
                    KeyCode::Enter => return self.pick_model(selected, form),
                    KeyCode::Esc => return self.pick_model(self.commit_model, form),
                    _ => {}
                }
                self.overlay = Overlay::ModelPick { selected, form };
            }
            Overlay::ConfirmDiscard { path, section, mark } => match key.code {
                KeyCode::Char('y') | KeyCode::Enter => {
                    if let Some(root) = self.side.root.clone() {
                        self.effects.push(Effect::GitOp { root, op: GitOp::Discard { path, section, mark } });
                    }
                }
                KeyCode::Char('n') | KeyCode::Esc => {}
                _ => self.overlay = Overlay::ConfirmDiscard { path, section, mark },
            },
            Overlay::Commit(mut form) => {
                if let Some((staged, total)) = self.change_counts() {
                    if staged != form.staged {
                        form.all = staged == 0;
                    }
                    (form.staged, form.total) = (staged, total);
                }
                let out = form.handle(&key);
                self.commit_model = form.model;
                self.commit_draft = form.message.clone();
                let root = self.side.root.clone();
                match (out, root) {
                    (CommitOutcome::Cancel, _) => return,
                    (CommitOutcome::Generate, Some(root)) => self.effects.push(Effect::GenerateCommit {
                        root,
                        all: form.all,
                        run: self.commit_models[form.model].run.clone(),
                        id: form.generation,
                    }),
                    (CommitOutcome::Commit(message), Some(root)) => {
                        self.effects.push(Effect::Commit { root, message, all: form.all })
                    }
                    _ => {}
                }
                self.overlay = Overlay::Commit(form);
            }
            Overlay::ConfirmTrash { rel, is_dir } => match key.code {
                KeyCode::Char('y') | KeyCode::Enter => self.effects.push(Effect::Trash { rel }),
                KeyCode::Char('n') | KeyCode::Esc => {}
                _ => self.overlay = Overlay::ConfirmTrash { rel, is_dir },
            },
            Overlay::Palette(mut p) => match p.handle(&key) {
                palette::Outcome::Continue => self.overlay = Overlay::Palette(p),
                palette::Outcome::Cancel => {}
                palette::Outcome::Pick(item) => self.pick(item),
            },
            Overlay::Commands { list, mut selected } => {
                let pick = match key.code {
                    KeyCode::Esc => return,
                    KeyCode::Enter => Some(selected),
                    KeyCode::Up | KeyCode::Char('k') => {
                        selected = selected.saturating_sub(1);
                        None
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        selected = (selected + 1).min(list.len().saturating_sub(1));
                        None
                    }
                    KeyCode::Char(c) => command_by_key(&list, c),
                    _ => None,
                };
                match pick.and_then(|i| list.get(i)) {
                    Some(cmd) => self.create_tab(NewTab {
                        name: cmd.name.clone(),
                        kind: TabKind::Command,
                        launch: cmd.launch(),
                    }),
                    None => self.overlay = Overlay::Commands { list, selected },
                }
            }
            Overlay::NewWorkspace { mut form, repo, folder } => match form.handle(&key) {
                Outcome::Continue => self.overlay = Overlay::NewWorkspace { form, repo, folder },
                Outcome::Cancel => {}
                Outcome::Submit((branch, base)) => {
                    self.say(trf!("creating worktree {branch}…", "creando worktree {branch}…"));
                    self.effects.push(Effect::CreateWorkspace { repo, branch, base });
                }
            },
            Overlay::ConfirmRemoveProject { index, alive } => match key.code {
                KeyCode::Char('y') | KeyCode::Enter => self.remove_project(index),
                KeyCode::Char('n') | KeyCode::Esc => {}
                _ => self.overlay = Overlay::ConfirmRemoveProject { index, alive },
            },
            Overlay::ConfirmDeleteWs { repo, path, branch, delete_branch, missing } => match key.code {
                KeyCode::Char('y') => {
                    let branch = delete_branch.then_some(branch);
                    self.effects.push(Effect::RemoveWorkspace { repo, path, branch });
                }
                KeyCode::Char('b') if !missing => {
                    self.overlay =
                        Overlay::ConfirmDeleteWs { repo, path, branch, delete_branch: !delete_branch, missing }
                }
                KeyCode::Char('n') | KeyCode::Esc => {}
                _ => self.overlay = Overlay::ConfirmDeleteWs { repo, path, branch, delete_branch, missing },
            },
            Overlay::Relaunch { count } => match key.code {
                KeyCode::Char('y') | KeyCode::Char('s') | KeyCode::Enter => {
                    let active = self.active_tab().map(|t| t.id.clone());
                    let ids: Vec<String> = self
                        .tabs()
                        .filter(|t| t.status == TabStatus::NotStarted && Some(&t.id) != active.as_ref())
                        .map(|t| t.id.clone())
                        .collect();
                    self.effects.extend(ids.into_iter().map(|id| Effect::Start { id }));
                }
                KeyCode::Char('n') | KeyCode::Esc => {}
                _ => self.overlay = Overlay::Relaunch { count },
            },
            Overlay::Help => {}
            Overlay::Markdown(mut v) => {
                let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
                let page = v.page();
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => return,
                    KeyCode::Char('e') => {
                        let launch = self.editor_launch(&v.rel);
                        self.open_tab(TabKind::Editor { file: v.rel }, launch);
                        return;
                    }
                    KeyCode::Char('o') => self.effects.push(Effect::Reveal { rel: v.rel.clone() }),
                    KeyCode::Char('c') | KeyCode::Tab | KeyCode::BackTab => v.code = !v.code,
                    KeyCode::Char('u') if ctrl => v.scroll_by(-page / 2),
                    KeyCode::Char('d') if ctrl => v.scroll_by(page / 2),
                    KeyCode::Up | KeyCode::Char('k') => v.scroll_by(-1),
                    KeyCode::Down | KeyCode::Char('j') | KeyCode::Enter => v.scroll_by(1),
                    KeyCode::PageUp | KeyCode::Char('b') => v.scroll_by(-page),
                    KeyCode::PageDown | KeyCode::Char(' ') => v.scroll_by(page),
                    KeyCode::Home | KeyCode::Char('g') => v.scroll = 0,
                    KeyCode::End | KeyCode::Char('G') => v.scroll_by(isize::MAX),
                    _ => {}
                }
                self.overlay = Overlay::Markdown(v);
            }
            Overlay::Auto(s) => self.auto_key(s, key),
            Overlay::Image { rel } => match key.code {
                KeyCode::Char(' ') => self.effects.push(Effect::OpenDefault { rel }),
                KeyCode::Char('o') => self.effects.push(Effect::Reveal { rel }),
                KeyCode::Char('e') => {
                    let launch = self.editor_launch(&rel);
                    self.open_tab(TabKind::Editor { file: rel }, launch);
                }
                _ => {}
            },
            other => self.overlay = other,
        }
    }

    /// Files and saved commands arrived (from `LoadPalette`): show it.
    pub fn open_palette(&mut self, files: Vec<PathBuf>, commands: Vec<SavedCommand>) {
        self.keys.pending = false;
        self.overlay = Overlay::Palette(Box::new(Palette::new(self.palette_entries(files, commands))));
    }

    fn palette_entries(&self, files: Vec<PathBuf>, commands: Vec<SavedCommand>) -> Vec<Entry> {
        let mut out = Vec::new();
        // The shown project first, then the others.
        let order = std::iter::once(self.project).chain((0..self.projects.len()).filter(|&i| i != self.project));
        let mut places = Vec::new();
        for pi in order {
            for r in self.projects[pi].workspaces(pi) {
                let (p, f, w) = (&self.projects[pi], &self.projects[pi].folders[r.folder], self.workspace(r));
                let place = format!("{} › {} › {}", p.name, f.name, w.branch());
                for (i, t) in w.tabs.iter().enumerate() {
                    let status = match t.status {
                        TabStatus::Running => tr("running", "vivo"),
                        TabStatus::Exited(_) => tr("exited", "terminó"),
                        TabStatus::NotStarted => tr("stopped", "parado"),
                    };
                    out.push(Entry {
                        item: Item::Tab { ws: r, index: i },
                        kind: Kind::Tab,
                        label: format!("{} · {}", t.name, w.branch()),
                        detail: format!("{} › {} · {status}", p.name, f.name),
                    });
                }
                let n = w.tabs.len();
                places.push(Entry {
                    item: Item::Workspace(r),
                    kind: Kind::Workspace,
                    label: place,
                    detail: format!("{n} tab{}", if n == 1 { "" } else { "s" }),
                });
            }
        }
        out.extend(places);
        out.extend(commands.into_iter().map(|c| Entry {
            label: c.name.clone(),
            detail: c.run.clone(),
            kind: Kind::Command,
            item: Item::Command(c),
        }));
        out.extend(self.templates.iter().enumerate().map(|(i, t)| Entry {
            item: Item::Template(i),
            kind: Kind::Template,
            label: trf!("new tab: {}", "nueva tab: {}", t.label),
            detail: match &t.launch {
                Launch::Shell => "$SHELL".into(),
                Launch::Program { command, args } => std::iter::once(command.as_str())
                    .chain(args.iter().map(String::as_str))
                    .collect::<Vec<_>>()
                    .join(" "),
                Launch::ShellCommand { line, .. } => line.clone(),
            },
        }));
        out.extend(PALETTE_ACTIONS.iter().map(|(en, es, key, action)| Entry {
            item: Item::Action(action.clone()),
            kind: Kind::Action,
            label: tr(en, es).into(),
            detail: (*key).into(),
        }));
        out.extend(self.bot_entries());
        let editor = self.editor.clone();
        out.extend(files.into_iter().map(|f| Entry {
            label: f.to_string_lossy().into_owned(),
            item: Item::File(f),
            kind: Kind::File,
            detail: editor.clone(),
        }));
        out
    }

    fn pick(&mut self, item: Item) {
        match item {
            Item::Workspace(r) => self.go_to(r),
            Item::Tab { ws, index } => {
                self.go_to(ws);
                self.select_tab(index);
                self.focus = Focus::Tree;
                self.activate();
            }
            Item::File(rel) => {
                let launch = self.editor_launch(&rel);
                self.open_tab(TabKind::Editor { file: rel }, launch);
            }
            Item::Command(c) => {
                self.create_tab(NewTab { name: c.name.clone(), kind: TabKind::Command, launch: c.launch() })
            }
            Item::Template(i) => {
                if let Some(t) = self.templates.get(i).cloned() {
                    self.create_tab(NewTab { name: t.label, kind: t.kind, launch: t.launch });
                }
            }
            Item::Action(a) => self.apply(a),
        }
    }

    /// Show a workspace, switching project if needed.
    fn go_to(&mut self, r: WsRef) {
        if self.mode == Mode::Scroll {
            self.exit_scroll(false);
        }
        self.mode = Mode::Navigation;
        self.select_ws(r);
    }

    /// Saved commands for the active workspace arrived (from `LoadCommands`).
    pub fn open_commands(&mut self, list: Vec<SavedCommand>) {
        if list.is_empty() {
            self.say(tr("no saved commands: s saves the current tab, or edit config.toml", "no hay comandos guardados: s guarda la tab actual, o edita config.toml"));
        } else {
            self.overlay = Overlay::Commands { list, selected: 0 };
        }
    }

    /// After the daemon reports its sessions: offer to start restored tabs
    /// that have no process.
    pub fn offer_relaunch(&mut self) {
        // The visible tab starts by itself; do not count it.
        let active = self.active_tab().map(|t| t.id.clone());
        let count = self
            .tabs()
            .filter(|t| t.status == TabStatus::NotStarted && Some(&t.id) != active.as_ref())
            .count();
        if count > 0 && self.overlay == Overlay::None {
            self.overlay = Overlay::Relaunch { count };
        }
    }

    fn exit_scroll(&mut self, to_terminal: bool) {
        if self.mode != Mode::Scroll {
            return;
        }
        let running = self.active_tab().is_some_and(|t| t.status == TabStatus::Running);
        self.mode = if to_terminal && running { Mode::Terminal } else { self.scroll_back };
        if let Some(id) = self.active_tab().map(|t| t.id.clone()) {
            self.effects.push(Effect::Scroll { id, cmd: ScrollCmd::Bottom });
        }
    }

    /// The tab has no history to read (empty, or a full-screen program).
    pub fn scroll_unavailable(&mut self, alternate: bool) {
        if self.mode == Mode::Scroll {
            self.mode = self.scroll_back;
        }
        self.say(if alternate {
            tr("full screen (vim, less…): use the program's own scroll", "pantalla completa (vim, less…): usa el scroll del propio programa")
        } else {
            tr("no history in this tab yet", "todavía no hay historial en esta tab")
        });
    }

    /// A worktree was created for the folder at `repo`: show it.
    pub fn workspace_created(&mut self, repo: &Path, ws: Workspace) {
        let found = self.projects.iter().enumerate().find_map(|(pi, p)| {
            p.folders.iter().position(|f| f.repo_path == repo).map(|fi| (pi, fi))
        });
        let Some((pi, fi)) = found else { return };
        let name = ws.name.clone();
        self.projects[pi].folders[fi].workspaces.push(ws);
        let wi = self.projects[pi].folders[fi].workspaces.len() - 1;
        let target = WsRef { project: pi, folder: fi, workspace: wi };
        if let Some(i) = self.projects[pi].workspaces(pi).iter().position(|r| *r == target) {
            self.projects[pi].selected = i;
        }
        self.show_project(pi);
        self.say(trf!("workspace {name} ready", "workspace {name} listo"));
    }

    /// Result of looking for uncommitted changes before deleting.
    pub fn confirm_delete_ws(&mut self, repo: PathBuf, path: PathBuf, changes: Result<Vec<String>, String>) {
        let Some(ws) = self.workspace_at(&path) else { return };
        let branch = ws.branch().to_string();
        let missing = !path.exists();
        match changes {
            _ if missing => {}
            Ok(c) if !c.is_empty() => {
                let first = c[0].get(3..).unwrap_or(&c[0]).to_string();
                self.say(trf!("{branch} has {} uncommitted change(s) ({first}…): not deleting it", "{branch} tiene {} cambio(s) sin commit ({first}…): no lo borro", c.len()));
                return;
            }
            Ok(_) => {}
            Err(e) => {
                self.say(trf!("couldn't read the changes of {branch}: {e}", "no pude ver los cambios de {branch}: {e}"));
                return;
            }
        }
        self.overlay = Overlay::ConfirmDeleteWs { repo, path, branch, delete_branch: false, missing };
    }

    /// The worktree at `path` is gone: kill its tabs and drop it.
    pub fn workspace_removed(&mut self, path: &Path) {
        for p in &mut self.projects {
            for f in &mut p.folders {
                if let Some(i) = f.workspaces.iter().position(|w| w.path == path) {
                    let ws = f.workspaces.remove(i);
                    self.effects.extend(ws.tabs.into_iter().map(|t| Effect::Kill { id: t.id }));
                }
            }
        }
        self.show_project(self.project);
        if self.mode == Mode::Terminal && self.active_tab().is_none() {
            self.mode = Mode::Navigation;
        }
    }

    fn workspace_at(&self, path: &Path) -> Option<&Workspace> {
        self.projects.iter().flat_map(|p| &p.folders).flat_map(|f| &f.workspaces).find(|w| w.path == path)
    }

    pub fn add_project(&mut self, name: String, folder: Folder) {
        self.projects.push(Project { name, folders: vec![folder], selected: 0, collapsed: false, icon: None, color: None, group: None });
        self.show_project(self.projects.len() - 1);
    }

    pub fn add_folder(&mut self, folder: Folder) {
        let p = &mut self.projects[self.project];
        if p.folders.iter().any(|f| f.repo_path == folder.repo_path) {
            self.say(tr("that folder is already in the project", "esa carpeta ya está en el proyecto"));
            return;
        }
        p.folders.push(folder);
        let last = self.sidebar_workspaces().len() - 1;
        self.projects[self.project].selected = last;
        self.show_project(self.project);
    }

    fn save_command(&mut self) {
        let Some(t) = self.active_tab() else { return };
        let run = match &t.launch {
            Launch::ShellCommand { line, .. } => line.clone(),
            Launch::Program { command, args } => {
                std::iter::once(command.as_str()).chain(args.iter().map(String::as_str)).collect::<Vec<_>>().join(" ")
            }
            Launch::Shell => {
                self.say(tr("a shell can't be saved as a command; create a tab with \"command…\"", "una shell no se guarda como comando; crea una tab con \"comando…\""));
                return;
            }
        };
        let name = t.name.clone();
        self.effects.push(Effect::SaveCommand { name, run });
    }

    fn create_tab(&mut self, new: NewTab) {
        let a = self.active;
        self.next_id += 1;
        let ws = self.workspace(a);
        let name = unique_name(ws, &new.name);
        let id = format!("{}#{}-{:x}", ws.path.display(), name, self.next_id);
        let ws = self.workspace_mut(a);
        ws.tabs.push(Tab {
            id,
            name,
            kind: new.kind,
            launch: new.launch,
            status: TabStatus::NotStarted,
            activity: Activity::Idle,
            unseen: false,
            last_output: None,
            session: None,
            resumed: false,
        });
        ws.active_tab = ws.tabs.len() - 1;
        self.mode = Mode::Terminal;
    }

    fn close_tab(&mut self) {
        let Some(t) = self.active_tab() else { return };
        if t.status == TabStatus::Running {
            self.overlay = Overlay::ConfirmClose { id: t.id.clone(), name: t.name.clone() };
        } else {
            let id = t.id.clone();
            self.remove_tab(&id);
        }
    }

    fn remove_tab(&mut self, id: &str) {
        for p in &mut self.projects {
            for f in &mut p.folders {
                for w in &mut f.workspaces {
                    if let Some(i) = w.tabs.iter().position(|t| t.id == id) {
                        w.tabs.remove(i);
                        if w.active_tab >= i && w.active_tab > 0 {
                            w.active_tab -= 1;
                        }
                    }
                }
            }
        }
        self.effects.push(Effect::Kill { id: id.to_string() });
        self.mark_seen();
    }

    fn write_active(&mut self, data: Vec<u8>) {
        if let Some(t) = self.active_tab()
            && t.status == TabStatus::Running
        {
            let id = t.id.clone();
            self.effects.push(Effect::Write { id, data });
        }
    }

    fn move_vertical(&mut self, delta: isize) {
        match self.focus {
            Focus::Side => self.side.move_cursor(delta),
            Focus::Tree => {
                let rows = self.sidebar_rows();
                let cur = self.sidebar_row();
                let i = rows.iter().position(|r| *r == cur).unwrap_or(0);
                let next = (i as isize + delta).clamp(0, rows.len() as isize - 1) as usize;
                self.set_row(rows[next]);
            }
        }
    }

    /// Show the next/previous project (tests use it to move around).
    #[cfg(test)]
    pub fn cycle_project(&mut self, delta: isize) {
        let n = self.projects.len() as isize;
        let next = (self.project as isize + delta).rem_euclid(n) as usize;
        self.show_project(next);
    }

    /// Show project `i` in the sidebar and activate its remembered workspace
    /// (a project without workspaces keeps the current one active).
    fn show_project(&mut self, i: usize) {
        let list = self.projects[i].workspaces(i);
        if list.is_empty() {
            self.set_row(Row::Project(i));
            return;
        }
        let r = list[self.projects[i].selected.min(list.len() - 1)];
        self.select_ws(r);
    }

    fn on_header(&self) -> bool {
        self.focus == Focus::Tree && self.header.is_some()
    }

    fn activate(&mut self) {
        if let (Focus::Tree, Some(p)) = (self.focus, self.header) {
            self.set_collapsed(p, !self.projects[p].collapsed);
            return;
        }
        if self.focus == Focus::Side {
            match self.side.view {
                SideView::Files => {
                    if !self.side.toggle_dir() {
                        self.open_selected_file();
                    }
                }
                SideView::Changes => self.diff_selected(),
                SideView::History => self.history_activate(),
            }
            return;
        }
        match self.active_tab().map(|t| (t.id.clone(), t.status)) {
            None => self.apply(Action::NewTab),
            Some((id, TabStatus::Exited(_))) => {
                if let Some(t) = self.tab_mut(&id) {
                    t.status = TabStatus::NotStarted;
                }
                self.effects.push(Effect::Respawn { id });
                self.mode = Mode::Terminal;
            }
            Some(_) => self.mode = Mode::Terminal,
        }
    }

    /// Staged files and all changed files (a file both staged and
    /// modified counts once).
    fn change_counts(&self) -> Option<(usize, usize)> {
        let changes = match &self.side.git {
            Some(Ok(s)) => &s.changes,
            _ => return None,
        };
        let staged = changes.iter().filter(|c| c.section == ChangeSection::Staged).count();
        let total = changes.iter().map(|c| &c.path).collect::<std::collections::HashSet<_>>().len();
        Some((staged, total))
    }

    /// + / − / ↺ on change `i` (None: the selected one).
    fn change_op(&mut self, i: Option<usize>, act: FileAct) {
        if i.is_none() && !(self.focus == Focus::Side && self.side.view == SideView::Changes) {
            return self.say(tr("that works in the changes panel (g)", "eso va en el panel de cambios (g)"));
        }
        let i = i.unwrap_or(self.side.changes_cursor);
        let (Some(c), Some(root)) = (self.side.changes().get(i).cloned(), self.side.root.clone()) else { return };
        let staged = c.section == ChangeSection::Staged;
        let op = match act {
            FileAct::Stage if staged => return self.say(tr("already staged", "ya está en stage")),
            FileAct::Unstage if !staged => return self.say(tr("not staged", "no está en stage")),
            FileAct::Stage => GitOp::Stage(vec![c.path]),
            FileAct::Unstage => GitOp::Unstage(vec![c.path]),
            FileAct::Discard => {
                self.overlay = Overlay::ConfirmDiscard { path: c.path, section: c.section, mark: c.mark };
                return;
            }
        };
        self.effects.push(Effect::GitOp { root, op });
    }

    /// + / − on a section header: every file in it.
    fn section_op(&mut self, section: ChangeSection, act: FileAct) {
        let Some(root) = self.side.root.clone() else { return };
        let paths: Vec<String> =
            self.side.changes().iter().filter(|c| c.section == section).map(|c| c.path.clone()).collect();
        let op = match act {
            FileAct::Stage => GitOp::Stage(paths),
            FileAct::Unstage if section == ChangeSection::Staged => GitOp::UnstageAll,
            FileAct::Unstage => GitOp::Unstage(paths),
            FileAct::Discard => return,
        };
        self.effects.push(Effect::GitOp { root, op });
    }

    /// A stage / unstage / discard finished (from `GitOp`).
    pub fn git_done(&mut self, result: Result<String, String>) {
        self.effects.push(Effect::RefreshGit);
        match result {
            Ok(msg) if msg.is_empty() => {}
            Ok(msg) | Err(msg) => self.say(msg),
        }
    }

    fn open_model_pick(&mut self) {
        if self.commit_models.is_empty() {
            return self.say(tr("no models: install claude or add [[commit_model]] to config.toml", "no hay modelos: instala claude o añade [[commit_model]] a config.toml"));
        }
        let form = match std::mem::replace(&mut self.overlay, Overlay::None) {
            Overlay::Commit(f) => Some(f),
            Overlay::ModelPick { form, .. } => form,
            other => {
                self.overlay = other;
                None
            }
        };
        self.keys.pending = false;
        self.overlay = Overlay::ModelPick { selected: self.commit_model, form };
    }

    fn pick_model(&mut self, i: usize, form: Option<Box<CommitForm>>) {
        self.commit_model = i.min(self.commit_models.len().saturating_sub(1));
        self.overlay = match form {
            Some(mut f) => {
                f.model = self.commit_model;
                Overlay::Commit(f)
            }
            None => Overlay::None,
        };
    }

    /// Move project `p` one place up or down; the cursor goes with it.
    fn move_project(&mut self, p: usize, d: isize) {
        let Some(q) = p.checked_add_signed(d).filter(|q| *q < self.projects.len()) else { return };
        if p >= self.projects.len() {
            return;
        }
        self.projects.swap(p, q);
        self.reindex(|i| if i == p { q } else if i == q { p } else { i });
    }

    /// Order projects by name (case-insensitive), keeping the cursor on
    /// the same project.
    fn sort_projects(&mut self) {
        let mut order: Vec<usize> = (0..self.projects.len()).collect();
        order.sort_by_key(|i| self.projects[*i].name.to_lowercase());
        let mut new_index = vec![0; order.len()];
        for (new, old) in order.iter().enumerate() {
            new_index[*old] = new;
        }
        let mut old: Vec<Option<Project>> = std::mem::take(&mut self.projects).into_iter().map(Some).collect();
        self.projects = order.iter().map(|i| old[*i].take().expect("each index once")).collect();
        self.reindex(|i| new_index[i]);
        self.say(tr("projects sorted by name", "proyectos ordenados por nombre"));
    }

    /// Projects moved: point the cursor, the shown workspace and the folded
    /// header at their new places.
    fn reindex(&mut self, to: impl Fn(usize) -> usize) {
        self.active.project = to(self.active.project);
        self.project = to(self.project);
        self.header = self.header.map(&to);
    }

    fn ask_remove_project(&mut self, p: usize) {
        if p >= self.projects.len() {
            return;
        }
        if self.projects.len() == 1 {
            return self.say(tr("it's the only project: create another before removing it (p)", "es el único proyecto: crea otro antes de quitarlo (p)"));
        }
        let alive = self.projects[p]
            .folders
            .iter()
            .flat_map(|f| &f.workspaces)
            .flat_map(|w| &w.tabs)
            .filter(|t| t.status == TabStatus::Running)
            .count();
        self.keys.pending = false;
        self.overlay = Overlay::ConfirmRemoveProject { index: p, alive };
    }

    /// Forget project `p` and stop its processes. Nothing on disk changes.
    fn remove_project(&mut self, p: usize) {
        if p >= self.projects.len() || self.projects.len() == 1 {
            return;
        }
        if self.mode != Mode::Navigation {
            self.leave_tab_modes();
        }
        let gone = self.projects.remove(p);
        let ids = gone.folders.into_iter().flat_map(|f| f.workspaces).flat_map(|w| w.tabs).map(|t| t.id);
        self.effects.extend(ids.map(|id| Effect::Kill { id }));
        let shift = |i: usize| if i > p { i - 1 } else { i };
        self.header = None;
        if self.active.project == p {
            // Show the neighbour; one without workspaces keeps the cursor on its header.
            let next = p.min(self.projects.len() - 1);
            match self.projects[next].workspaces(next).first() {
                Some(_) => self.show_project(next),
                None => {
                    self.project = next;
                    self.header = Some(next);
                }
            }
        } else {
            self.active.project = shift(self.active.project);
            self.project = self.active.project;
        }
        self.say(trf!("project {} removed from deck (its folders stay on disk)", "proyecto {} quitado de deck (sus carpetas siguen en el disco)", gone.name));
    }

    /// Stop editing the commit message (the draft stays).
    fn leave_commit(&mut self) {
        if let Overlay::Commit(f) = &self.overlay
            && f.busy.is_none()
        {
            self.commit_draft = f.message.clone();
            self.overlay = Overlay::None;
        }
    }

    fn open_commit(&mut self) {
        if matches!(self.overlay, Overlay::Commit(_)) {
            return;
        }
        self.layout.side_visible = true;
        self.layout.zen = false;
        self.side.view = SideView::Changes;
        self.focus = Focus::Side;
        let changes = match &self.side.git {
            Some(Ok(s)) => &s.changes,
            Some(Err(e)) => return self.say(trf!("no git here: {e}", "sin git aquí: {e}")),
            None => return self.say(tr("reading git… try again", "leyendo git… prueba otra vez")),
        };
        if changes.is_empty() {
            return self.say(tr("nothing to commit", "no hay cambios que commitear"));
        }
        if changes.iter().any(|c| c.section == ChangeSection::Conflicts) {
            return self.say(tr("there are conflicts: resolve them before committing", "hay conflictos: resuélvelos antes de hacer commit"));
        }
        let (staged, total) = self.change_counts().unwrap_or_default();
        let models = self.commit_models.iter().map(|m| m.name.clone()).collect();
        self.keys.pending = false;
        let mut form = CommitForm::new(models, self.commit_model, staged, total);
        form.message = self.commit_draft.clone();
        self.overlay = Overlay::Commit(Box::new(form));
    }

    /// A model answered (from `GenerateCommit`); stale answers are dropped.
    pub fn commit_generated(&mut self, id: u64, result: Result<String, String>) {
        if let Overlay::Commit(f) = &mut self.overlay
            && f.generation == id
            && f.busy == Some(Busy::Generating)
        {
            f.busy = None;
            match result {
                Ok(m) => f.message.set(&m),
                Err(e) => f.error = Some(e),
            }
        }
    }

    /// `git commit` finished (from `Commit`).
    pub fn committed(&mut self, result: Result<String, String>) {
        self.effects.push(Effect::RefreshGit);
        match result {
            Ok(done) => {
                if matches!(&self.overlay, Overlay::Commit(f) if f.busy == Some(Busy::Committing)) {
                    self.overlay = Overlay::None;
                }
                self.commit_draft = TextInput::default();
                self.side.history.reset(self.side.root.as_deref());
                self.say(format!("commit {done}"));
            }
            Err(e) => match &mut self.overlay {
                Overlay::Commit(f) => {
                    f.busy = None;
                    f.error = Some(e);
                }
                _ => self.say(e),
            },
        }
    }

    /// Where folder pickers start: the folder holding the active repo
    /// (its siblings are likely candidates), as `~/…/`.
    fn start_dir(&self) -> String {
        let repo = &self.projects[self.active.project].folders.get(self.active.folder).map(|f| f.repo_path.clone());
        let parent = repo.as_ref().and_then(|r| crate::state::expand_home(r).parent().map(Path::to_path_buf));
        let Some(dir) = parent else { return "~/".into() };
        let home = std::env::var_os("HOME").map(PathBuf::from);
        match home.and_then(|h| dir.strip_prefix(&h).ok().map(Path::to_path_buf)) {
            Some(rel) if rel.as_os_str().is_empty() => "~/".into(),
            Some(rel) => format!("~/{}/", rel.display()),
            None => format!("{}/", dir.display()),
        }
    }

    fn ask_delete_file(&mut self) {
        if self.focus != Focus::Side {
            self.say(tr("Del deletes the file selected in the right panel (f or g to go there)", "Supr borra el archivo marcado en el panel derecho (f o g para ir)"));
            return;
        }
        let target = match self.side.view {
            SideView::Files => self.side.selected_file().map(|e| (e.rel.clone(), e.is_dir)),
            // In the changes list Supr discards (new files go to the Trash).
            SideView::Changes => return self.change_op(None, FileAct::Discard),
            SideView::History => return,
        };
        if let Some((rel, is_dir)) = target {
            self.overlay = Overlay::ConfirmTrash { rel, is_dir };
        }
    }

    /// Does Esc alone leave the visible tab?
    pub fn esc_exits(&self) -> bool {
        match self.keys.esc {
            EscMode::Exit => true,
            EscMode::Program => false,
            // Agents (claude, codex…): Esc leaves; prefix + Esc interrupts them.
            // Shells: Esc leaves unless a full-screen program (vim) runs.
            // Editor and diff tabs: Esc is the program's.
            EscMode::Auto => match self.active_tab().map(|t| &t.kind) {
                Some(TabKind::Shell | TabKind::Command) => !self.alt_screen,
                Some(TabKind::Editor { .. } | TabKind::Diff { .. }) => false,
                _ => true,
            },
        }
    }

    fn in_file_tree(&self) -> bool {
        self.focus == Focus::Side && self.side.view == SideView::Files
    }

    /// Path (relative to the workspace) under the right panel's cursor.
    /// Enter on a file: images, GIFs and videos are shown here, audio and
    /// PDFs in their default app, the rest in the editor.
    fn open_selected_file(&mut self) {
        let Some(rel) = self.side.selected_file().filter(|e| !e.is_dir).map(|e| e.rel.clone()) else { return };
        match crate::files::media(&rel) {
            crate::files::Media::Image | crate::files::Media::Video => self.overlay = Overlay::Image { rel },
            crate::files::Media::Preview => self.effects.push(Effect::OpenDefault { rel }),
            crate::files::Media::Text if crate::markdown::is_markdown(&rel) => {
                self.effects.push(Effect::LoadMarkdown { rel })
            }
            crate::files::Media::Text => self.edit_selected(),
        }
    }

    /// Answer to `LoadBranches`: the base can be picked from them.
    pub fn branches_loaded(&mut self, for_repo: &Path, list: Vec<crate::git::Branch>) {
        if let Overlay::NewWorkspace { form, repo, .. } = &mut self.overlay
            && repo == for_repo
        {
            form.set_branches(list);
        }
    }

    /// Answer to `LoadMarkdown`: show the file, or edit it if it can't be
    /// read as text.
    pub fn open_markdown(&mut self, rel: PathBuf, text: Result<String, String>) {
        match text {
            Ok(text) => self.overlay = Overlay::Markdown(Box::new(MdView::new(rel, text))),
            Err(e) => {
                self.say(e);
                let launch = self.editor_launch(&rel);
                self.open_tab(TabKind::Editor { file: rel }, launch);
            }
        }
    }

    /// Give a tab, project or folder a new name (deck's own; nothing on
    /// disk changes). An empty name keeps the old one.
    fn rename(&mut self, target: RenameTarget, name: String) {
        let name = name.trim().to_string();
        if name.is_empty() {
            return;
        }
        match target {
            RenameTarget::Tab => {
                let a = self.active;
                let ws = self.workspace_mut(a);
                let i = ws.active_tab;
                if let Some(t) = ws.tabs.get_mut(i) {
                    t.name = name;
                }
            }
            RenameTarget::Project(p) => {
                if let Some(pr) = self.projects.get_mut(p) {
                    pr.name = name;
                }
            }
            RenameTarget::Folder { project, folder } => {
                if let Some(fo) = self.projects.get_mut(project).and_then(|p| p.folders.get_mut(folder)) {
                    fo.name = name;
                }
            }
        }
    }

    /// Folder (relative to the workspace) that pasted files go to: the
    /// selected folder, or the selected file's.
    pub fn paste_folder(&self) -> PathBuf {
        match self.side.selected_file() {
            Some(e) if e.is_dir => e.rel.clone(),
            Some(e) => e.rel.parent().map(Path::to_path_buf).unwrap_or_default(),
            None => PathBuf::new(),
        }
    }

    /// Cmd+C in the files panel: the selected file's path to the
    /// clipboard. False if the files panel isn't where Cmd+C goes.
    pub fn copy_selected_file(&mut self) -> bool {
        if self.focus != Focus::Side || self.side.view != SideView::Files || self.mode != Mode::Navigation {
            return false;
        }
        if self.overlay != Overlay::None {
            return false;
        }
        if let Some(e) = self.side.selected_file() {
            self.effects.push(Effect::CopyPath { rel: e.rel.clone() });
        }
        true
    }

    /// Answer to `CopyFiles`.
    pub fn files_copied(&mut self, result: Result<Vec<String>, String>) {
        match result {
            Ok(names) if names.len() == 1 => self.say(trf!("pasted {}", "pegado {}", names[0])),
            Ok(names) => self.say(trf!("pasted {} items", "pegados {} elementos", names.len())),
            Err(e) => self.say(e),
        }
        self.side.rebuild();
        self.effects.push(Effect::RefreshGit);
    }

    fn selected_path(&self) -> Option<(PathBuf, bool)> {
        match self.side.view {
            SideView::Files => self.side.selected_file().filter(|e| !e.is_dir).map(|e| (e.rel.clone(), false)),
            SideView::Changes => {
                self.side.selected_change().map(|c| (PathBuf::from(&c.path), c.mark == GitMark::Deleted))
            }
            SideView::History => self.history_selected_path(),
        }
    }

    /// How to open `rel` in the editor (with deck's vimrc if it applies).
    fn editor_launch(&self, rel: &Path) -> Launch {
        editor_launch(&self.editor, self.vimrc.as_deref(), rel, None)
    }

    fn edit_selected(&mut self) {
        match self.selected_path() {
            None => {}
            Some((_, true)) => self.say(tr("that file is deleted; ⏎ shows the diff", "ese archivo está borrado; ⏎ enseña el diff")),
            Some((rel, false)) => {
                let launch = self.editor_launch(&rel);
                self.open_tab(TabKind::Editor { file: rel }, launch);
            }
        }
    }

    fn diff_selected(&mut self) {
        let Some(c) = self.side.selected_change() else { return };
        let launch = Launch::ShellCommand { line: crate::git::diff_command(c), env: vec![] };
        let file = PathBuf::from(&c.path);
        // Staged and unstaged diffs of one file are different tabs.
        let kind = TabKind::Diff { file: if c.section == ChangeSection::Staged { file.join("(staged)") } else { file } };
        self.open_tab(kind, launch);
    }

    /// Switch to the tab of this kind in the workspace (restarting it if it
    /// ended), or create it.
    fn open_tab(&mut self, kind: TabKind, launch: Launch) {
        self.open_tab_named(kind, launch, None)
    }

    /// `open_tab`, with the name a new tab gets (None: from its file).
    pub(crate) fn open_tab_named(&mut self, kind: TabKind, launch: Launch, custom: Option<String>) {
        let existing = self.active_ws().tabs.iter().position(|t| t.kind == kind);
        match existing {
            Some(i) => {
                self.select_tab(i);
                if let Some(t) = self.active_tab()
                    && t.launch != launch
                {
                    let id = t.id.clone();
                    if let Some(t) = self.tab_mut(&id) {
                        t.launch = launch;
                    }
                }
                self.focus = Focus::Tree;
                self.activate();
            }
            None => {
                let name = match &kind {
                    TabKind::Editor { file } | TabKind::Diff { file } => {
                        let staged = file.ends_with("(staged)");
                        let f = if staged { file.parent().unwrap_or(file) } else { file };
                        let base = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        match (&kind, staged) {
                            (TabKind::Diff { .. }, true) => format!("Δ {base} (staged)"),
                            (TabKind::Diff { .. }, false) => format!("Δ {base}"),
                            _ => base,
                        }
                    }
                    _ => "tab".into(),
                };
                let name = custom.unwrap_or(name);
                self.focus = Focus::Tree;
                self.create_tab(NewTab { name, kind, launch });
            }
        }
    }

    /// Change tab; from inside a tab, go straight into the new one.
    fn switch_tab(&mut self, change: impl FnOnce(&mut Self)) {
        let inside = self.mode != Mode::Navigation;
        if self.mode == Mode::Scroll {
            self.exit_scroll(false);
        }
        change(self);
        if inside {
            self.mode = Mode::Navigation;
            self.focus = Focus::Tree;
            self.header = None;
            self.activate();
        }
    }

    fn cycle_tab(&mut self, delta: isize) {
        let n = self.active_ws().tabs.len();
        if n == 0 {
            return;
        }
        let cur = self.active_ws().active_tab as isize;
        self.select_tab((cur + delta).rem_euclid(n as isize) as usize);
    }

    fn select_tab(&mut self, i: usize) {
        let a = self.active;
        self.workspace_mut(a).active_tab = i;
        self.mark_seen();
    }

    fn mark_seen(&mut self) {
        let a = self.active;
        let ws = self.workspace_mut(a);
        let i = ws.active_tab;
        if let Some(t) = ws.tabs.get_mut(i) {
            t.unseen = false;
        }
    }
}

/// Actions offered in the palette: label (English, Spanish), key shown next to it, action.
const PALETTE_ACTIONS: &[(&str, &str, &str, Action)] = &[
    ("new tab", "nueva tab", "n", Action::NewTab),
    ("close tab", "cerrar tab", "x", Action::CloseTab),
    ("rename tab", "renombrar tab", "r", Action::RenameTab),
    ("rename project (in deck)", "renombrar proyecto (en deck)", "r", Action::RenameProject),
    ("rename folder (in deck)", "renombrar carpeta (en deck)", "R", Action::RenameFolder),
    ("saved commands", "comandos guardados", "c", Action::Commands),
    ("commit (written or AI-generated)", "commit (escrito o generado con IA)", "C", Action::Commit),
    ("save tab as command", "guardar tab como comando", "s", Action::SaveCommand),
    ("new workspace (git worktree)", "nuevo workspace (git worktree)", "w", Action::NewWorkspace),
    ("delete workspace", "borrar workspace", "X", Action::DeleteWorkspace),
    ("new project", "nuevo proyecto", "p", Action::NewProject),
    ("add folder to project", "añadir carpeta al proyecto", "a", Action::AddFolder),
    ("remove project from deck", "quitar proyecto de deck", "X", Action::RemoveProject),
    ("move project up", "subir proyecto", "K", Action::MoveProject(-1)),
    ("move project down", "bajar proyecto", "J", Action::MoveProject(1)),
    ("sort projects by name", "ordenar proyectos por nombre", "", Action::SortProjects),
    ("show files", "ver archivos", "f", Action::ShowSide(SideView::Files)),
    ("show git changes", "ver cambios de git", "g", Action::ShowSide(SideView::Changes)),
    ("show commit history", "ver historial de commits", "H", Action::ShowSide(SideView::History)),
    ("agents: add or edit agent CLIs", "agentes: añadir o editar CLIs de agentes", "", Action::Automation(crate::automate::Pane::Agents)),
    ("bots: agent + prompt, run on demand", "bots: agente + prompt, a demanda", "B", Action::Automation(crate::automate::Pane::Bots)),
    ("automations: scheduled tasks", "automatizaciones: tareas programadas", "A", Action::Automation(crate::automate::Pane::Tasks)),
    ("show or hide right panel", "mostrar u ocultar panel derecho", "b", Action::ToggleSide),
    ("zen mode", "modo zen", "z", Action::ToggleZen),
    ("tab history", "historial de la tab", "PgUp", Action::EnterScroll(ScrollCmd::Lines(0))),
    ("help: keyboard shortcuts", "ayuda: atajos de teclado", "?", Action::Help),
    ("quit…", "salir…", "q", Action::Quit),
];

/// Digit or letter shortcut: a command's own `key`, else its position (1-9).
pub fn command_by_key(list: &[SavedCommand], c: char) -> Option<usize> {
    if let Some(i) = list.iter().position(|cmd| cmd.key == Some(c)) {
        return Some(i);
    }
    let n = c.to_digit(10)? as usize;
    (n >= 1 && n <= list.len() && list[n - 1].key.is_none()).then_some(n - 1)
}

/// `name`, or `name·2`, `name·3`… if the workspace already has it.
/// How to open `rel` in `editor` (a program, or a command line), with
/// deck's vimrc and, for editors that take `+N`, at `line`.
pub fn editor_launch(editor: &str, vimrc: Option<&Path>, rel: &Path, line: Option<u32>) -> Launch {
    let file = rel.to_string_lossy().into_owned();
    let mut rc: Vec<String> = match vimrc {
        Some(p) => vec!["-u".into(), p.to_string_lossy().into_owned()],
        None => vec![],
    };
    let bin = editor.split_whitespace().next().unwrap_or("");
    let bin_name = Path::new(bin).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some(n) = line
        && ["vim", "nvim", "vi", "hx", "nano", "emacs", "kak", "micro"].contains(&bin_name.as_str())
    {
        rc.push(format!("+{n}"));
    }
    match editor.split_once(char::is_whitespace) {
        Some((bin, rest)) => {
            let words = [bin.to_string()]
                .into_iter()
                .chain(rc.iter().map(|a| crate::git::shell_quote(a)))
                .chain([rest.trim().to_string(), crate::git::shell_quote(&file)]);
            let line = words.filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
            Launch::ShellCommand { line, env: vec![] }
        }
        None => Launch::Program { command: editor.to_string(), args: rc.into_iter().chain([file]).collect() },
    }
}

fn unique_name(ws: &Workspace, name: &str) -> String {
    let taken = |n: &str| ws.tabs.iter().any(|t| t.name == n);
    if !taken(name) {
        return name.to_string();
    }
    (2..).map(|i| format!("{name}·{i}")).find(|n| !taken(n)).expect("infinite range")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake;
    use crate::model::{Launch, TabKind};
    use ratatui::crossterm::event::KeyModifiers;

    fn app() -> App {
        App::new(fake::projects(), fake::side_panel(), crate::agents::templates_from("", |_| false))
    }
    fn key(app: &mut App, code: KeyCode) {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE), false);
    }
    fn typ(app: &mut App, s: &str) {
        for c in s.chars() {
            key(app, KeyCode::Char(c));
        }
    }
    fn ctrl(app: &mut App, c: char) {
        app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL), false);
    }
    fn active_id(app: &App) -> String {
        app.active_tab().unwrap().id.clone()
    }
    fn tab_names(app: &App) -> Vec<String> {
        app.active_ws().tabs.iter().map(|t| t.name.clone()).collect()
    }
    fn writes(app: &mut App) -> Vec<u8> {
        app.effects
            .drain(..)
            .flat_map(|e| match e {
                Effect::Write { data, .. } => data,
                _ => vec![],
            })
            .collect()
    }
    /// Go to the tienda project, workspace feat/shopping-cart (3 tabs).
    fn to_shopping_cart(a: &mut App) {
        a.cycle_project(1);
        assert_eq!(a.active_ws().name, "feat/shopping-cart");
    }

    #[test]
    fn starts_on_first_project() {
        let a = app();
        assert_eq!(a.project, 0);
        assert_eq!(a.active, WsRef { project: 0, folder: 0, workspace: 0 });
    }

    #[test]
    fn editor_opens_at_a_line_when_it_can() {
        let l = editor_launch("nvim", None, Path::new("src/a.rs"), Some(12));
        assert_eq!(l, Launch::Program { command: "nvim".into(), args: vec!["+12".into(), "src/a.rs".into()] });
        let l = editor_launch("code -w", None, Path::new("a b.rs"), Some(3));
        assert_eq!(l, Launch::ShellCommand { line: "code -w 'a b.rs'".into(), env: vec![] });
    }

    #[test]
    fn tab_ids_are_unique() {
        let a = app();
        let mut ids: Vec<_> = a.tabs().map(|t| t.id.clone()).collect();
        let n = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), n);
    }

    #[test]
    fn projects_cycle_and_remember_selection() {
        let mut a = app();
        to_shopping_cart(&mut a); // tienda remembers selected = 1
        key(&mut a, KeyCode::Down);
        assert_eq!(a.active_ws().name, "fix/auth");
        a.cycle_project(1); // blog
        assert_eq!(a.project, 2);
        a.cycle_project(-1);
        assert_eq!(a.active_ws().name, "fix/auth");
        a.cycle_project(-1);
        a.cycle_project(-1);
        assert_eq!(a.project, 2, "wraps around");
    }

    #[test]
    fn up_down_walk_workspaces_across_folders_and_clamp() {
        let mut a = app();
        to_shopping_cart(&mut a);
        for _ in 0..3 {
            key(&mut a, KeyCode::Down);
        }
        assert_eq!(a.active, WsRef { project: 1, folder: 1, workspace: 1 });
        for _ in 0..20 {
            key(&mut a, KeyCode::Down);
        }
        assert_eq!(a.active, WsRef { project: 2, folder: 0, workspace: 0 }, "into the next project");
        for _ in 0..20 {
            key(&mut a, KeyCode::Up);
        }
        assert_eq!((a.header, a.active), (Some(0), WsRef { project: 0, folder: 0, workspace: 0 }));
    }

    #[test]
    fn project_headers_fold_and_unfold() {
        let mut a = app(); // deck main
        key(&mut a, KeyCode::Down);
        assert_eq!((a.header, a.project), (Some(1), 1), "tienda's header");
        key(&mut a, KeyCode::Left);
        assert!(a.projects[1].collapsed);
        key(&mut a, KeyCode::Down);
        assert_eq!(a.header, Some(2), "folded workspaces are skipped");
        key(&mut a, KeyCode::Up);
        key(&mut a, KeyCode::Enter);
        assert!(!a.projects[1].collapsed);
        key(&mut a, KeyCode::Down);
        assert_eq!((a.header, a.active), (None, WsRef { project: 1, folder: 0, workspace: 0 }));

        // Folding the active workspace's project leaves the cursor on it.
        a.set_collapsed(1, true);
        assert_eq!(a.sidebar_row(), Row::Project(1));
        // Jumping there (palette, ] ) unfolds it again.
        a.go_to(WsRef { project: 1, folder: 1, workspace: 0 });
        assert!(!a.projects[1].collapsed);
        assert_eq!(a.sidebar_row(), Row::Workspace(WsRef { project: 1, folder: 1, workspace: 0 }));
    }

    #[test]
    fn tabs_wrap_and_clear_unseen() {
        let mut a = app();
        to_shopping_cart(&mut a);
        let id = a.active_ws().tabs[1].id.clone();
        a.on_output(&id);
        assert!(a.active_ws().tabs[1].unseen);
        key(&mut a, KeyCode::Right);
        assert_eq!(a.active_ws().active_tab, 1);
        assert!(!a.active_ws().tabs[1].unseen);
        key(&mut a, KeyCode::Left);
        key(&mut a, KeyCode::Left);
        assert_eq!(a.active_ws().active_tab, 2);
        key(&mut a, KeyCode::Char('9'));
        assert_eq!(a.active_ws().active_tab, 2, "out-of-range GoTab is ignored");
    }

    #[test]
    fn new_tab_from_template_becomes_active_and_enters_terminal() {
        let mut a = app();
        key(&mut a, KeyCode::Char('n'));
        assert!(matches!(a.overlay, Overlay::NewTab(_)));
        key(&mut a, KeyCode::Enter); // default template: shell
        assert_eq!(a.overlay, Overlay::None);
        assert_eq!(tab_names(&a), ["shell", "claude", "shell·2"]);
        let t = a.active_tab().unwrap();
        assert_eq!((t.name.as_str(), &t.launch, t.status), ("shell·2", &Launch::Shell, TabStatus::NotStarted));
        assert_eq!(a.mode, Mode::Terminal);
    }

    #[test]
    fn new_tab_custom_command() {
        let mut a = app();
        key(&mut a, KeyCode::Char('n'));
        key(&mut a, KeyCode::Up); // "comando…"
        typ(&mut a, "cargo test");
        ctrl(&mut a, 'a'); // prefix is just a key inside dialogs
        key(&mut a, KeyCode::Enter);
        let t = a.active_tab().unwrap();
        assert_eq!(t.name, "cargo");
        assert_eq!(t.kind, TabKind::Command);
        assert_eq!(t.launch, Launch::ShellCommand { line: "cargo test".into(), env: vec![] });
    }

    #[test]
    fn new_tab_esc_cancels() {
        let mut a = app();
        key(&mut a, KeyCode::Char('n'));
        key(&mut a, KeyCode::Esc);
        assert_eq!(a.overlay, Overlay::None);
        assert_eq!(tab_names(&a).len(), 2);
    }

    #[test]
    fn enter_on_workspace_without_tabs_opens_new_tab() {
        let mut a = app();
        a.cycle_project(-1); // blog: no tabs
        key(&mut a, KeyCode::Enter);
        assert!(matches!(a.overlay, Overlay::NewTab(_)));
    }

    #[test]
    fn rename_keeps_id() {
        let mut a = app();
        let id = active_id(&a);
        key(&mut a, KeyCode::Char('r'));
        typ(&mut a, "-zsh");
        key(&mut a, KeyCode::Enter);
        assert_eq!(a.active_tab().unwrap().name, "shell-zsh");
        assert_eq!(active_id(&a), id);
    }

    #[test]
    fn renames_project_and_folder_and_saves_them() {
        let mut a = app();
        a.cycle_project(1); // tienda: backend
        // r on the project header renames the project.
        key(&mut a, KeyCode::Up);
        key(&mut a, KeyCode::Up);
        assert!(a.header.is_some());
        key(&mut a, KeyCode::Char('r'));
        assert!(matches!(a.overlay, Overlay::Rename { target: RenameTarget::Project(1), .. }), "{:?}", a.overlay);
        ctrl(&mut a, 'u');
        typ(&mut a, "shop");
        key(&mut a, KeyCode::Enter);
        assert_eq!(a.projects[1].name, "shop");
        // R renames the active workspace's folder.
        key(&mut a, KeyCode::Down);
        let folder = a.active.folder;
        let old = a.projects[1].folders[folder].name.clone();
        key(&mut a, KeyCode::Char('R'));
        typ(&mut a, "-api");
        key(&mut a, KeyCode::Enter);
        assert_eq!(a.projects[1].folders[folder].name, format!("{old}-api"));
        // Esc and an empty name leave it alone; tabs keep their names.
        key(&mut a, KeyCode::Char('R'));
        ctrl(&mut a, 'u');
        key(&mut a, KeyCode::Enter);
        assert_eq!(a.projects[1].folders[folder].name, format!("{old}-api"));
        let text = crate::state::to_string(&a.projects, a.project).unwrap();
        let (back, _) = crate::state::from_str(&text).unwrap();
        assert_eq!((back[1].name.as_str(), back[1].folders[folder].name.clone()), ("shop", format!("{old}-api")));
        // In the palette too.
        assert!(PALETTE_ACTIONS.iter().any(|e| e.3 == Action::RenameProject));
        assert!(PALETTE_ACTIONS.iter().any(|e| e.3 == Action::RenameFolder));
        a.apply(Action::RenameProject);
        assert!(matches!(a.overlay, Overlay::Rename { target: RenameTarget::Project(1), .. }));
    }

    #[test]
    fn closing_running_tab_asks_then_kills() {
        let mut a = app();
        let id = active_id(&a);
        a.on_attached(&id);
        key(&mut a, KeyCode::Char('x'));
        assert!(matches!(a.overlay, Overlay::ConfirmClose { .. }));
        key(&mut a, KeyCode::Char('n'));
        assert_eq!(tab_names(&a).len(), 2);
        key(&mut a, KeyCode::Char('x'));
        key(&mut a, KeyCode::Char('y'));
        assert_eq!(tab_names(&a), ["claude"]);
        assert_eq!(a.effects, vec![Effect::Kill { id }]);
    }

    #[test]
    fn closing_stopped_tab_needs_no_confirmation() {
        let mut a = app();
        key(&mut a, KeyCode::Right); // claude, not started
        key(&mut a, KeyCode::Char('x'));
        assert_eq!(a.overlay, Overlay::None);
        assert_eq!(tab_names(&a), ["shell"]);
        assert_eq!(a.active_ws().active_tab, 0);
        key(&mut a, KeyCode::Char('x'));
        key(&mut a, KeyCode::Char('x')); // no tabs left: no-op
        assert!(a.active_ws().tabs.is_empty());
    }

    #[test]
    fn terminal_mode_sends_keys_to_running_tab() {
        let mut a = app();
        let id = active_id(&a);
        a.on_attached(&id);
        key(&mut a, KeyCode::Enter);
        assert_eq!(a.mode, Mode::Terminal);
        key(&mut a, KeyCode::Char('q'));
        assert!(!a.should_quit());
        ctrl(&mut a, 'a');
        ctrl(&mut a, 'a');
        assert_eq!(writes(&mut a), b"q\x01");
        ctrl(&mut a, 'a');
        key(&mut a, KeyCode::Esc);
        assert_eq!(writes(&mut a), b"\x1b", "prefix + Esc reaches the program");
        assert_eq!(a.mode, Mode::Terminal);
        key(&mut a, KeyCode::Esc);
        assert_eq!(a.mode, Mode::Navigation);
        assert!(a.effects.is_empty());
    }

    #[test]
    fn esc_auto_leaves_shells_but_not_vim_or_agents() {
        let mut a = app(); // deck: shell, claude
        let shell = active_id(&a);
        a.on_attached(&shell);
        key(&mut a, KeyCode::Enter);
        a.alt_screen = true; // nvim running in the shell
        key(&mut a, KeyCode::Esc);
        assert_eq!(a.mode, Mode::Terminal);
        assert_eq!(writes(&mut a), b"\x1b");
        ctrl(&mut a, 'a');
        key(&mut a, KeyCode::Esc);
        assert_eq!(a.mode, Mode::Navigation, "prefix + Esc leaves");

        a.alt_screen = false;
        key(&mut a, KeyCode::Right); // claude
        let claude = active_id(&a);
        a.on_attached(&claude);
        key(&mut a, KeyCode::Enter);
        key(&mut a, KeyCode::Esc);
        assert_eq!(a.mode, Mode::Navigation, "Esc leaves agents");
        key(&mut a, KeyCode::Enter);
        ctrl(&mut a, 'a');
        key(&mut a, KeyCode::Esc);
        assert_eq!((a.mode, writes(&mut a)), (Mode::Terminal, b"\x1b".to_vec()), "prefix + Esc interrupts them");

        a.keys.esc = EscMode::Exit;
        key(&mut a, KeyCode::Esc);
        assert_eq!(a.mode, Mode::Navigation);
        a.keys.esc = EscMode::Program;
        key(&mut a, KeyCode::Left);
        key(&mut a, KeyCode::Enter);
        key(&mut a, KeyCode::Esc);
        assert_eq!(a.mode, Mode::Terminal, "shell, but Esc set to the program");
    }

    #[test]
    fn files_panel_media_finder_and_paste() {
        let entry = |rel: &str, is_dir: bool| crate::side::FileEntry {
            depth: 0,
            name: rel.rsplit('/').next().unwrap().into(),
            rel: rel.into(),
            is_dir,
            expanded: false,
            git: None,
        };
        let mut a = app();
        key(&mut a, KeyCode::Char('f'));
        a.side.files = vec![entry("docs", true), entry("docs/shot.png", false), entry("docs/demo.mov", false)];
        a.side.files_cursor = 1;
        // An image opens inside deck; any key closes it.
        key(&mut a, KeyCode::Enter);
        assert_eq!(a.overlay, Overlay::Image { rel: "docs/shot.png".into() });
        key(&mut a, KeyCode::Esc);
        assert_eq!(a.overlay, Overlay::None);
        // Videos play inside too; Space opens anything in its default app.
        a.side.files_cursor = 2;
        key(&mut a, KeyCode::Enter);
        assert_eq!(a.overlay, Overlay::Image { rel: "docs/demo.mov".into() });
        key(&mut a, KeyCode::Esc);
        key(&mut a, KeyCode::Char(' '));
        assert_eq!(a.effects.pop(), Some(Effect::OpenDefault { rel: "docs/demo.mov".into() }));
        // o: Finder, with the file selected.
        key(&mut a, KeyCode::Char('o'));
        assert_eq!(a.effects.pop(), Some(Effect::Reveal { rel: "docs/demo.mov".into() }));
        // Cmd+C copies the file's path; paths dropped or pasted go next to it.
        assert!(a.copy_selected_file());
        assert_eq!(a.effects.pop(), Some(Effect::CopyPath { rel: "docs/demo.mov".into() }));
        a.on_paste("/Users/me/My\\ Pic.png", true);
        assert_eq!(a.effects.pop(), Some(Effect::CopyFiles { sources: vec!["/Users/me/My Pic.png".into()], dest: "docs".into() }));
        a.side.files_cursor = 0;
        a.on_paste("not a path", true);
        assert!(a.effects.is_empty(), "plain text is no file");
        a.on_paste("/tmp/x", true);
        assert_eq!(a.effects.pop(), Some(Effect::CopyFiles { sources: vec!["/tmp/x".into()], dest: "docs".into() }), "into the selected folder");
        // Elsewhere Cmd+C is the text selection's.
        a.focus = Focus::Tree;
        assert!(!a.copy_selected_file());
    }

    #[test]
    fn markdown_opens_rendered_scrolls_and_toggles_to_code() {
        let mut a = app();
        key(&mut a, KeyCode::Char('f'));
        a.side.files = vec![crate::side::FileEntry {
            depth: 0,
            name: "README.md".into(),
            rel: "README.md".into(),
            is_dir: false,
            expanded: false,
            git: None,
        }];
        a.side.files_cursor = 0;
        key(&mut a, KeyCode::Enter);
        assert_eq!(a.effects.pop(), Some(Effect::LoadMarkdown { rel: "README.md".into() }));
        a.open_markdown("README.md".into(), Ok("# Hi\n\ntext\n".into()));
        let view = |a: &App| match &a.overlay {
            Overlay::Markdown(v) => (v.scroll, v.code),
            o => panic!("{o:?}"),
        };
        assert_eq!(view(&a), (0, false));
        // Drawing tells the view how far it scrolls: here 10 lines, 5 rows.
        if let Overlay::Markdown(v) = &a.overlay {
            v.fit.set((10, 5));
        }
        key(&mut a, KeyCode::Down);
        key(&mut a, KeyCode::Char('j'));
        assert_eq!(view(&a), (2, false));
        key(&mut a, KeyCode::PageDown);
        assert_eq!(view(&a).0, 6);
        key(&mut a, KeyCode::Char('G'));
        assert_eq!(view(&a).0, 10, "bottom, clamped");
        key(&mut a, KeyCode::Down);
        assert_eq!(view(&a).0, 10);
        key(&mut a, KeyCode::Char('k'));
        key(&mut a, KeyCode::PageUp);
        assert_eq!(view(&a).0, 5);
        a.on_mouse(Target::MarkdownArea, MouseAct::WheelUp);
        assert_eq!(view(&a).0, 2);
        a.on_mouse(Target::MarkdownArea, MouseAct::Click);
        // c switches to the source and back, keeping the place.
        key(&mut a, KeyCode::Char('c'));
        assert_eq!(view(&a), (2, true));
        key(&mut a, KeyCode::Char('g'));
        key(&mut a, KeyCode::Char('c'));
        assert_eq!(view(&a), (0, false));
        key(&mut a, KeyCode::Char('o'));
        assert_eq!(a.effects.pop(), Some(Effect::Reveal { rel: "README.md".into() }));
        key(&mut a, KeyCode::Esc);
        assert_eq!(a.overlay, Overlay::None);
        // e: into the editor, like editing from the panel.
        a.open_markdown("README.md".into(), Ok(String::new()));
        let n = a.active_ws().tabs.len();
        key(&mut a, KeyCode::Char('e'));
        assert_eq!(a.overlay, Overlay::None);
        assert_eq!(a.active_ws().tabs.len(), n + 1);
        assert_eq!(a.active_tab().unwrap().kind, TabKind::Editor { file: "README.md".into() });
        // q closes too; a file that can't be read goes to the editor.
        a.open_markdown("README.md".into(), Ok(String::new()));
        key(&mut a, KeyCode::Char('q'));
        assert_eq!(a.overlay, Overlay::None);
        a.open_markdown("bin.md".into(), Err("bin.md: invalid UTF-8".into()));
        assert_eq!(a.active_tab().unwrap().kind, TabKind::Editor { file: "bin.md".into() });
        assert!(a.flash.is_some());
    }

    #[test]
    fn delete_asks_then_trashes_and_only_from_the_panel() {
        let mut a = app();
        key(&mut a, KeyCode::Delete);
        assert_eq!(a.overlay, Overlay::None);
        assert!(a.flash.is_some(), "explains where it works");

        key(&mut a, KeyCode::Char('f'));
        a.side.files = vec![crate::side::FileEntry {
            depth: 0,
            name: "a.rs".into(),
            rel: "src/a.rs".into(),
            is_dir: false,
            expanded: false,
            git: None,
        }];
        key(&mut a, KeyCode::Delete);
        assert_eq!(a.overlay, Overlay::ConfirmTrash { rel: "src/a.rs".into(), is_dir: false });
        key(&mut a, KeyCode::Char('n'));
        assert!(a.effects.is_empty());
        ctrl(&mut a, 'u'); // Cmd+Backspace in Ghostty
        key(&mut a, KeyCode::Char('y'));
        assert_eq!(a.effects, vec![Effect::Trash { rel: "src/a.rs".into() }]);
    }

    #[test]
    fn leaving_a_file_returns_to_the_panel() {
        let mut a = app();
        key(&mut a, KeyCode::Char('g'));
        key(&mut a, KeyCode::Char('e')); // staged file in the editor
        let id = active_id(&a);
        a.on_attached(&id);
        assert_eq!(a.mode, Mode::Terminal);
        ctrl(&mut a, 'a');
        key(&mut a, KeyCode::Esc);
        assert_eq!((a.mode, a.focus), (Mode::Navigation, Focus::Side));
        // A shell still goes back to the workspaces.
        a.focus = Focus::Tree;
        key(&mut a, KeyCode::Char('1'));
        let id = active_id(&a);
        a.on_attached(&id);
        key(&mut a, KeyCode::Enter);
        key(&mut a, KeyCode::Esc);
        assert_eq!((a.mode, a.focus), (Mode::Navigation, Focus::Tree));
    }

    #[test]
    fn switching_tabs_from_inside_enters_the_new_one() {
        let mut a = app(); // deck: shell, claude
        let id = active_id(&a);
        a.on_attached(&id);
        key(&mut a, KeyCode::Enter);
        a.on_key(KeyEvent::new(KeyCode::Right, KeyModifiers::ALT), false);
        assert_eq!(a.active_ws().active_tab, 1);
        assert_eq!(a.mode, Mode::Terminal, "not started yet: starts it and goes in");
        let claude = active_id(&a);
        a.on_attached(&claude);
        key(&mut a, KeyCode::Enter);
        a.on_key(KeyEvent::new(KeyCode::Left, KeyModifiers::ALT), false);
        assert_eq!((a.active_ws().active_tab, a.mode), (0, Mode::Terminal), "running: straight in");
    }

    #[test]
    fn commit_dialog_flow() {
        let mut a = app();
        a.commit_models = vec![
            crate::config::CommitModel { name: "claude haiku".into(), run: "claude -p --model haiku".into() },
            crate::config::CommitModel { name: "claude sonnet".into(), run: "claude -p --model sonnet".into() },
        ];
        a.side.root = Some("/w".into());
        key(&mut a, KeyCode::Char('C'));
        let Overlay::Commit(f) = &a.overlay else { panic!("no dialog: {:?}", a.overlay) };
        assert_eq!((f.staged, f.total, f.all), (1, 5, false));
        key(&mut a, KeyCode::Tab); // sonnet
        ctrl(&mut a, 'g');
        assert_eq!(
            a.effects.pop(),
            Some(Effect::GenerateCommit { root: "/w".into(), all: false, run: "claude -p --model sonnet".into(), id: 1 })
        );
        a.commit_generated(0, Ok("viejo".into()));
        a.commit_generated(1, Ok("feat: carrito".into()));
        let Overlay::Commit(f) = &a.overlay else { panic!() };
        assert_eq!((f.message.value.as_str(), f.busy), ("feat: carrito", None), "stale answer dropped");
        key(&mut a, KeyCode::Enter);
        assert_eq!(a.effects.pop(), Some(Effect::Commit { root: "/w".into(), message: "feat: carrito".into(), all: false }));
        a.committed(Err("hook falló".into()));
        let Overlay::Commit(f) = &a.overlay else { panic!() };
        assert_eq!(f.error.as_deref(), Some("hook falló"));
        key(&mut a, KeyCode::Enter);
        a.committed(Ok("abc123 feat: carrito".into()));
        assert_eq!(a.overlay, Overlay::None);
        assert_eq!(a.commit_model, 1, "model remembered");
        assert!(a.effects.contains(&Effect::RefreshGit));
    }

    #[test]
    fn changes_panel_buttons_and_keys() {
        let mut a = app();
        a.side.root = Some("/w".into());
        key(&mut a, KeyCode::Char('+'));
        assert!(a.effects.is_empty() && a.flash.is_some(), "only in the changes panel");
        key(&mut a, KeyCode::Char('g')); // cursor on staged src/routes/mod.rs
        key(&mut a, KeyCode::Char(' '));
        let op = |o| Some(Effect::GitOp { root: "/w".into(), op: o });
        assert_eq!(a.effects.pop(), op(GitOp::Unstage(vec!["src/routes/mod.rs".into()])));
        key(&mut a, KeyCode::Down); // Cargo.toml, unstaged
        key(&mut a, KeyCode::Char('+'));
        assert_eq!(a.effects.pop(), op(GitOp::Stage(vec!["Cargo.toml".into()])));
        key(&mut a, KeyCode::Char('-'));
        assert!(a.effects.is_empty(), "not staged");

        // Discard asks first.
        key(&mut a, KeyCode::Char('d'));
        assert!(matches!(a.overlay, Overlay::ConfirmDiscard { .. }));
        key(&mut a, KeyCode::Char('y'));
        assert_eq!(
            a.effects.pop(),
            op(GitOp::Discard { path: "Cargo.toml".into(), section: ChangeSection::Unstaged, mark: GitMark::Modified })
        );
        key(&mut a, KeyCode::Delete);
        assert!(matches!(a.overlay, Overlay::ConfirmDiscard { .. }), "Supr discards here too");
        key(&mut a, KeyCode::Esc);

        // Mouse: buttons on files and section headers.
        a.on_mouse(Target::ChangeAct(4, FileAct::Stage), MouseAct::Click);
        assert_eq!(a.side.changes_cursor, 4);
        assert_eq!(a.effects.pop(), op(GitOp::Stage(vec!["src/cart/mod.rs".into()])));
        a.on_mouse(Target::SectionAct(ChangeSection::Untracked, FileAct::Stage), MouseAct::Click);
        assert_eq!(a.effects.pop(), op(GitOp::Stage(vec!["migrations/0007_cart.sql".into(), "src/cart/mod.rs".into()])));
        a.on_mouse(Target::SectionAct(ChangeSection::Staged, FileAct::Unstage), MouseAct::Click);
        assert_eq!(a.effects.pop(), op(GitOp::UnstageAll));
        a.git_done(Err("falló".into()));
        assert_eq!(a.effects.pop(), Some(Effect::RefreshGit));
    }

    #[test]
    fn commit_box_draft_and_model_pick() {
        let mut a = app();
        a.commit_models = crate::config::commit_models(&crate::config::Config::default(), |b| b == "claude");
        a.side.root = Some("/w".into());
        a.on_mouse(Target::CommitBox, MouseAct::Click);
        assert!(matches!(a.overlay, Overlay::Commit(_)));
        assert_eq!((a.focus, a.side.view), (Focus::Side, SideView::Changes));
        typ(&mut a, "fix: x");
        // Clicking elsewhere keeps the draft.
        a.on_mouse(Target::Terminal, MouseAct::Click);
        assert_eq!((a.overlay.clone(), a.commit_draft.value.as_str()), (Overlay::None, "fix: x"));

        // Model list from the button, also while typing.
        a.on_mouse(Target::CommitModel, MouseAct::Click);
        a.on_mouse(Target::ModelEntry(2), MouseAct::Click);
        assert_eq!((a.commit_model, a.overlay.clone()), (2, Overlay::None));
        a.on_mouse(Target::CommitBox, MouseAct::Click);
        key(&mut a, KeyCode::Char('x'));
        a.on_mouse(Target::CommitModel, MouseAct::Click);
        key(&mut a, KeyCode::Up);
        key(&mut a, KeyCode::Enter);
        let Overlay::Commit(f) = &a.overlay else { panic!("back to typing: {:?}", a.overlay) };
        assert_eq!((f.model, f.message.value.as_str()), (1, "fix: xx"));

        // Generate and commit buttons.
        a.on_mouse(Target::CommitGenerate, MouseAct::Click);
        assert!(matches!(a.effects.pop(), Some(Effect::GenerateCommit { run, .. }) if run.contains("sonnet")));
        a.commit_generated(1, Ok("feat: y".into()));
        a.on_mouse(Target::CommitButton, MouseAct::Click);
        assert_eq!(a.effects.pop(), Some(Effect::Commit { root: "/w".into(), message: "feat: y".into(), all: false }));
        a.committed(Ok("abc feat: y".into()));
        assert_eq!((a.overlay.clone(), a.commit_draft.value.as_str()), (Overlay::None, ""));
    }

    #[test]
    fn agent_states_notify_when_not_looking() {
        let mut a = app(); // deck: shell, claude
        let claude = a.active_ws().tabs[1].id.clone();
        a.on_agent(&claude, AgentState::Idle, Some("s1".into()), false);
        assert_eq!(a.find_tab(&claude).unwrap().1.session.as_deref(), Some("s1"));
        a.on_agent(&claude, AgentState::Working, None, false);
        assert!(a.effects.is_empty());
        a.on_agent(&claude, AgentState::Waiting, None, false);
        let t = a.find_tab(&claude).unwrap().1;
        assert_eq!((t.activity, t.unseen, t.session.as_deref()), (Activity::WaitingInput, true, Some("s1")));
        assert_eq!(a.effects.pop(), Some(Effect::Notify { text: "deck · claude · main: needs you".into() }));
        a.on_agent(&claude, AgentState::Waiting, None, false);
        assert!(a.effects.is_empty(), "same state: once");

        // Looking at it: no notification.
        key(&mut a, KeyCode::Right);
        a.on_attached(&claude);
        key(&mut a, KeyCode::Enter);
        a.on_agent(&claude, AgentState::Done, None, false);
        assert!(a.effects.is_empty());
        assert_eq!(a.active_tab().unwrap().activity, Activity::Done);
        // Catch-up on connect is quiet; notify = false is too.
        a.on_agent(&claude, AgentState::Working, None, true);
        a.mode = Mode::Navigation;
        a.notify = false;
        a.on_agent(&claude, AgentState::Done, None, false);
        assert!(a.effects.is_empty());
        assert!(a.active_tab().unwrap().unseen);
    }

    #[test]
    fn failed_resume_forgets_the_session() {
        let mut a = app();
        let claude = a.active_ws().tabs[1].id.clone();
        let t = a.tab_mut(&claude).unwrap();
        t.session = Some("viejo".into());
        t.resumed = true;
        a.on_exited(&claude, 1);
        assert_eq!(a.find_tab(&claude).unwrap().1.session, None);
        assert!(a.flash.is_some());
        let t = a.tab_mut(&claude).unwrap();
        t.session = Some("bueno".into());
        a.on_exited(&claude, 1);
        assert_eq!(a.find_tab(&claude).unwrap().1.session.as_deref(), Some("bueno"), "not a resumed start");
    }

    #[test]
    fn remove_projects_from_header_or_button() {
        let mut a = app(); // deck (active), tienda, blog
        let tienda_tabs: Vec<String> = a.projects[1].folders.iter().flat_map(|f| &f.workspaces).flat_map(|w| &w.tabs).map(|t| t.id.clone()).collect();
        let running = tienda_tabs[0].clone();
        a.on_attached(&running);
        key(&mut a, KeyCode::Char('X'));
        assert!(!matches!(a.overlay, Overlay::ConfirmRemoveProject { .. }), "on a workspace X is delete workspace");
        a.overlay = Overlay::None;
        key(&mut a, KeyCode::Down); // tienda's header
        key(&mut a, KeyCode::Char('X'));
        assert_eq!(a.overlay, Overlay::ConfirmRemoveProject { index: 1, alive: 1 });
        key(&mut a, KeyCode::Char('n'));
        assert_eq!(a.projects.len(), 3);
        key(&mut a, KeyCode::Char('X'));
        key(&mut a, KeyCode::Char('y'));
        assert_eq!(a.projects.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["deck", "blog"]);
        let killed: Vec<String> = a.effects.iter().filter_map(|e| match e { Effect::Kill { id } => Some(id.clone()), _ => None }).collect();
        assert_eq!(killed, tienda_tabs);
        assert_eq!(a.active, WsRef { project: 0, folder: 0, workspace: 0 }, "deck still shown");

        // The shown project: its neighbour takes over.
        a.on_mouse(Target::ProjectRemove(0), MouseAct::Click);
        key(&mut a, KeyCode::Enter);
        assert_eq!(a.projects.len(), 1);
        assert_eq!((a.active.project, a.project), (0, 0));
        assert_eq!(a.projects[0].name, "blog");
        // The last one stays.
        a.on_mouse(Target::ProjectRemove(0), MouseAct::Click);
        assert_eq!(a.overlay, Overlay::None);
        assert!(a.flash.is_some());
    }

    #[test]
    fn move_and_sort_projects() {
        let mut a = app(); // deck (shown), tienda, blog
        let names = |a: &App| a.projects.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
        key(&mut a, KeyCode::Char('K'));
        assert_eq!(names(&a), ["deck", "tienda", "blog"], "first one can't go up");
        key(&mut a, KeyCode::Char('J'));
        assert_eq!(names(&a), ["tienda", "deck", "blog"]);
        assert_eq!((a.active.project, a.project), (1, 1), "cursor follows it");
        assert_eq!(a.active_ws().branch(), "main");
        a.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT), false);
        assert_eq!(names(&a), ["tienda", "blog", "deck"]);
        a.sort_projects();
        assert_eq!(names(&a), ["blog", "deck", "tienda"]);
        assert_eq!(a.projects[a.active.project].name, "deck", "still on deck");
    }

    #[test]
    fn no_writes_before_process_exists() {
        let mut a = app();
        key(&mut a, KeyCode::Enter);
        key(&mut a, KeyCode::Char('x'));
        assert!(a.effects.is_empty());
    }

    #[test]
    fn paste_goes_into_dialog_fields() {
        let mut a = app();
        key(&mut a, KeyCode::Char('r')); // rename the shell
        for _ in 0..10 {
            key(&mut a, KeyCode::Backspace);
        }
        a.on_paste("servidor\n", true);
        key(&mut a, KeyCode::Enter);
        assert_eq!(a.active_tab().unwrap().name, "servidor");

        // A confirmation ignores pastes: "y" must not answer it.
        a.overlay = Overlay::ConfirmRemoveProject { index: 1, alive: 0 };
        a.on_paste("y", true);
        assert_eq!(a.projects.len(), 3);
        assert!(matches!(a.overlay, Overlay::ConfirmRemoveProject { .. }));
        assert!(a.effects.is_empty());
    }

    #[test]
    fn paste_is_bracketed_when_requested() {
        let mut a = app();
        let id = active_id(&a);
        a.on_attached(&id);
        a.on_paste("ls", true);
        assert!(a.effects.is_empty(), "navigation mode ignores paste");
        key(&mut a, KeyCode::Enter);
        a.on_paste("ls", true);
        a.on_paste("ls", false);
        assert_eq!(writes(&mut a), b"\x1b[200~ls\x1b[201~ls");
    }

    #[test]
    fn sessions_from_daemon_set_statuses() {
        let mut a = app();
        let id = active_id(&a);
        a.on_sessions(&[SessionInfo { id: id.clone(), exited: Some(2) }]);
        assert_eq!(a.active_tab().unwrap().status, TabStatus::Exited(2));
        a.on_sessions(&[SessionInfo { id: id.clone(), exited: None }]);
        assert_eq!(a.active_tab().unwrap().status, TabStatus::Running);
        assert_eq!(a.alive_count(), 1);
    }

    #[test]
    fn exit_of_visible_tab_leaves_terminal_mode_and_enter_respawns() {
        let mut a = app();
        let id = active_id(&a);
        a.on_attached(&id);
        key(&mut a, KeyCode::Enter);
        a.on_exited(&id, 0);
        assert_eq!(a.mode, Mode::Navigation);
        assert_eq!(a.active_tab().unwrap().status, TabStatus::Exited(0));
        assert!(!a.active_tab().unwrap().unseen);
        key(&mut a, KeyCode::Enter);
        assert_eq!(a.effects, vec![Effect::Respawn { id: id.clone() }]);
        assert_eq!(a.active_tab().unwrap().status, TabStatus::NotStarted);
        assert_eq!(a.mode, Mode::Terminal);
    }

    #[test]
    fn background_output_marks_unseen_and_records_time() {
        let mut a = app();
        let other = a.projects[1].folders[0].workspaces[2].tabs[0].id.clone();
        a.tick = 42;
        a.on_output(&other);
        let t = &a.projects[1].folders[0].workspaces[2].tabs[0];
        assert!(t.unseen);
        assert_eq!(t.last_output, Some(42));
        let visible = active_id(&a);
        a.on_output(&visible);
        assert!(!a.active_tab().unwrap().unseen);
    }

    #[test]
    fn quit_without_processes_detaches_immediately() {
        let mut a = app();
        key(&mut a, KeyCode::Char('q'));
        assert_eq!(a.quit, Some(QuitKind::Detach));
    }

    #[test]
    fn quit_with_processes_asks_detach_or_kill() {
        let mut a = app();
        let id = active_id(&a);
        a.on_attached(&id);
        key(&mut a, KeyCode::Char('q'));
        assert_eq!(a.overlay, Overlay::Quit { alive: 1 });
        key(&mut a, KeyCode::Esc);
        assert_eq!(a.overlay, Overlay::None);
        assert!(!a.should_quit());
        key(&mut a, KeyCode::Char('q'));
        key(&mut a, KeyCode::Char('k'));
        assert_eq!(a.quit, Some(QuitKind::KillAll));
        let mut b = app();
        b.on_attached(&id);
        key(&mut b, KeyCode::Char('q'));
        key(&mut b, KeyCode::Enter);
        assert_eq!(b.quit, Some(QuitKind::Detach));
    }

    #[test]
    fn diff_and_editor_tabs_open_reuse_and_close_themselves() {
        let mut a = app();
        let before = a.active_ws().tabs.len();
        key(&mut a, KeyCode::Char('g')); // changes: staged routes/mod.rs first
        key(&mut a, KeyCode::Enter);
        let t = a.active_tab().unwrap().clone();
        assert_eq!(t.name, "Δ mod.rs (staged)");
        assert!(matches!(&t.launch, Launch::ShellCommand { line, .. } if line.starts_with("git diff --cached")));
        assert_eq!(a.mode, Mode::Terminal);

        a.on_attached(&t.id);
        a.on_exited(&t.id, 0);
        assert_eq!(a.active_ws().tabs.len(), before, "closed itself");
        assert_eq!((a.mode, a.focus), (Mode::Navigation, Focus::Side));
        assert!(a.effects.contains(&Effect::RefreshGit));

        key(&mut a, KeyCode::Down); // Cargo.toml (unstaged)
        key(&mut a, KeyCode::Char('e'));
        let t = a.active_tab().unwrap().clone();
        assert_eq!(t.kind, TabKind::Editor { file: "Cargo.toml".into() });
        assert_eq!(t.launch, Launch::Program { command: "vim".into(), args: vec!["Cargo.toml".into()] });
        // A failing editor stays open to show the error.
        a.on_attached(&t.id);
        a.on_exited(&t.id, 1);
        assert_eq!(a.active_ws().tabs.len(), before + 1);
        // Opening it again reuses (and restarts) the same tab.
        a.focus = Focus::Side;
        a.effects.clear();
        key(&mut a, KeyCode::Char('e'));
        assert_eq!(a.active_ws().tabs.len(), before + 1);
        assert_eq!(a.effects, vec![Effect::Respawn { id: t.id.clone() }]);

        a.mode = Mode::Navigation;
        a.focus = Focus::Side;
        key(&mut a, KeyCode::Down); // old_rl.rs, deleted
        key(&mut a, KeyCode::Char('e'));
        assert!(a.flash.as_ref().unwrap().0.contains("deleted"));

        a.editor = "code -w".into();
        key(&mut a, KeyCode::Down); // untracked, sorted: migrations/0007_cart.sql
        key(&mut a, KeyCode::Char('e'));
        assert_eq!(
            a.active_tab().unwrap().launch,
            Launch::ShellCommand { line: "code -w 'migrations/0007_cart.sql'".into(), env: vec![] }
        );
    }

    #[test]
    fn file_tree_keys() {
        let d = crate::testutil::TempDir::new();
        std::fs::create_dir_all(d.0.join("src")).unwrap();
        std::fs::write(d.0.join("src/main.rs"), "").unwrap();
        let mut a = app();
        a.side.set_root(&d.0);
        key(&mut a, KeyCode::Char('f'));
        key(&mut a, KeyCode::Right); // open src (does not change tab)
        let tab = a.active_ws().active_tab;
        assert_eq!(a.side.files.len(), 2);
        key(&mut a, KeyCode::Down);
        key(&mut a, KeyCode::Left); // back to src, closed
        assert_eq!((a.side.files.len(), a.side.files_cursor), (1, 0));
        key(&mut a, KeyCode::Enter); // Enter toggles folders too
        key(&mut a, KeyCode::Down);
        key(&mut a, KeyCode::Enter); // file: opens the editor
        assert_eq!(a.active_tab().unwrap().kind, TabKind::Editor { file: "src/main.rs".into() });
        assert_ne!(a.active_ws().active_tab, tab);
    }

    #[test]
    fn mouse_clicks_and_wheel() {
        let mut a = app();
        // A project header folds it, then a workspace, then double click
        // enters the tab.
        a.on_mouse(Target::Project(1), MouseAct::Click);
        assert_eq!((a.project, a.header, a.projects[1].collapsed), (1, Some(1), true));
        let fix = WsRef { project: 1, folder: 0, workspace: 2 };
        a.on_mouse(Target::Workspace(fix), MouseAct::Click);
        assert_eq!((a.active, a.mode), (fix, Mode::Navigation));
        let id = active_id(&a);
        a.on_attached(&id);
        a.on_mouse(Target::Workspace(fix), MouseAct::DoubleClick);
        assert_eq!(a.mode, Mode::Terminal);

        // Clicking elsewhere leaves the tab; clicking the terminal goes back.
        a.on_mouse(Target::SideView(SideView::Changes), MouseAct::Click);
        assert_eq!((a.mode, a.focus, a.side.view), (Mode::Navigation, Focus::Side, SideView::Changes));
        a.on_mouse(Target::Terminal, MouseAct::Click);
        assert_eq!(a.mode, Mode::Terminal);

        // Side entries: click selects, double click opens.
        a.on_mouse(Target::SideEntry(1), MouseAct::Click);
        assert_eq!((a.side.changes_cursor, a.mode), (1, Mode::Navigation));
        let tabs = a.active_ws().tabs.len();
        a.on_mouse(Target::SideEntry(1), MouseAct::DoubleClick);
        assert_eq!(a.active_ws().tabs.len(), tabs + 1);
        assert_eq!(a.active_tab().unwrap().name, "Δ Cargo.toml");

        // Wheel: lists move, tabs cycle, terminal is left to main.
        let mut b = app();
        b.on_mouse(Target::Sidebar, MouseAct::WheelDown);
        assert_eq!(b.active, WsRef { project: 0, folder: 0, workspace: 0 }, "deck has one workspace");
        assert_eq!(b.header, Some(1), "on tienda's header");
        b.on_mouse(Target::Sidebar, MouseAct::WheelDown);
        assert_eq!((b.active, b.header), (WsRef { project: 1, folder: 0, workspace: 0 }, None));
        b.on_mouse(Target::SidePanel, MouseAct::WheelDown);
        assert_eq!(b.side.files_cursor, 0, "fake files list is empty");
        b.on_mouse(Target::Tab(0), MouseAct::WheelDown);
        assert_eq!(b.active_ws().active_tab, 1 % b.active_ws().tabs.len().max(1));

        // Dialogs swallow clicks; the help closes on one.
        b.overlay = Overlay::Help;
        b.on_mouse(Target::Project(0), MouseAct::Click);
        assert_eq!((b.overlay.clone(), b.project), (Overlay::None, 1));
        b.overlay = Overlay::Relaunch { count: 1 };
        b.on_mouse(Target::Project(0), MouseAct::Click);
        assert_eq!(b.project, 1);
    }

    fn open_pal(a: &mut App) {
        ctrl(a, 'p');
        assert_eq!(a.effects.pop(), Some(Effect::LoadPalette));
        a.open_palette(vec!["src/main.rs".into(), "src/cart/mod.rs".into()], vec![cmd("lint", None)]);
    }

    fn pal(a: &App) -> &Palette {
        match &a.overlay {
            Overlay::Palette(p) => p,
            o => panic!("no palette: {o:?}"),
        }
    }

    #[test]
    fn palette_jumps_to_tabs_across_projects() {
        let mut a = app();
        let id = a.projects[1].folders[0].workspaces[1].tabs[2].id.clone();
        a.on_attached(&id);
        open_pal(&mut a);
        assert_eq!(pal(&a).entries[0].kind, Kind::Tab, "tabs of the shown project first");
        assert!(pal(&a).matches.iter().all(|m| pal(&a).entries[m.entry].kind != Kind::File));
        typ(&mut a, "cargo watch");
        assert_eq!(pal(&a).selected_entry().unwrap().label, "cargo watch · feat/shopping-cart");
        key(&mut a, KeyCode::Enter);
        assert_eq!(a.overlay, Overlay::None);
        assert_eq!(a.active, WsRef { project: 1, folder: 0, workspace: 1 });
        assert_eq!(active_id(&a), id);
        assert_eq!(a.mode, Mode::Terminal, "a running tab is entered");
    }

    #[test]
    fn palette_files_commands_templates_and_actions() {
        let mut a = app();
        open_pal(&mut a);
        typ(&mut a, "/cart");
        assert_eq!(pal(&a).matches.len(), 1);
        key(&mut a, KeyCode::Enter);
        assert_eq!(a.active_tab().unwrap().kind, TabKind::Editor { file: "src/cart/mod.rs".into() });

        let mut a = app();
        open_pal(&mut a);
        typ(&mut a, "lint");
        key(&mut a, KeyCode::Enter);
        assert_eq!(a.active_tab().unwrap().launch, Launch::ShellCommand { line: "run lint".into(), env: vec![] });

        let mut a = app();
        open_pal(&mut a);
        typ(&mut a, "new tab: shell");
        key(&mut a, KeyCode::Enter);
        assert_eq!(a.active_tab().unwrap().launch, Launch::Shell);

        let mut a = app();
        open_pal(&mut a);
        typ(&mut a, ">zen");
        key(&mut a, KeyCode::Enter);
        assert!(a.layout.zen);

        let mut a = app();
        let id = active_id(&a);
        a.on_attached(&id);
        open_pal(&mut a);
        typ(&mut a, ">quit");
        key(&mut a, KeyCode::Enter);
        assert!(matches!(a.overlay, Overlay::Quit { .. }), "quitting still asks");
    }

    #[test]
    fn palette_mouse() {
        let mut a = app();
        open_pal(&mut a);
        a.on_mouse(Target::PaletteEntry(1), MouseAct::Click);
        assert_eq!(pal(&a).selected, 1);
        a.on_mouse(Target::Sidebar, MouseAct::WheelDown);
        assert_eq!(pal(&a).selected, 2);
        let picked = pal(&a).entries[pal(&a).matches[2].entry].item.clone();
        a.on_mouse(Target::PaletteEntry(2), MouseAct::DoubleClick);
        assert_eq!(a.overlay, Overlay::None);
        if let Item::Tab { ws, index } = picked {
            assert_eq!((a.active, a.active_ws().active_tab), (ws, index));
        }
    }

    #[test]
    fn side_panel_focus_and_zen() {
        let mut a = app();
        key(&mut a, KeyCode::Char('g'));
        assert_eq!(a.focus, Focus::Side);
        assert_eq!(a.side.view, SideView::Changes);
        key(&mut a, KeyCode::Down);
        assert_eq!(a.side.changes_cursor, 1);
        key(&mut a, KeyCode::Char('z'));
        assert!(a.layout.zen);
        assert_eq!(a.focus, Focus::Tree);
        key(&mut a, KeyCode::Tab);
        assert_eq!(a.focus, Focus::Tree, "cannot focus a hidden panel");
    }

    fn cmd(name: &str, key: Option<char>) -> SavedCommand {
        SavedCommand { name: name.into(), run: format!("run {name}"), key, env: vec![], origin: crate::config::Origin::Global }
    }

    #[test]
    fn commands_dialog_launches_by_enter_digit_or_key() {
        let mut a = app();
        key(&mut a, KeyCode::Char('c'));
        assert_eq!(a.effects, vec![Effect::LoadCommands]);
        a.effects.clear();
        a.open_commands(vec![cmd("lint", None), cmd("db", Some('d')), cmd("test", None)]);
        key(&mut a, KeyCode::Char('2')); // position 2 has its own key: ignored
        assert!(matches!(a.overlay, Overlay::Commands { .. }));
        key(&mut a, KeyCode::Char('d'));
        let t = a.active_tab().unwrap();
        assert_eq!(t.name, "db");
        assert_eq!(t.launch, Launch::ShellCommand { line: "run db".into(), env: vec![] });
        assert_eq!(a.mode, Mode::Terminal);

        let mut b = app();
        b.open_commands(vec![cmd("lint", None), cmd("test", None)]);
        key(&mut b, KeyCode::Down);
        key(&mut b, KeyCode::Enter);
        assert_eq!(b.active_tab().unwrap().name, "test");

        let mut c = app();
        c.open_commands(vec![]);
        assert_eq!(c.overlay, Overlay::None);
        assert!(c.flash.is_some());
    }

    #[test]
    fn save_command_only_for_commands_and_programs() {
        let mut a = app();
        key(&mut a, KeyCode::Char('s')); // shell
        assert!(a.effects.is_empty());
        assert!(a.flash.is_some());
        key(&mut a, KeyCode::Right); // claude
        key(&mut a, KeyCode::Char('s'));
        assert_eq!(a.effects, vec![Effect::SaveCommand { name: "claude".into(), run: "claude".into() }]);
    }

    #[test]
    fn relaunch_offer_starts_every_stopped_tab() {
        let mut a = app();
        let running = active_id(&a);
        a.on_attached(&running);
        a.offer_relaunch();
        assert_eq!(a.overlay, Overlay::Relaunch { count: a.tabs().count() - 1 });
        a.overlay = Overlay::None;
        // The visible, not yet started tab is not counted either.
        a.on_exited(&running, 0);
        a.on_daemon_reset();
        a.offer_relaunch();
        let total = a.tabs().count();
        assert_eq!(a.overlay, Overlay::Relaunch { count: total - 1 });
        key(&mut a, KeyCode::Char('y'));
        assert_eq!(a.effects.len(), total - 1);
        assert!(!a.effects.contains(&Effect::Start { id: running }));
        let mut b = app();
        b.offer_relaunch();
        key(&mut b, KeyCode::Char('n'));
        assert!(b.effects.is_empty());
        assert_eq!(b.overlay, Overlay::None);
    }

    #[test]
    fn selection_reads_in_order_either_way() {
        let sel = Selection { tab: "t".into(), anchor: (3, 5), head: (1, 2) };
        assert_eq!(sel.range(), ((1, 2), (3, 5)));
        assert!(sel.contains(1, 2) && sel.contains(2, 0) && sel.contains(3, 5));
        assert!(!sel.contains(1, 1) && !sel.contains(3, 6));
        assert!(Selection { tab: "t".into(), anchor: (1, 1), head: (1, 1) }.is_empty());
    }

    #[test]
    fn new_project_and_add_folder() {
        let mut a = app();
        key(&mut a, KeyCode::Char('p'));
        // A folder that doesn't exist: no suggestions get in the way.
        for c in "/nonexistent-deck/x".chars() {
            key(&mut a, KeyCode::Char(c));
        }
        key(&mut a, KeyCode::Enter);
        assert_eq!(a.effects, vec![Effect::NewProject { name: "x".into(), path: "/nonexistent-deck/x".into() }]);
        let folder = a.projects[0].folders[0].clone();
        a.add_project("nuevo".into(), folder.clone());
        assert_eq!(a.project, a.projects.len() - 1);
        assert_eq!(a.projects[a.project].name, "nuevo");

        key(&mut a, KeyCode::Char('a'));
        for c in "/nonexistent-deck/y".chars() {
            key(&mut a, KeyCode::Char(c));
        }
        key(&mut a, KeyCode::Enter);
        assert_eq!(a.effects.last(), Some(&Effect::AddFolder { path: "/nonexistent-deck/y".into() }));
        a.add_folder(folder.clone());
        assert!(a.flash.is_some(), "duplicate folder rejected");
        let mut other = folder;
        other.repo_path = "/otra".into();
        a.add_folder(other);
        assert_eq!(a.projects[a.project].folders.len(), 2);
        assert_eq!(a.active, WsRef { project: a.project, folder: 1, workspace: 0 });
    }

    #[test]
    fn new_workspace_uses_main_branch_as_base() {
        let mut a = app();
        a.cycle_project(1); // tienda: backend
        key(&mut a, KeyCode::Char('w'));
        let Overlay::NewWorkspace { form, repo, folder } = &a.overlay else { panic!("{:?}", a.overlay) };
        assert_eq!(form.base.value, "dev");
        assert_eq!(folder, "backend");
        let repo = repo.clone();
        assert_eq!(a.effects, vec![Effect::LoadBranches { repo: repo.clone() }]);
        a.effects.clear();
        // The branch list arrives: the base can be picked from it.
        let b = |name: &str, current: bool| crate::git::Branch {
            name: name.into(),
            remote: name.starts_with("origin/"),
            current,
            date: String::new(),
            subject: String::new(),
        };
        a.branches_loaded(Path::new("/elsewhere"), vec![b("other", true)]);
        a.branches_loaded(&repo, vec![b("feat/old", false), b("dev", true), b("origin/dev", false)]);
        let Overlay::NewWorkspace { form, .. } = &a.overlay else { panic!() };
        assert_eq!((form.base.value.as_str(), form.branches.len()), ("dev", 3), "another repo's list is ignored");
        typ(&mut a, "feat/x");
        key(&mut a, KeyCode::Tab);
        key(&mut a, KeyCode::Down);
        key(&mut a, KeyCode::Enter);
        assert_eq!(a.effects, vec![Effect::CreateWorkspace { repo: repo.clone(), branch: "feat/x".into(), base: "origin/dev".into() }]);

        let path = PathBuf::from("/tmp/backend-wt/feat-x");
        let ws = crate::state::new_workspace(&path, WorkspaceKind::Worktree { branch: "feat/x".into(), base: "dev".into() });
        a.workspace_created(&repo, ws);
        assert_eq!(a.active_ws().path, path);
        assert_eq!(a.active, WsRef { project: 1, folder: 0, workspace: 3 });
    }

    #[test]
    fn delete_workspace_refuses_main_and_dirty_worktrees() {
        let mut a = app();
        a.cycle_project(1);
        key(&mut a, KeyCode::Up);
        key(&mut a, KeyCode::Char('X')); // dev: main checkout
        assert!(a.effects.is_empty());
        assert!(a.flash.as_ref().unwrap().0.contains("main checkout"));

        key(&mut a, KeyCode::Down); // feat/shopping-cart (worktree)
        key(&mut a, KeyCode::Char('X'));
        let Some(Effect::CheckWorkspace { repo, path }) = a.effects.pop() else { panic!() };
        // The demo path does not exist: offered as "forget", ignoring changes.
        a.confirm_delete_ws(repo.clone(), path.clone(), Ok(vec![" M src/a.rs".into()]));
        assert!(matches!(a.overlay, Overlay::ConfirmDeleteWs { missing: true, .. }));
        key(&mut a, KeyCode::Char('b'));
        assert!(matches!(a.overlay, Overlay::ConfirmDeleteWs { delete_branch: false, .. }), "no branch option when missing");
        key(&mut a, KeyCode::Char('y'));
        assert_eq!(a.effects, vec![Effect::RemoveWorkspace { repo, path: path.clone(), branch: None }]);
        a.effects.clear();

        let tabs = a.active_ws().tabs.len();
        a.workspace_removed(&path);
        assert_eq!(a.effects.len(), tabs, "its tabs are killed");
        assert!(a.workspace_at(&path).is_none());
        assert_eq!(a.active_ws().name, "fix/auth");
    }

    #[test]
    fn delete_existing_worktree_checks_changes() {
        let d = crate::testutil::TempDir::new();
        let mut a = app();
        a.cycle_project(1);
        key(&mut a, KeyCode::Down);
        let real = d.0.clone();
        a.projects[1].folders[0].workspaces[1].path = real.clone();
        let repo = a.projects[1].folders[0].repo_path.clone();
        a.confirm_delete_ws(repo.clone(), real.clone(), Ok(vec!["?? nuevo.txt".into()]));
        assert_eq!(a.overlay, Overlay::None);
        assert!(a.flash.as_ref().unwrap().0.contains("1 uncommitted change(s) (nuevo.txt…)"));
        a.confirm_delete_ws(repo.clone(), real.clone(), Ok(vec![]));
        key(&mut a, KeyCode::Char('b'));
        key(&mut a, KeyCode::Char('y'));
        assert_eq!(
            a.effects,
            vec![Effect::RemoveWorkspace { repo, path: real, branch: Some("feat/shopping-cart".into()) }]
        );
    }

    #[test]
    fn open_at_prefers_the_workspace_at_path() {
        let mut a = app();
        let path = a.projects[1].folders[1].workspaces[1].path.clone();
        a.open_at(0, Some(&path));
        assert_eq!(a.active, WsRef { project: 1, folder: 1, workspace: 1 });
        a.open_at(2, Some(std::path::Path::new("/nada")));
        assert_eq!(a.project, 2);
        a.open_at(9, None);
        assert_eq!(a.project, 2, "out of range is ignored");
        let id = a.projects[1].folders[0].workspaces[1].tabs[2].id.clone();
        let (ws, t) = a.find_tab(&id).unwrap();
        assert_eq!((ws.name.as_str(), t.name.as_str()), ("feat/shopping-cart", "cargo watch"));
    }

    #[test]
    fn flash_expires() {
        let mut a = app();
        key(&mut a, KeyCode::Char('X')); // main checkout: refused with a message
        assert!(a.flash.is_some());
        for _ in 0..=FLASH_TICKS + 1 {
            a.on_tick();
        }
        assert!(a.flash.is_none());
    }
}
